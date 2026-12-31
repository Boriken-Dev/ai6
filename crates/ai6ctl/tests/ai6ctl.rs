use ai6::directorates::m::mission::MissionState;
use std::collections::BTreeMap;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use ai6::directorates::registry::backend::*;
use ai6::{
    AgentRole, Attempt, Authenticator, AuthorizationDecision, AuthorizationRequest, Authorizer,
    Directory, FileRegistry, Lookup, Person, Verdict, guatiao::library::ProviderError,
};
use ai6_diptel::{
    ControlAction, ControlId, FrameReceiver, IncomingFrame, LifecycleEvent, MissionControl,
    MissionId, OperationId, RunId, RunState, control_frames,
};
use tokio::sync::oneshot;
use universal_exports::{AccessProviders, Gateway, GatewayConfig, GatewayLimits};

struct TestAuthenticator;

impl Authenticator for TestAuthenticator {
    fn authenticate(&self, attempt: Attempt) -> Result<Verdict, ProviderError> {
        match (attempt.name.as_deref(), attempt.secret.as_deref()) {
            (Some("viewer"), Some("secret")) => Ok(Verdict::Valid(Lookup {
                by: "name".to_owned(),
                value: "viewer".to_owned(),
                ..Default::default()
            })),
            _ => Ok(Verdict::Invalid),
        }
    }
}

struct TestDirectory;

impl Directory for TestDirectory {
    fn lookup(&self, lookup: Lookup) -> Result<Option<Person>, ProviderError> {
        Ok(
            matches!(lookup.value.as_str(), "viewer" | "viewer-007").then(|| Person {
                id: "viewer-007".to_owned(),
                name: "viewer".to_owned(),
                display_name: None,
                email: None,
                groups: Vec::new(),
                attributes: BTreeMap::new(),
                ..Person::default()
            }),
        )
    }
}

struct TestAuthorizer;

impl Authorizer for TestAuthorizer {
    fn authorize(
        &self,
        _request: AuthorizationRequest,
    ) -> Result<AuthorizationDecision, ProviderError> {
        Ok(AuthorizationDecision {
            allowed: true,
            limits: BTreeMap::new(),
        })
    }
}

async fn start_gateway() -> (String, oneshot::Sender<()>, String, tempfile::TempDir) {
    let token = "exports-test-credential-with-more-than-32-bytes";
    let config = GatewayConfig::new(
        "https://exports.example",
        token,
        GatewayLimits::default(),
        Duration::from_secs(60),
        Duration::from_secs(30),
    )
    .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(directory.path());
    registry
        .check_in(
            "station-01",
            serde_json::from_value(serde_json::json!({
                "operations": ["operation-01"],
                "roles": ["execution"],
                "running": 1,
                "capacity": 4
            }))
            .unwrap(),
        )
        .unwrap();
    registry
        .elect("station-01", Duration::from_secs(60))
        .unwrap();
    registry
        .put_agent_role(
            "operation-01",
            &serde_json::from_value::<AgentRole>(serde_json::json!({
                "id": "case-officer",
                "purpose": "Review case material",
                "policy": "Follow the Operation policy"
            }))
            .unwrap(),
        )
        .unwrap();
    let gateway = Gateway::with_registry(config, Arc::new(registry))
        .relay_key(
            universal_exports::relay::RelayKey::parse(
                "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc",
            )
            .unwrap(),
        )
        .access_providers(AccessProviders::new(
            Arc::new(TestAuthenticator),
            Arc::new(TestDirectory),
            Arc::new(TestAuthorizer),
        ));
    let station = OperationId::new("station-01").unwrap();
    let mission = MissionId::new("mission-007").unwrap();
    let run = RunId::new("provider-id-007").unwrap();
    gateway
        .register_run(token, station.clone(), mission.clone(), run.clone())
        .await
        .unwrap();
    gateway
        .publish_lifecycle(
            token,
            LifecycleEvent {
                operation_id: station,
                mission_id: mission,
                run_id: run,
                state: RunState::Working,
                reason: None,
                sequence: 1,
            },
        )
        .await
        .unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (shutdown, stopped) = oneshot::channel();
    tokio::spawn(async move {
        axum::serve(listener, gateway.router())
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await
            .unwrap();
    });
    let server = format!("http://{address}");
    let login = test_client()
        .post(format!("{server}/v1/auth/login"))
        .header("origin", "https://exports.example")
        .header("x-forwarded-proto", "https")
        .json(&serde_json::json!({"name": "viewer", "secret": "secret"}))
        .send()
        .await
        .unwrap();
    assert_eq!(login.status(), reqwest::StatusCode::CREATED);
    let access_token = login.json::<serde_json::Value>().await.unwrap()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    (server, shutdown, access_token, directory)
}

async fn ai6ctl(server: String, token: Option<String>, args: &[&str]) -> std::process::Output {
    let args = args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
    tokio::task::spawn_blocking(move || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ai6ctl"));
        command
            // A loaded machine can take longer than the five seconds a person would wait.
            .arg("--timeout")
            .arg("120")
            .arg("--server")
            .arg(server)
            .args(args)
            .env_remove("UNEX_ACCESS_TOKEN");
        if let Some(token) = token {
            command.env("UNEX_ACCESS_TOKEN", token);
        }
        command.output().unwrap()
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn mission_backfill_prints_counts_and_unfilled_missions() {
    let (server, shutdown, token, directory) = start_gateway().await;
    let registry = FileRegistry::open(directory.path());
    let brief: ai6::Brief = serde_json::from_value(serde_json::json!({
        "id": "old", "title": "Historical Mission", "body": "Do the work.", "operation": "operation-01"
    })).unwrap();
    let brief = registry
        .enter_brief(&brief, &MissionEntry::person(Some("operation-01")))
        .unwrap();
    let claim = registry.claim_new(Some(&brief.key())).unwrap().unwrap();
    registry
        .finish(&claim, &ai6::MissionOutcome::bare(true), true, None, None)
        .unwrap();
    let output = ai6ctl(
        server,
        Some(token),
        &["missions", "backfill", "--operation", "operation-01"],
    )
    .await;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lines = String::from_utf8(output.stdout).unwrap();
    assert!(
        lines.contains(
            "Missions scanned: 1\nReports created: 0\nMission links added: 0\nUnfilled: 1\n"
        ),
        "{lines}"
    );
    assert!(
        lines.contains(&format!(
            "{}\t-\tthe filed outcome has no final report",
            brief.key()
        )),
        "{lines}"
    );
    let _ = shutdown.send(());
}

#[tokio::test]
async fn health_stations_missions_and_run_commands_use_the_public_gateway() {
    let (server, shutdown, access_token, _registry_dir) = start_gateway().await;

    let response = test_client()
        .get(format!("{server}/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);

    let health = ai6ctl(server.clone(), None, &["health"]).await;
    assert!(health.status.success());
    assert_eq!(
        String::from_utf8(health.stdout).unwrap().trim(),
        "Universal Exports is healthy\nUniversal Exports is ready"
    );

    let stations = ai6ctl(server.clone(), Some(access_token.clone()), &["stations"]).await;
    assert!(
        stations.status.success(),
        "{}",
        String::from_utf8_lossy(&stations.stderr)
    );
    let stations = String::from_utf8(stations.stdout).unwrap();
    assert!(stations.contains("STATION\tHEALTH\tHQS\tRUNNING/CAPACITY"));
    assert!(stations.contains("station-01\thealthy\tyes\t1/4\texecution\toperation-01"));

    let station = ai6ctl(
        server.clone(),
        Some(access_token.clone()),
        &["station", "station-01"],
    )
    .await;
    assert!(
        station.status.success(),
        "{}",
        String::from_utf8_lossy(&station.stderr)
    );
    assert!(
        String::from_utf8(station.stdout)
            .unwrap()
            .contains("station-01\thealthy\tyes\t1/4")
    );

    let roles = ai6ctl(
        server.clone(),
        Some(access_token.clone()),
        &["agent-roles", "--operation", "operation-01"],
    )
    .await;
    assert!(
        roles.status.success(),
        "{}",
        String::from_utf8_lossy(&roles.stderr)
    );
    let roles = String::from_utf8(roles.stdout).unwrap();
    assert!(roles.contains("ROLE\tOPERATION_OVERRIDE\tPURPOSE\tPOLICY"));
    assert!(
        roles.contains("case-officer\ttrue\tReview case material\tFollow the Operation policy")
    );

    let missing_station = ai6ctl(
        server.clone(),
        Some(access_token.clone()),
        &["station", "not-a-station"],
    )
    .await;
    assert_eq!(missing_station.status.code(), Some(1));
    assert!(
        String::from_utf8(missing_station.stderr)
            .unwrap()
            .contains("Station was not found")
    );

    let missions = ai6ctl(server.clone(), Some(access_token.clone()), &["missions"]).await;
    assert!(
        missions.status.success(),
        "{}",
        String::from_utf8_lossy(&missions.stderr)
    );
    let missions = String::from_utf8(missions.stdout).unwrap();
    assert!(missions.contains("OPERATION\tMISSION\tRUNS"));
    assert!(missions.contains("station-01\tmission-007\t1"));

    let mission = ai6ctl(
        server.clone(),
        Some(access_token.clone()),
        &["mission", "mission-007"],
    )
    .await;
    assert!(mission.status.success());
    let mission = String::from_utf8(mission.stdout).unwrap();
    assert!(mission.contains("RUN\tSTATE\tREASON\tSEQUENCE\tEXPOSURE"));
    assert!(mission.contains("provider-id-007\tworking\t-\t1\t-"));

    let runs = ai6ctl(
        server.clone(),
        Some(access_token.clone()),
        &["runs", "--state", "working"],
    )
    .await;
    assert!(
        runs.status.success(),
        "{}",
        String::from_utf8_lossy(&runs.stderr)
    );
    let runs = String::from_utf8(runs.stdout).unwrap();
    assert!(runs.contains("STATION\tMISSION\tRUN\tSTATE\tSEQUENCE\tEXPOSURE"));
    assert!(runs.contains("station-01\tmission-007\tprovider-id-007\tworking\t1\t-"));

    let run = ai6ctl(
        server.clone(),
        Some(access_token.clone()),
        &["run", "provider-id-007"],
    )
    .await;
    assert!(run.status.success());
    assert!(
        String::from_utf8(run.stdout)
            .unwrap()
            .contains("provider-id-007")
    );

    let missing = ai6ctl(server.clone(), Some(access_token), &["run", "not-a-run"]).await;
    assert_eq!(missing.status.code(), Some(1));
    assert!(
        String::from_utf8(missing.stderr)
            .unwrap()
            .contains("Run was not found")
    );

    let no_token = ai6ctl(server.clone(), None, &["runs"]).await;
    assert_eq!(no_token.status.code(), Some(1));
    assert!(
        String::from_utf8(no_token.stderr)
            .unwrap()
            .contains("UNEX_ACCESS_TOKEN")
    );

    let no_mission_token = ai6ctl(server.clone(), None, &["missions"]).await;
    assert_eq!(no_mission_token.status.code(), Some(1));
    assert!(
        String::from_utf8(no_mission_token.stderr)
            .unwrap()
            .contains("UNEX_ACCESS_TOKEN")
    );

    let _ = shutdown.send(());
}

const STATION_TOKEN: &str = "exports-test-credential-with-more-than-32-bytes";

#[tokio::test]
async fn mission_prints_the_reason_a_station_gave_for_a_runs_state() {
    let (server, shutdown, access_token, _registry_dir) = start_gateway().await;
    let published = test_client()
        .post(format!(
            "{server}/v1/station/runs/provider-id-007/lifecycle/2"
        ))
        .bearer_auth(STATION_TOKEN)
        .json(&serde_json::json!({
            "operation_id": "station-01",
            "mission_id": "mission-007",
            "state": "done",
            "reason": "permission-denied",
        }))
        .send()
        .await
        .unwrap();
    assert!(published.status().is_success(), "{}", published.status());

    let mission = ai6ctl(server, Some(access_token), &["mission", "mission-007"]).await;
    assert!(
        mission.status.success(),
        "{}",
        String::from_utf8_lossy(&mission.stderr)
    );
    let mission = String::from_utf8(mission.stdout).unwrap();
    assert!(
        mission.contains("provider-id-007\tdone\tpermission-denied\t2\t-"),
        "{mission}"
    );
    let _ = shutdown.send(());
}

fn decode_control(schema: &[u8], frame: &[u8]) -> MissionControl {
    let mut receiver = FrameReceiver::new();
    receiver.accept(schema).unwrap();
    match receiver.accept(frame).unwrap() {
        Some(IncomingFrame::Control(control)) => control,
        other => panic!("the gateway must send a control frame, not {other:?}"),
    }
}

/// Plays the Station: takes each control queued for `station-01` and reports the outcome a
/// real Station would give the Mission the test drives through its states.
async fn fake_station(server: String, stop: tokio::sync::watch::Receiver<bool>) {
    let client = test_client();
    let template = MissionControl::new(
        ControlId::new("schema").unwrap(),
        OperationId::new("schema").unwrap(),
        MissionId::new("schema").unwrap(),
        ControlAction::Cancel,
    );
    let schema = control_frames(&template).unwrap().0;
    let mut retaken = false;
    while !*stop.borrow() {
        let Ok(response) = client
            .get(format!(
                "{server}/v1/station/controls/next?station=station-01&wait_ms=100"
            ))
            .bearer_auth(STATION_TOKEN)
            .send()
            .await
        else {
            continue;
        };
        if response.status() != reqwest::StatusCode::OK {
            continue;
        }
        let frame = response.bytes().await.unwrap();
        let control = decode_control(&schema, &frame);
        let mut report = match control.action() {
            ControlAction::Cancel => {
                serde_json::json!({"outcome": "applied", "state": "abandoned", "reason": null})
            }
            ControlAction::Retry => {
                assert_eq!(control.agent(), Some("008"));
                serde_json::json!({"outcome": "applied", "state": "queued", "reason": null})
            }
            ControlAction::Retake if !retaken => {
                retaken = true;
                serde_json::json!({"outcome": "applied", "state": "queued", "reason": null})
            }
            ControlAction::Retake => serde_json::json!({
                "outcome": "rejected",
                "state": "failed",
                "reason": "Run run-1 was already retaken by ada at 1"
            }),
            ControlAction::Resume => {
                assert_eq!(control.message(), Some("carry on"));
                serde_json::json!({"outcome": "applied", "state": "working", "reason": null})
            }
            _ => serde_json::json!({
                "outcome": "rejected",
                "state": "blocked",
                "reason": "only a working Run can be interrupted"
            }),
        };
        report["station"] = serde_json::json!("station-01");
        let reported = client
            .post(format!(
                "{server}/v1/station/controls/{}/result",
                control.control_id()
            ))
            .bearer_auth(STATION_TOKEN)
            .json(&report)
            .send()
            .await
            .unwrap();
        assert_eq!(reported.status(), reqwest::StatusCode::NO_CONTENT);
    }
}

#[tokio::test]
async fn a_queued_control_prints_its_waiting_line() {
    let (server, shutdown, access_token, _registry_dir) = start_gateway().await;
    // No Station polls, so the control stays queued.
    let cancel = ai6ctl(
        server,
        Some(access_token),
        &["mission", "cancel", "mission-007", "--wait", "0"],
    )
    .await;
    assert!(
        cancel.status.success(),
        "{}",
        String::from_utf8_lossy(&cancel.stderr)
    );
    let cancel = String::from_utf8(cancel.stdout).unwrap();
    assert!(
        cancel.contains("	cancel	mission-007	station-01	queued	-	-"),
        "{cancel}"
    );
    let waiting = cancel.lines().nth(2).unwrap();
    assert!(
        waiting.starts_with("waiting: 0 ahead, Station last seen ")
            && waiting.contains(" s ago, expires in "),
        "{waiting}"
    );
    let _ = shutdown.send(());
}

#[tokio::test]
async fn mission_and_run_controls_reach_the_station_and_report_its_outcome() {
    let (server, shutdown, access_token, _registry_dir) = start_gateway().await;
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let station = tokio::spawn(fake_station(server.clone(), stopped));
    let token = Some(access_token);

    let cancel = ai6ctl(
        server.clone(),
        token.clone(),
        &["mission", "cancel", "mission-007"],
    )
    .await;
    assert!(
        cancel.status.success(),
        "{}",
        String::from_utf8_lossy(&cancel.stderr)
    );
    let cancel = String::from_utf8(cancel.stdout).unwrap();
    assert!(cancel.contains("CONTROL\tACTION\tMISSION\tSTATION\tSTATUS\tSTATE\tREASON"));
    assert!(cancel.contains("\tcancel\tmission-007\tstation-01\tapplied\tabandoned\t-"));

    let retry_args = [
        "mission",
        "retry",
        "mission-007",
        "--agent",
        "008",
        "--operation",
        "station-01",
        "--idempotency-key",
        "retry-1",
    ];
    let retry = ai6ctl(server.clone(), token.clone(), &retry_args).await;
    assert!(
        retry.status.success(),
        "{}",
        String::from_utf8_lossy(&retry.stderr)
    );
    let retry = String::from_utf8(retry.stdout).unwrap();
    assert!(retry.contains("\tretry\tmission-007\tstation-01\tapplied\tqueued\t-"));
    // The same key returns the same control rather than asking the Station again.
    let repeated = ai6ctl(server.clone(), token.clone(), &retry_args).await;
    assert_eq!(
        String::from_utf8(repeated.stdout).unwrap().lines().nth(1),
        retry.lines().nth(1)
    );

    let resume = ai6ctl(
        server.clone(),
        token.clone(),
        &["mission", "resume", "mission-007", "--message", "carry on"],
    )
    .await;
    assert!(
        resume.status.success(),
        "{}",
        String::from_utf8_lossy(&resume.stderr)
    );
    assert!(
        String::from_utf8(resume.stdout)
            .unwrap()
            .contains("\tresume\tmission-007\tstation-01\tapplied\tworking\t-")
    );

    // A retake is one control per ask: the Station refuses the second for the same failed Run,
    // naming the first, and the command says so and fails.
    let retake = async |key: &str| {
        ai6ctl(
            server.clone(),
            token.clone(),
            &[
                "mission",
                "retake",
                "mission-007",
                "--operation",
                "station-01",
                "--idempotency-key",
                key,
            ],
        )
        .await
    };
    let first = retake("retake-1").await;
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(
        String::from_utf8(first.stdout)
            .unwrap()
            .contains("\tretake\tmission-007\tstation-01\tapplied\tqueued\t-")
    );
    let second = retake("retake-2").await;
    assert_eq!(second.status.code(), Some(1));
    assert!(
        String::from_utf8(second.stdout)
            .unwrap()
            .contains("\tretake\tmission-007\tstation-01\trejected\tfailed\tRun run-1 was already retaken by ada at 1")
    );

    // Executing a Mission starts its next Run (a retry); executing a Run that ran resumes it.
    let started = ai6ctl(
        server.clone(),
        token.clone(),
        &[
            "exec",
            "mission-007",
            "--agent",
            "008",
            "--operation",
            "station-01",
        ],
    )
    .await;
    assert!(
        started.status.success(),
        "{}",
        String::from_utf8_lossy(&started.stderr)
    );
    assert!(
        String::from_utf8(started.stdout)
            .unwrap()
            .contains("	retry	mission-007	station-01	applied	queued	-")
    );
    let resumed = ai6ctl(
        server.clone(),
        token.clone(),
        &["exec", "provider-id-007", "--message", "carry on"],
    )
    .await;
    assert!(
        resumed.status.success(),
        "{}",
        String::from_utf8_lossy(&resumed.stderr)
    );
    assert!(
        String::from_utf8(resumed.stdout)
            .unwrap()
            .contains("	resume	mission-007	station-01	applied	working	-")
    );

    let interrupt = ai6ctl(
        server.clone(),
        token.clone(),
        &["run", "interrupt", "provider-id-007"],
    )
    .await;
    assert_eq!(interrupt.status.code(), Some(1));
    assert!(String::from_utf8(interrupt.stdout).unwrap().contains(
        "\tinterrupt\tmission-007\tstation-01\trejected\tblocked\tonly a working Run can be interrupted"
    ));
    assert!(
        String::from_utf8(interrupt.stderr)
            .unwrap()
            .contains("the Station rejected the control")
    );

    let unknown = ai6ctl(
        server.clone(),
        token.clone(),
        &["mission", "cancel", "mission-unseen"],
    )
    .await;
    assert_eq!(unknown.status.code(), Some(1));
    assert!(
        String::from_utf8(unknown.stderr)
            .unwrap()
            .contains("pass --operation")
    );

    let _ = stop.send(true);
    station.await.unwrap();
    let _ = shutdown.send(());
}

/// A green ink request from Agent 007 in operation-01, waiting for an hour.
fn asked(registry: &FileRegistry, target: &str, key: &str) -> ai6::ApprovalRequest {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let request = ai6::ApprovalRequest::try_new(
        "operation-01",
        ai6::MissionId::try_new("mission-007").unwrap(),
        ai6::RunId::try_new("provider-id-007").unwrap(),
        "007",
        ai6::ActionScope::try_new("push", target).unwrap(),
        "the release branch is green",
        key,
        &Default::default(),
    )
    .unwrap()
    .expiring(now, Duration::from_secs(3600));
    registry.request_approval(&request).unwrap();
    request
}

#[tokio::test]
async fn green_ink_shows_what_a_charge_recommends_and_why_a_question_is_parked() {
    use ai6::directorates::registry::backend::*;
    use ai6::{OnExpiry, Recommended, Referral, Referring};

    let (server, shutdown, token, directory) = start_gateway().await;
    let registry = FileRegistry::open(directory.path());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let mut rejection = ai6::Rejection::default();
    rejection.request = "green-ink-earlier".to_owned();
    rejection.by = "ana".to_owned();
    rejection.at = 1_000.0;
    rejection.note = Some("keep\nit".to_owned());
    let refer = |key: &str, asked_at: f64| {
        let request = ai6::ApprovalRequest::try_new(
            "operation-01",
            ai6::MissionId::try_new(format!("report-{key}")).unwrap(),
            ai6::RunId::try_new("report").unwrap(),
            "007",
            ai6::ActionScope::try_new("decision", format!("report:{key}")).unwrap(),
            "May we drop it?",
            key,
            &Default::default(),
        )
        .unwrap()
        .expiring(asked_at, Duration::from_secs(60));
        let reject = Some(Recommended::Reject);
        let enact = Some(OnExpiry::EnactRecommendation);
        let why = Some("clients still\ncall it");
        let referring = Referring::new(reject, why, enact, OnExpiry::Park).unwrap();
        let by = "charge:operation:operation-01";
        let mut referral = Referral::new(request.id.clone(), "operation-01", key, by, &referring);
        referral.rejected = Some(rejection.clone());
        registry.keep_referral(&referral).unwrap();
        registry.request_approval(&request).unwrap();
        request.id
    };
    let waits = refer("waits", now);
    let lapsed = refer("lapsed", now - 120.0);
    assert!(
        registry
            .park_referral(
                "operation-01",
                &lapsed,
                now - 60.0,
                now,
                "the switch is off",
                None,
            )
            .unwrap()
    );
    let run = |more: &'static [&'static str]| {
        let (server, token) = (server.clone(), token.clone());
        async move {
            let args = [&["green-ink", "list", "--operation", "operation-01"], more].concat();
            lines(&ai6ctl(server, Some(token), &args).await)
        }
    };
    let waiting = run(&[]).await;
    let row: Vec<&str> = waiting[1].split('\t').collect();
    assert_eq!(
        row.len(),
        14,
        "a text of its own makes no column: {waiting:?}"
    );
    assert_eq!((row[0], row[6], row[7]), (waits.as_str(), "park", "reject"));
    assert_eq!(row[9], "charge:operation:operation-01");
    assert!(row[10].contains("clients still"), "{waiting:?}");
    assert!(row[11].contains("default_on_expiry"), "{waiting:?}");
    assert_eq!(row[12], "ana at 1000: keep\u{fffd}it");
    assert_eq!(row[13], "-", "its charge answers");

    let expired = run(&["--expired"]).await;
    let row: Vec<&str> = expired[1].split('\t').collect();
    assert_eq!((row[0], row[7]), (lapsed.as_str(), "reject"));
    assert_eq!(row[8], "charge:operation:operation-01");
    assert_eq!(row[9], "the switch is off");
    assert_eq!(row[10], "ana at 1000: keep\u{fffd}it");

    // A question about a Report that no charge of the Operation referred: nobody would answer.
    let request = ai6::ApprovalRequest::try_new(
        "operation-01",
        ai6::MissionId::try_new("report-person").unwrap(),
        ai6::RunId::try_new("report").unwrap(),
        "M",
        ai6::ActionScope::try_new("decision", "report:person").unwrap(),
        "May we keep it?",
        "person",
        &Default::default(),
    )
    .unwrap()
    .expiring(now, Duration::from_secs(60));
    registry.request_approval(&request).unwrap();
    let waiting = run(&[]).await;
    let row = waiting
        .iter()
        .find(|row| row.starts_with(&request.id))
        .unwrap();
    assert!(
        row.ends_with("approve or reject it, and your note goes with it"),
        "{row}"
    );
    for args in [
        [
            "green-ink",
            "rework",
            &request.id,
            "--operation",
            "operation-01",
            "--note",
            "why",
        ]
        .as_slice(),
        [
            "green-ink",
            "say",
            &request.id,
            "--operation",
            "operation-01",
            "why",
        ]
        .as_slice(),
    ] {
        let output = ai6ctl(server.clone(), Some(token.clone()), args).await;
        assert!(!output.status.success());
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(said.contains("approve or reject it"), "{said}");
    }
    let _ = shutdown.send(());
}

#[tokio::test]
async fn pools_lists_an_operations_accounts_and_their_quota() {
    use ai6::directorates::registry::backend::*;

    let (server, shutdown, token, directory) = start_gateway().await;
    let registry = FileRegistry::open(directory.path());
    let pool = ai6::AccountPool::new("team", "claude")
        .account(ai6::Account::new("alpha", ai6::AccountKind::ClaudeOauthToken).max_concurrent(2))
        .account(ai6::Account::from_provider(
            "beta",
            ai6::ProvidedAccount::new("anthropic_accounts", "anthropic-api-key"),
        ));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
        .floor();
    for name in ["alpha", "beta"] {
        let account = ai6::AccountRef::new("team", name);
        let profile =
            ai6::AccountProfile::of(&pool, name, vec!["operation-01".to_owned()]).unwrap();
        registry
            .declare_account(&account, "station-01", &profile)
            .unwrap();
    }
    let alpha = ai6::AccountRef::new("team", "alpha");
    registry
        .report_quota(
            &alpha,
            &[ai6::QuotaWindow::new("five_hour", now).used_permille(425)],
        )
        .unwrap();
    registry.limit_account(&alpha, now + 600.0).unwrap();
    registry
        .record_account_usage(&alpha, 900, now as i64)
        .unwrap();

    let output = ai6ctl(
        server.clone(),
        Some(token.clone()),
        &["pools", "--operation", "operation-01"],
    )
    .await;
    let printed = lines(&output);
    assert_eq!(
        printed[0],
        "POOL\tACCOUNT\tKIND\tRUNS\tWINDOWS\tREAD_UNIX\tLIMITED_UNTIL_UNIX\tTOKENS_TODAY"
    );
    assert_eq!(
        printed[1],
        format!(
            "team\talpha\tclaude-oauth-token\t0/2\tfive_hour=42.5%\t{now:.0}\t{:.0}\t900",
            now + 600.0
        )
    );
    assert_eq!(printed[2], "team\tbeta\tanthropic-api-key\t0\t-\t-\t-\t0");
    assert_eq!(
        printed.len(),
        3,
        "no account needs a sign-in yet: {printed:?}"
    );
    registry
        .mark_sign_in_needed(&ai6::AccountRef::new("team", "beta"), "401 Unauthorized")
        .unwrap();
    let signing = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &["pools", "--operation", "operation-01"],
        )
        .await,
    );
    assert_eq!(
        signing[3..],
        ["", "SIGN_IN_NEEDED\tWHY", "team/beta\t401 Unauthorized"],
        "{signing:?}"
    );
    let refused = ai6ctl(
        server.clone(),
        None,
        &["pools", "--operation", "operation-01"],
    )
    .await;
    assert!(!refused.status.success());
    let cleared = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &[
                "pools",
                "clear-limit",
                "team",
                "alpha",
                "--operation",
                "operation-01",
            ],
        )
        .await,
    );
    assert_eq!(cleared, ["team/alpha: limit cleared"]);
    assert_eq!(
        registry
            .accounts()
            .unwrap()
            .into_iter()
            .find(|state| state.account == alpha)
            .unwrap()
            .limited_until,
        None
    );
    let _ = shutdown.send(());
}

#[tokio::test]
async fn pools_assistant_shows_and_lifts_the_limit_of_an_account_no_operation_draws_from() {
    use ai6::directorates::registry::backend::*;

    let (server, shutdown, token, directory) = start_gateway().await;
    let registry = FileRegistry::open(directory.path());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
        .floor();
    let hers = ai6::AccountRef::new("route-0123", "login");
    registry.limit_account(&hers, now + 600.0).unwrap();

    let printed = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &["pools", "--assistant"],
        )
        .await,
    );
    assert_eq!(printed.len(), 2, "{printed:?}");
    assert!(printed[1].starts_with("route-0123	login	"), "{printed:?}");
    assert!(
        printed[1].contains(&format!("{:.0}", now + 600.0)),
        "{printed:?}"
    );
    let cleared = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &["pools", "clear-limit", "route-0123", "login", "--assistant"],
        )
        .await,
    );
    assert_eq!(cleared, ["route-0123/login: limit cleared"]);
    assert_eq!(
        registry
            .accounts()
            .unwrap()
            .into_iter()
            .find(|state| state.account == hers)
            .unwrap()
            .limited_until,
        None
    );
    let after = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &["pools", "--assistant"],
        )
        .await,
    );
    assert_eq!(after.len(), 1, "nothing limited is left to show");
    let _ = shutdown.send(());
}

#[tokio::test]
async fn pools_usage_asks_a_station_and_prints_the_account_and_how_it_went() {
    use ai6::directorates::registry::backend::*;

    let (server, shutdown, token, directory) = start_gateway().await;
    let registry = FileRegistry::open(directory.path());
    let pool = ai6::AccountPool::new("team", "claude")
        .account(ai6::Account::new("alpha", ai6::AccountKind::ClaudeOauthToken).max_concurrent(2));
    let alpha = ai6::AccountRef::new("team", "alpha");
    registry
        .declare_account(
            &alpha,
            "station-01",
            &ai6::AccountProfile::of(&pool, "alpha", vec!["operation-01".to_owned()]).unwrap(),
        )
        .unwrap();
    // A Station holding the account answers the ask on its beat, after reading it.
    let station = FileRegistry::open(directory.path());
    let answering = alpha.clone();
    let answered = std::thread::spawn(move || {
        for _ in 0..500 {
            let asked = station
                .accounts()
                .unwrap()
                .into_iter()
                .find(|state| state.account == answering)
                .and_then(|state| state.usage_request)
                .filter(|ask| ask.waits());
            if let Some(ask) = asked {
                station
                    .report_quota(
                        &answering,
                        &[ai6::QuotaWindow::new("five_hour", ask.at + 1.0).used_permille(420)],
                    )
                    .unwrap();
                ai6::directorates::q::usage_standing::answer(
                    &station,
                    &answering,
                    ask.at,
                    ask.at + 1.0,
                    "read",
                    ai6::Limit::at(300),
                )
                .unwrap();
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    });
    let output = ai6ctl(
        server.clone(),
        Some(token.clone()),
        &[
            "pools",
            "usage",
            "team",
            "alpha",
            "--operation",
            "operation-01",
        ],
    )
    .await;
    assert!(answered.join().unwrap(), "the Station saw the ask");
    assert!(output.status.success());
    let printed = lines(&output);
    assert_eq!(
        printed[0],
        "POOL\tACCOUNT\tKIND\tRUNS\tWINDOWS\tREAD_UNIX\tLIMITED_UNTIL_UNIX\tTOKENS_TODAY"
    );
    assert!(
        printed[1].starts_with("team\talpha\tclaude-oauth-token\t0/2\tfive_hour=42.0%\t"),
        "{printed:?}"
    );
    assert_eq!(printed.last().unwrap(), "usage: read");
    let missing = ai6ctl(
        server.clone(),
        Some(token.clone()),
        &[
            "pools",
            "usage",
            "team",
            "nobody",
            "--operation",
            "operation-01",
        ],
    )
    .await;
    assert!(!missing.status.success());
    assert!(
        String::from_utf8(missing.stderr)
            .unwrap()
            .contains("HTTP 404")
    );
    let _ = shutdown.send(());
}

#[tokio::test]
async fn agents_lists_each_agents_record_in_the_operation() {
    let (server, shutdown, token, directory) = start_gateway().await;
    let registry = FileRegistry::open(directory.path());
    registry
        .check_in(
            "station-01",
            serde_json::from_value(serde_json::json!({
                "operations": ["operation-01"],
                "agent_clearances": {"operation-01": {"007": {
                            "clearance": "field", "configured": "field", "aliases": []
                }}}
            }))
            .unwrap(),
        )
        .unwrap();
    for (key, outcome) in [
        ("m-1#3", ai6::AgentOutcome::Done),
        ("m-2#3", ai6::AgentOutcome::Done),
        ("m-3#2", ai6::AgentOutcome::Stalled),
        ("m-4#1#lost", ai6::AgentOutcome::Lost),
    ] {
        registry
            .record_agent_outcome(
                &ai6::AgentOutcomeReport::new(
                    "007",
                    Some("operation-01".to_owned()),
                    outcome,
                    key,
                    1_000.0,
                )
                .model(Some("opus".to_owned())),
            )
            .unwrap();
    }
    let printed = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &["agents", "--operation", "operation-01"],
        )
        .await,
    );
    assert_eq!(
        printed,
        [
            "AGENT\tPOSTED\tDONE\tFAILED\tBLOWN\tABANDONED\tSTALLED\tLOST\tQUARANTINED\tBUDGET_STOPS\tGREEN_INK_REJECTED\tLAST_MISSION_UNIX\tMODEL\tRETIREMENT\tCLEARANCE\tPROMOTION\tHOLDS",
            "007\tfalse\t2\t0\t0\t0\t1\t1\t0\t0\t0\t1000\topus\t-\tfield\t-\t-",
        ]
    );
    let lowered = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &[
                "agents",
                "lower",
                "007",
                "desk",
                "--reason",
                "under review",
                "--operation",
                "operation-01",
            ],
        )
        .await,
    );
    assert_eq!(lowered, ["007: held at desk in operation-01"]);
    let grant = registry
        .clearance_grant("operation-01", "007")
        .unwrap()
        .unwrap();
    assert_eq!(
        (grant.signer.as_str(), grant.reason.as_deref()),
        ("viewer-007", Some("under review"))
    );
    let restored = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &["agents", "restore", "007", "--operation", "operation-01"],
        )
        .await,
    );
    assert_eq!(
        restored,
        ["007: grant to desk removed; configured clearance applies in operation-01"]
    );
    let missing = ai6ctl(
        server.clone(),
        Some(token.clone()),
        &["agents", "restore", "007", "--operation", "operation-01"],
    )
    .await;
    assert!(!missing.status.success());
    let _ = shutdown.send(());
}

#[tokio::test]
async fn models_prints_what_each_station_found_and_why_a_handler_could_not_say() {
    let (server, shutdown, token, directory) = start_gateway().await;
    let registry = FileRegistry::open(directory.path());
    let not_supported = serde_json::json!({"state": "not_supported"});
    registry
        .check_in(
            "station-02",
            serde_json::from_value(serde_json::json!({
                "models": [
                    {"source": "team/alpha", "pool": "team", "account": "alpha", "handler": "claude", "at": 20.0,
                        "options": {
                            "models": {"state": "known", "value": [
                                    {"id": "opus", "name": null, "description": null},
                                    {"id": "haiku", "name": "Haiku", "description": null}]},
                            "efforts": {"state": "known", "value": [
                                    {"id": "low", "name": null, "description": null},
                                    {"id": "high", "name": null, "description": null}]},
                            "modes": {"state": "unknown", "reason": "the handler could not ask"},
                            "config": not_supported,
                            "sessions": not_supported,
                    }},
                    {"source": "007/acp/-", "agent": "007", "handler": "acp", "at": 10.0,
                        "options": {
                            "models": {"state": "unknown", "reason": "this handler does not describe its options"},
                            "efforts": {"state": "unknown", "reason": "this handler does not describe its options"},
                            "modes": not_supported,
                            "config": not_supported,
                            "sessions": not_supported,
                    }},
                ]
            })).unwrap(),
        )
        .unwrap();
    let printed = lines(&ai6ctl(server.clone(), Some(token.clone()), &["models"]).await);
    assert_eq!(
        printed,
        [
            "station-02 team/alpha (claude)",
            "  models:   known: opus, haiku",
            "  efforts:  known: low, high",
            "  modes:    unknown: the handler could not ask",
            "  config:   not supported",
            "  sessions: not supported",
            "station-02 007/acp/- (acp)",
            "  models:   unknown: this handler does not describe its options",
            "  efforts:  unknown: this handler does not describe its options",
            "  modes:    not supported",
            "  config:   not supported",
            "  sessions: not supported",
        ]
    );
    let _ = shutdown.send(());
}

#[tokio::test]
async fn agents_lift_ends_a_hold_on_the_agent_or_on_one_route() {
    let (server, shutdown, token, directory) = start_gateway().await;
    let registry = FileRegistry::open(directory.path());
    let now = 1_800_000_000.0;
    let route = ai6::RouteRef::new("claude", Some("opus".to_owned()), None);
    registry
        .put_hold(&ai6::RosterHold::new(
            "operation-01",
            "007",
            None,
            "failing",
            "m",
            now,
        ))
        .unwrap();
    registry
        .put_hold(&ai6::RosterHold::new(
            "operation-01",
            "007",
            Some(route),
            "slow",
            "alice",
            now,
        ))
        .unwrap();
    registry
        .record_agent_outcome(&ai6::AgentOutcomeReport::new(
            "007",
            Some("operation-01".to_owned()),
            ai6::AgentOutcome::Done,
            "m-1#1#done",
            1_000.0,
        ))
        .unwrap();
    let listed = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &["agents", "--operation", "operation-01"],
        )
        .await,
    );
    assert!(
        listed[1].ends_with("\tagent:m,claude/opus/-:alice"),
        "{}",
        listed[1]
    );
    let whole = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &["agents", "lift", "007", "--operation", "operation-01"],
        )
        .await,
    );
    assert_eq!(whole, ["007: hold by m lifted in operation-01: failing"]);
    let one = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &[
                "agents",
                "lift",
                "007",
                "--handler",
                "claude",
                "--model",
                "opus",
                "--operation",
                "operation-01",
            ],
        )
        .await,
    );
    assert_eq!(one, ["007: hold by alice lifted in operation-01: slow"]);
    assert!(registry.holds("operation-01").unwrap().is_empty());
    let again = ai6ctl(
        server.clone(),
        Some(token.clone()),
        &["agents", "lift", "007", "--operation", "operation-01"],
    )
    .await;
    assert!(!again.status.success(), "no hold left");
    let _ = shutdown.send(());
}

#[tokio::test]
async fn agents_scorecard_prints_each_row_and_the_runs_behind_a_judgment() {
    let (server, shutdown, token, directory) = start_gateway().await;
    let registry = FileRegistry::open(directory.path());
    for (mission, state) in [("m-1", "done"), ("m-2", "failed"), ("m-3", "abandoned")] {
        let record = registry
            .open_run(
                ai6::NewRun::builder(format!("{mission}.1"), mission, "station-01")
                    .operation("operation-01")
                    .launch(
                        ai6::RunLaunch::new("claude", "pipe", "/w")
                            .model(Some("opus".to_owned()), None)
                            .agent(Some("007".to_owned())),
                    )
                    .build(),
                Duration::from_secs(60),
            )
            .unwrap();
        registry
            .update_run(
                &record.id,
                "station-01",
                record.fence,
                ai6::RunUpdate::default()
                    .result(ai6::RunResult::new(state))
                    .status(ai6::RunStatus::Ended),
            )
            .unwrap();
    }
    let printed = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &[
                "agents",
                "scorecard",
                "--operation",
                "operation-01",
                "--show",
                "failed",
            ],
        )
        .await,
    );
    assert!(printed[0].starts_with("# the last 30 days;"), "{printed:?}");
    assert!(printed[1].starts_with("AGENT\tROUTE\tJUDGED\tFAILURE_RATE\tSAMPLE\tDONE\tFAILED\t"));
    assert!(
        printed[2]
            .starts_with("007\tall\t2\t50%\tSMALL\t1\t1\t0\t0\t0\t0\t0\t0\t0\t0\t1\t0\t0\t0\t"),
        "{}",
        printed[2]
    );
    assert!(printed[3].starts_with("007\tclaude opus -\t2\t50%\tSMALL\t"));
    assert!(printed[4].starts_with("(model)\topus\t2\t"));
    assert_eq!(
        &printed[5..],
        [
            "AGENT\tROUTE\tJUDGMENT\tMISSION\tRUN",
            "007\tall\tfailed\tm-2\tm-2.1",
            "007\tclaude opus -\tfailed\tm-2\tm-2.1",
            "(model)\topus\tfailed\tm-2\tm-2.1",
        ]
    );
    let _ = shutdown.send(());
}

/// The lines a successful ai6ctl run printed.
fn lines(output: &std::process::Output) -> Vec<String> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone())
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn a_green_ink_note_over_the_bound_prints_the_gateways_reason() {
    let (server, shutdown, token, directory) = start_gateway().await;
    let registry = FileRegistry::open(directory.path());
    let main = asked(&registry, "origin:refs/heads/main", "push-main");
    let long = "x".repeat(1_025);
    let args = [
        "green-ink",
        "approve",
        main.id.as_str(),
        "--operation",
        "operation-01",
        "--note",
        long.as_str(),
    ];
    let refused = ai6ctl(server.clone(), Some(token.clone()), &args).await;
    assert_eq!(refused.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("the note must be 1 to 1024 bytes"),
        "the bound is named: {stderr}"
    );
    assert!(!stderr.contains("out of bounds"), "{stderr}");
    let still_waiting = lines(
        &ai6ctl(
            server,
            Some(token),
            &["green-ink", "list", "--operation", "operation-01"],
        )
        .await,
    );
    assert_eq!(
        still_waiting.len(),
        2,
        "nothing was decided: {still_waiting:?}"
    );
    let _ = shutdown.send(());
}

#[tokio::test]
async fn green_ink_is_listed_signed_refused_and_revoked_and_class_authorisations_revoked() {
    let (server, shutdown, token, directory) = start_gateway().await;
    let registry = FileRegistry::open(directory.path());
    let main = asked(&registry, "origin:refs/heads/main", "push-main");
    let tag = asked(&registry, "origin:refs/tags/v1.0.0", "push-tag");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let class = ai6::ClassAuthorization::new(
        "operation-01",
        vec!["push".to_owned()],
        "origin:refs/heads/ai6/*",
        "operator-m",
        now,
        now + 3600.0,
    )
    .for_agents(vec!["007".to_owned()])
    .max_uses(3);
    registry.put_class_authorization(&class).unwrap();
    let run = |args: Vec<String>| {
        let (server, token) = (server.clone(), token.clone());
        async move {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            ai6ctl(server, Some(token), &args).await
        }
    };
    let words = |text: &str| text.split(' ').map(str::to_owned).collect::<Vec<_>>();
    let decide = |action: &str, id: &str, extra: &[&str]| {
        let mut args = words(&format!("green-ink {action} {id} --operation operation-01"));
        args.extend(extra.iter().map(|arg| (*arg).to_owned()));
        args
    };

    let waiting = lines(&run(words("green-ink list --operation operation-01")).await);
    assert_eq!(
        waiting[0],
        "REQUEST\tMISSION\tAGENT\tSTEP\tTARGET\tEXPIRES_UNIX\tON_EXPIRY\tRECOMMENDED\tREASON\t\
         RECOMMENDED_BY\tRECOMMENDED_WHY\tPARKS_BECAUSE\tREJECTED_BEFORE\tNO_REWORK"
    );
    assert_eq!(waiting.len(), 3, "{waiting:?}");
    let main_row = waiting
        .iter()
        .find(|row| row.starts_with(&main.id))
        .unwrap();
    assert!(
        main_row.starts_with(&format!(
            "{}\tmission-007\t007\tpush\torigin:refs/heads/main\t",
            main.id
        )) && main_row.ends_with("\tpark\t-\tthe release branch is green\t-\t-\t-\t-\t-"),
        "a request that names no mode is parked, with nothing recommended: {main_row}"
    );

    let approved = lines(
        &run(decide(
            "approve",
            &main.id,
            &["--expires-in", "600", "--note", "main only"],
        ))
        .await,
    );
    assert_eq!(
        approved[0],
        "REQUEST\tSTEP\tTARGET\tDECISION\tSIGNER\tEXPIRES_UNIX\tREVOKED_BY"
    );
    let fields: Vec<&str> = approved[1].split('\t').collect();
    assert_eq!(
        (
            fields[0], fields[1], fields[2], fields[3], fields[4], fields[6]
        ),
        (
            main.id.as_str(),
            "push",
            "origin:refs/heads/main",
            "approved",
            "viewer-007",
            "-"
        )
    );
    let lasts = fields[5].parse::<f64>().unwrap() - now;
    assert!((590.0..=700.0).contains(&lasts), "{lasts}");

    let rejected = lines(&run(decide("reject", &tag.id, &["--reason", "not yet"])).await);
    assert!(
        rejected[1].ends_with("\trejected\tviewer-007\t-\t-"),
        "{rejected:?}"
    );

    // A decided request is not waiting, so a client that did not say what it read is told so; one that
    // names the revision it read is told who decided it.
    let unnamed = run(decide("reject", &main.id, &[])).await;
    assert_eq!(unnamed.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&unnamed.stderr).contains("is not waiting"),
        "{}",
        String::from_utf8_lossy(&unnamed.stderr)
    );
    let again = run(decide("reject", &main.id, &["--revision", "1"])).await;
    assert_eq!(again.status.code(), Some(1));
    let said = String::from_utf8_lossy(&again.stderr);
    assert!(
        said.contains("409") && said.contains("already approved by viewer-007"),
        "a decided request stays decided: {said}"
    );

    let empty = lines(&run(words("green-ink list --operation operation-01")).await);
    assert_eq!(empty.len(), 1, "nothing waits: {empty:?}");

    let revoked = lines(&run(decide("revoke", &main.id, &[])).await);
    assert!(revoked[1].ends_with("\tviewer-007"), "{revoked:?}");
    assert!(
        registry
            .live_approval("operation-01", "mission-007", &main.scope, now + 1.0)
            .unwrap()
            .is_none()
    );

    let classes = lines(&run(words("class-authorizations list --operation operation-01")).await);
    assert_eq!(
        classes[0],
        "CLASS\tKINDS\tTARGET\tAGENTS\tROLES\tCLEARANCE\tUSES\tEXPIRES_UNIX\tSTATE"
    );
    assert!(
        classes[1].starts_with(&format!(
            "{}\tpush\torigin:refs/heads/ai6/*\t007\t-\tfield\t0/3\t",
            class.id
        )) && classes[1].ends_with("\tlive"),
        "{classes:?}"
    );
    let revoked_class = lines(
        &run(words(&format!(
            "class-authorizations revoke {} --operation operation-01",
            class.id
        )))
        .await,
    );
    assert!(revoked_class[1].ends_with("\trevoked"), "{revoked_class:?}");

    let audit = registry.audit_records().unwrap();
    for (action, target) in [
        (
            "green_ink.approved",
            format!("{} push origin:refs/heads/main", main.id),
        ),
        (
            "green_ink.rejected",
            format!("{} push origin:refs/tags/v1.0.0", tag.id),
        ),
        (
            "green_ink.revoked",
            format!("{} push origin:refs/heads/main", main.id),
        ),
        (
            "class_authorization.revoked",
            format!("{} push origin:refs/heads/ai6/*", class.id),
        ),
    ] {
        assert!(
            audit.iter().any(|record| record.action == action
                && record.actor == "viewer-007"
                && record.target == target),
            "{action}: {audit:?}"
        );
    }
    assert!(
        audit
            .iter()
            .all(|record| !record.target.contains("release branch is green")),
        "the Agent's reason is never audited"
    );
    let _ = shutdown.send(());
}

#[tokio::test]
async fn green_ink_rework_say_options_and_answer_work_through_ai6ctl() {
    let (server, shutdown, token, directory) = start_gateway().await;
    let registry = FileRegistry::open(directory.path());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();

    // 1. A request with offered options is talked over, sent back for rework, and one option
    // is approved.
    let mut with_options = ai6::ApprovalRequest::try_new(
        "operation-01",
        ai6::MissionId::try_new("mission-007").unwrap(),
        ai6::RunId::try_new("run-opt").unwrap(),
        "007",
        ai6::ActionScope::try_new("push", "origin:refs/heads/main").unwrap(),
        "need to push release branch",
        "opt-key",
        &ai6::ApprovalLimits::default(),
    )
    .unwrap()
    .expiring(now, std::time::Duration::from_secs(3600));
    with_options.options = vec![
        ai6::ApprovalOption::new(
            "staging",
            "Push staging",
            "Staging release branch",
            "origin:refs/heads/staging",
        ),
        ai6::ApprovalOption::new("main", "Push main", "Main branch", "origin:refs/heads/main"),
    ];
    registry.request_approval(&with_options).unwrap();

    let said = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &[
                "green-ink",
                "say",
                with_options.id.as_str(),
                "--operation",
                "operation-01",
                "why main instead of staging?",
            ],
        )
        .await,
    );
    assert!(said[1].contains("[awaiting agent]"), "{said:?}");

    // Agent replies via Registry amendment, bringing it back to `awaiting = person`.
    registry
        .amend_approval(
            "operation-01",
            &with_options.id,
            &ai6::Amendment::Reply {
                by: "007".to_owned(),
                text: "Staging is enough for tonight.".to_owned(),
                at: now + 1.0,
            },
            now + 1.0,
        )
        .unwrap();

    let reworked = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &[
                "green-ink",
                "rework",
                with_options.id.as_str(),
                "--operation",
                "operation-01",
                "--note",
                "Drop main from the options.",
            ],
        )
        .await,
    );
    assert!(reworked[1].contains("[awaiting agent]"), "{reworked:?}");

    registry
        .amend_approval(
            "operation-01",
            &with_options.id,
            &ai6::Amendment::Revise(
                ai6::Revising::new(
                    ai6::RunId::try_new("run-opt").unwrap(),
                    "push staging only",
                    "origin:refs/heads/staging",
                    Vec::new(),
                    now + 2.0,
                    now + 3600.0,
                )
                .options(with_options.options[..1].to_vec()),
            ),
            now + 2.0,
        )
        .unwrap();

    // Revision 2 waits. Without a terminal, a script that did not say it read it signs nothing, and
    // one that read revision 1 is told which waits.
    let unread = ai6ctl(
        server.clone(),
        Some(token.clone()),
        &[
            "green-ink",
            "approve",
            with_options.id.as_str(),
            "--operation",
            "operation-01",
            "--option",
            "staging",
        ],
    )
    .await;
    assert_eq!(unread.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&unread.stderr);
    assert!(
        stderr.contains("Revision 2 of") && stderr.contains("pass --revision 2"),
        "{stderr}"
    );
    let stale = ai6ctl(
        server.clone(),
        Some(token.clone()),
        &[
            "green-ink",
            "approve",
            with_options.id.as_str(),
            "--operation",
            "operation-01",
            "--option",
            "staging",
            "--revision",
            "1",
        ],
    )
    .await;
    assert_eq!(stale.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&stale.stderr);
    assert!(
        stderr.contains("HTTP 409") && stderr.contains("revision 2 waits now"),
        "{stderr}"
    );
    assert!(
        registry
            .audit_records()
            .unwrap()
            .iter()
            .all(|record| record.action != "green_ink.approved"),
        "nothing was signed"
    );
    let approved = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &[
                "green-ink",
                "approve",
                with_options.id.as_str(),
                "--operation",
                "operation-01",
                "--option",
                "staging",
                "--revision",
                "2",
            ],
        )
        .await,
    );
    assert!(
        approved[1].contains("origin:refs/heads/staging\tapproved\tviewer-007"),
        "{approved:?}"
    );

    // 2. An `ask_person` question is answered from a TOML file via `green-ink answer -f`.
    let mut question = ai6::ApprovalRequest::try_new(
        "operation-01",
        ai6::MissionId::try_new("mission-007").unwrap(),
        ai6::RunId::try_new("run-q").unwrap(),
        "007",
        ai6::ActionScope::try_new(ai6::QUESTION_KIND, "Deploy target").unwrap(),
        "Which target should I verify?",
        "q-key",
        &ai6::ApprovalLimits::default(),
    )
    .unwrap()
    .expiring(now, std::time::Duration::from_secs(3600));
    question.question = true;
    question.title = Some("Deploy target".to_owned());
    question.form = Some(
        serde_json::from_value(serde_json::json!({
            "type": "object",
            "required": ["env"],
            "properties": {
                "env": {"type": "string"},
                "retries": {"type": "integer"}
            }
        }))
        .unwrap(),
    );
    registry.request_approval(&question).unwrap();

    let answers_dir = tempfile::tempdir().unwrap();
    let answers_path = answers_dir.path().join("answers.toml");
    std::fs::write(&answers_path, "env = \"staging\"\nretries = 2\n").unwrap();
    let answered = lines(
        &ai6ctl(
            server,
            Some(token),
            &[
                "green-ink",
                "answer",
                question.id.as_str(),
                "--operation",
                "operation-01",
                "-f",
                answers_path.to_str().unwrap(),
            ],
        )
        .await,
    );
    assert!(answered[1].contains("approved\tviewer-007"), "{answered:?}");
    let _ = shutdown.send(());
}

#[tokio::test]
async fn a_class_authorisation_is_granted_from_ai6ctl_signed_and_audited() {
    let (server, shutdown, token, directory) = start_gateway().await;
    let registry = FileRegistry::open(directory.path());
    let run = |args: &'static [&'static str]| ai6ctl(server.clone(), Some(token.clone()), args);

    let granted = lines(
        &run(&[
            "class-authorizations",
            "grant",
            "operation-01",
            "push",
            "--target",
            "origin:refs/heads/ai6/*",
            "--expires-in",
            "600",
            "--agent",
            "007",
            "--max-uses",
            "2",
        ])
        .await,
    );
    assert_eq!(granted.len(), 2, "{granted:?}");
    assert!(
        granted[1].contains("\tpush\torigin:refs/heads/ai6/*\t007\t-\tfield\t0/2\t")
            && granted[1].ends_with("\tlive"),
        "{granted:?}"
    );

    let stored = registry.class_authorizations("operation-01").unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].signer, "viewer-007");
    assert!(granted[1].starts_with(&stored[0].id));
    let audit = registry.audit_records().unwrap();
    assert!(
        audit
            .iter()
            .any(|record| record.action == "class_authorization.created"
                && record.actor == "viewer-007"
                && record.target == format!("{} push origin:refs/heads/ai6/*", stored[0].id)),
        "{audit:?}"
    );

    // No expiry, or one the gateway refuses, grants nothing.
    let no_expiry = run(&[
        "class-authorizations",
        "grant",
        "operation-01",
        "push",
        "--target",
        "*",
    ])
    .await;
    assert_eq!(no_expiry.status.code(), Some(2));
    let none_covered = run(&[
        "class-authorizations",
        "grant",
        "operation-01",
        "push",
        "--target",
        "*",
        "--expires-in",
        "60",
    ])
    .await;
    assert_eq!(
        none_covered.status.code(),
        Some(1),
        "no Agent or role named"
    );
    assert_eq!(
        registry.class_authorizations("operation-01").unwrap().len(),
        1
    );
    let _ = shutdown.send(());
}

/// A loopback stand-in that answers `GET /health`, and `GET /ready` with `ready` when there is one
/// (a gateway from before that route answers 404), and the URL it is reached at.
async fn health_stand_in(
    ready: Option<(axum::http::StatusCode, &'static str)>,
) -> (String, oneshot::Sender<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let mut app = axum::Router::new().route(
        "/health",
        axum::routing::get(|| async { axum::Json(serde_json::json!({"status": "ok"})) }),
    );
    if let Some(answer) = ready {
        app = app.route("/ready", axum::routing::get(move || async move { answer }));
    }
    let (stop, stopped) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = stopped.await;
            })
            .await;
    });
    (url, stop)
}

#[tokio::test]
async fn health_says_whether_the_gateway_is_ready_too() {
    use axum::http::StatusCode;
    for (ready, succeeds, wanted) in [
        (
            Some((StatusCode::NO_CONTENT, "")),
            true,
            "Universal Exports is ready",
        ),
        (
            Some((
                StatusCode::SERVICE_UNAVAILABLE,
                "the Registry was changed by a newer build",
            )),
            false,
            "the Registry was changed by a newer build",
        ),
        (None, true, "this gateway does not offer /ready"),
    ] {
        let (url, stop) = health_stand_in(ready).await;
        let output = tokio::task::spawn_blocking(move || {
            Command::new(env!("CARGO_BIN_EXE_ai6ctl"))
                .args(["health", "--server", &url])
                .env_remove("UNEX_URL")
                .env_remove("UNEX_ACCESS_TOKEN")
                .output()
                .unwrap()
        })
        .await
        .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.status.success(), succeeds, "{said}");
        assert!(said.contains("Universal Exports is healthy"), "{said}");
        assert!(said.contains(wanted), "{said}");
        let _ = stop.send(());
    }
}

#[tokio::test]
async fn the_origin_comes_from_the_flag_then_unex_url_then_ai6_cfg() {
    let (url, stop) = health_stand_in(None).await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("ai6.cfg");
    std::fs::write(
        &config,
        format!(
            "[unex]\nurl = \"{url}\"\n\
             station_token = {{ provider = \"inline\", value = \"never-read\" }}\n"
        ),
    )
    .unwrap();
    let health = |extra: Vec<String>, unex_url: Option<String>| {
        let config = config.clone();
        tokio::task::spawn_blocking(move || {
            let mut command = Command::new(env!("CARGO_BIN_EXE_ai6ctl"));
            command
                .arg("health")
                .args(extra)
                .env("AI6_CONFIG", &config)
                .env_remove("UNEX_URL")
                .env_remove("UNEX_ACCESS_TOKEN");
            if let Some(unex_url) = unex_url {
                command.env("UNEX_URL", unex_url);
            }
            command.output().unwrap()
        })
    };
    let reached = health(Vec::new(), None).await.unwrap();
    assert!(
        reached.status.success(),
        "ai6.cfg's [unex] url: {reached:?}"
    );

    // Nothing listens on port 9 of loopback: a flag or UNEX_URL that names it wins and fails.
    let closed = "http://127.0.0.1:9".to_owned();
    let flag = health(vec!["--server".to_owned(), closed.clone()], None)
        .await
        .unwrap();
    assert!(!flag.status.success(), "--server beats ai6.cfg");
    let variable = health(Vec::new(), Some(closed)).await.unwrap();
    assert!(!variable.status.success(), "UNEX_URL beats ai6.cfg");
    let _ = stop.send(());
}

/// A gateway over BODYGUARD > FORTITUDE > SOUTH and OTHER, a Mission in SOUTH and in OTHER,
/// and a configuration directory holding those Operations.
async fn start_tree_gateway() -> (String, oneshot::Sender<()>, String, tempfile::TempDir) {
    let token = "exports-test-credential-with-more-than-32-bytes";
    let directory = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(directory.path().join("registry"));
    registry
        .check_in(
            "station-01",
            serde_json::from_value(serde_json::json!({
                "operations": ["SOUTH", "OTHER"],
                "operation_lineage": {
                    "BODYGUARD": [], "FORTITUDE": ["BODYGUARD"],
                    "SOUTH": ["FORTITUDE", "BODYGUARD"], "OTHER": []
                }
            }))
            .unwrap(),
        )
        .unwrap();
    let config = directory.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("operations.toml"),
        "[operation.BODYGUARD]\n[operation.BODYGUARD.green_ink]\npreset = \"licensed\"\n\
         [operation.FORTITUDE]\nparent = \"BODYGUARD\"\n\
         [operation.SOUTH]\nparent = \"FORTITUDE\"\npath = \"/srv/south\"\n\
         [operation.OTHER]\npath = \"/srv/other\"\n",
    )
    .unwrap();
    let gateway = Gateway::with_registry(
        GatewayConfig::new(
            "https://exports.example",
            token,
            GatewayLimits::default(),
            Duration::from_secs(60),
            Duration::from_secs(30),
        )
        .unwrap(),
        Arc::new(registry),
    )
    // Every gateway with a Registry seals its Run documents under one shared key.
    .relay_key(
        universal_exports::relay::RelayKey::parse("BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc")
            .unwrap(),
    )
    .access_providers(AccessProviders::new(
        Arc::new(TestAuthenticator),
        Arc::new(TestDirectory),
        Arc::new(TestAuthorizer),
    ))
    .roster(Arc::new(ai6::FileProvider::new(&config)));
    for (operation, mission) in [("SOUTH", "m-south"), ("OTHER", "m-other")] {
        let operation = OperationId::new(operation).unwrap();
        let mission = MissionId::new(mission).unwrap();
        let run = RunId::new(format!("run-{mission}")).unwrap();
        gateway
            .register_run(token, operation.clone(), mission.clone(), run.clone())
            .await
            .unwrap();
        gateway
            .publish_lifecycle(
                token,
                LifecycleEvent {
                    operation_id: operation,
                    mission_id: mission,
                    run_id: run,
                    state: RunState::Working,
                    reason: None,
                    sequence: 1,
                },
            )
            .await
            .unwrap();
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (shutdown, stopped) = oneshot::channel();
    tokio::spawn(async move {
        axum::serve(listener, gateway.router())
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await
            .unwrap();
    });
    let server = format!("http://{address}");
    let login = test_client()
        .post(format!("{server}/v1/auth/login"))
        .header("origin", "https://exports.example")
        .header("x-forwarded-proto", "https")
        .json(&serde_json::json!({"name": "viewer", "secret": "secret"}))
        .send()
        .await
        .unwrap();
    let access_token = login.json::<serde_json::Value>().await.unwrap()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    (server, shutdown, access_token, directory)
}

#[tokio::test]
async fn operations_prints_the_tree_shows_an_effective_policy_and_missions_take_a_subtree() {
    let (server, shutdown, token, _directory) = start_tree_gateway().await;

    let tree = lines(&ai6ctl(server.clone(), Some(token.clone()), &["operations"]).await);
    let names: Vec<&str> = tree
        .iter()
        .map(|line| line.split('\t').next().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "OPERATION",
            "BODYGUARD",
            "  FORTITUDE",
            "    SOUTH",
            "OTHER"
        ]
    );
    assert!(tree[1].contains("mission.read"), "{tree:?}");

    let shown = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &["operations", "show", "SOUTH", "--effective"],
        )
        .await,
    );
    assert!(shown.contains(&"parent\tFORTITUDE".to_owned()), "{shown:?}");
    assert!(shown.contains(&"lineage\tFORTITUDE > BODYGUARD".to_owned()));
    assert!(
        shown.contains(&"green_ink.preset = \"licensed\"\tfrom BODYGUARD".to_owned()),
        "{shown:?}"
    );
    assert!(shown.contains(&"path = \"/srv/south\"\town".to_owned()));
    let unknown = ai6ctl(
        server.clone(),
        Some(token.clone()),
        &["operations", "show", "MISSING"],
    )
    .await;
    assert!(!unknown.status.success());

    let subtree = lines(
        &ai6ctl(
            server.clone(),
            Some(token.clone()),
            &["missions", "--operation", "BODYGUARD", "--subtree"],
        )
        .await,
    );
    assert_eq!(
        subtree,
        [
            "OPERATION\tMISSION\tRUNS\tNAME\tUID",
            "SOUTH\tm-south\t1\t-\tm-south"
        ]
    );
    let own = lines(
        &ai6ctl(
            server.clone(),
            Some(token),
            &["missions", "--operation", "BODYGUARD"],
        )
        .await,
    );
    assert_eq!(own, ["OPERATION\tMISSION\tRUNS\tNAME\tUID"]);
    let _ = shutdown.send(());
}

/// A TLS listener that answers every request 204, with a certificate for `name` from a new
/// certificate authority: its origin and the authority's PEM.
fn tls_gateway(name: &str) -> (String, String) {
    use std::io::{Read, Write};

    let ca_key = rcgen::KeyPair::generate().unwrap();
    let mut ca = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    ca.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let ca_pem = ca.self_signed(&ca_key).unwrap().pem();
    let issuer = rcgen::Issuer::new(ca, ca_key);
    let key = rcgen::KeyPair::generate().unwrap();
    let leaf = rcgen::CertificateParams::new(vec![name.to_owned()])
        .unwrap()
        .signed_by(&key, &issuer)
        .unwrap();
    let config = Arc::new(
        rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![leaf.der().clone()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        )
        .unwrap(),
    );
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("https://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let connection = rustls::ServerConnection::new(config.clone()).unwrap();
            let mut tls = rustls::StreamOwned::new(connection, stream);
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") {
                match tls.read(&mut byte) {
                    Ok(1) => request.push(byte[0]),
                    _ => break,
                }
            }
            if request.ends_with(b"\r\n\r\n") {
                let _ = tls.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
                tls.conn.send_close_notify();
                let _ = tls.flush();
            }
        }
    });
    (origin, ca_pem)
}

/// `ai6ctl health` against `server`, reading no bootstrap file but the one named in `args`.
fn health(server: &str, args: &[&str]) -> std::process::Output {
    let empty = tempfile::tempdir().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_ai6ctl"));
    command
        .arg("--server")
        .arg(server)
        .args(args)
        .arg("health")
        .env_remove("UNEX_CA_FILE")
        .env_remove("AI6_CONFIG")
        .env("XDG_CONFIG_HOME", empty.path())
        .env("APPDATA", empty.path())
        .env("HOME", empty.path());
    command.output().unwrap()
}

#[test]
fn an_enterprise_gateway_is_refused_without_its_ca_and_accepted_with_it() {
    let (server, ca) = tls_gateway("127.0.0.1");
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ca.pem");
    std::fs::write(&file, &ca).unwrap();
    let file = file.to_str().unwrap();

    let refused = health(&server, &[]);
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("could not contact"),
        "{refused:?}"
    );

    let accepted = health(&server, &["--ca-file", file]);
    assert!(accepted.status.success(), "{accepted:?}");
    assert!(String::from_utf8_lossy(&accepted.stdout).contains("healthy"));

    // The bootstrap file's, relative to it; and the flag beats it.
    let config = dir.path().join("ai6.cfg");
    std::fs::write(
        &config,
        format!("[unex]\nurl = \"{server}\"\nca_file = \"ca.pem\"\n"),
    )
    .unwrap();
    let config = config.to_str().unwrap();
    let from_file = health(&server, &["--config", config]);
    assert!(from_file.status.success(), "{from_file:?}");
    let other = dir.path().join("other.pem");
    let (_, other_ca) = tls_gateway("127.0.0.1");
    std::fs::write(&other, other_ca).unwrap();
    let flag_wins = health(
        &server,
        &["--config", config, "--ca-file", other.to_str().unwrap()],
    );
    assert!(!flag_wins.status.success(), "{flag_wins:?}");
}

#[test]
fn a_ca_does_not_vouch_for_a_gateway_of_another_name() {
    let (server, ca) = tls_gateway("other.example");
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ca.pem");
    std::fs::write(&file, &ca).unwrap();
    let refused = health(&server, &["--ca-file", file.to_str().unwrap()]);
    assert!(!refused.status.success(), "{refused:?}");
}

#[test]
fn a_ca_file_that_trusts_nothing_is_refused_naming_it_before_any_request() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty.pem");
    std::fs::write(&empty, "").unwrap();
    for file in [empty, dir.path().join("missing.pem")] {
        let refused = health("http://127.0.0.1:9", &["--ca-file", file.to_str().unwrap()]);
        let said = String::from_utf8_lossy(&refused.stderr).into_owned();
        assert!(!refused.status.success(), "{said}");
        assert!(said.contains(file.to_str().unwrap()), "{said}");
        assert!(!said.contains("could not contact"), "{said}");
    }
}

// Each test launches the CLI with a private SoftHSM token and p11-kit configuration.
// The gateway's test endpoint uses the same mTLS authenticator as its page routes.
#[cfg(target_os = "linux")]
mod client_certificates {
    use super::*;
    use coqui_access_kit::pick::Pick;
    use coqui_access_mtls::{MtlsAccounts, TrustMode};
    use coqui_sslcontext::{CertificateAuthority, ClientAuth, Trust};
    use std::io::{Read, Write};
    use std::path::{Path, PathBuf};

    struct Keystore {
        directory: tempfile::TempDir,
        config: PathBuf,
        module: PathBuf,
        authority: CertificateAuthority,
    }

    impl Keystore {
        fn new() -> Option<Self> {
            let module = [
                "/usr/lib64/pkcs11/libsofthsm2.so",
                "/usr/lib/softhsm/libsofthsm2.so",
                "/usr/lib/aarch64-linux-gnu/softhsm/libsofthsm2.so",
                "/usr/lib/x86_64-linux-gnu/softhsm/libsofthsm2.so",
            ]
            .into_iter()
            .map(PathBuf::from)
            .find(|path| path.exists());
            let Some(module) = module else {
                eprintln!("SoftHSM is unavailable");
                return None;
            };
            let directory = tempfile::tempdir().unwrap();
            let dir = directory.path();
            let tokens = dir.join("tokens");
            std::fs::create_dir(&tokens).unwrap();
            let config = dir.join("softhsm2.conf");
            std::fs::write(
                &config,
                format!(
                    "directories.tokendir = {}\nobjectstore.backend = file\n",
                    tokens.display()
                ),
            )
            .unwrap();
            let shim = dir.join("login.so");
            let built = Command::new("cc")
                .args(["-shared", "-fPIC", "-o"])
                .arg(&shim)
                .arg(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/fixtures/softhsm-login.c"
                ))
                .arg("-ldl")
                .status()
                .unwrap();
            assert!(built.success(), "build the test-only PKCS#11 module");
            let modules = dir.join("pkcs11/modules");
            std::fs::create_dir_all(&modules).unwrap();
            std::fs::write(
                modules.join("softhsm2.module"),
                format!("module: {}\n", shim.display()),
            )
            .unwrap();
            std::fs::write(modules.join("opensc.module"), "module:\n").unwrap();
            let keystore = Self {
                directory,
                config,
                module,
                authority: CertificateAuthority::builder("Client Test CA")
                    .create()
                    .unwrap(),
            };
            keystore.tool(
                "softhsm2-util",
                &[
                    "--init-token",
                    "--free",
                    "--label",
                    "ai6ctl-test",
                    "--pin",
                    "1234",
                    "--so-pin",
                    "5678",
                ],
            );
            Some(keystore)
        }

        fn tool(&self, program: &str, args: &[&str]) {
            let output = Command::new(program)
                .args(args)
                .env("SOFTHSM2_CONF", &self.config)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{program}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        fn add(&self, name: &str, id: &str) -> String {
            let leaf = self
                .authority
                .leaf(["localhost"])
                .common_name(name)
                .issue()
                .unwrap();
            let dir = self.directory.path();
            let key = dir.join(format!("{id}.key"));
            let cert = dir.join(format!("{id}.der"));
            std::fs::write(&key, leaf.key_pem()).unwrap();
            std::fs::write(&cert, leaf.certificate_der().as_ref()).unwrap();
            self.tool(
                "softhsm2-util",
                &[
                    "--import",
                    key.to_str().unwrap(),
                    "--token",
                    "ai6ctl-test",
                    "--label",
                    name,
                    "--id",
                    id,
                    "--pin",
                    "1234",
                ],
            );
            std::fs::remove_file(key).unwrap();
            self.tool(
                "pkcs11-tool",
                &[
                    "--module",
                    self.module.to_str().unwrap(),
                    "--login",
                    "--pin",
                    "1234",
                    "--write-object",
                    cert.to_str().unwrap(),
                    "--type",
                    "cert",
                    "--label",
                    "",
                    "--id",
                    id,
                ],
            );
            data_encoding::HEXLOWER.encode(leaf.info().unwrap().sha1())
        }

        fn health(
            &self,
            server: &str,
            ca: &Path,
            args: &[&str],
            env: Option<&str>,
        ) -> std::process::Output {
            self.health_command(server, ca, args, env).output().unwrap()
        }

        fn health_command(
            &self,
            server: &str,
            ca: &Path,
            args: &[&str],
            env: Option<&str>,
        ) -> Command {
            let mut command = Command::new(env!("CARGO_BIN_EXE_ai6ctl"));
            command
                .arg("--server")
                .arg(server)
                .arg("--ca-file")
                .arg(ca)
                .args(args)
                .arg("health")
                .env_remove("UNEX_CLIENT_CERT")
                .env_remove("AI6_CONFIG")
                .env_remove("P11_KIT_NO_USER_CONFIG")
                .env("XDG_CONFIG_HOME", self.directory.path())
                .env("HOME", self.directory.path())
                .env("SOFTHSM2_CONF", &self.config)
                .env("AI6_TEST_SOFTHSM_MODULE", &self.module);
            if let Some(value) = env {
                command.env("UNEX_CLIENT_CERT", value);
            }
            command
        }

        fn gateway(&self, require_certificate: bool) -> (String, PathBuf) {
            let server_ca = CertificateAuthority::builder("Gateway Test CA")
                .create()
                .unwrap();
            let server_ca_file = self.directory.path().join("server-ca.pem");
            std::fs::write(&server_ca_file, server_ca.certificate_pem()).unwrap();
            let client_ca_file = self.directory.path().join("client-ca.pem");
            std::fs::write(&client_ca_file, self.authority.certificate_pem()).unwrap();
            let authenticator = MtlsAccounts::builder()
                .trust(TrustMode::Ca)
                .ca(coqui_peer_tls::CaPolicy::new(client_ca_file))
                .account(vec![Pick::new("subject.cn", "id")])
                .build()
                .unwrap();
            let trust = Trust::Roots(vec![self.authority.certificate_der().clone()]);
            let auth = if require_certificate {
                ClientAuth::Required(trust)
            } else {
                ClientAuth::Optional(trust)
            };
            let config = server_ca
                .issue(["127.0.0.1"])
                .unwrap()
                .server_config(auth)
                .unwrap();
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let server = format!("https://{}", listener.local_addr().unwrap());
            std::thread::spawn(move || {
                for stream in listener.incoming().map_while(Result::ok) {
                    stream
                        .set_read_timeout(Some(Duration::from_secs(10)))
                        .unwrap();
                    let connection = rustls::ServerConnection::new(config.clone()).unwrap();
                    let mut tls = rustls::StreamOwned::new(connection, stream);
                    let mut request = Vec::new();
                    let mut byte = [0];
                    while !request.ends_with(b"\r\n\r\n") {
                        if tls.read(&mut byte).ok() != Some(1) {
                            break;
                        }
                        request.push(byte[0]);
                    }
                    if !request.ends_with(b"\r\n\r\n") {
                        continue;
                    }
                    let certificates = tls
                        .conn
                        .peer_certificates()
                        .map(|chain| chain.iter().map(|der| der.to_vec().into()).collect());
                    let verdict = authenticator
                        .authenticate(Attempt {
                            secure: Some(true),
                            certificates,
                            ..Attempt::default()
                        })
                        .unwrap();
                    let allowed = matches!(verdict, Verdict::Valid(ref lookup)
                        if lookup.by == "id" && lookup.value == "alice");
                    let status = if allowed || !require_certificate {
                        "204 No Content"
                    } else {
                        "401 Unauthorized"
                    };
                    let _ = write!(
                        tls,
                        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
                    );
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                }
            });
            (server, server_ca_file)
        }
    }

    /// A forward proxy on loopback that tunnels `CONNECT` requests and counts them.
    fn connect_proxy() -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = format!("http://{}", listener.local_addr().unwrap());
        let tunnels = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = tunnels.clone();
        std::thread::spawn(move || {
            for mut client in listener.incoming().map_while(Result::ok) {
                client
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                let mut head = Vec::new();
                let mut byte = [0];
                while !head.ends_with(b"\r\n\r\n") {
                    if client.read(&mut byte).ok() != Some(1) {
                        break;
                    }
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let Some(target) = head
                    .strip_prefix("CONNECT ")
                    .and_then(|rest| rest.split(' ').next())
                else {
                    continue;
                };
                let Ok(upstream) = std::net::TcpStream::connect(target) else {
                    continue;
                };
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                client
                    .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                    .unwrap();
                client.set_read_timeout(None).unwrap();
                let (mut client_in, mut upstream_out) =
                    (client.try_clone().unwrap(), upstream.try_clone().unwrap());
                let (mut upstream_in, mut client_out) = (upstream, client);
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut client_in, &mut upstream_out);
                    let _ = upstream_out.shutdown(std::net::Shutdown::Write);
                });
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut upstream_in, &mut client_out);
                    let _ = client_out.shutdown(std::net::Shutdown::Write);
                });
            }
        });
        (proxy, tunnels)
    }

    #[test]
    fn a_client_certificate_reaches_the_gateway_through_a_configured_proxy() {
        let Some(keystore) = Keystore::new() else {
            return;
        };
        keystore.add("alice", "01");
        let (server, ca) = keystore.gateway(true);
        let (proxy, tunnels) = connect_proxy();
        let output = keystore
            .health_command(&server, &ca, &[], None)
            .env("HTTPS_PROXY", &proxy)
            .env_remove("https_proxy")
            .env_remove("ALL_PROXY")
            .env_remove("all_proxy")
            // Loopback is never proxied unless NO_PROXY takes that bypass away, and this
            // gateway is on loopback.
            .env("NO_PROXY", "<-loopback>")
            .env_remove("no_proxy")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        // Two requests, liveness and readiness, which may share a tunnel or not.
        assert!(
            tunnels.load(std::sync::atomic::Ordering::SeqCst) >= 1,
            "the request did not go through HTTPS_PROXY"
        );
    }

    #[test]
    fn a_client_certificate_from_a_test_keystore_signs_in_through_mtls() {
        let Some(keystore) = Keystore::new() else {
            return;
        };
        keystore.add("alice", "01");
        let (server, ca) = keystore.gateway(true);
        let output = keystore.health(&server, &ca, &[], None);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn ca_file_trust_is_kept_with_a_client_certificate() {
        let Some(keystore) = Keystore::new() else {
            return;
        };
        let thumbprint = keystore.add("alice", "01");
        keystore.add("bob", "02");
        let (server, ca) = keystore.gateway(true);
        let config = keystore.directory.path().join("ai6.cfg");
        std::fs::write(&config, "[unex]\nclient_cert = \"alice\"\n").unwrap();
        let config = config.to_str().unwrap();
        let output = keystore.health(&server, &ca, &["--config", config], None);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = keystore.health(&server, &ca, &["--config", config], Some("none"));
        assert!(!output.status.success());
        let output = keystore.health(
            &server,
            &ca,
            &["--config", config, "--client-cert", &thumbprint],
            Some("none"),
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let wrong_ca = keystore.directory.path().join("client-ca.pem");
        let output = keystore.health(&server, &wrong_ca, &["--client-cert", "alice"], None);
        assert!(!output.status.success());
    }

    #[test]
    fn auto_with_two_matching_certificates_fails_naming_both() {
        let Some(keystore) = Keystore::new() else {
            return;
        };
        let alice = keystore.add("alice", "01");
        let bob = keystore.add("bob", "02");
        // An optional certificate request must fail locally on ambiguity, even if
        // the gateway would accept a connection carrying no certificate.
        let (server, ca) = keystore.gateway(false);
        let output = keystore.health(&server, &ca, &[], None);
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "ambiguous selection succeeded");
        for name in [
            "alice",
            "bob",
            alice.as_str(),
            bob.as_str(),
            "ai6ctl-test",
            "--client-cert",
        ] {
            assert!(said.contains(name), "{name} missing from {said}");
        }
        let output = keystore.health(&server, &ca, &["--client-cert", "alice"], None);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = keystore.health(&server, &ca, &["--client-cert", "CN="], None);
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{said}");
        assert!(said.contains("alice") && said.contains("bob"), "{said}");
        let output = keystore.health(&server, &ca, &["--client-cert", "none"], None);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[tokio::test]
async fn ai6ctl_starts_from_the_one_file_every_program_shares_and_refuses_a_key_nobody_knows() {
    let (url, stop) = health_stand_in(None).await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("ai6.cfg");
    let text = include_str!("../../ai6/tests/one_file.cfg")
        .replace("UNEX_URL", &url)
        .replace("GATEWAY_LISTEN", "127.0.0.1:9")
        .replace("STATION_LISTEN", "127.0.0.1:9");
    let health = |document: String| {
        let config = config.clone();
        tokio::task::spawn_blocking(move || {
            std::fs::write(&config, document).unwrap();
            Command::new(env!("CARGO_BIN_EXE_ai6ctl"))
                .arg("health")
                .arg("--config")
                .arg(&config)
                .env_remove("UNEX_URL")
                .env_remove("UNEX_ACCESS_TOKEN")
                .output()
                .unwrap()
        })
    };
    let reached = health(text.clone()).await.unwrap();
    assert!(reached.status.success(), "{reached:?}");
    for (document, key) in [
        (
            format!("nobody_knows = \"pl4nted\"\n{text}"),
            "nobody_knows",
        ),
        (
            text.replace("[station]", "[station]\nnobody = \"pl4nted\""),
            "station.nobody",
        ),
    ] {
        let refused = health(document).await.unwrap();
        let said = String::from_utf8_lossy(&refused.stderr).into_owned();
        assert_eq!(refused.status.code(), Some(1), "{said}");
        assert!(said.contains(key), "names {key}: {said}");
        assert!(!said.contains("pl4nted"), "{said}");
    }
    let _ = stop.send(());
}

#[tokio::test]
async fn a_mission_is_found_by_any_handle_it_had_and_renamed_through_the_gateway() {
    let (server, shutdown, access_token, registry_dir) = start_gateway().await;
    let registry = FileRegistry::open(registry_dir.path());
    let brief: ai6::Brief = serde_json::from_value(serde_json::json!({
        "title": "Fix it", "id": "fix", "operation": "station-01"
    }))
    .unwrap();
    let entered = registry
        .enter_brief(&brief, &ai6::MissionEntry::person(Some("station-01")))
        .unwrap();
    let uid = entered.key();
    assert_eq!(entered.handle.as_deref(), Some("station-01-1"));
    let registered = test_client()
        .post(format!("{server}/v1/station/runs"))
        .bearer_auth("exports-test-credential-with-more-than-32-bytes")
        .json(&serde_json::json!({
            "operation_id": "station-01", "mission_id": uid, "run_id": "provider-id-8"
        }))
        .send()
        .await
        .unwrap();
    assert!(registered.status().is_success());

    let renamed = ai6ctl(
        server.clone(),
        Some(access_token.clone()),
        &["missions", "rename", "station-01-1", "station-01-fix"],
    )
    .await;
    assert!(
        renamed.status.success(),
        "{}",
        String::from_utf8_lossy(&renamed.stderr)
    );
    assert_eq!(
        String::from_utf8(renamed.stdout).unwrap().trim(),
        format!("{uid}: station-01-1 is now station-01-fix")
    );

    for id in ["station-01-1", "STATION-01-FIX", uid.as_str()] {
        let shown = ai6ctl(server.clone(), Some(access_token.clone()), &["mission", id]).await;
        assert!(
            shown.status.success(),
            "{id}: {}",
            String::from_utf8_lossy(&shown.stderr)
        );
        let shown = String::from_utf8(shown.stdout).unwrap();
        assert!(
            shown.contains("OPERATION\tMISSION\tRUNS\tNAME\tUID"),
            "{shown}"
        );
        assert!(
            shown.contains(&format!("station-01\tstation-01-fix\t1\t-\t{uid}")),
            "{id}: {shown}"
        );
    }
    let runs = ai6ctl(
        server.clone(),
        Some(access_token.clone()),
        &["runs", "--mission", "station-01-1"],
    )
    .await;
    let runs = String::from_utf8(runs.stdout).unwrap();
    assert!(runs.contains("provider-id-8"), "{runs}");
    assert!(!runs.contains("provider-id-007"), "{runs}");

    let other = registry
        .enter_brief(&brief, &ai6::MissionEntry::person(Some("station-01")))
        .unwrap();
    let refused = ai6ctl(
        server.clone(),
        Some(access_token.clone()),
        &[
            "missions",
            "rename",
            &other.key(),
            "station-01-1",
            "--operation",
            "station-01",
        ],
    )
    .await;
    assert_eq!(refused.status.code(), Some(1));
    let said = String::from_utf8(refused.stderr).unwrap();
    assert!(said.contains("409"), "{said}");
    assert!(said.contains("is taken by another Mission"), "{said}");
    let _ = shutdown.send(());
}

#[tokio::test]
async fn a_queued_mission_is_withdrawn_with_a_note_and_a_placed_one_is_told_to_cancel() {
    let (server, shutdown, access_token, registry_dir) = start_gateway().await;
    let registry = FileRegistry::open(registry_dir.path());
    let brief = |id: &str| -> ai6::Brief {
        serde_json::from_value(serde_json::json!({
            "title": "Never placed", "id": id, "operation": "station-01"
        }))
        .unwrap()
    };
    let queued = registry
        .enter_brief(
            &brief("queued"),
            &ai6::MissionEntry::person(Some("station-01")),
        )
        .unwrap();
    let withdrawn = ai6ctl(
        server.clone(),
        Some(access_token.clone()),
        &[
            "mission",
            "withdraw",
            &queued.key(),
            "--operation",
            "station-01",
            "--note",
            "pinned to a Station that is gone",
        ],
    )
    .await;
    assert!(
        withdrawn.status.success(),
        "{}",
        String::from_utf8_lossy(&withdrawn.stderr)
    );
    assert_eq!(
        String::from_utf8(withdrawn.stdout).unwrap(),
        format!(
            "MISSION\tSTATE\tREASON\n{}\twithdrawn\twithdrawn by viewer-007: pinned to a Station \
             that is gone\n",
            queued.key()
        )
    );
    let filed = registry.filed_brief(&queued.key()).unwrap().unwrap();
    assert_eq!(filed.state, ai6::BriefState::Failed);

    let placed = registry
        .enter_brief(
            &brief("placed"),
            &ai6::MissionEntry::person(Some("station-01")),
        )
        .unwrap();
    registry
        .claim_with_lease(
            Some(&placed.key()),
            "station-01",
            Duration::from_secs(60),
            ai6::LeaseMeta::default(),
        )
        .unwrap()
        .unwrap();
    let refused = ai6ctl(
        server.clone(),
        Some(access_token.clone()),
        &[
            "mission",
            "withdraw",
            &placed.key(),
            "--operation",
            "station-01",
        ],
    )
    .await;
    assert_eq!(refused.status.code(), Some(1));
    let said = String::from_utf8(refused.stderr).unwrap();
    assert!(
        said.contains("409") && said.contains("`mission cancel`"),
        "{said}"
    );
    let _ = shutdown.send(());
}

#[tokio::test]
async fn a_verifying_mission_is_probed_and_decided_from_the_command_line() {
    let (server, shutdown, access_token, registry_dir) = start_gateway().await;
    let registry = FileRegistry::open(registry_dir.path());
    // The board's Mission `mission-007` is `station-01`'s; a Station must serve that Operation.
    registry
        .check_in(
            "worker-01",
            serde_json::from_value(serde_json::json!({ "operations": ["station-01"] })).unwrap(),
        )
        .unwrap();
    let verifying = |key: &str, state: &str| {
        let opened = registry
            .open_run(
                ai6::NewRun::builder(format!("{key}-run"), key, "worker-01")
                    .operation("station-01")
                    .build(),
                Duration::from_secs(60),
            )
            .unwrap();
        registry
            .update_run(
                &opened.id,
                "worker-01",
                opened.fence,
                ai6::RunUpdate::default()
                    .result(ai6::RunResult::new(state))
                    .deliverables(vec![
                        ai6::directorates::m::deliverables::Deliverable::parse("branch:fix-1")
                            .unwrap(),
                    ]),
            )
            .unwrap();
    };
    let key = "mission-007";
    verifying(key, "verifying");
    let run = |args: Vec<&'static str>, key: String| {
        let (server, token) = (server.clone(), access_token.clone());
        async move {
            let mut full = vec!["missions", args[0], key.as_str()];
            full.extend_from_slice(&args[1..]);
            ai6ctl(server, Some(token), &full).await
        }
    };

    // Asked and not answered: the Station has not run it.
    let asked = run(
        vec!["probe", "--operation", "station-01", "--wait", "1"],
        key.to_owned(),
    )
    .await;
    assert!(
        asked.status.success(),
        "{}",
        String::from_utf8_lossy(&asked.stderr)
    );
    let said = String::from_utf8(asked.stdout).unwrap();
    assert!(
        said.contains("no findings yet") && said.contains("has not answered"),
        "{said}"
    );
    let record = registry.latest_run(key).unwrap().unwrap();
    assert!(record.probe_requested.is_some());

    // The Station's findings are printed.
    registry
        .update_run(
            &record.id,
            "worker-01",
            record.fence,
            ai6::RunUpdate::default()
                .evidence(vec![ai6::Evidence::new(
                    ai6::directorates::m::deliverables::Deliverable::parse("branch:fix-1").unwrap(),
                    ai6::ProbeResult::Missing,
                    "branch fix-1 is not on the remote",
                    f64::MAX / 2.0,
                )])
                .probed(),
        )
        .unwrap();
    let again = run(
        vec!["probe", "--operation", "station-01", "--wait", "5"],
        key.to_owned(),
    )
    .await;
    let said = String::from_utf8(again.stdout).unwrap();
    assert!(
        said.contains("EVIDENCE\tRESULT\tDETAIL")
            && said.contains("branch:fix-1\tmissing\tbranch fix-1 is not on the remote"),
        "{said}"
    );

    // A decision needs its reason and is the run's verdict.
    let bare = run(
        vec!["verify", "redispatch", "--operation", "station-01"],
        key.to_owned(),
    )
    .await;
    assert_eq!(bare.status.code(), Some(2), "--reason is required");
    let decided = run(
        vec![
            "verify",
            "redispatch",
            "--reason",
            "no branch on the remote",
            "--amend",
            "Push the branch.",
            "--operation",
            "station-01",
        ],
        key.to_owned(),
    )
    .await;
    assert!(
        decided.status.success(),
        "{}",
        String::from_utf8_lossy(&decided.stderr)
    );
    assert_eq!(
        String::from_utf8(decided.stdout).unwrap(),
        format!("{key} run 1: redispatch by viewer-007\n")
    );
    let verdict = registry.latest_run(key).unwrap().unwrap().verdict.unwrap();
    assert_eq!(verdict.verdict, ai6::OutcomeVerdict::Redispatch);
    assert_eq!(verdict.note.as_deref(), Some("no branch on the remote"));
    assert_eq!(verdict.amendment.as_deref(), Some("Push the branch."));

    // A Mission that is not verifying is refused.
    verifying("settled", "done");
    let settled = run(
        vec![
            "verify",
            "done",
            "--reason",
            "x",
            "--operation",
            "station-01",
        ],
        "settled".to_owned(),
    )
    .await;
    assert_eq!(settled.status.code(), Some(1));
    assert!(
        String::from_utf8(settled.stderr).unwrap().contains("409"),
        "refused with the gateway's status"
    );
    let _ = shutdown.send(());
}

#[tokio::test]
async fn a_run_shows_every_start_with_its_handler_history_and_prompt() {
    let (server, shutdown, access_token, registry_dir) = start_gateway().await;
    let registry = FileRegistry::open(registry_dir.path());
    registry
        .check_in(
            "worker-01",
            serde_json::from_value(serde_json::json!({ "operations": ["station-01"] })).unwrap(),
        )
        .unwrap();
    let prompt = "Fix the failing test in the parser.";
    let rollover: ai6::WorkspaceRollover = serde_json::from_value(serde_json::json!({
        "cause": "missing",
        "reason": "No such file or directory",
        "abandoned": "/state/old",
        "changes": 2,
        "kept": false,
        "now": "/state/new",
    }))
    .unwrap();
    let first = ai6::RunStart::new(
        1_800_000_000.0,
        "claude",
        "worker-01",
        ai6::RunHistory::Fresh,
        ai6::PromptRecord::new(prompt, 12),
    )
    .workspace(
        ai6::WorkspaceNotes::new(false)
            .rolled_over(Some(rollover))
            .stale_base(Some(ai6::StaleBase {
                base: "origin/main".to_owned(),
                committed_at: 1_790_000_000,
                reason: "it did not answer".to_owned(),
            })),
    );
    let digest = first.prompt.sha256.clone();
    let opened = registry
        .open_run(
            ai6::NewRun::builder("run-a", "mission-007", "worker-01")
                .operation("station-01")
                .provider_id("provider-id-007")
                .start(first)
                .build(),
            Duration::from_secs(60),
        )
        .unwrap();
    registry
        .update_run(
            &opened.id,
            "worker-01",
            opened.fence,
            ai6::RunUpdate::default().started(
                ai6::RunStart::new(
                    1_800_000_100.0,
                    "claude",
                    "worker-01",
                    ai6::RunHistory::Resumed {
                        provider_id: "provider-id-007".to_owned(),
                    },
                    ai6::PromptRecord::new("carry on", 12),
                )
                .workspace(ai6::WorkspaceNotes::new(true)),
            ),
        )
        .unwrap();

    let shown = ai6ctl(
        server.clone(),
        Some(access_token.clone()),
        &["mission", "mission-007"],
    )
    .await;
    assert!(
        shown.status.success(),
        "{}",
        String::from_utf8_lossy(&shown.stderr)
    );
    let shown = String::from_utf8(shown.stdout).unwrap();
    assert!(
        shown.contains("START\tAT\tHANDLER\tSTATION\tHISTORY\tPROMPT_CHARS\tPROMPT_SHA256\tPROMPT"),
        "{shown}"
    );
    assert!(
        shown.contains(&format!(
            "START\t1800000000\tclaude\tworker-01\tfresh\t{}\t{digest}\tFix the fail",
            prompt.chars().count()
        )),
        "{shown}"
    );
    assert!(
        shown.contains("START\t1800000100\tclaude\tworker-01\tresumed provider-id-007\t8\t"),
        "{shown}"
    );
    assert!(
        shown.contains("WORKSPACE\tdetached\t"),
        "a start in a detached source says so: {shown}"
    );
    assert!(
        shown.contains(
            "WORKSPACE\trolled-over\tmissing\t/state/old\t2 change(s)\tgone\t/state/new\t\
             No such file or directory"
        ),
        "a start in a fresh safe house says why and what it left: {shown}"
    );
    assert!(
        shown.contains("WORKSPACE\told-base\tthe work starts from origin/main")
            && !shown.contains("Unix seconds"),
        "a start on an earlier fetch says so, in local time: {shown}"
    );
    assert_eq!(
        shown.matches("WORKSPACE\t").count(),
        3,
        "only what the starts had: {shown}"
    );

    let run = ai6ctl(server, Some(access_token), &["run", "provider-id-007"]).await;
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let run = String::from_utf8(run.stdout).unwrap();
    assert!(
        run.contains("START	1800000000	claude	worker-01	fresh"),
        "{run}"
    );
    let _ = shutdown.send(());
}

#[tokio::test]
async fn pools_changes_who_holds_a_login_forgets_it_and_shows_what_a_person_must_run() {
    use ai6::directorates::registry::backend::*;

    let (server, shutdown, token, directory) = start_gateway().await;
    let registry = FileRegistry::open(directory.path());
    let pool = ai6::AccountPool::new("free", "acp").account(
        ai6::Account::new("shared", ai6::AccountKind::HarnessLogin).files([".fake/auth.json"]),
    );
    let account = ai6::AccountRef::new("free", "shared");
    registry
        .declare_account(
            &account,
            "station-01",
            &ai6::AccountProfile::of(&pool, "shared", vec!["operation-01".to_owned()]).unwrap(),
        )
        .unwrap();
    let run = |args: Vec<&'static str>| {
        let (server, token) = (server.clone(), token.clone());
        async move { ai6ctl(server, Some(token), &args).await }
    };

    // Declared to keep a login, none added: a person is needed, and the command says what to run.
    let listed = lines(&run(vec!["pools", "--operation", "operation-01"]).await);
    assert!(
        listed
            .iter()
            .any(|line| line.starts_with("free/shared\t-\t")
                && line.contains("no login is kept for this account")
                && line.contains("ai6 pools add-login free shared --handler acp --replace")),
        "{listed:?}"
    );

    // With no login there is nothing to change.
    let refused = run(vec![
        "pools",
        "add-station",
        "free",
        "shared",
        "host-b",
        "--operation",
        "operation-01",
    ])
    .await;
    assert!(!refused.status.success());

    registry
        .change_login(&account, &mut |state| {
            let mut login = ai6::LoginState::default();
            login.stations = vec!["station-01".to_owned()];
            login.revision = 1;
            *state = Some(login);
        })
        .unwrap();
    let added = lines(
        &run(vec![
            "pools",
            "add-station",
            "free",
            "shared",
            "host-b",
            "--operation",
            "operation-01",
        ])
        .await,
    );
    assert_eq!(
        added,
        ["free/shared: asked a Station holding the login to seal it to host-b"]
    );
    let removed = lines(
        &run(vec![
            "pools",
            "remove-station",
            "free",
            "shared",
            "station-01",
            "--operation",
            "operation-01",
        ])
        .await,
    );
    assert_eq!(
        removed,
        ["free/shared: asked a Station holding the login to stop sealing it to station-01"]
    );
    let login = registry
        .accounts()
        .unwrap()
        .into_iter()
        .find(|state| state.account == account)
        .and_then(|state| state.login)
        .unwrap();
    assert_eq!(login.requests.len(), 2);
    let listed = lines(&run(vec!["pools", "--operation", "operation-01"]).await);
    assert!(
        listed
            .iter()
            .any(|line| line.starts_with("free/shared\tstation-01\t") && line.contains("\t2\t-")),
        "two changes wait: {listed:?}"
    );

    let signed_out = lines(
        &run(vec![
            "pools",
            "remove-login",
            "free",
            "shared",
            "--operation",
            "operation-01",
            "--sign-out",
        ])
        .await,
    );
    assert_eq!(
        signed_out,
        [
            "free/shared: asked a Station holding the login to sign it out at its provider and forget it"
        ]
    );
    let forgotten = lines(
        &run(vec![
            "pools",
            "remove-login",
            "free",
            "shared",
            "--operation",
            "operation-01",
        ])
        .await,
    );
    assert_eq!(forgotten, ["free/shared: login forgotten"]);
    assert!(
        registry
            .accounts()
            .unwrap()
            .into_iter()
            .find(|state| state.account == account)
            .and_then(|state| state.login)
            .is_none()
    );
    let audited: Vec<String> = registry
        .audit_records()
        .unwrap()
        .into_iter()
        .map(|record| record.action)
        .filter(|action| action.starts_with("pool.login"))
        .collect();
    assert_eq!(audited.len(), 4, "{audited:?}");
    let _ = shutdown.send(());
}

#[tokio::test]
async fn a_charge_whose_turns_failed_is_acknowledged_from_the_command_line() {
    let (server, shutdown, access_token, registry_dir) = start_gateway().await;
    let registry = FileRegistry::open(registry_dir.path());
    let record = registry
        .claim_charge(
            "operation:station-01",
            "007",
            "station-01",
            Duration::from_secs(60),
        )
        .unwrap();
    registry
        .update_charge(
            "operation:station-01",
            "station-01",
            record.fence,
            None,
            ai6::directorates::registry::charges::ChargeUpdate::default().turn_ended(true),
        )
        .unwrap();
    let acknowledged = ai6ctl(
        server.clone(),
        Some(access_token.clone()),
        &["charge", "acknowledge", "operation:station-01"],
    )
    .await;
    assert!(
        acknowledged.status.success(),
        "{}",
        String::from_utf8_lossy(&acknowledged.stderr)
    );
    assert_eq!(
        String::from_utf8(acknowledged.stdout).unwrap(),
        "CHARGE\tACKNOWLEDGED\noperation:station-01\tyes\n"
    );
    let kept = registry.charge("operation:station-01").unwrap().unwrap();
    assert_eq!(kept.failed_turns, 0);
    assert_eq!(kept.logbook.last().unwrap().kind, "acknowledged");

    let missing = ai6ctl(
        server.clone(),
        Some(access_token.clone()),
        &["charge", "acknowledge", "operation:nowhere"],
    )
    .await;
    assert_eq!(missing.status.code(), Some(1));
    let _ = shutdown.send(());
}

#[tokio::test]
async fn a_charge_is_woken_now_from_the_command_line_and_a_running_turn_is_reported() {
    let (server, shutdown, access_token, registry_dir) = start_gateway().await;
    let registry = FileRegistry::open(registry_dir.path());
    let record = registry
        .claim_charge(
            "operation:station-01",
            "007",
            "station-01",
            Duration::from_secs(60),
        )
        .unwrap();
    macro_rules! wake {
        ($scope:expr) => {
            ai6ctl(
                server.clone(),
                Some(access_token.clone()),
                &["charges", "wake", $scope],
            )
            .await
        };
    }
    let woken = wake!("operation:station-01");
    assert!(
        woken.status.success(),
        "{}",
        String::from_utf8_lossy(&woken.stderr)
    );
    assert_eq!(
        String::from_utf8(woken.stdout).unwrap(),
        "CHARGE\tWAKE\noperation:station-01\trequested\n"
    );
    let waiting = registry.charge("operation:station-01").unwrap().unwrap();
    assert_eq!(waiting.controls.len(), 1);

    // The Station takes it and a turn begins: the next ask says so and adds nothing.
    registry
        .update_charge(
            "operation:station-01",
            "station-01",
            record.fence,
            None,
            ai6::directorates::registry::charges::ChargeUpdate::default()
                .took_controls(vec![waiting.controls[0].id.clone()])
                .running(1.0),
        )
        .unwrap();
    let running = wake!("operation:station-01");
    assert_eq!(
        String::from_utf8(running.stdout).unwrap(),
        "CHARGE\tWAKE\noperation:station-01\trunning\nTURN\trunning\t1\n"
    );
    assert!(
        registry
            .charge("operation:station-01")
            .unwrap()
            .unwrap()
            .controls
            .is_empty()
    );
    assert_eq!(wake!("operation:nowhere").status.code(), Some(1));
    let _ = shutdown.send(());
}

#[tokio::test]
async fn a_gateway_that_does_not_answer_is_reported_as_a_timeout_with_the_setting() {
    // Accepts the connection and never replies.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    let output = tokio::task::spawn_blocking(move || {
        let _held = std::thread::spawn(move || listener.accept().map(|(stream, _)| stream));
        Command::new(env!("CARGO_BIN_EXE_ai6ctl"))
            .args(["--timeout", "0.5", "--server", &server, "health"])
            .env_remove("UNEX_ACCESS_TOKEN")
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    assert!(!output.status.success());
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("did not answer within 0.5 s"), "{said}");
    assert!(said.contains("--timeout 0.5"), "{said}");
}

#[tokio::test]
async fn a_charge_is_restarted_from_the_command_line_once_and_a_second_ask_is_pending() {
    let (server, shutdown, access_token, registry_dir) = start_gateway().await;
    let registry = FileRegistry::open(registry_dir.path());
    registry
        .claim_charge(
            "operation:station-01",
            "007",
            "station-01",
            Duration::from_secs(60),
        )
        .unwrap();
    let restart = || {
        ai6ctl(
            server.clone(),
            Some(access_token.clone()),
            &["charges", "restart", "operation:station-01"],
        )
    };
    let asked = restart().await;
    assert!(
        asked.status.success(),
        "{}",
        String::from_utf8_lossy(&asked.stderr)
    );
    assert_eq!(
        String::from_utf8(asked.stdout).unwrap(),
        "CHARGE\tRESTART\noperation:station-01\trequested\n"
    );
    let waiting = registry.charge("operation:station-01").unwrap().unwrap();
    assert_eq!(waiting.controls.len(), 1);
    assert!(waiting.controls[0].restart);
    let again = restart().await;
    assert_eq!(
        String::from_utf8(again.stdout).unwrap(),
        "CHARGE\tRESTART\noperation:station-01\tpending\n"
    );
    assert_eq!(
        registry
            .charge("operation:station-01")
            .unwrap()
            .unwrap()
            .controls
            .len(),
        1,
        "a restart already waiting adds none"
    );
    let _ = shutdown.send(());
}

#[tokio::test]
async fn quarantine_list_prints_the_reason_and_lift_needs_one() {
    let (server, shutdown, access_token, registry_dir) = start_gateway().await;
    let registry = FileRegistry::open(registry_dir.path());
    registry
        .quarantine_agent(&ai6::Quarantine::new(
            "007",
            None,
            "turned by a hostile page",
            "operator",
            1_000.0,
        ))
        .unwrap();
    let run =
        |args: &'static [&'static str]| ai6ctl(server.clone(), Some(access_token.clone()), args);

    let listed = run(&["quarantine", "list"]).await;
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let text = String::from_utf8(listed.stdout).unwrap();
    assert!(
        text.starts_with("AGENT\tSCOPE\tBY\tAT\tREASON\tMISSIONS\tSTALLS\tBUDGET_STOPS\tBLOWN\n")
            && text.contains("007\t(all)\toperator\t1000\tturned by a hostile page\t"),
        "{text}"
    );

    let unexplained = run(&["quarantine", "lift", "007", "--all"]).await;
    assert!(!unexplained.status.success(), "a lift states why");
    assert!(
        String::from_utf8_lossy(&unexplained.stderr).contains("--reason"),
        "{}",
        String::from_utf8_lossy(&unexplained.stderr)
    );
    let unnamed = run(&["quarantine", "lift", "007", "--reason", "checked"]).await;
    assert!(!unnamed.status.success(), "a lift names its scope");
    assert!(registry.is_quarantined("007", Some("G")).unwrap());

    let lifted = run(&["quarantine", "lift", "007", "--all", "--reason", "checked"]).await;
    assert!(
        lifted.status.success(),
        "{}",
        String::from_utf8_lossy(&lifted.stderr)
    );
    assert_eq!(
        String::from_utf8(lifted.stdout).unwrap(),
        "AGENT\tLIFTED\tMISSIONS\tSTALLS\tBUDGET_STOPS\tBLOWN\tCOUNT\n007\tyes\t0\t0\t0\t0\tdefault\n"
    );
    assert!(!registry.is_quarantined("007", Some("G")).unwrap());
    let _ = shutdown.send(());
}

#[tokio::test]
async fn green_ink_list_names_the_records_the_gateway_could_not_read() {
    let (server, shutdown, token, directory) = start_gateway().await;
    let registry = FileRegistry::open(directory.path());
    let good = asked(&registry, "origin:refs/heads/main", "push-main");
    let bad = asked(&registry, "origin:refs/tags/v1.0.0", "push-tag");
    // A stored request nothing can decode, with a value no listing may repeat.
    let path = directory
        .path()
        .join("approvals")
        .join("pending")
        .join("operation-01")
        .join(format!("{}.json", bad.id));
    std::fs::write(&path, r#"{"secret":"hunter2"}"#).unwrap();

    let listed = ai6ctl(
        server,
        Some(token),
        &["green-ink", "list", "--operation", "operation-01"],
    )
    .await;
    assert_eq!(listed.status.code(), Some(0));
    let text = String::from_utf8_lossy(&listed.stdout);
    assert!(text.contains(good.id.as_str()), "{text}");
    assert!(
        text.contains(&format!("1 record unreadable: {}", bad.id)),
        "{text}"
    );
    assert!(!text.contains("hunter2"), "{text}");
    let _ = shutdown.send(());
}

#[tokio::test]
async fn missions_verdict_passes_the_run() {
    let (server, shutdown, access_token, registry_dir) = start_gateway().await;
    let registry = FileRegistry::open(registry_dir.path());
    registry
        .check_in(
            "worker-01",
            serde_json::from_value(serde_json::json!({ "operations": ["station-01"] })).unwrap(),
        )
        .unwrap();
    // Run 1 waits for verification; a newer attempt at the same Mission was lost.
    let first = registry
        .open_run(
            ai6::NewRun::builder("behind-1", "behind", "worker-01")
                .operation("station-01")
                .build(),
            Duration::from_secs(60),
        )
        .unwrap();
    registry
        .update_run(
            &first.id,
            "worker-01",
            first.fence,
            ai6::RunUpdate::default().result(ai6::RunResult::new(MissionState::Verifying)),
        )
        .unwrap();
    registry
        .open_run(
            ai6::NewRun::builder("behind-2", "behind", "worker-01")
                .operation("station-01")
                .number(2, Some("behind-1".to_owned()))
                .build(),
            Duration::from_millis(1),
        )
        .unwrap();
    std::thread::sleep(Duration::from_millis(50));
    registry
        .lose_run("behind-2", "its Station went dark")
        .unwrap();
    let verdict = |run: &'static str| {
        let (server, token) = (server.clone(), access_token.clone());
        async move {
            let args = [
                "missions",
                "verdict",
                "behind",
                "disputed",
                "--run",
                run,
                "--operation",
                "station-01",
            ];
            ai6ctl(server, Some(token), &args).await
        }
    };

    // The lost newer attempt is refused, and the refusal names the Run that holds verification.
    let masked = verdict("behind-2").await;
    assert_eq!(masked.status.code(), Some(1));
    let said = String::from_utf8(masked.stderr).unwrap();
    assert!(said.contains("409") && said.contains("behind-1"), "{said}");
    for id in ["behind-1", "behind-2"] {
        assert_eq!(registry.run(id).unwrap().unwrap().verdict, None, "{id}");
    }

    let judged = verdict("behind-1").await;
    assert!(
        judged.status.success(),
        "{}",
        String::from_utf8_lossy(&judged.stderr)
    );
    assert_eq!(
        String::from_utf8(judged.stdout).unwrap(),
        "behind run 1: disputed by viewer-007\n"
    );
    let kept = registry.run("behind-1").unwrap().unwrap().verdict.unwrap();
    assert_eq!(kept.verdict, ai6::OutcomeVerdict::Disputed);
    assert_eq!(registry.run("behind-2").unwrap().unwrap().verdict, None);
    let _ = shutdown.send(());
}

/// A client with no failover relay, so a test needs no process-wide crypto provider.
fn test_client() -> reqwest::Client {
    coqui_syshttp::reqwest::builder()
        .failover(false)
        .build()
        .unwrap()
}
