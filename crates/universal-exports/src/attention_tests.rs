//! The attention summary through the gateway: what is current, what is past, and what could
//! not be checked.

use std::sync::Arc;
use std::time::Duration;

use ai6::directorates::registry::backend::*;
use ai6::directorates::registry::charges::{ChargeLogEntry, ChargeUpdate};
use ai6::directorates::registry::reports::{Report, ReportFiler, ReportScope};
use ai6::{
    ActionScope, ApprovalLimits, ApprovalRequest, ConfigProvider, ConfigRecord, ConfigScope,
};
use ai6::{AuditRecord, SqlProvider};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::controls::tests::{STATION_TOKEN, Served, served_configured};

/// `watcher-007` reads and decides in G, reads the audit of G and of Station `worker`;
/// `viewer-007` only reads G.
const ROLES: &str = r#"
    [role.watcher]
    actions = ["mission.read", "mission.create", "mission.control", "approval.decide", "audit.read", "station.read", "station.configure", "pool.read"]

    [role.viewer]
    actions = ["mission.read"]

    [[rule]]
    subject = "person:operator-007"
    scope = "operation:G"
    role = "watcher"

    [[rule]]
    subject = "person:operator-007"
    scope = "station:worker"
    role = "watcher"

    [[rule]]
    subject = "person:operator-007"
    scope = "config:reports"
    role = "watcher"

    [[rule]]
    subject = "person:operator-007"
    scope = "operation:gone"
    role = "watcher"

    [[rule]]
    subject = "person:viewer-007"
    scope = "operation:G"
    role = "viewer"
"#;

struct Fixture {
    served: Served,
    source: Arc<SqlProvider>,
    _config: crate::controls::tests::CaseDir,
}

/// A gateway whose roster keeps M and every Station with a charge, so no gap is an item.
async fn fixture() -> Fixture {
    fixture_with(true).await
}

/// As [`fixture`], with the charges M and every Station must have only when `covered`.
async fn fixture_with(covered: bool) -> Fixture {
    fixture_configured(covered, |gateway| gateway).await
}

/// As [`fixture_with`], with `configure` applied to the gateway before it serves.
async fn fixture_configured(
    covered: bool,
    configure: impl FnOnce(crate::Gateway) -> crate::Gateway,
) -> Fixture {
    let config = crate::controls::tests::CaseDir::new();
    let location = format!("sqlite:{}", config.path().join("config.db").display());
    let source = Arc::new(SqlProvider::open(&location).unwrap());
    if covered {
        source
            .put(
                ConfigRecord::Agent,
                &ConfigScope::Global,
                "007",
                &crate::rec(json!({"handler": "mock-agent", "clearance": "00"})),
            )
            .unwrap();
        for scope in ["m", "station:*"] {
            source
                .put(
                    ConfigRecord::Charge,
                    &ConfigScope::Global,
                    scope,
                    &crate::rec(json!({"agent": "007"})),
                )
                .unwrap();
        }
    }
    for operation in ["G", "L"] {
        source
            .put(
                ConfigRecord::Operation,
                &ConfigScope::Global,
                operation,
                &crate::rec(json!({})),
            )
            .unwrap();
    }
    let served = served_configured(ROLES, Some(source.clone()), None, configure).await;
    Fixture {
        served,
        source,
        _config: config,
    }
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

impl Fixture {
    /// Station `worker`'s check-in as it reports `config`.
    fn report(&self, config: Value) {
        self.served
            .registry
            .check_in(
                "worker",
                serde_json::from_value(serde_json::json!({
                    "operations": ["G", "L"],
                    "config": config
                }))
                .unwrap(),
            )
            .unwrap();
    }

    /// The audit record a Station writes when it refuses a configuration.
    fn refusal(&self, station: &str, revision: u64, ago: f64) {
        self.served
            .registry
            .record_audit(&AuditRecord {
                id: format!("config-refused-{revision}-{station}"),
                actor: format!("station:{station}"),
                action: "config.refused".to_owned(),
                operation: String::new(),
                resource: Some(format!("station:{station}")),
                target: format!("configuration revision {revision}: the roster does not parse"),
                at: now() - ago,
            })
            .unwrap();
    }

    /// An open Report of `scope`, filed by a person.
    fn open_report(&self, id: &str, scope: ReportScope, title: &str) {
        self.served
            .registry
            .file_report(&Report::new(
                id,
                scope,
                "finding",
                ai6::directorates::registry::logbook::Severity::Info,
                title,
                "What was seen.",
                ReportFiler::Person {
                    person: "operator-007".to_owned(),
                },
                now() - 60.0,
            ))
            .unwrap();
    }

    /// `scope`'s charge, held by `worker` for `lease`, whose last turn recorded `turn`.
    fn charge(&self, scope: &str, lease: Duration, turn: &str) {
        let record = self
            .served
            .registry
            .claim_charge(scope, "kg", "worker", lease)
            .unwrap();
        let mut update = ChargeUpdate::default();
        update.last_wake = Some(1_000.0);
        update.turn_at = Some(1_000.0);
        update.log = vec![ChargeLogEntry::new("turn", turn, 1_000.0)];
        self.served
            .registry
            .update_charge(scope, "worker", record.fence, None, update)
            .unwrap();
    }

    async fn get(&self, token: &str, path: &str) -> (StatusCode, Value) {
        let response = reqwest::Client::new()
            .request(Method::GET, format!("{}{path}", self.served.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn summary(&self, token: &str) -> Value {
        let (status, body) = self.get(token, "/v1/user/attention").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn lifecycle(&self, operation: &str, mission: &str, run: &str, reason: &str) {
        let response = reqwest::Client::new()
            .post(format!(
                "{}/v1/station/runs/{run}/lifecycle/1",
                self.served.base
            ))
            .bearer_auth(STATION_TOKEN)
            .json(&json!({"operation_id": operation, "mission_id": mission,
                          "state": "blocked", "reason": reason}))
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success(), "{}", response.status());
    }

    /// Rewrites Station `worker`'s last check-in to `seconds` ago.
    fn go_dark(&self, seconds: f64) {
        let path = self
            .served
            .directory
            .path()
            .join("stations")
            .join("worker.json");
        let mut record: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        record["seen"] = json!(now() - seconds);
        std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
    }
}

fn items<'a>(summary: &'a Value, kind: &str) -> Vec<&'a Value> {
    summary["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["kind"] == kind)
        .collect()
}

fn coverage<'a>(summary: &'a Value, source: &str) -> &'a Value {
    summary["coverage"]
        .as_array()
        .unwrap()
        .iter()
        .find(|read| read["source"] == source)
        .unwrap_or_else(|| panic!("no coverage for {source}: {summary}"))
}

/// A held brief a person who only reads the Operation still sees counted, by its title and
/// age, and never by its text.
#[tokio::test]
async fn a_person_who_only_reads_an_operation_is_told_of_its_held_briefs() {
    let fixture = fixture().await;
    let brief: ai6::Brief = serde_json::from_value(json!({
        "title": "Crash on save",
        "body": "the secret body words",
        "id": "org/repo#1",
        "source": "source:github",
        "operation": "G",
    }))
    .unwrap();
    fixture.served.registry.submit_brief(&brief).unwrap();
    let vetting = ai6::Vetting::from_findings(vec![ai6::Finding::new(
        ai6::FindingKind::Duplicate,
        "quotes the secret body words",
    )]);
    fixture
        .served
        .registry
        .hold_brief("G", &brief.key(), &vetting, 1.0)
        .unwrap()
        .unwrap();

    let summary = fixture.summary(&fixture.served.viewer).await;
    let read = coverage(&summary, "held_briefs");
    assert_eq!(read["status"], "checked", "{summary}");
    let held = items(&summary, "held_brief");
    assert_eq!(held.len(), 1, "{summary}");
    assert_eq!(held[0]["entity"]["id"], brief.key().as_str());
    assert!(held[0]["title"].as_str().unwrap().contains("Crash on save"));
    assert!(
        !summary.to_string().contains("secret body words"),
        "{summary}"
    );
    // The Operation the person cannot read is still not checked for them.
    assert!(
        !read["checked"]
            .as_array()
            .unwrap()
            .iter()
            .any(|scope| scope == "operation:L"),
        "{summary}"
    );
}

#[tokio::test]
async fn an_online_station_refusing_a_configuration_now_is_a_current_item() {
    let fixture = fixture().await;
    fixture.report(json!({
        "revision": "77",
        "refused": ["configuration revision 78: the roster does not parse"],
    }));
    // The refusal is also in the audit log; it is one item, not two.
    fixture.refusal("worker", 78, 30.0);
    let summary = fixture.summary(&fixture.served.operator).await;

    let refused = items(&summary, "config_refused");
    assert_eq!(refused.len(), 1, "{summary}");
    let item = refused[0];
    assert_eq!(item["condition"], "current");
    assert_eq!(item["scope"], "station:worker");
    assert_eq!(item["entity"]["kind"], "station");
    assert_eq!(item["entity"]["id"], "worker");
    assert_eq!(item["link"], "app:/stations?station_id=worker&tab=settings");
    assert_eq!(
        item["route"].to_string(),
        r#"{"page":"stations","station_id":"worker","tab":"settings"}"#
    );
    assert!(item["title"].as_str().unwrap().contains("revision 78"));
    assert!(
        item["title"]
            .as_str()
            .unwrap()
            .contains("keeps running revision 77")
    );
    assert!(item["checked_at"].as_f64().unwrap() > 0.0);
    assert!(item["observed_at"].as_f64().unwrap() > 0.0);
    // Where a change is reviewed: the record editor on this Station's records.
    assert_eq!(item["revision"], "78");
    // A refusal is a fault to look at: nothing waits for a person.
    assert_eq!(item["attention"], "worth_a_look");
    assert_eq!(
        item["editor_link"],
        "app:/stations?station_id=worker&section=configuration"
    );

    assert_eq!(summary["clear"], false);
    assert_eq!(summary["current"], 1);
    assert_eq!(summary["scope"]["label"], "All accessible Operations");
    assert!(
        summary["headline"]
            .as_str()
            .unwrap()
            .contains("1 worth a look")
    );
}

#[tokio::test]
async fn an_older_refusal_followed_by_an_accepted_revision_is_historical_and_not_current() {
    let fixture = fixture().await;
    // The Station refused revision 78, then accepted 79 and reports no refusal.
    fixture.report(json!({"revision": "79"}));
    fixture.refusal("worker", 78, 3600.0);
    let summary = fixture.summary(&fixture.served.operator).await;

    let refused = items(&summary, "config_refused");
    assert_eq!(refused.len(), 1, "{summary}");
    assert_eq!(refused[0]["condition"], "historical");
    let detail = refused[0]["detail"].as_str().unwrap();
    assert!(detail.contains("now runs revision 79"), "{detail}");
    assert!(refused[0]["since"].as_f64().unwrap() < now() - 3000.0);

    assert_eq!(summary["current"], 0);
    assert_eq!(summary["historical"], 1);
    assert_eq!(summary["clear"], true, "{summary}");
    let headline = summary["headline"].as_str().unwrap();
    assert!(
        headline.starts_with("Nothing needs a person or a look now"),
        "{headline}"
    );
    assert!(headline.contains("historical"), "{headline}");
}

#[tokio::test]
async fn a_refusal_older_than_the_window_is_left_out() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    fixture.refusal("worker", 78, 30.0 * 86_400.0);
    let summary = fixture.summary(&fixture.served.operator).await;
    assert!(items(&summary, "config_refused").is_empty(), "{summary}");
    assert_eq!(summary["clear"], true);
}

#[tokio::test]
async fn a_dark_station_leaves_its_old_refusal_unverified() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    fixture.refusal("worker", 78, 600.0);
    fixture.go_dark(3600.0);
    let summary = fixture.summary(&fixture.served.operator).await;

    let dark = items(&summary, "station_dark");
    assert_eq!(dark.len(), 1, "{summary}");
    assert_eq!(dark[0]["condition"], "current");
    let refused = items(&summary, "config_refused");
    assert_eq!(refused[0]["condition"], "unverified", "{summary}");
    assert!(
        refused[0]["detail"]
            .as_str()
            .unwrap()
            .contains("could not be checked")
    );
    assert_eq!(summary["clear"], false);
    assert!(
        summary["headline"]
            .as_str()
            .unwrap()
            .contains("could not be confirmed")
    );
}

#[tokio::test]
async fn what_the_person_may_not_read_is_named_and_the_rest_is_still_answered() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    fixture.refusal("worker", 78, 3600.0);
    // The viewer reads G but neither decides nor audits.
    let summary = fixture.summary(&fixture.served.viewer).await;

    for source in ["green_ink", "mission_proposals", "audit"] {
        let read = coverage(&summary, source);
        assert_eq!(read["status"], "not_permitted", "{source}: {summary}");
        assert!(read["checked"].as_array().unwrap().is_empty());
    }
    assert_eq!(coverage(&summary, "stations")["status"], "checked");
    assert_eq!(coverage(&summary, "runs")["status"], "checked");
    // The refusal history is not theirs to see, so it is not listed.
    assert!(items(&summary, "config_refused").is_empty());
    let headline = summary["headline"].as_str().unwrap();
    assert!(headline.contains("Not visible to you"), "{headline}");
    assert!(headline.contains("Green ink requests"), "{headline}");
}

/// A Mission that ended is put before a person when no charge can check it, and not while one can.
#[tokio::test]
async fn a_mission_no_charge_can_check_waits_for_a_person() {
    use ai6::directorates::m::mission::MissionState;

    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    fixture.lifecycle("G", "mission-g", "run-g", "budget").await;
    let registry = &fixture.served.registry;
    let run = registry
        .open_run(
            ai6::NewRun::builder("run-g", "mission-g", "worker")
                .operation("G")
                .build(),
            Duration::from_secs(600),
        )
        .unwrap();
    registry
        .update_run(
            "run-g",
            "worker",
            run.fence,
            ai6::RunUpdate::default().result(ai6::RunResult::new(MissionState::Verifying)),
        )
        .unwrap();

    let summary = fixture.summary(&fixture.served.viewer).await;
    let waits = items(&summary, "check_waits");
    assert_eq!(waits.len(), 1, "{summary}");
    assert_eq!(waits[0]["attention"], "needs_person");
    assert_eq!(waits[0]["entity"]["id"], "mission-g");
    assert!(
        waits[0]["detail"]
            .as_str()
            .unwrap()
            .contains("no Station runs the charge `operation:G`"),
        "{summary}"
    );
    let (_, detail) = fixture
        .get(
            &fixture.served.viewer,
            "/v1/operations/G/missions/mission-g",
        )
        .await;
    assert_eq!(detail["wait"]["words"], waits[0]["detail"], "{detail}");

    fixture.charge("operation:G", Duration::from_secs(600), "kept");
    let kept = fixture.summary(&fixture.served.viewer).await;
    assert!(items(&kept, "check_waits").is_empty(), "{kept}");
}

#[tokio::test]
async fn a_request_for_green_ink_is_one_item_with_its_blocked_run() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    fixture
        .lifecycle("G", "mission-g", "run-g", "green-ink")
        .await;

    // Blocked for green ink with no request visible: the Run is the item.
    let summary = fixture.summary(&fixture.served.viewer).await;
    let blocked = items(&summary, "blocked_run");
    assert_eq!(blocked.len(), 1, "{summary}");
    assert_eq!(blocked[0]["entity"]["id"], "run-g");
    assert!(
        blocked[0]["title"]
            .as_str()
            .unwrap()
            .contains("waits for green ink")
    );
    assert_eq!(blocked[0]["link"], "app:/green_ink?operation_id=G");
    // It waits on a person alone.
    assert_eq!(blocked[0]["attention"], "needs_person");
    assert_eq!(
        blocked[0]["route"].to_string(),
        r#"{"page":"green_ink","operation_id":"G"}"#
    );

    // Where the person may decide, the request is the item and the Run is not a second.
    let request = ApprovalRequest::try_new(
        "G",
        ai6::MissionId::try_new("mission-g").unwrap(),
        ai6::RunId::try_new("run-g").unwrap(),
        "007",
        ActionScope::try_new("push", "origin main").unwrap(),
        "release",
        "push-1",
        &ApprovalLimits::default(),
    )
    .unwrap()
    .expiring(now(), std::time::Duration::from_secs(3600));
    fixture.served.registry.request_approval(&request).unwrap();
    let summary = fixture.summary(&fixture.served.operator).await;
    assert!(items(&summary, "blocked_run").is_empty(), "{summary}");
    let asked = items(&summary, "green_ink");
    assert_eq!(asked.len(), 1, "{summary}");
    assert_eq!(asked[0]["entity"]["kind"], "approval");
    assert_eq!(asked[0]["scope"], "operation:G");
    assert_eq!(asked[0]["attention"], "needs_person");
    assert!(
        asked[0]["link"]
            .as_str()
            .unwrap()
            .starts_with("app:/green_ink?operation_id=G&request_id=green-ink-")
    );
}

#[tokio::test]
async fn an_operation_filter_narrows_the_scope_and_says_so() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    fixture.lifecycle("G", "mission-g", "run-g", "budget").await;
    let (status, summary) = fixture
        .get(
            &fixture.served.operator,
            "/v1/user/attention?operation_id=L",
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert_eq!(summary["scope"]["kind"], "operation");
    assert_eq!(summary["scope"]["label"], "Operation L");
    assert!(
        items(&summary, "blocked_run").is_empty(),
        "G is not in the scope"
    );

    let (_, all) = fixture
        .get(
            &fixture.served.operator,
            "/v1/user/attention?operation_id=G",
        )
        .await;
    assert_eq!(items(&all, "blocked_run").len(), 1, "{all}");

    let (status, _) = fixture
        .get(&fixture.served.operator, "/v1/user/attention?operation_id=")
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = fixture.get("not-a-token", "/v1/user/attention").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_blocked_run_read_through_a_compartment_is_listed_and_the_crossing_is_audited() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    fixture.lifecycle("L", "mission-l", "run-l", "budget").await;
    // The viewer holds no rule on L.
    let before = fixture.summary(&fixture.served.viewer).await;
    assert!(items(&before, "blocked_run").is_empty(), "{before}");
    let audits = |fixture: &Fixture| {
        fixture
            .served
            .registry
            .list_audit(100)
            .unwrap()
            .into_iter()
            .filter(|record| record.action == "compartment.read")
            .count()
    };
    assert_eq!(audits(&fixture), 0);

    fixture
        .source
        .put(
            ConfigRecord::Compartment,
            &ConfigScope::Global,
            "LAPWING",
            &crate::rec(json!({
                "actions": ["mission.read"],
                "covers": [{"operation": "L"}],
                "read_in": [{"subject": "person:viewer-007"}],
            })),
        )
        .unwrap();
    let after = fixture.summary(&fixture.served.viewer).await;
    let blocked = items(&after, "blocked_run");
    assert_eq!(blocked.len(), 1, "{after}");
    assert_eq!(blocked[0]["entity"]["operation_id"], "L");
    assert!(
        audits(&fixture) > 0,
        "the crossing is written to the audit log"
    );
}

#[tokio::test]
async fn an_unassessed_report_is_an_item_that_opens_it_and_coverage_says_what_was_read() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    fixture.open_report(
        "report-g",
        ReportScope::Operation("G".to_owned()),
        "Key in log",
    );
    fixture.open_report("report-m", ReportScope::M, "Upstream advisory");
    let summary = fixture.summary(&fixture.served.operator).await;

    let reports = items(&summary, "report");
    assert_eq!(reports.len(), 2, "{summary}");
    let in_g = reports
        .iter()
        .find(|r| r["id"] == "report:report-g")
        .unwrap();
    assert_eq!(in_g["condition"], "current");
    assert_eq!(in_g["scope"], "operation:G");
    assert_eq!(in_g["entity"]["kind"], "report");
    assert_eq!(in_g["entity"]["operation_id"], "G");
    assert_eq!(in_g["link"], "app:/reports?report_id=report-g");
    assert_eq!(
        in_g["route"].to_string(),
        r#"{"page":"reports","report_id":"report-g"}"#
    );
    assert!(in_g["title"].as_str().unwrap().contains("Key in log"));
    let in_m = reports
        .iter()
        .find(|r| r["id"] == "report:report-m")
        .unwrap();
    assert_eq!(in_m["scope"], "m");
    assert_eq!(in_m["link"], "app:/reports?report_id=report-m");

    let read = coverage(&summary, "reports");
    assert_eq!(read["status"], "checked");
    let checked: Vec<&str> = read["checked"]
        .as_array()
        .unwrap()
        .iter()
        .map(|scope| scope.as_str().unwrap())
        .collect();
    assert!(checked.contains(&"operation:G"), "{read}");
    assert!(checked.contains(&"station:worker"), "{read}");
    assert!(checked.contains(&"m"), "{read}");
    assert_eq!(summary["clear"], false);
}

/// The summary lists at most `[timeline] attention_items`, and its totals count everything open:
/// the bell shows 105 when 100 are listed and 5 are left out.
#[tokio::test]
async fn the_totals_count_every_open_report_when_the_list_is_cut() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    for index in 0..105 {
        fixture.open_report(
            &format!("report-{index:03}"),
            ReportScope::Operation("G".to_owned()),
            &format!("Notice {index}"),
        );
    }
    let summary = fixture.summary(&fixture.served.operator).await;
    assert_eq!(summary["items"].as_array().unwrap().len(), 100, "{summary}");
    let total: u64 = ["current", "unverified", "historical"]
        .iter()
        .map(|count| summary[*count].as_u64().unwrap())
        .sum();
    assert!(summary["current"].as_u64().unwrap() >= 105, "{summary}");
    assert_eq!(
        summary["omitted"].as_u64().unwrap(),
        total - 100,
        "{summary}"
    );
}

#[tokio::test]
async fn reports_a_person_may_not_read_are_named_not_listed_and_m_is_not_mentioned() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    fixture.open_report(
        "report-g",
        ReportScope::Operation("G".to_owned()),
        "Visible",
    );
    fixture.open_report(
        "report-w",
        ReportScope::Station("worker".to_owned()),
        "Not for the viewer",
    );
    fixture.open_report("report-m", ReportScope::M, "Not for the viewer either");
    let summary = fixture.summary(&fixture.served.viewer).await;

    // The viewer reads G's Reports but may not assess them, so none is theirs to act on.
    assert!(items(&summary, "report").is_empty(), "{summary}");
    let read = coverage(&summary, "reports");
    assert!(
        read["checked"].to_string().contains("operation:G"),
        "the scope was read: {read}"
    );
    assert_eq!(read["status"], "partial");
    assert_eq!(read["not_permitted"], json!(["station:worker"]));
    assert!(!summary.to_string().contains("Not for the viewer"));
    assert!(
        summary["headline"]
            .as_str()
            .unwrap()
            .contains("Not visible to you"),
        "{summary}"
    );
}

#[tokio::test]
async fn user_audit_filters_by_action_prefix() {
    let fixture = fixture().await;
    for (index, action) in [
        "internal.read",
        "run.context.read",
        "internal.read",
        "config.refused",
    ]
    .into_iter()
    .enumerate()
    {
        fixture
            .served
            .registry
            .record_audit(&AuditRecord {
                id: format!("audit-{index}"),
                actor: "station-api".to_owned(),
                action: action.to_owned(),
                operation: "G".to_owned(),
                resource: Some("operation:G".to_owned()),
                target: format!("GET /internal/missions/{{mission_id}} {index}"),
                at: now() - 10.0 + index as f64,
            })
            .unwrap();
    }
    let operator = fixture.served.operator.clone();
    let (status, all) = fixture
        .get(&operator, "/v1/user/audit?operation_id=G")
        .await;
    assert_eq!(status, StatusCode::OK, "{all}");
    assert_eq!(all.as_array().unwrap().len(), 4, "{all}");

    let (status, reads) = fixture
        .get(&operator, "/v1/user/audit?operation_id=G&action=internal.")
        .await;
    assert_eq!(status, StatusCode::OK, "{reads}");
    let actions: Vec<&str> = reads
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["action"].as_str().unwrap())
        .collect();
    assert_eq!(actions, ["internal.read", "internal.read"], "{reads}");

    // The prefix is applied before the page is cut: one record of what was asked for, though
    // newer records of other actions exist.
    let (_, one) = fixture
        .get(
            &operator,
            "/v1/user/audit?operation_id=G&action=internal.&limit=1",
        )
        .await;
    assert_eq!(one.as_array().unwrap().len(), 1, "{one}");
    assert_eq!(one[0]["action"], "internal.read");

    let (none, empty) = fixture
        .get(
            &operator,
            "/v1/user/audit?operation_id=G&action=nothing.like.it",
        )
        .await;
    assert_eq!(none, StatusCode::OK);
    assert!(empty.as_array().unwrap().is_empty(), "{empty}");
    let (bad, _) = fixture
        .get(&operator, "/v1/user/audit?operation_id=G&action=")
        .await;
    assert_eq!(bad, StatusCode::BAD_REQUEST, "an empty prefix is no prefix");

    // The viewer holds no audit.read: the filter shows nothing it would not, and it is refused.
    let (refused, _) = fixture
        .get(
            &fixture.served.viewer,
            "/v1/user/audit?operation_id=G&action=internal.",
        )
        .await;
    assert_eq!(refused, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn audit_action_window_survives_newer_assistant_calls() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "80"}));
    fixture.refusal("worker", 79, 60.0);
    let now = now();
    for index in 0..500 {
        fixture
            .served
            .registry
            .record_audit(&AuditRecord {
                id: format!("mcp-call-{index}"),
                actor: "operator-007".to_owned(),
                action: "assistant.external.mcp".to_owned(),
                operation: String::new(),
                resource: Some("config:assistant".to_owned()),
                target: "session=fixture board".to_owned(),
                at: now,
            })
            .unwrap();
    }
    let (status, history) = fixture
        .get(
            &fixture.served.operator,
            "/v1/user/audit?station_id=worker&action=config.refused&limit=1",
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{history}");
    assert_eq!(history[0]["id"], "config-refused-79-worker", "{history}");
    let summary = fixture.summary(&fixture.served.operator).await;
    let refusals = items(&summary, "config_refused");
    assert_eq!(refusals.len(), 1, "{summary}");
    assert_eq!(refusals[0]["condition"], "historical");
}

#[tokio::test]
async fn audit_operation_and_station_filters_survive_newer_assistant_calls() {
    let fixture = fixture().await;
    let now = now();
    // An Operation's record and a Station's, each older than everything below.
    for (id, operation, resource) in [
        ("old-in-g", "G", "operation:G"),
        ("old-at-worker", "", "station:worker"),
    ] {
        fixture
            .served
            .registry
            .record_audit(&AuditRecord {
                id: id.to_owned(),
                actor: "operator-007".to_owned(),
                action: "mission.create".to_owned(),
                operation: operation.to_owned(),
                resource: Some(resource.to_owned()),
                target: "mission-1".to_owned(),
                at: now - 1_000.0,
            })
            .unwrap();
    }
    for index in 0..500 {
        fixture
            .served
            .registry
            .record_audit(&AuditRecord {
                id: format!("mcp-call-{index}"),
                actor: "operator-007".to_owned(),
                action: "assistant.external.mcp".to_owned(),
                operation: String::new(),
                resource: Some("config:assistant".to_owned()),
                target: "session=fixture board".to_owned(),
                at: now - f64::from(index) / 1_000.0,
            })
            .unwrap();
    }
    let operator = fixture.served.operator.clone();
    let (status, found) = fixture
        .get(&operator, "/v1/user/audit?operation_id=G")
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found[0]["id"], "old-in-g", "{found}");
    let (status, found) = fixture
        .get(&operator, "/v1/user/audit?station_id=worker")
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found[0]["id"], "old-at-worker", "{found}");
}

#[tokio::test]
async fn a_lapsed_unspent_approval_report_is_an_attention_item_for_one_who_may_assess_it() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    // What the Station files when an approval lapses with no step taken under it.
    fixture
        .served
        .registry
        .file_report(&Report::new(
            "report-lapsed",
            ReportScope::Operation("G".to_owned()),
            "green_ink",
            ai6::directorates::registry::logbook::Severity::Warning,
            "Approved push origin:refs/heads/main lapsed unspent",
            "operator approved request r1 at 2026-11-27T10:00:00Z, valid until 2026-11-27T11:00:00Z.",
            ReportFiler::Probe {
                probe: "green-ink".to_owned(),
            },
            now() - 60.0,
        ))
        .unwrap();
    let summary = fixture.summary(&fixture.served.operator).await;
    let reports = items(&summary, "report");
    assert_eq!(reports.len(), 1, "{summary}");
    assert_eq!(reports[0]["id"], "report:report-lapsed");
    assert!(
        reports[0]["title"]
            .as_str()
            .unwrap()
            .contains("lapsed unspent"),
        "{summary}"
    );
    // Someone who reads G but may not assess is not told.
    let viewer = fixture.summary(&fixture.served.viewer).await;
    assert!(items(&viewer, "report").is_empty(), "{viewer}");
}

#[tokio::test]
async fn a_report_the_person_cannot_read_or_assess_is_not_an_attention_item() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    fixture.open_report(
        "report-g",
        ReportScope::Operation("G".to_owned()),
        "Assessable by the operator",
    );
    // Held back by a compartment the operator is not read in to.
    let mut hidden = Report::new(
        "report-hidden",
        ReportScope::Operation("G".to_owned()),
        "finding",
        ai6::directorates::registry::logbook::Severity::Info,
        "Held back title",
        "What was seen.",
        ReportFiler::Person {
            person: "someone".to_owned(),
        },
        now() - 60.0,
    );
    hidden.compartments = vec!["KESTREL".to_owned()];
    fixture.served.registry.file_report(&hidden).unwrap();
    fixture
        .source
        .put(
            ConfigRecord::Compartment,
            &ConfigScope::Global,
            "KESTREL",
            &crate::rec(json!({
                "actions": ["mission.status"],
                "covers": [],
                "read_in": [{"subject": "person:someone"}],
            })),
        )
        .unwrap();
    let summary = fixture.summary(&fixture.served.operator).await;
    let reports = items(&summary, "report");
    assert_eq!(reports.len(), 1, "{summary}");
    assert_eq!(reports[0]["id"], "report:report-g");
    assert!(
        !summary.to_string().contains("not read in to its content")
            && !summary.to_string().contains("report-hidden"),
        "the held-back report is neither named nor counted: {summary}"
    );
    assert!(
        coverage(&summary, "reports")["checked"]
            .to_string()
            .contains("operation:G"),
        "the scope still counts as read"
    );
}

#[tokio::test]
async fn a_report_read_through_a_compartment_is_not_assessable_and_the_crossing_is_audited() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    fixture.lifecycle("L", "mission-l", "run-l", "budget").await;
    fixture.open_report("report-l", ReportScope::Operation("L".to_owned()), "In L");
    let before = fixture.summary(&fixture.served.viewer).await;
    assert!(items(&before, "report").is_empty(), "{before}");
    let crossings = |fixture: &Fixture| {
        fixture
            .served
            .registry
            .list_audit(100)
            .unwrap()
            .into_iter()
            .filter(|record| record.action == "compartment.read")
            .count()
    };
    assert_eq!(crossings(&fixture), 0);

    fixture
        .source
        .put(
            ConfigRecord::Compartment,
            &ConfigScope::Global,
            "LAPWING",
            &crate::rec(json!({
                "actions": ["mission.read"],
                "covers": [{"operation": "L"}],
                "read_in": [{"subject": "person:viewer-007"}],
            })),
        )
        .unwrap();
    let after = fixture.summary(&fixture.served.viewer).await;
    // A compartment gives the read, not `mission.control`: the crossing is audited and the
    // Report, which the viewer may not assess, is not listed.
    assert!(items(&after, "report").is_empty(), "{after}");
    assert!(crossings(&fixture) > 0, "the crossing is audited");
}

#[tokio::test]
async fn a_charge_whose_last_turn_failed_or_whose_lease_lapsed_is_an_item() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    fixture.charge(
        "operation:G",
        Duration::from_secs(600),
        "woke for a timer; the turn ended failed: the model refused. It said: nothing",
    );
    fixture.charge(
        "station:worker",
        Duration::ZERO,
        "woke for a timer; the turn ended completed. It said: all well",
    );
    tokio::time::sleep(Duration::from_millis(20)).await;
    let summary = fixture.summary(&fixture.served.operator).await;

    let failed = items(&summary, "charge_failed");
    assert_eq!(failed.len(), 1, "{summary}");
    assert_eq!(failed[0]["id"], "charge_failed:operation:G");
    assert_eq!(failed[0]["condition"], "current");
    assert_eq!(failed[0]["entity"]["kind"], "charge");
    assert_eq!(failed[0]["entity"]["operation_id"], "G");
    assert_eq!(failed[0]["link"], "app:/charges?operation_id=G");
    assert_eq!(
        failed[0]["route"].to_string(),
        r#"{"page":"charges","operation_id":"G"}"#
    );
    assert!(
        failed[0]["detail"]
            .as_str()
            .unwrap()
            .contains("failed: the model refused"),
        "{summary}"
    );
    // A completed turn is no trouble; its lapsed lease is.
    let lapsed = items(&summary, "charge_lapsed");
    assert_eq!(lapsed.len(), 1, "{summary}");
    assert_eq!(lapsed[0]["entity"]["station_id"], "worker");
    assert_eq!(lapsed[0]["link"], "app:/charges?station_id=worker");
    assert_eq!(
        lapsed[0]["route"].to_string(),
        r#"{"page":"charges","station_id":"worker"}"#
    );
    assert_eq!(coverage(&summary, "charges")["status"], "checked");
}

#[tokio::test]
async fn a_healthy_charge_is_not_an_item_and_one_the_person_cannot_see_is_not_read() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    fixture.charge(
        "operation:G",
        Duration::from_secs(600),
        "woke for a timer; the turn ended completed",
    );
    fixture.charge(
        "operation:L",
        Duration::from_secs(600),
        "woke for a timer; the turn ended failed: no quota",
    );
    let summary = fixture.summary(&fixture.served.operator).await;
    assert!(items(&summary, "charge_failed").is_empty(), "{summary}");
    assert!(items(&summary, "charge_lapsed").is_empty(), "{summary}");
}

#[tokio::test]
async fn titles_name_an_operation_by_its_name_and_by_its_id_when_it_has_none() {
    let fixture = fixture().await;
    fixture
        .served
        .registry
        .check_in(
            "worker",
            serde_json::from_value(serde_json::json!({
                "operations": ["G", "L"],
                "operation_lineage": {"G": [], "L": []},
                "operation_names": {"G": "Guatiao"},
                "config": {"revision": "79"}
            }))
            .unwrap(),
        )
        .unwrap();
    fixture.open_report("report-g", ReportScope::Operation("G".to_owned()), "In G");
    fixture.charge(
        "operation:G",
        Duration::from_secs(600),
        "woke for a timer; the turn ended failed: no quota",
    );
    let summary = fixture.summary(&fixture.served.operator).await;
    let title = |kind: &str| {
        items(&summary, kind)[0]["title"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert!(
        title("report").ends_with("in Operation Guatiao"),
        "{summary}"
    );
    assert!(
        title("charge_failed").starts_with("Charge of Operation Guatiao"),
        "{summary}"
    );
    let all = summary.to_string();
    assert!(!all.contains("Operation G "), "{all}");
    // The scope's label is the person's words too; the ID stays in the machine fields.
    assert_eq!(summary["scope"]["label"], "All accessible Operations");
    let (_, narrowed) = fixture
        .get(
            &fixture.served.operator,
            "/v1/user/attention?operation_id=G",
        )
        .await;
    assert_eq!(narrowed["scope"]["label"], "Operation Guatiao");
    assert_eq!(narrowed["scope"]["operation_id"], "G");
}

#[tokio::test]
async fn a_harness_login_that_needs_a_person_is_one_item_saying_what_to_run() {
    use ai6::{Account, AccountKind, AccountPool, AccountProfile, AccountRef};

    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    let pool = AccountPool::new("free", "acp")
        .account(Account::new("shared", AccountKind::HarnessLogin).files([".fake/auth.json"]))
        .account(Account::new("steady", AccountKind::HarnessLogin).files([".fake/auth.json"]));
    for name in ["shared", "steady"] {
        fixture
            .served
            .registry
            .declare_account(
                &AccountRef::new("free", name),
                "worker",
                &AccountProfile::of(&pool, name, vec!["G".to_owned()]).unwrap(),
            )
            .unwrap();
    }
    let at = now() - 60.0;
    let standing = |needs: Option<&str>| {
        let needs = needs.map(str::to_owned);
        move |state: &mut Option<ai6::LoginState>| {
            let mut login = ai6::LoginState::default();
            login.stations = vec!["worker".to_owned()];
            login.last_attempt_at = Some(at);
            login.needs_person = needs.clone();
            *state = Some(login);
        }
    };
    // `shared` has none yet; `steady` is healthy.
    fixture
        .served
        .registry
        .change_login(&AccountRef::new("free", "steady"), &mut standing(None))
        .unwrap();
    let summary = fixture.summary(&fixture.served.operator).await;
    let needing = items(&summary, "login_needs_person");
    assert_eq!(needing.len(), 1, "{summary}");
    assert_eq!(needing[0]["id"], "login_needs_person:free/shared");
    assert_eq!(needing[0]["condition"], "current");
    assert_eq!(needing[0]["entity"]["kind"], "account");
    assert_eq!(needing[0]["entity"]["operation_id"], "G");
    assert_eq!(needing[0]["link"], "app:/pools?operation_id=G&pool=free");
    assert_eq!(
        needing[0]["route"].to_string(),
        r#"{"page":"pools","operation_id":"G","pool":"free"}"#
    );
    assert!(
        needing[0]["detail"]
            .as_str()
            .unwrap()
            .contains("ai6 pools add-login free shared --handler acp --replace"),
        "{summary}"
    );
    assert_eq!(coverage(&summary, "pools")["status"], "checked");
    assert!(!summary["clear"].as_bool().unwrap());

    // A renewal that was refused marks the other one as well, and says why.
    fixture
        .served
        .registry
        .change_login(
            &AccountRef::new("free", "steady"),
            &mut standing(Some("3 renewals failed in a row")),
        )
        .unwrap();
    let summary = fixture.summary(&fixture.served.operator).await;
    let needing = items(&summary, "login_needs_person");
    assert_eq!(needing.len(), 2, "{summary}");
    let steady = needing
        .iter()
        .find(|item| item["id"] == "login_needs_person:free/steady")
        .unwrap();
    assert_eq!(steady["since"], at);
    assert!(
        steady["detail"]
            .as_str()
            .unwrap()
            .contains("3 renewals failed in a row")
    );
    assert!(!summary.to_string().contains("auth.json"), "{summary}");

    // Reading logins is `pool.read`, which the viewer lacks: named, not a gap.
    let summary = fixture.summary(&fixture.served.viewer).await;
    assert_eq!(coverage(&summary, "pools")["status"], "not_permitted");
    assert!(items(&summary, "login_needs_person").is_empty());
}

#[tokio::test]
async fn an_acknowledged_failed_turn_is_no_longer_an_item_until_the_next_one_fails() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    fixture.charge(
        "operation:G",
        Duration::from_secs(600),
        "woke for a timer; the turn ended failed: the model refused",
    );
    let summary = fixture.summary(&fixture.served.operator).await;
    assert_eq!(items(&summary, "charge_failed").len(), 1, "{summary}");

    fixture
        .served
        .registry
        .acknowledge_charge("operation:G", "operator-007")
        .unwrap();
    let summary = fixture.summary(&fixture.served.operator).await;
    assert!(items(&summary, "charge_failed").is_empty(), "{summary}");

    let mut next = ChargeUpdate::default();
    next.log = vec![ChargeLogEntry::new(
        "turn",
        "woke for a timer; the turn ended failed: the model refused again",
        2_000.0,
    )];
    fixture
        .served
        .registry
        .update_charge("operation:G", "worker", 1, None, next)
        .unwrap();
    let summary = fixture.summary(&fixture.served.operator).await;
    assert_eq!(items(&summary, "charge_failed").len(), 1, "{summary}");
}

#[tokio::test]
async fn requests_waiting_on_the_agent_are_omitted_and_questions_are_shown_under_mission_read() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));

    let mut waiting_on_agent = ApprovalRequest::try_new(
        "G",
        ai6::MissionId::try_new("mission-rework").unwrap(),
        ai6::RunId::try_new("run-rework").unwrap(),
        "007",
        ActionScope::try_new("push", "origin main").unwrap(),
        "release",
        "rework-1",
        &ApprovalLimits::default(),
    )
    .unwrap()
    .expiring(now(), Duration::from_secs(3600));
    waiting_on_agent.awaiting = ai6::Awaiting::Agent;
    fixture
        .served
        .registry
        .request_approval(&waiting_on_agent)
        .unwrap();

    let mut question = ApprovalRequest::try_new(
        "G",
        ai6::MissionId::try_new("mission-q").unwrap(),
        ai6::RunId::try_new("run-q").unwrap(),
        "007",
        ActionScope::try_new(ai6::QUESTION_KIND, "Pick environment").unwrap(),
        "Which environment should be verified?",
        "q-1",
        &ApprovalLimits::default(),
    )
    .unwrap()
    .expiring(now(), Duration::from_secs(3600));
    question.question = true;
    question.title = Some("Pick environment".to_owned());
    question.form = Some(
        serde_json::from_value(json!({
            "type": "object",
            "required": ["env"],
            "properties": {
                "env": {"type": "string"}
            }
        }))
        .unwrap(),
    );
    fixture.served.registry.request_approval(&question).unwrap();

    // Operator sees only the question waiting on a person, not the request awaiting the Agent.
    let summary = fixture.summary(&fixture.served.operator).await;
    let asked = items(&summary, "green_ink");
    assert_eq!(asked.len(), 1, "{summary}");
    assert_eq!(asked[0]["entity"]["id"], question.id);
    assert!(
        asked[0]["title"]
            .as_str()
            .unwrap()
            .contains("Pick environment"),
        "{summary}"
    );

    // Viewer lacks `approval.decide`, holds `mission.read`: sees the `ask_person` question.
    let viewer_summary = fixture.summary(&fixture.served.viewer).await;
    let viewer_asked = items(&viewer_summary, "green_ink");
    assert_eq!(viewer_asked.len(), 1, "{viewer_summary}");
    assert_eq!(viewer_asked[0]["entity"]["id"], question.id);
}

/// A brief settled because its change was already on the branch has nothing left for a person
/// to do: it is not a held brief, and no Run of it is blocked.
#[tokio::test]
async fn a_brief_settled_as_already_implemented_is_not_waiting_for_anyone() {
    let fixture = fixture().await;
    let brief: ai6::Brief = serde_json::from_value(json!({
        "title": "Crash on save",
        "body": "the work is on main",
        "id": "org/repo#1",
        "source": "source:github",
        "operation": "G",
    }))
    .unwrap();
    fixture.served.registry.submit_brief(&brief).unwrap();
    let claim = fixture
        .served
        .registry
        .claim_new(Some(&brief.key()))
        .unwrap()
        .unwrap();
    fixture
        .served
        .registry
        .finish(
            &claim,
            &ai6::MissionOutcome::AlreadyImplemented(ai6::AlreadyImplemented {
                mission_id: brief.key(),
                branch: "main".to_owned(),
                by: ai6::SettledBy::Tracker,
                reason: "already on main: pull request 9 was merged".to_owned(),
                proofs: Vec::new(),
                evidence: None,
                agent: None,
                run_ids: Vec::new(),
                station: None,
            }),
            true,
            None,
            None,
        )
        .unwrap();

    let summary = fixture.summary(&fixture.served.viewer).await;
    assert_eq!(coverage(&summary, "held_briefs")["status"], "checked");
    assert!(items(&summary, "held_brief").is_empty(), "{summary}");
    assert!(items(&summary, "blocked_run").is_empty(), "{summary}");
    assert!(
        !summary.to_string().contains("Crash on save"),
        "nothing about it is waiting: {summary}"
    );
}

#[tokio::test]
async fn a_missing_charge_is_on_the_attention_list() {
    let fixture = fixture_with(false).await;
    fixture.report(json!({"revision": "79"}));
    let summary = fixture.summary(&fixture.served.operator).await;

    // The roster holds no charge: Station `worker`, which the operator reads, has none.
    let missing = items(&summary, "charge_missing");
    assert_eq!(missing.len(), 1, "{summary}");
    assert_eq!(missing[0]["id"], "charge_missing:station:worker");
    assert_eq!(missing[0]["condition"], "current");
    assert_eq!(missing[0]["entity"]["kind"], "charge");
    assert_eq!(missing[0]["entity"]["station_id"], "worker");
    assert_eq!(missing[0]["link"], "app:/charges?station_id=worker");
    assert!(
        missing[0]["detail"]
            .as_str()
            .unwrap()
            .contains("station:worker"),
        "{summary}"
    );
    assert!(
        items(
            &fixture.summary(&fixture.served.viewer).await,
            "charge_missing"
        )
        .is_empty(),
        "a person who may not read the Station is not told"
    );
}

/// A Mission still names an Operation no Station lists any more (it was removed from every
/// roster): its scope is not read, so the coverage names no source that "could not be read" for
/// ever, and the refusal that was there says what it refused.
#[tokio::test]
async fn an_operation_no_station_lists_is_not_read_and_leaves_no_gap() {
    let fixture = fixture().await;
    // The Station listed it once, and a Mission was filed there; then it checks in without it.
    fixture
        .served
        .registry
        .check_in(
            "worker",
            serde_json::from_value(json!({"operations": ["G", "L", "gone"]})).unwrap(),
        )
        .unwrap();
    let registered = reqwest::Client::new()
        .post(format!("{}/v1/station/runs", fixture.served.base))
        .bearer_auth(STATION_TOKEN)
        .json(
            &json!({"operation_id": "gone", "mission_id": "mission-gone",
                      "run_id": "run-gone", "station": "worker"}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(registered.status(), 201);
    fixture
        .lifecycle("gone", "mission-gone", "run-gone", "budget")
        .await;
    fixture.report(json!({"revision": "79"}));
    fixture.lifecycle("G", "mission-g", "run-g", "budget").await;
    let summary = fixture.summary(&fixture.served.operator).await;
    for source in ["green_ink", "held_briefs", "mission_proposals"] {
        let read = coverage(&summary, source);
        let unavailable = read["unavailable"].as_array().unwrap();
        assert!(unavailable.is_empty(), "{source}: {read}");
        let checked = read["checked"].to_string();
        assert!(!checked.contains("gone"), "{source}: {read}");
        assert!(checked.contains("operation:G"), "{source}: {read}");
    }
    assert_eq!(summary["complete"], true, "{summary}");
}

/// An Operation whose only Station has been silent for days, and is stopped on purpose, is still
/// looked at: what waits there for a person's decision stays on the list.
#[tokio::test]
async fn what_waits_in_an_operation_whose_station_is_silent_stays_on_the_list() {
    let fixture = fixture().await;
    fixture.report(json!({"revision": "79"}));
    let request = ApprovalRequest::try_new(
        "G",
        ai6::MissionId::try_new("mission-g").unwrap(),
        ai6::RunId::try_new("run-g").unwrap(),
        "007",
        ActionScope::try_new("push", "origin main").unwrap(),
        "release",
        "push-1",
        &ApprovalLimits::default(),
    )
    .unwrap()
    .expiring(now(), std::time::Duration::from_secs(3600));
    fixture.served.registry.request_approval(&request).unwrap();
    fixture.go_dark(3.0 * 86_400.0);
    for marked in [false, true] {
        if marked {
            let hour = std::time::Duration::from_secs(3600);
            fixture
                .served
                .registry
                .stop_station("worker", hour, "disk swap", "alice")
                .unwrap();
        }
        let summary = fixture.summary(&fixture.served.operator).await;
        assert_eq!(items(&summary, "green_ink").len(), 1, "{marked}: {summary}");
    }
}

#[test]
fn a_refusal_for_an_unknown_operation_says_what_was_refused() {
    let refused = crate::ApiError::from(crate::GatewayError::NotFound);
    assert!(refused.message.contains("no Station lists the Operation"));
    let refused = crate::ApiError::from(crate::GatewayError::StationAway);
    assert!(refused.message.contains("away"), "{}", refused.message);
    assert!(!refused.message.contains("gateway request was refused"));
}

/// A revocation the gateway cannot read is one item that needs a person, naming the record and
/// what ends it, until it reads again; Stations are still believed meanwhile.
#[cfg(feature = "cli")]
#[tokio::test]
async fn a_revocation_the_gateway_cannot_read_is_one_item_until_it_reads_and_locks_no_station_out()
{
    use crate::station_link_tests::certified;
    use ai6::directorates::q::sealing::{Revocation, publish_revocation};

    let root = certified::root();
    let trust = certified::trust(&root);
    let fixture = fixture_configured(true, |gateway| gateway.secret_trust(trust)).await;
    let registry = &fixture.served.registry;
    let revocation = Revocation::issue(&root, "station:far", 4, 1.0);
    publish_revocation(registry, &revocation, "root", 1.0).unwrap();
    let operator = fixture.served.operator.clone();
    let summary = fixture.summary(&operator).await;
    assert!(items(&summary, "revocation_unread").is_empty(), "{summary}");

    let sealed = fixture.served.directory.path().join("sealed");
    for record in std::fs::read_dir(&sealed).unwrap() {
        std::fs::write(record.unwrap().path(), "{").unwrap();
    }
    let summary = fixture.summary(&operator).await;
    let unread = items(&summary, "revocation_unread");
    assert_eq!(unread.len(), 1, "{summary}");
    assert_eq!(
        summary["items"][0]["kind"], "revocation_unread",
        "{summary}"
    );
    assert_eq!(unread[0]["attention"], "needs_person");
    assert_eq!(unread[0]["condition"], "current");
    assert_eq!(
        unread[0]["id"],
        "revocation_unread:secret-revoked/station:far/4"
    );
    let detail = unread[0]["detail"].as_str().unwrap();
    assert!(detail.contains("secret-revoked/station:far/4"), "{detail}");
    assert!(
        detail.ends_with("--root KEY --subject station:far --serial 4 --publish`"),
        "{detail}"
    );
    let said = summary.to_string();
    assert!(!said.contains(&root.public_key().to_text()), "{said}");
    assert!(!said.contains(&revocation.signature), "{said}");
    // One who reads no Station is not told what is wrong with the gateway.
    let viewer = fixture.summary(&fixture.served.viewer).await;
    assert!(items(&viewer, "revocation_unread").is_empty(), "{viewer}");

    // A certified Station's proof is taken as before: the row locks no one out.
    let station = certified::credential(&root, "worker", 1);
    let registered = certified::register(&fixture.served.base, &station, "run-past", None).await;
    assert!(registered.status().is_success(), "{}", registered.status());

    publish_revocation(registry, &revocation, "root", 2.0).unwrap();
    let summary = fixture.summary(&operator).await;
    assert!(items(&summary, "revocation_unread").is_empty(), "{summary}");
}
