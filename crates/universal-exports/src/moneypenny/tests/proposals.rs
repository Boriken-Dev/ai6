//! What a proposal shows the person before they confirm it: the kinds a tool may reach, what
//! the request would do, and what must still hold when they confirm.

use super::*;
use ai6::directorates::m::mission::MissionState;

fn write_tool(name: &str) -> &'static super::super::actions::WriteTool {
    super::super::actions::write_tools()
        .iter()
        .find(|tool| tool.name == name)
        .unwrap()
}

/// The proposals among the frames of a finished turn, oldest first.
fn proposals_in(frames: &[Value]) -> Vec<Value> {
    frames
        .iter()
        .filter(|frame| frame["type"] == "entry" && frame["entry"]["role"] == "proposal")
        .map(|frame| frame["entry"]["data"].clone())
        .collect()
}

/// The text of a tool call's answer.
fn said(answer: &Value) -> &str {
    answer["content"][0]["text"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn an_mcp_tool_listing_starts_the_named_server_on_the_named_station_only_after_confirm() {
    use ai6::ConfigProvider;

    let directory = crate::controls::tests::CaseDir::new();
    std::fs::write(
        directory.path().join("loadouts.toml"),
        "[loadout.007]\nmcp = [\"files\"]\n[mcp.files]\ncommand = [\"mcp-files\"]\n",
    )
    .unwrap();
    let source = Arc::new(ai6::FileProvider::new(directory.path()));
    source.load("").unwrap();
    let served = served_with(AssistantConfig::default(), Some(source)).await;
    let (mut app, job) = accepted(&served, &served.operator, "List the tools.").await;
    let input = json!({"name": "files", "station_id": "worker"});
    let proposed = call_tool(&served, &job.mcp_token, "propose_mcp_tools", input).await;
    assert_eq!(proposed["isError"], false, "{proposed}");
    let frames = finish(&served, &mut app, &job).await;
    let proposal = proposal_of(&frames);
    let summary = proposal["summary"].as_str().unwrap();
    assert!(
        summary.contains("MCP server files on Station worker"),
        "{summary}"
    );
    assert!(
        summary.contains("starts the server's configured command"),
        "{summary}"
    );

    let client = reqwest::Client::new();
    let next = |station, wait_ms| {
        client
            .get(format!(
                "{}/v1/station/mcp-tools/next?station={station}&wait_ms={wait_ms}",
                served.base
            ))
            .bearer_auth(STATION_TOKEN)
    };
    assert_eq!(
        next("worker", 0).send().await.unwrap().status(),
        StatusCode::NO_CONTENT
    );
    assert!(audits(&served, "mcp.tools").is_empty());

    app.send(WsMessage::Text(
        json!({"type": "confirm", "proposal": proposal["id"]})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let request: Value = next("worker", 3000)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(request["server"], "files");
    assert_eq!(request["station"], "worker");
    let id = request["id"].as_str().unwrap();
    let answered = client
        .post(format!("{}/v1/station/mcp-tools/{id}/result", served.base))
        .bearer_auth(STATION_TOKEN)
        .json(&json!({
            "server": "files", "station_id": "worker", "at": 1.0,
            "tools": [{"name": "read_file", "input_schema": {"type": "object"}}],
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(answered.status(), StatusCode::NO_CONTENT);
    let frames = receive_until(&mut app, |frame| {
        frame["type"] == "proposal"
            && frame["proposal"]["id"] == proposal["id"]
            && frame["proposal"]["status"] != "confirming"
    })
    .await;
    let settled = proposal_of(&frames);
    assert_eq!(settled["status"], "done", "{settled}");
    assert!(
        settled["result"].as_str().unwrap().contains("read_file"),
        "{settled}"
    );
    let audited = audits(&served, "mcp.tools");
    assert_eq!(audited.len(), 1);
    assert_eq!(audited[0].actor, "operator-007");
    assert_eq!(audited[0].target, "mcp files (station:worker)");
}

#[test]
fn an_apply_takes_the_kinds_a_roster_edit_takes_and_no_other() {
    let apply = write_tool("propose_resources_apply");
    let current = ai6::AssistantSettings::default();
    for refused in [
        json!({"records": [{"kind": "secrets", "key": "k", "definition": {}}]}),
        json!({"records": [{"kind": "agents", "key": "a", "definition": {}},
                           {"kind": "unex", "key": "unex", "definition": {}}]}),
        json!({"records": [{"kind": "secret_providers", "key": "k", "definition": {}}]}),
        json!({"records": [{"kind": "agent", "key": "a", "definition": {}}]}),
        json!({"records": [{"kind": "agents", "key": "a", "definition": {}, "extra": 1}]}),
        json!({"records": [{"kind": "agents", "key": "a", "definition": []}]}),
        json!({"records": [{"kind": "assistant", "key": "moneypenny", "definition": {}}]}),
        json!({"records": [{"kind": "assistant", "key": "settings",
                            "definition": {"unknown": 1}}]}),
        json!({"records": [{"kind": "assistant", "key": "settings",
                            "definition": {"personal_repo": "ext::sh"}}]}),
    ] {
        assert!(
            apply.draft(&refused, "p", Some(&current)).is_err(),
            "{refused}"
        );
    }
    for kind in ["operations", "agents", "roles", "covers"] {
        let input = json!({"records": [{"kind": kind, "key": "k", "definition": {}}]});
        assert!(apply.draft(&input, "p", None).is_ok(), "{kind}");
    }
    // No proposal reaches where a secret comes from, whoever would confirm it.
    for kind in ["secret_providers", "secret_provider", "secrets"] {
        let edit = json!({"kind": kind, "key": "k", "definition": {}});
        let edit = write_tool("propose_roster_edit").draft(&edit, "p", None);
        assert!(edit.is_err(), "{kind}");
        let removal = json!({"kind": kind, "key": "k"});
        let removal = write_tool("propose_roster_removal").draft(&removal, "p", None);
        assert!(removal.is_err(), "{kind}");
    }
}

#[test]
fn an_apply_shows_what_her_own_settings_are_outside_the_policy_as_a_roster_edit_does() {
    let apply = write_tool("propose_resources_apply");
    let loose = json!({"records": [
        {"kind": "agents", "key": "a", "definition": {}},
        {"kind": "assistant", "key": "settings", "definition": {"allow_elevated": true}},
    ]});
    let draft = apply
        .draft(&loose, "p", Some(&ai6::AssistantSettings::default()))
        .unwrap();
    assert!(
        draft
            .outside
            .findings
            .iter()
            .any(|finding| finding.key == "allow_elevated"),
        "{:?}",
        draft.outside
    );
    let unknown = apply.draft(&loose, "p", None).unwrap_err();
    assert!(
        unknown.text.starts_with("Nothing was proposed"),
        "{}",
        unknown.text
    );
}

#[cfg(feature = "cli")]
#[tokio::test]
async fn an_apply_shows_what_each_record_comes_to_and_what_it_is_outside_the_policy_and_stores_nothing()
 {
    use ai6::{ConfigProvider, ConfigRecord, SqlProvider};

    let directory = crate::controls::tests::CaseDir::new();
    let location = format!("sqlite:{}", directory.path().join("roster.db").display());
    let source = Arc::new(SqlProvider::open(&location).unwrap());
    source
        .put(
            ConfigRecord::Operation,
            &ai6::ConfigScope::Global,
            "G",
            &crate::rec(json!({"roster": ["007"]})),
        )
        .unwrap();
    source
        .put(
            ConfigRecord::Agent,
            &ai6::ConfigScope::Global,
            "007",
            &crate::rec(json!({"handler": "mock-agent", "priority": 1})),
        )
        .unwrap();
    let served = served_with(
        tuned(|limits| limits.apply_records = ai6::Limit::at(2)),
        Some(source.clone()),
    )
    .await;
    let (mut app, job) = accepted(&served, &served.operator, "Apply these.").await;
    let token = &job.mcp_token;
    let revision = source.revision("").unwrap();

    let mixed = call_tool(
        &served,
        token,
        "propose_resources_apply",
        json!({"records": [
            {"kind": "agents", "key": "008", "definition": {"handler": "mock-agent"}},
            {"kind": "agents", "key": "007",
             "definition": {"handler": "mock-agent", "priority": 5}},
        ]}),
    )
    .await;
    assert_eq!(mixed["isError"], false, "{mixed}");
    let loose = call_tool(
        &served,
        token,
        "propose_resources_apply",
        json!({"records": [
            {"kind": "assistant", "key": "settings", "definition": {"allow_elevated": true}},
        ]}),
    )
    .await;
    assert_eq!(loose["isError"], false, "{loose}");

    // More records than the deployment allows, a kind the roster route serves but she may not
    // propose, and a record the roster would refuse are not proposals.
    let many = call_tool(
        &served,
        token,
        "propose_resources_apply",
        json!({"records": [
            {"kind": "agents", "key": "a1", "definition": {"handler": "mock-agent"}},
            {"kind": "agents", "key": "a2", "definition": {"handler": "mock-agent"}},
            {"kind": "agents", "key": "a3", "definition": {"handler": "mock-agent"}},
        ]}),
    )
    .await;
    assert_eq!(many["isError"], true, "{many}");
    assert!(said(&many).contains("at most 2 records"), "{}", said(&many));
    let secrets = call_tool(
        &served,
        token,
        "propose_resources_apply",
        json!({"records": [{"kind": "secrets", "key": "k", "definition": {}}]}),
    )
    .await;
    assert_eq!(secrets["isError"], true, "{secrets}");
    let bad = call_tool(
        &served,
        token,
        "propose_resources_apply",
        json!({"records": [{"kind": "agents", "key": "009", "definition": {"clearance": "root"}}]}),
    )
    .await;
    assert_eq!(bad["isError"], true, "{bad}");
    assert!(said(&bad).contains("would refuse"), "{}", said(&bad));

    let frames = finish(&served, &mut app, &job).await;
    let proposals = proposals_in(&frames);
    assert_eq!(proposals.len(), 2, "{proposals:?}");
    let shown = proposals[0]["summary"].as_str().unwrap();
    assert_eq!(
        shown,
        "Apply 2 roster records at once (agent/008: created; agent/007: changed)"
    );
    assert!(shown.contains("008: created"), "{shown}");
    assert!(shown.contains("007: changed"), "{shown}");
    let outside = &proposals[1];
    assert_eq!(
        outside["summary"],
        "Apply 1 roster records at once (assistant/settings: created)"
    );
    let findings = outside["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "named once: {outside}");
    assert_eq!(findings[0]["key"], "allow_elevated", "{outside}");
    assert_eq!(findings[0]["policy"], "default", "{outside}");
    assert_eq!(findings[0]["response"], "report", "{outside}");
    // The one with a new finding is held by the roster until it is confirmed there: a 200 that
    // applied nothing is shown as held, not as done.
    app.send(WsMessage::Text(
        json!({"type": "confirm", "proposal": proposals[1]["id"]})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let frames = receive_until(&mut app, |frame| {
        frame["type"] == "proposal"
            && frame["proposal"]["status"] != "pending"
            && frame["proposal"]["status"] != "confirming"
    })
    .await;
    let settled = proposal_of(&frames);
    assert_eq!(settled["status"], "held", "{settled}");
    assert!(
        settled["result"]
            .as_str()
            .unwrap()
            .starts_with("AI6 answered 200 but applied nothing"),
        "{settled}"
    );
    assert!(source.load("").unwrap().roster.agent(None, "008").is_err());
    assert_eq!(source.revision("").unwrap(), revision);
}

/// A green ink request of Agent 007 to push `origin/main` in Mission `mission-g`, waiting.
fn waiting(
    served: &Served,
    retry: &str,
    options: Vec<ai6::ApprovalOption>,
) -> ai6::ApprovalRequest {
    let now = crate::unix_timestamp().ok().unwrap();
    let request = ai6::ApprovalRequest::try_new(
        "G",
        ai6::MissionId::try_new("mission-g").unwrap(),
        ai6::RunId::try_new("run-g").unwrap(),
        "007",
        ai6::ActionScope::try_new("push", "origin/main").unwrap(),
        "Ship the fix.",
        retry,
        &Default::default(),
    )
    .unwrap()
    .options(options)
    .expiring(now, Duration::from_secs(3600));
    served.registry.request_approval(&request).unwrap();
    request
}

#[tokio::test]
async fn a_green_ink_proposal_shows_what_the_dialog_shows_and_is_refused_for_what_is_not_there() {
    let served = served(AssistantConfig::default()).await;
    let request = waiting(
        &served,
        "a",
        vec![ai6::ApprovalOption::new(
            "safe",
            "Push the reviewed branch",
            "detail",
            "origin/review",
        )],
    );
    let (mut app, job) = accepted(&served, &served.operator, "Decide.").await;
    let token = &job.mcp_token;
    let approve = call_tool(
        &served,
        token,
        "propose_green_ink",
        json!({"operation_id": "G", "request_id": request.id, "change": "approve",
               "body": {"option": "safe", "expires_in_secs": 600, "note": "ok"}}),
    )
    .await;
    assert_eq!(approve["isError"], false, "{approve}");
    let reject = call_tool(
        &served,
        token,
        "propose_green_ink",
        json!({"operation_id": "G", "request_id": request.id, "change": "reject"}),
    )
    .await;
    assert_eq!(reject["isError"], false, "{reject}");
    for refused in [
        json!({"operation_id": "G", "request_id": request.id, "change": "approve",
               "body": {"option": "nothing"}}),
        json!({"operation_id": "G", "request_id": "green-ink-not-there", "change": "approve"}),
    ] {
        let answer = call_tool(&served, token, "propose_green_ink", refused).await;
        assert_eq!(answer["isError"], true, "{answer}");
    }
    let frames = finish(&served, &mut app, &job).await;
    let proposals = proposals_in(&frames);
    assert_eq!(proposals.len(), 2, "{proposals:?}");
    let approving = proposals[0]["summary"].as_str().unwrap();
    for shown in [
        "007 push Push the reviewed branch (origin/review) in Mission mission-g",
        "600 seconds",
        "(Unix seconds)",
    ] {
        assert!(approving.contains(shown), "{shown}: {approving}");
    }
    let refusing = proposals[1]["summary"].as_str().unwrap();
    assert!(
        refusing.starts_with("Refuse 007 push origin/main in Mission mission-g"),
        "{refusing}"
    );
}

#[tokio::test]
async fn a_question_nobody_answers_is_approved_or_rejected_and_never_sent_back() {
    let served = served(AssistantConfig::default()).await;
    let now = crate::unix_timestamp().ok().unwrap();
    let request = ai6::ApprovalRequest::try_new(
        "G",
        ai6::MissionId::try_new("report-1").unwrap(),
        ai6::RunId::try_new("report").unwrap(),
        "M",
        ai6::ActionScope::try_new("decision", "report:1").unwrap(),
        "May we drop it?",
        "one",
        &Default::default(),
    )
    .unwrap()
    .expiring(now, Duration::from_secs(3600));
    served.registry.request_approval(&request).unwrap();
    let (mut app, job) = accepted(&served, &served.operator, "Decide.").await;
    let propose = |change: &'static str, body: serde_json::Value| {
        let request = json!({"operation_id": "G", "request_id": request.id, "change": change,
                             "body": body});
        call_tool(&served, &job.mcp_token, "propose_green_ink", request)
    };
    for (change, body) in [
        ("rework", json!({"note": "why"})),
        ("say", json!({"text": "why"})),
    ] {
        let answer = propose(change, body).await;
        assert_eq!(answer["isError"], true, "{answer}");
        assert!(
            answer.to_string().contains("approve or reject it"),
            "{answer}"
        );
    }
    let answer = propose("reject", json!({"reason": "why"})).await;
    assert_eq!(answer["isError"], false, "{answer}");
    finish(&served, &mut app, &job).await;
}

#[tokio::test]
async fn a_green_ink_proposal_is_signed_only_while_the_request_is_what_the_person_was_shown() {
    let served = served(AssistantConfig::default()).await;
    let steady = waiting(&served, "steady", Vec::new());
    let moved = waiting(&served, "moved", Vec::new());
    let revised = waiting(&served, "revised", Vec::new());
    let (mut app, job) = accepted(&served, &served.operator, "Decide.").await;
    for request in [&steady, &moved, &revised] {
        let proposed = call_tool(
            &served,
            &job.mcp_token,
            "propose_green_ink",
            json!({"operation_id": "G", "request_id": request.id, "change": "approve"}),
        )
        .await;
        assert_eq!(proposed["isError"], false, "{proposed}");
    }
    let frames = finish(&served, &mut app, &job).await;
    let proposals = proposals_in(&frames);
    // Another person's decision lands between the proposal and the Confirm.
    let rejected = reqwest::Client::new()
        .post(format!(
            "{}/v1/user/operations/G/green-ink/{}/reject",
            served.base, moved.id
        ))
        .bearer_auth(&served.operator)
        .json(&json!({"reason": "no", "revision": 1}))
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), StatusCode::OK);
    // Another person sends a third back and its Agent asks again: revision 2 is not what was
    // proposed, and revision 1 is not what is signed.
    let now = crate::unix_timestamp().ok().unwrap();
    served
        .registry
        .amend_approval(
            "G",
            &revised.id,
            &ai6::Amendment::Rework {
                by: "operator-007".into(),
                revision: 1,
                note: "change it".into(),
                at: now,
            },
            now,
        )
        .unwrap();
    served
        .registry
        .amend_approval(
            "G",
            &revised.id,
            &ai6::Amendment::Revise(ai6::Revising::new(
                ai6::RunId::try_new("run-g").unwrap(),
                "Ship the fix.",
                "origin/next",
                Vec::new(),
                now + 1.0,
                now + 3600.0,
            )),
            now + 1.0,
        )
        .unwrap();
    for (proposal, outcome) in [
        (&proposals[1], "failed"),
        (&proposals[2], "failed"),
        (&proposals[0], "done"),
    ] {
        app.send(WsMessage::Text(
            json!({"type": "confirm", "proposal": proposal["id"]})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
        let frames = receive_until(&mut app, |frame| {
            frame["type"] == "proposal"
                && frame["proposal"]["status"] != "pending"
                && frame["proposal"]["status"] != "confirming"
        })
        .await;
        let settled = proposal_of(&frames);
        assert_eq!(settled["status"], outcome, "{settled}");
        if outcome == "failed" {
            assert!(
                settled["result"]
                    .as_str()
                    .unwrap()
                    .contains("not what the proposal showed"),
                "{settled}"
            );
        }
    }
    // Only the request that held was signed, and only it was audited as confirmed.
    assert_eq!(audits(&served, "green_ink.approved").len(), 1);
    assert_eq!(audits(&served, "moneypenny.confirmed").len(), 1);
}

#[test]
fn a_library_approval_preview_names_its_trust_and_rejects_model_supplied_confirmation_fields() {
    let approve = write_tool("propose_library_approval");
    let draft = |trust: &str| {
        approve.draft(
            &json!({"station_id": "hq",
                    "body": {"file": "a.so", "digest": "d", "trust": trust}}),
            "p",
            None,
        )
    };
    let publisher = draft("publisher").unwrap();
    assert!(
        publisher
            .summary
            .contains("the same publisher key signs, not only these bytes"),
        "{}",
        publisher.summary
    );
    let pin = draft("pin").unwrap();
    assert!(
        pin.summary.contains("exactly these bytes"),
        "{}",
        pin.summary
    );
    assert_eq!(
        pin.call.body,
        ai6::wire::OpaqueJson::capture(json!({"file": "a.so", "digest": "d", "trust": "pin"})).ok()
    );
    assert!(draft("unsigned").is_err());
    for refused in [
        json!({"file": "a.so", "digest": "d", "trust": "pin", "confirm": true}),
        json!({"file": "a.so", "digest": "d", "trust": "pin", "record_revision": "r"}),
        json!({"file": "a.so", "digest": "d", "trust": "publisher", "publisher": "key"}),
        json!({"file": "a.so", "digest": "d"}),
    ] {
        let input = json!({"station_id": "hq", "body": refused});
        assert!(approve.draft(&input, "p", None).is_err(), "{input}");
    }
}

#[cfg(feature = "cli")]
#[tokio::test]
async fn one_confirm_approves_the_previewed_library_and_refuses_a_changed_digest_or_revision() {
    use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};

    let directory = crate::controls::tests::CaseDir::new();
    let location = format!("sqlite:{}", directory.path().join("roster.db").display());
    let source = Arc::new(SqlProvider::open(&location).unwrap());
    let station_id = "library-station";
    let station = ConfigScope::Station(station_id.to_owned());
    let approved_digest = format!("sha256:{}", "ab".repeat(32));
    let replacement_digest = format!("sha256:{}", "cd".repeat(32));
    let publisher = format!("ed25519:{}", "12".repeat(32));
    source
        .put(
            ConfigRecord::Plugin,
            &ConfigScope::Global,
            "known.so",
            &crate::rec(json!({"publisher": publisher})),
        )
        .unwrap();
    let prior = json!({"pin": replacement_digest});
    source
        .put(
            ConfigRecord::Plugin,
            &station,
            "steady.so",
            &crate::rec(prior.clone()),
        )
        .unwrap();
    let served = served_with(AssistantConfig::default(), Some(source.clone())).await;
    let check_in = |digest: &str| {
        served
            .registry
            .check_in(
                station_id,
                serde_json::from_value(serde_json::json!({
                    "found_libraries": [
                        {"file": "steady.so", "digest": approved_digest, "kinds": [],
                            "verdict": "unpinned", "signed": true, "publisher": publisher},
                        {"file": "changed-digest.so", "digest": digest, "kinds": [],
                            "verdict": "unpinned", "signed": false},
                        {"file": "changed-record.so", "digest": approved_digest, "kinds": [],
                            "verdict": "unpinned", "signed": false},
                    ]
                }))
                .unwrap(),
            )
            .unwrap();
    };
    check_in(&approved_digest);
    let stored = || {
        source
            .definitions(ConfigRecord::Plugin, &station)
            .unwrap()
            .records
            .into_iter()
            .map(|(key, definition)| (key, serde_json::to_value(definition).unwrap()))
            .collect::<BTreeMap<_, _>>()
    };
    let (mut app, job) = accepted(&served, &served.operator, "Approve these libraries.").await;
    for (file, trust) in [
        ("steady.so", "publisher"),
        ("changed-digest.so", "pin"),
        ("changed-record.so", "pin"),
    ] {
        let proposed = call_tool(
            &served,
            &job.mcp_token,
            "propose_library_approval",
            json!({"station_id": station_id,
                   "body": {"file": file, "digest": approved_digest, "trust": trust}}),
        )
        .await;
        assert_eq!(proposed["isError"], false, "{proposed}");
    }
    let proposals = proposals_in(&finish(&served, &mut app, &job).await);
    assert_eq!(proposals.len(), 3);
    assert_eq!(
        stored(),
        BTreeMap::from([("steady.so".to_owned(), prior.clone())])
    );
    assert!(audits(&served, "plugin.approve").is_empty());

    check_in(&replacement_digest);
    source
        .put(
            ConfigRecord::Plugin,
            &station,
            "changed-record.so",
            &crate::rec(json!({"pin": replacement_digest})),
        )
        .unwrap();
    for (proposal, (status, result)) in proposals.iter().zip([
        ("done", "AI6 answered 200"),
        ("failed", "reports no library changed-digest.so with digest"),
        ("failed", "AI6 answered 409"),
    ]) {
        app.send(WsMessage::Text(
            json!({"type": "confirm", "proposal": proposal["id"]})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
        let frames = receive_until(&mut app, |frame| {
            frame["type"] == "proposal"
                && frame["proposal"]["id"] == proposal["id"]
                && frame["proposal"]["status"] != "confirming"
        })
        .await;
        let settled = proposal_of(&frames);
        assert_eq!(settled["status"], status, "{settled}");
        assert!(
            settled["result"].as_str().unwrap().contains(result),
            "{settled}"
        );
    }
    let body = &proposals[0]["request"]["body"];
    assert_eq!(
        body,
        &json!({"file": "steady.so", "digest": approved_digest, "trust": "publisher",
                "confirm": true, "record_revision": crate::access_admin::token(Some(&crate::rec(prior.clone()))),
                "publisher": publisher})
    );
    let summary = proposals[0]["summary"].as_str().unwrap();
    assert!(
        summary.contains("already trusted for known.so, now extended to steady.so"),
        "{summary}"
    );
    assert_eq!(
        proposals[0]["findings"][0]["key"], "publisher_signature_only",
        "{}",
        proposals[0]
    );
    assert_eq!(
        stored(),
        BTreeMap::from([
            (
                "changed-record.so".to_owned(),
                json!({"pin": replacement_digest})
            ),
            (
                "steady.so".to_owned(),
                json!({"pin": replacement_digest, "publisher": publisher})
            ),
        ])
    );
    let approved = audits(&served, "plugin.approve");
    assert_eq!(approved.len(), 1);
    assert_eq!(approved[0].actor, "operator-007");
}

#[test]
fn a_summary_says_what_a_cover_a_read_in_and_a_copied_login_reach() {
    let compartment = write_tool("propose_compartment_change");
    let read_in = |extra: Value| {
        let mut input = json!({"id": "c1", "change": "put_read_in", "subject": "group:ops"});
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        compartment.draft(&input, "p", None).unwrap().summary
    };
    let defaulted = read_in(json!({}));
    assert!(
        defaulted.contains("propagate yes (the default"),
        "{defaulted}"
    );
    assert!(read_in(json!({"propagate": false})).contains("propagate no"));
    let cover = compartment
        .draft(
            &json!({"id": "c1", "change": "put_cover", "resource": "operation:G"}),
            "p",
            None,
        )
        .unwrap();
    assert!(cover.summary.contains("propagating"), "{}", cover.summary);

    let pools = write_tool("propose_pool_change");
    let copied = pools
        .draft(
            &json!({"operation_id": "G", "pool": "p", "account": "a",
                    "change": "add_login_station", "body": {"station": "worker"}}),
            "p",
            None,
        )
        .unwrap();
    assert!(
        copied
            .summary
            .contains("Copy the model login of account p/a to Station worker"),
        "{}",
        copied.summary
    );
    assert!(
        pools
            .draft(
                &json!({"operation_id": "G", "pool": "p", "account": "a",
                        "change": "add_login_station", "body": {"station": "w", "x": 1}}),
                "p",
                None,
            )
            .is_err()
    );
}

/// A Report of Operation G marked `confidential`, which the operator is cleared to read.
fn marked_report(served: &Served) -> String {
    served
        .registry
        .put_report_clearance(&ai6::directorates::registry::reports::ReportClearance::new(
            "person:operator-007",
            "confidential",
            "test",
            1.0,
        ))
        .unwrap();
    let report = Report::new(
        uuid::Uuid::new_v4().to_string(),
        ReportScope::Operation("G".to_owned()),
        "finding",
        ai6::Severity::Info,
        "Open port",
        "Port 22 is open.",
        ReportFiler::Agent {
            agent: "007".to_owned(),
            run: "run-g".to_owned(),
            mission: "mission-g".to_owned(),
        },
        1.0,
    )
    .classified("confidential");
    served.registry.file_report(&report).unwrap();
    report.id
}

#[tokio::test]
async fn a_report_marking_says_what_changes_and_when_it_declassifies() {
    let served = served(AssistantConfig::default()).await;
    let report = marked_report(&served);
    let (mut app, job) = accepted(&served, &served.operator, "Mark it.").await;
    for body in [
        json!({"classification": "restricted"}),
        json!({"classification": "confidential"}),
    ] {
        let proposed = call_tool(
            &served,
            &job.mcp_token,
            "propose_report_change",
            json!({"change": "mark", "id": report, "body": body}),
        )
        .await;
        assert_eq!(proposed["isError"], false, "{proposed}");
    }
    let frames = finish(&served, &mut app, &job).await;
    let proposals = proposals_in(&frames);
    let lowering = proposals[0]["summary"].as_str().unwrap();
    assert!(
        lowering.contains("classification: confidential -> restricted"),
        "{lowering}"
    );
    assert!(lowering.contains("DECLASSIFIES"), "{lowering}");
    let same = proposals[1]["summary"].as_str().unwrap();
    assert!(!same.contains("DECLASSIFIES"), "{same}");
    assert!(same.contains("Open port"), "{same}");
}

#[cfg(feature = "cli")]
#[tokio::test]
async fn a_compartment_and_a_role_are_shown_as_a_difference_from_what_is_stored() {
    use ai6::{ConfigProvider, ConfigRecord, SqlProvider};

    let directory = crate::controls::tests::CaseDir::new();
    let location = format!("sqlite:{}", directory.path().join("roster.db").display());
    let source = Arc::new(SqlProvider::open(&location).unwrap());
    source
        .put(
            ConfigRecord::Compartment,
            &ai6::ConfigScope::Global,
            "c1",
            &crate::rec(json!({"description": "Old words", "actions": ["mission.read"]})),
        )
        .unwrap();
    let served = served_with(AssistantConfig::default(), Some(source)).await;
    let (mut app, job) = accepted(&served, &served.operator, "Change them.").await;
    let token = &job.mcp_token;
    let put = call_tool(
        &served,
        token,
        "propose_compartment_change",
        json!({"id": "c1", "change": "put",
               "body": {"description": "New words", "actions": ["mission.read"]}}),
    )
    .await;
    assert_eq!(put["isError"], false, "{put}");
    let role = |purpose: &str| {
        json!({"operation_id": "G", "change": "set_role", "role": "reviewer",
               "body": {"id": "reviewer", "purpose": purpose,
                        "policy": "Follow the configured Operation rules."}})
    };
    let stored = reqwest::Client::new()
        .put(format!(
            "{}/v1/user/operations/G/agent-roles/reviewer",
            served.base
        ))
        .bearer_auth(&served.operator)
        .json(&role("Review changes")["body"])
        .send()
        .await
        .unwrap();
    assert_eq!(stored.status(), StatusCode::NO_CONTENT);
    let changed = call_tool(
        &served,
        token,
        "propose_agent_change",
        role("Review Operation changes"),
    )
    .await;
    assert_eq!(changed["isError"], false, "{changed}");
    let frames = finish(&served, &mut app, &job).await;
    let proposals = proposals_in(&frames);
    let compartment = proposals[0]["summary"].as_str().unwrap();
    assert!(
        compartment.contains("description: Old words -> New words"),
        "{compartment}"
    );
    assert!(!compartment.contains("actions"), "{compartment}");
    let role = proposals[1]["summary"].as_str().unwrap();
    assert!(
        role.contains("purpose: Review changes -> Review Operation changes"),
        "{role}"
    );
}

#[tokio::test]
async fn a_report_change_needs_the_control_of_the_scope_the_report_is_filed_in() {
    let served = served(AssistantConfig::default()).await;
    let report = marked_report(&served);
    let (mut app, job) = accepted(&served, &served.operator, "Reopen it.").await;
    let token = &job.mcp_token;
    // A scope she names is no input: where the Report is filed decides.
    let claimed = call_tool(
        &served,
        token,
        "propose_report_change",
        json!({"change": "reopen", "id": report, "scope": "station:hq", "reason": "r"}),
    )
    .await;
    assert_eq!(claimed["isError"], true, "{claimed}");
    let missing = call_tool(
        &served,
        token,
        "propose_report_change",
        json!({"change": "reopen", "id": "no-such-report", "reason": "r"}),
    )
    .await;
    assert_eq!(missing["isError"], true, "{missing}");
    let reopened = call_tool(
        &served,
        token,
        "propose_report_change",
        json!({"change": "reopen", "id": report, "reason": "r"}),
    )
    .await;
    assert_eq!(reopened["isError"], false, "{reopened}");
    let frames = finish(&served, &mut app, &job).await;
    let proposal = proposal_of(&frames);
    assert_eq!(proposal["needs"]["action"], "mission.control");
    assert_eq!(proposal["needs"]["on"], "operation:G");
}

#[tokio::test]
async fn what_she_is_told_of_a_decision_carries_the_proposal_and_never_the_summary() {
    let served = served(AssistantConfig::default()).await;
    let (mut app, job) = accepted(&served, &served.operator, "Remove it.").await;
    let proposed = call_tool(
        &served,
        &job.mcp_token,
        "propose_roster_removal",
        json!({"kind": "covers", "key": "zz-cover-needle"}),
    )
    .await;
    assert_eq!(proposed["isError"], false, "{proposed}");
    let frames = finish(&served, &mut app, &job).await;
    let proposal = proposal_of(&frames);
    assert!(
        proposal["summary"]
            .as_str()
            .unwrap()
            .contains("zz-cover-needle")
    );
    app.send(WsMessage::Text(
        json!({"type": "cancel", "proposal": proposal["id"]})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    receive_until(&mut app, |frame| frame["type"] == "proposal").await;
    say(&mut app, "Thanks.", None).await;
    let next = take(&served, "hq").await;
    assert!(
        next.message.starts_with(&format!(
            "[App: the person cancelled {}.]",
            proposal["id"].as_str().unwrap()
        )),
        "{}",
        next.message
    );
    assert!(
        !next.message.contains("zz-cover-needle"),
        "{}",
        next.message
    );
}

/// Proposes each of `calls` as the operator in one turn and returns the proposals, oldest first.
async fn cards(served: &Served, calls: Vec<(&str, Value)>) -> Vec<Value> {
    let (mut app, job) = accepted(served, &served.operator, "Propose.").await;
    for (tool, arguments) in calls {
        let answer = call_tool(served, &job.mcp_token, tool, arguments).await;
        assert_eq!(answer["isError"], false, "{tool}: {answer}");
    }
    proposals_in(&finish(served, &mut app, &job).await)
}

#[tokio::test]
async fn fixed_cards_of_a_key_revocation_a_link_acceptance_and_new_preferences() {
    let served = served(AssistantConfig::default()).await;
    served
        .registry
        .put_api_key(&ai6::ApiKeyRecord::new(
            "key-1",
            "account-1",
            "operator-007",
            "Ann Operator",
            "old laptop",
            vec!["mission.read@operation:G".to_owned()],
            1.0,
        ))
        .unwrap();
    served
        .registry
        .bind_agent_link(
            &ai6::AgentLinkRecord::new(
                "link-1",
                "operator-007",
                "the office laptop",
                "sha256:abc123",
                now(),
            ),
            ai6::Limit::at(4),
        )
        .unwrap();
    let body = json!({"chat": {"min_width": 300.0}, "appearance": {"look": "dossier"}});
    let made = cards(
        &served,
        vec![
            ("propose_key_revoke", json!({"id": "key-1"})),
            ("propose_agent_link_accept", json!({"link_id": "link-1"})),
            ("propose_oo_preferences", json!({"body": body})),
        ],
    )
    .await;
    assert_eq!(
        made[0]["summary"],
        "Revoke API key key-1 \"old laptop\" of Ann Operator (operator-007)"
    );
    assert_eq!(made[0]["request"]["method"], "DELETE");
    assert_eq!(made[0]["request"]["path"], "/v1/user/keys/key-1");
    assert_eq!(
        made[1]["summary"],
        "Confirm the pending link link-1 \"the office laptop\" to the person's own agent. Its \
         relay key is sha256:abc123: compare it with the peer ID the relay printed (\"this \
         agent's peer ID\") and confirm only if they are the same, since a confirmed link may \
         be given tools"
    );
    assert_eq!(made[1]["request"]["method"], "POST");
    assert_eq!(
        made[1]["request"]["path"],
        "/v1/user/assistant/agent-links/link-1/confirm"
    );
    assert_eq!(
        made[2]["summary"],
        "Replace the person's Outer Office preferences (they saved none): chat.min_width: \
         none -> 300.0; appearance.look: none -> dossier"
    );
    assert_eq!(made[2]["request"]["body"], body);
}

#[tokio::test]
async fn fixed_card_of_changed_preferences() {
    let served = served(AssistantConfig::default()).await;
    let saved = reqwest::Client::new()
        .put(format!("{}/v1/user/oo-preferences", served.base))
        .bearer_auth(&served.operator)
        .json(&json!({"chat": {"min_width": 300.0}, "appearance": {"look": "dossier"}}))
        .send()
        .await
        .unwrap();
    assert!(saved.status().is_success(), "{}", saved.status());
    let made = cards(
        &served,
        vec![(
            "propose_oo_preferences",
            json!({"body": {"appearance": {"look": "office"}}}),
        )],
    )
    .await;
    assert_eq!(
        made[0]["summary"],
        "Replace the person's Outer Office preferences (changes what they saved): \
         appearance.look: dossier -> office; chat.min_width: 300.0 -> default"
    );
}

#[tokio::test]
async fn fixed_cards_of_a_report_marking_and_assessment() {
    let served = served(AssistantConfig::default()).await;
    let report = marked_report(&served);
    let marks = json!({"classification": "restricted", "handling": "keep",
                       "compartments": ["x"], "tearline": "t"});
    let made = cards(
        &served,
        vec![
            (
                "propose_report_change",
                json!({"change": "mark", "id": report, "body": marks}),
            ),
            (
                "propose_report_change",
                json!({"change": "assess", "id": report,
                       "body": {"assessment": "mission", "reason": "r"}}),
            ),
        ],
    )
    .await;
    assert_eq!(
        made[0]["summary"],
        format!(
            "Mark Report {report} \"Open port\": classification: confidential -> restricted; \
             handling: none -> keep; compartments added: [\"x\"]; tearline: none -> t. \
             This DECLASSIFIES it: readers cleared for less may read it"
        )
    );
    assert_eq!(made[0]["request"]["body"], marks);
    assert_eq!(
        made[1]["summary"],
        format!(
            "Assess Report {report} \"Open port\" (open): assessment: none -> mission; \
             reason: none -> r"
        )
    );
}

#[cfg(feature = "cli")]
#[tokio::test]
async fn fixed_cards_of_a_new_role_and_a_changed_compartment() {
    use ai6::{ConfigProvider, ConfigRecord, SqlProvider};

    let directory = crate::controls::tests::CaseDir::new();
    let location = format!("sqlite:{}", directory.path().join("roster.db").display());
    let source = Arc::new(SqlProvider::open(&location).unwrap());
    source
        .put(
            ConfigRecord::Compartment,
            &ai6::ConfigScope::Global,
            "c1",
            &crate::rec(json!({"description": "Old words", "actions": ["mission.read"]})),
        )
        .unwrap();
    let served = served_with(AssistantConfig::default(), Some(source)).await;
    let made = cards(
        &served,
        vec![
            (
                "propose_compartment_change",
                json!({"id": "c1", "change": "put",
                       "body": {"description": "New words", "actions": ["mission.read", "x"]}}),
            ),
            (
                "propose_agent_change",
                json!({"operation_id": "G", "change": "set_role", "role": "scout",
                       "body": {"id": "scout", "purpose": "Look",
                                "policy": "Follow the configured Operation rules."}}),
            ),
        ],
    )
    .await;
    assert_eq!(
        made[0]["summary"],
        "Set compartment c1 (changes it): description: Old words -> New words; \
         actions: [\"mission.read\"] -> [\"mission.read\",\"x\"]"
    );
    assert_eq!(
        made[1]["summary"],
        "Set Agent role scout in Operation G (a new role): id: none -> scout; \
         purpose: none -> Look; policy: none -> Follow the configured Operation rules."
    );
}

#[tokio::test]
async fn fixed_cards_of_green_ink_decisions_and_their_digest() {
    let served = served(AssistantConfig::default()).await;
    let request = waiting(
        &served,
        "a",
        vec![ai6::ApprovalOption::new(
            "safe",
            "Push the reviewed branch",
            "detail",
            "origin/review",
        )],
    );
    let at = format!("{:.0}", request.expires_at);
    let made = cards(
        &served,
        vec![
            (
                "propose_green_ink",
                json!({"operation_id": "G", "request_id": request.id, "change": "approve",
                       "body": {"option": "safe", "expires_in_secs": 600, "note": "ok"}}),
            ),
            (
                "propose_green_ink",
                json!({"operation_id": "G", "request_id": request.id, "change": "reject"}),
            ),
        ],
    )
    .await;
    assert_eq!(
        made[0]["summary"],
        format!(
            "Sign in green ink: let 007 push Push the reviewed branch (origin/review) in \
             Mission mission-g. The approval lasts 600 seconds. The request expires at \
             {at} (Unix seconds) (request {} revision 1, Operation G; approve: \
             {{\"expires_in_secs\":600,\"note\":\"ok\",\"option\":\"safe\"}})",
            request.id
        )
    );
    assert_eq!(
        made[1]["summary"],
        format!(
            "Refuse 007 push origin/main in Mission mission-g. The request expires at \
             {at} (Unix seconds) (request {} revision 1, Operation G; reject: {{}})",
            request.id
        )
    );
}

#[cfg(feature = "cli")]
#[tokio::test]
async fn an_apply_card_shows_the_exposure_each_operation_comes_to() {
    use ai6::{ConfigProvider, ConfigRecord, SqlProvider};

    let directory = crate::controls::tests::CaseDir::new();
    let location = format!("sqlite:{}", directory.path().join("roster.db").display());
    let source = Arc::new(SqlProvider::open(&location).unwrap());
    for (kind, key, definition) in [
        (ConfigRecord::Operation, "G", json!({"roster": ["007"]})),
        (ConfigRecord::Agent, "007", json!({"handler": "mock-agent"})),
    ] {
        source
            .put(
                kind,
                &ai6::ConfigScope::Global,
                key,
                &crate::rec(definition),
            )
            .unwrap();
    }
    let served = served_with(AssistantConfig::default(), Some(source)).await;
    let (mut app, job) = accepted(&served, &served.operator, "Relax it.").await;
    let proposed = call_tool(
        &served,
        &job.mcp_token,
        "propose_resources_apply",
        json!({"records": [
            {"kind": "operations", "key": "G", "definition":
                {"roster": ["007"], "exposure": {"preset": "strict-except-secrets"}}},
            {"kind": "agents", "key": "008", "definition": {"handler": "mock-agent"}},
        ]}),
    )
    .await;
    assert_eq!(proposed["isError"], false, "{proposed}");
    let frames = finish(&served, &mut app, &job).await;
    assert_eq!(
        proposal_of(&frames)["summary"],
        "Apply 2 roster records at once (operation/G: changed (an exposed Run is held to \
         proposals, approvals, cables, issues (it was held to proposals, approvals, cables, \
         secrets, issues)); agent/008: created)"
    );
}

#[tokio::test]
async fn a_done_card_shows_what_the_mission_is_still_owed_and_never_passes_over_it() {
    let served = served(AssistantConfig::default()).await;
    let opened = served
        .registry
        .open_run(
            ai6::NewRun::builder("m-owing-1", "m-owing", "worker")
                .operation("G")
                .build(),
            Duration::from_secs(60),
        )
        .unwrap();
    let wanted = ai6::directorates::m::deliverables::Deliverable::parse("branch:unpushed").unwrap();
    let look = ai6::Evidence::new(
        wanted.clone(),
        ai6::ProbeResult::Missing,
        "not on the remote",
        2.0,
    )
    .produced_by(opened.id.clone(), 0.0, 4_000_000_000.0);
    served
        .registry
        .update_run(
            &opened.id,
            "worker",
            opened.fence,
            ai6::RunUpdate::default()
                .result(ai6::RunResult::new(MissionState::Verifying))
                .deliverables(vec![wanted])
                .evidence(vec![look])
                .probed(),
        )
        .unwrap();

    let (mut app, job) = accepted(&served, &served.admin, "Is it done?").await;
    for input in [
        json!({"operation_id": "G", "mission_id": "m-owing", "change": "verify",
               "decision": "done", "reason": "looks fine"}),
        json!({"operation_id": "G", "mission_id": "m-owing", "change": "verdict",
               "verdict": "confirmed"}),
        json!({"operation_id": "G", "mission_id": "m-owing", "change": "verify",
               "decision": "failed", "reason": "no branch"}),
    ] {
        let proposed = call_tool(&served, &job.mcp_token, "propose_mission_decision", input).await;
        assert_eq!(proposed["isError"], false, "{proposed}");
    }
    let frames = finish(&served, &mut app, &job).await;
    let proposals = proposals_in(&frames);
    assert_eq!(proposals.len(), 3, "{proposals:?}");
    let owed = "; the Mission is still owed branch:unpushed: missing (not on the remote), so this \
                is refused unless you pass over them yourself";
    assert_eq!(
        proposals[0]["summary"],
        format!("verify Mission m-owing in Operation G{owed}")
    );
    assert_eq!(
        proposals[1]["summary"],
        format!("verdict Mission m-owing in Operation G{owed}")
    );
    assert_eq!(
        proposals[2]["summary"], "verify Mission m-owing in Operation G",
        "a failure is held to nothing"
    );

    // Confirming it is refused as the card said: the proposal carries no override.
    app.send(WsMessage::Text(
        json!({"type": "confirm", "proposal": proposals[0]["id"]})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let frames = receive_until(&mut app, |frame| {
        frame["type"] == "proposal"
            && frame["proposal"]["status"] != "pending"
            && frame["proposal"]["status"] != "confirming"
    })
    .await;
    let settled = proposal_of(&frames);
    assert_eq!(settled["status"], "failed", "{settled}");
    assert!(
        settled["result"]
            .as_str()
            .unwrap()
            .contains("branch:unpushed"),
        "{settled}"
    );
    assert!(audits(&served, "mission.verify.override").is_empty());
    let run = served.registry.run("m-owing-1").unwrap().unwrap();
    assert!(run.verdict.is_none(), "nothing was decided");
}

/// A proposal is kept until the person confirms it, so one that types a credential into a record is not made.
#[cfg(feature = "cli")]
#[tokio::test]
async fn a_proposal_that_types_a_credential_is_not_made() {
    use ai6::SqlProvider;

    let planted = "planted-in-a-proposal-0451";
    let directory = crate::controls::tests::CaseDir::new();
    let location = format!("sqlite:{}", directory.path().join("roster.db").display());
    let source = Arc::new(SqlProvider::open(&location).unwrap());
    let served = served_with(AssistantConfig::default(), Some(source)).await;
    let (_app, job) = accepted(&served, &served.operator, "Give 007 its token.").await;
    let agent = |token: serde_json::Value| {
        json!({"kind": "agents", "key": "007", "definition": {
            "handler": "mock-agent", "handler_settings": {"token": token}}})
    };
    let on_disk = async || {
        served.assistant.flush_log().await;
        crate::controls::tests::text_below(served.pages_dir.parent().unwrap())
    };
    for (token, refused) in [
        (json!(planted), true),
        (json!({"provider": "inline", "value": planted}), true),
        (json!({"secret": "team-0451"}), false),
    ] {
        for (tool, input) in [
            ("propose_roster_edit", agent(token.clone())),
            (
                "propose_resources_apply",
                json!({"records": [agent(token.clone())]}),
            ),
        ] {
            let answer = call_tool(&served, &job.mcp_token, tool, input).await;
            let said = said(&answer);
            assert!(!said.contains(planted), "{tool}: {said}");
            assert_eq!(
                said.contains("agent.007.handler_settings.token would hold a credential"),
                refused,
                "{tool}: {said}"
            );
            let kept = on_disk().await;
            assert!(kept.contains(tool), "the call is logged");
            assert!(!kept.contains(planted), "{tool}: it is on disk");
            assert_eq!(kept.contains("team-0451"), !refused, "{tool}");
        }
    }
    // A call no proposal can be made of is logged too.
    for (tool, input) in [
        (
            "propose_roster_edit",
            json!({"kind": "agents", "key": "007",
                "definition": format!("{{\"handler_settings\": {{\"token\": \"{planted}\"}}}}")}),
        ),
        ("propose_resources_apply", json!({"records": [planted]})),
        ("propose_resources_apply", json!({"records": planted})),
        (
            "propose_resources_apply",
            json!({"records": [{"kind": "no-such-kind", "key": "x", "definition": {"a": planted}}]}),
        ),
    ] {
        call_tool(&served, &job.mcp_token, tool, input).await;
        let kept = on_disk().await;
        assert!(!kept.contains(planted), "{tool}: it is on disk");
    }
}

/// A card that saves an Agent says what the save approves that stood in it before, and Confirm says yes to what the card
/// said: with one place more standing there by then, the save is held.
#[cfg(feature = "cli")]
#[tokio::test]
async fn a_cards_confirm_is_a_yes_to_the_places_it_showed() {
    use ai6::{ConfigProvider, ConfigRecord, SqlProvider};

    let agent = |all: &str| {
        json!({"handler": "mock-agent",
            "env": {"HTTPS_PROXY": "http://old.example", "ALL_PROXY": all}})
    };
    for (tool, moved) in [
        ("propose_roster_edit", false),
        ("propose_roster_edit", true),
        ("propose_resources_apply", false),
        ("propose_resources_apply", true),
    ] {
        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let seed = |all: &str| {
            source
                .put(
                    ConfigRecord::Agent,
                    &ai6::ConfigScope::Global,
                    "007",
                    &crate::rec(agent(all)),
                )
                .unwrap();
        };
        seed("http://first.example");
        let served = served_with(AssistantConfig::default(), Some(source.clone())).await;
        let keeper = issue_access_token_record(
            Arc::new(served.registry.clone()),
            "keeper-007".to_owned(),
            Duration::from_secs(600),
            ai6::TimeLimit::UNBOUNDED,
        )
        .await
        .ok()
        .unwrap()
        .token;
        let (mut app, job) = accepted(&served, &keeper, "Describe Agent 007.").await;
        let mut definition = agent("http://second.example");
        definition["description"] = json!("Reads the wiki.");
        let input = if tool == "propose_roster_edit" {
            json!({"kind": "agents", "key": "007", "definition": definition})
        } else {
            json!({"records": [{"kind": "agents", "key": "007", "definition": definition}]})
        };
        let proposed = call_tool(&served, &job.mcp_token, tool, input).await;
        assert_eq!(proposed["isError"], false, "{proposed}");
        let frames = finish(&served, &mut app, &job).await;
        let card = proposal_of(&frames);
        let shown = card["changes"].to_string();
        assert!(
            shown.contains("saving also approves HTTPS_PROXY")
                && !shown.contains("saving also approves ALL_PROXY"),
            "{tool}: {card}"
        );
        if moved {
            seed("http://second.example");
        }
        app.send(WsMessage::Text(
            json!({"type": "confirm", "proposal": card["id"]})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
        let frames = receive_until(&mut app, |frame| {
            frame["type"] == "proposal"
                && frame["proposal"]["status"] != "pending"
                && frame["proposal"]["status"] != "confirming"
        })
        .await;
        let status = frames.last().unwrap()["proposal"]["status"].clone();
        let expected = if moved { "held" } else { "done" };
        assert_eq!(status, expected, "{tool}: {frames:?}");
        let stored = source
            .definitions(ConfigRecord::Agent, &ai6::ConfigScope::Global)
            .unwrap();
        let agent = stored.records[0].1.to_string();
        assert_eq!(agent.contains("Reads the wiki."), !moved, "{tool}: {agent}");
    }
}
