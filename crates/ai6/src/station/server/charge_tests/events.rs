//! What a charge is woken with, recorded byte for byte: each kind of event as its Agent is shown
//! it, and the area summary, the stuck detail and the report duty a wake is built from.

use serde_json::json;

use super::keep::seed;
use super::station::{kit, names_of};
use super::*;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::m::mission::MissionState;
use crate::directorates::registry::store::Brief;
use crate::station::server::head_of_station::tests::{lease_mission, start};

/// The members a clock, a counter or a generator sets.
const CLOCK: &[&str] = &[
    "at",
    "since",
    "asked_at",
    "stuck_for_secs",
    "quiet_secs",
    "last_check_in",
];

fn masked(text: &str) -> String {
    crate::golden::calm(&crate::golden::mask(text, CLOCK))
}

fn brief(operation: &str, id: &str, body: &str) -> Brief {
    serde_json::from_value(json!({
        "title": format!("title of {id}"), "id": id, "source": "test",
        "operation": operation, "body": body,
    }))
    .unwrap()
}

/// A Source item the Operation's Reports hold, open.
fn item(id: &str) -> crate::SourceItem {
    crate::SourceItem {
        id: id.to_owned(),
        title: format!("title of {id}"),
        body: "It fails.".to_owned(),
        url: Some("https://example.invalid/1".to_owned()),
        labels: vec!["bug".to_owned()],
        author: Some("reporter".to_owned()),
        updated: "2026-01-01T00:00:00Z".to_owned(),
        code: None,
        code_tag: None,
        event: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_operations_charge_is_woken_with_its_events_as_recorded() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("e1", "stn-e1");
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_run_lost_after = 0\n", false),
        "",
    );
    let operation = names_of(tag);
    let scope = scope(tag);
    state
        .intake
        .claim_charge(
            &scope,
            &format!("k{tag}"),
            station,
            Duration::from_secs(600),
        )
        .unwrap();
    control(&state, tag, "look at the board");
    state.intake.restart_charge(&scope, "person-2").unwrap();
    seed(&state, &operation, station, "lost-e1", "lost");
    let judged = brief(&operation, "ver-e1", "the brief of ver-e1");
    state.intake.submit_brief(&judged).unwrap();
    seed(&state, &operation, station, &judged.key(), "verifying");
    crate::directorates::registry::source_items::offer(
        state.intake.as_ref(),
        &operation,
        "github",
        &item("o/r#1"),
        100.0,
    )
    .unwrap();

    let mut text = String::new();
    text.push_str(&format!(
        "== wake\n{}\n",
        masked(&charges::wake_text(&state, &scope).await)
    ));

    let charge = state.roster.charges().get(&scope).cloned().unwrap();
    let (looking, asked) = (state.clone(), charge.clone());
    let survey = tokio::task::spawn_blocking(move || {
        charges::area::survey(&looking, &asked, &mut BTreeMap::new(), unix_now())
    })
    .await
    .unwrap();
    text.push_str(&format!(
        "== summary\n{}\n",
        masked(&serde_json::to_string_pretty(&survey.summary()).unwrap())
    ));
    let (looking, asked) = (state.clone(), charge);
    let duty = tokio::task::spawn_blocking(move || charges::area::report_duty(&looking, &asked))
        .await
        .unwrap();
    text.push_str(&format!(
        "== duty\n{}\n",
        masked(&serde_json::to_string_pretty(&duty).unwrap())
    ));
    crate::golden::check("charge_events_operation.txt", &text);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stations_charge_is_woken_with_its_health_events_as_recorded() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("e2", "stn-e2");
    let sources = "sources = { gh = { provider = \"github\", repo = \"o/r\", token_env = \"AI6_TEST_NONE\" } }\n";
    let state = kit(root.path(), tag, station, ("", false), sources);
    let operation = names_of(tag);
    for id in ["stall-stuck-e2", "stall-working-e2"] {
        lease_mission(&state, &operation, id);
        start(&state, id).await;
        state
            .missions
            .lock()
            .unwrap()
            .transition(id, MissionState::Working)
            .unwrap();
    }
    state.runs.lock().unwrap()["stall-stuck-e2"]
        .watchdog
        .backdate(Duration::from_secs(3_600));
    let refuse = |_: &str,
                  _: &crate::station::sources::SourceSettings|
     -> Result<Box<dyn crate::Tracker>, String> {
        Err("401 bad credentials".to_owned())
    };
    crate::station::server::health::run_canaries_with(&state, 1_000.0, &refuse);

    let scope = ChargeScope::Station(station.to_owned()).to_string();
    let text = charges::wake_text(&state, &scope).await;
    assert!(text.contains("run-stalled"), "{text}");
    assert!(text.contains("source-write-failing"), "{text}");
    crate::golden::check("charge_events_station.txt", &masked(&text));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ms_charge_is_woken_with_its_health_events_as_recorded() {
    use crate::directorates::registry::quarantine::Quarantine;
    use crate::directorates::registry::sleepers::SleeperMark;
    let _only = super::station::M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("e3", "stn-e3");
    let operation = names_of(tag);
    let extra = format!(
        "sources = {{ tracker = {{ provider = \"tracker\", interval_secs = 3600 }} }}\n\
         [operation.{operation}.sleepers.deps]\nschedule = \"0 3 * * *\"\n\
         title = \"Update dependencies\"\nprompt = \"Update the lockfile.\"\n"
    );
    let state = kit(
        root.path(),
        tag,
        station,
        (
            "stuck_charge_after = 0\nsleeper_unsettled_after = 0\n",
            true,
        ),
        &extra,
    );
    // A standing order whose window did not fire.
    let order = state.roster.operation(&operation).unwrap().sleepers["deps"].clone();
    state
        .intake
        .authorize_sleeper(&operation, "deps", &order, "operator", 1_000)
        .unwrap();
    let mark = SleeperMark {
        since: 1_000,
        window: 90_000,
        settled: false,
        why: Some("the last run was in flight".to_owned()),
    };
    assert!(
        state
            .intake
            .mark_sleeper(&operation, "deps", &mark)
            .unwrap()
    );
    // An Agent quarantined, with a Mission held in its lane.
    lease_mission(&state, &operation, "held-e3");
    start(&state, "held-e3").await;
    state
        .missions
        .lock()
        .unwrap()
        .transition("held-e3", MissionState::Quarantined)
        .unwrap();
    state
        .intake
        .quarantine_agent(&Quarantine::new(
            "M",
            Some(operation.clone()),
            "it kept failing",
            "operator",
            50.0,
        ))
        .unwrap();

    // The Operation's charge was claimed by a Station that then went dark.
    state
        .intake
        .claim_charge(
            &scope(tag),
            &format!("k{tag}"),
            "gone-station",
            Duration::from_millis(1),
        )
        .unwrap();
    std::thread::sleep(Duration::from_millis(30));
    // A poll that began long ago and never ended.
    state.charges.polls.begin(
        &format!("{operation}/tracker"),
        Duration::from_secs(3_600),
        unix_now() - 1_000.0,
    );
    let text = charges::wake_text(&state, "m").await;
    for wanted in [
        "source-poll-frozen",
        "sleeper-unsettled",
        "quarantine",
        "charge-lapsed",
    ] {
        assert!(text.contains(wanted), "{wanted}: {text}");
    }
    let mut recorded = format!("== wake\n{}\n", masked(&text));

    // The stuck detail of a charge that is itself stuck.
    let m = state.roster.charges().get("m").cloned().unwrap();
    let looking = state.clone();
    let survey = tokio::task::spawn_blocking(move || {
        charges::area::survey(&looking, &m, &mut BTreeMap::new(), unix_now())
    })
    .await
    .unwrap();
    for stuck in &survey.stuck {
        recorded.push_str(&format!(
            "== stuck {}\n{}\n",
            stuck.condition,
            masked(
                &serde_json::to_string_pretty(&charges::area::stuck_detail(stuck, unix_now()))
                    .unwrap()
            )
        ));
    }
    crate::golden::check("charge_events_m.txt", &recorded);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_timer_wake_carries_the_summary_of_the_area_as_recorded() {
    let root = tempfile::tempdir().unwrap();
    let tag = "e4";
    let state = station(root.path(), tag, "test", "wake_every = 1\n", "");
    let operation = names_of(tag);
    seed(&state, &operation, "test", "work-e4", "working");
    charges::tend(&state, false, true).await;
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    tend_until(&state, "the timer wake", || {
        calls(&key(tag))
            .iter()
            .any(|call| call.text.contains("\"timer\""))
    })
    .await;
    let timed = calls(&key(tag))
        .into_iter()
        .find(|call| call.text.contains("\"timer\""))
        .unwrap();
    charges::close_all(&state).await;
    crate::golden::check("charge_event_timer.txt", &masked(&timed.text));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_verifying_mission_with_no_brief_is_shown_as_recorded() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("e5", "stn-e5");
    let state = kit(root.path(), tag, station, ("", false), "");
    let operation = names_of(tag);
    seed(&state, &operation, station, "ver-e5", "verifying");
    let text = charges::wake_text(&state, &scope(tag)).await;
    assert!(text.contains("\"brief\": null"), "{text}");
    crate::golden::check("charge_events_verifying_bare.txt", &masked(&text));
}

/// A Mission of `tag`'s Operation whose Run reported `verifying`, on Station `test`.
fn verifying_run(state: &DaemonState, tag: &str, mission: &str) {
    let operation = names(tag).0;
    state
        .intake
        .submit_brief(&brief(&operation, mission, "the brief"))
        .unwrap();
    seed(state, &operation, "test", mission, "verifying");
}

/// The keys of the verifying events the charge of `tag` has been told of.
fn told_verifying(state: &DaemonState, tag: &str) -> usize {
    record(state, tag)
        .seen
        .iter()
        .filter(|seen| seen.starts_with("verifying:"))
        .count()
}

/// How many wakes of the charge `tag` carried a verifying event.
fn wakes_with_verifying(tag: &str) -> usize {
    calls(&key(tag))
        .iter()
        .filter(|call| call.text.contains("\"kind\": \"verifying\""))
        .count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_called_no_charge_tool_leaves_its_verifying_event_unseen() {
    let root = tempfile::tempdir().unwrap();
    let tag = "u1";
    let state = station(root.path(), tag, "test", "", "");
    verifying_run(&state, tag, "ver-u1");
    charges::tend(&state, false, true).await;
    tend_until(&state, "the first turn", || turns(&state, tag) >= 1).await;
    // The stand-in answered `completed` and called none of the charge's tools.
    assert_eq!(
        told_verifying(&state, tag),
        0,
        "{:?}",
        record(&state, tag).seen
    );
    // So the next wake offers it again.
    tend_until(&state, "the event offered again", || {
        wakes_with_verifying(tag) >= 2
    })
    .await;
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_ended_on_a_limit_leaves_its_events_unseen() {
    let root = tempfile::tempdir().unwrap();
    let tag = "u2";
    ENDINGS.lock().unwrap().insert(
        key(tag),
        AgentEvent::new("limit", Some("You've hit your usage limit".to_owned())),
    );
    // The charge reaches its tools, and the turn still ends on the limit.
    super::station::acting(key(tag), |tools, _| {
        super::station::call(tools, &key("u2"), "operation_missions", json!({}));
    });
    let state = station(root.path(), tag, "test", "", "");
    verifying_run(&state, tag, "ver-u2");
    charges::tend(&state, false, true).await;
    tend_until(&state, "the first turn", || turns(&state, tag) >= 1).await;
    assert!(
        !super::station::answered(&key(tag), "operation_missions").is_empty(),
        "its tools answered"
    );
    assert_eq!(
        told_verifying(&state, tag),
        0,
        "{:?}",
        record(&state, tag).seen
    );
    tend_until(&state, "the event offered again", || {
        wakes_with_verifying(tag) >= 2
    })
    .await;
    ENDINGS.lock().unwrap().remove(&key(tag));
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tool_less_turns_report_the_charge_degraded() {
    let root = tempfile::tempdir().unwrap();
    let tag = "u3";
    let state = station(root.path(), tag, "test", "failing_after = 2\n", "");
    verifying_run(&state, tag, "ver-u3");
    charges::tend(&state, false, true).await;
    tend_until(&state, "two turns", || turns(&state, tag) >= 2).await;
    let found = charge_degradations(&state);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].subject, scope(tag));
    charges::close_all(&state).await;
}

/// A request for `kind` of `target` in `operation` that a person approved at once, for an hour.
fn approved(state: &DaemonState, operation: &str, key: &str, kind: &str, target: &str) -> String {
    use crate::directorates::m::approvals::ActionScope;
    use crate::directorates::registry::approvals::{ApprovalRequest, Ruling};
    use crate::{MissionId, RunId};
    let now = state.clock.now() as f64;
    let request = ApprovalRequest::try_new(
        operation,
        MissionId::try_new(format!("mission-{key}")).unwrap(),
        RunId::try_new(format!("run-{key}")).unwrap(),
        "007",
        ActionScope::try_new(kind, target).unwrap(),
        "the release is green",
        key,
        &Default::default(),
    )
    .unwrap()
    .expiring(now, Duration::from_secs(3_600));
    state.intake.request_approval(&request).unwrap();
    state
        .intake
        .decide_approval(
            operation,
            &request.id,
            &Ruling::approve("person-1", now, now + 3_600.0).note("go ahead"),
        )
        .unwrap();
    request.id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_decided_approval_is_offered_to_the_next_turn() {
    use crate::directorates::registry::approvals::{Revocation, Ruling};
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("e6", "stn-e6");
    let state = kit(root.path(), tag, station, ("", false), "");
    let operation = names_of(tag);
    let waiting = approved(&state, &operation, "e6-waiting", "push", "origin:main");
    let taken = approved(&state, &operation, "e6-taken", "push", "origin:other");
    let revoked = approved(&state, &operation, "e6-revoked", "merge", "pr-7");
    let now = state.clock.now() as f64;
    state
        .intake
        .mark_approval_used(&operation, &taken, now)
        .unwrap();
    state
        .intake
        .revoke_approval(
            &operation,
            &revoked,
            &Revocation::new("person-2", now, None),
        )
        .unwrap();
    // A refusal is no approval to enact.
    let refused = {
        use crate::directorates::registry::approvals::ApprovalRequest;
        let request = ApprovalRequest::try_new(
            operation.as_str(),
            crate::MissionId::try_new("mission-e6-no").unwrap(),
            crate::RunId::try_new("run-e6-no").unwrap(),
            "007",
            crate::directorates::m::approvals::ActionScope::try_new("push", "origin:no").unwrap(),
            "again",
            "e6-no",
            &Default::default(),
        )
        .unwrap()
        .expiring(now, Duration::from_secs(3_600));
        state.intake.request_approval(&request).unwrap();
        state
            .intake
            .decide_approval(
                &operation,
                &request.id,
                &Ruling::reject("person-1", now, None),
            )
            .unwrap();
        request.id
    };

    let text = charges::wake_text(&state, &scope(tag)).await;
    assert!(text.contains("\"approval_decided\""), "{text}");
    assert!(text.contains(&waiting), "{text}");
    for left_out in [&taken, &revoked, &refused] {
        assert!(!text.contains(left_out.as_str()), "{left_out}: {text}");
    }
    assert!(text.contains("go ahead"), "{text}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_approval_unused_after_two_wakes_is_a_health_event() {
    let root = tempfile::tempdir().unwrap();
    let tag = "e7";
    let state = station(root.path(), tag, "test", "", "");
    let operation = names_of(tag);
    let id = approved(&state, &operation, "e7", "push", "origin:main");

    // The charge is claimed by its first look; the first wake offers the approval, which is not a
    // health matter yet.
    charges::tend(&state, false, true).await;
    control(&state, tag, "first");
    tend_until(&state, "the first turn", || turns(&state, tag) >= 1).await;
    // The second wake finds it still unused.
    control(&state, tag, "second");
    tend_until(&state, "the second turn", || turns(&state, tag) >= 2).await;
    // The scan after two wakes tells the charge.
    tend_until(&state, "the health event", || {
        calls(&key(tag))
            .iter()
            .any(|call| call.text.contains("approval-unconsumed"))
    })
    .await;
    let told = calls(&key(tag));
    charges::close_all(&state).await;

    assert!(
        told[0].text.contains("\"approval_decided\""),
        "{}",
        told[0].text
    );
    assert!(told[0].text.contains(&id), "{}", told[0].text);
    assert!(
        told.iter()
            .take(2)
            .all(|call| !call.text.contains("approval-unconsumed")),
        "not told before the second wake has passed"
    );
    let health = told
        .iter()
        .find(|call| call.text.contains("approval-unconsumed"))
        .unwrap();
    assert!(health.text.contains("\"wakes\": 2"), "{}", health.text);
    assert!(health.text.contains(&id), "{}", health.text);
}

/// M's charge is told of a Station that checked in and went dark only within `[head_of_station]
/// dark_window` (a day unless set).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ms_charge_looks_for_dark_stations_as_far_back_as_the_setting_says() {
    use crate::bounds::Seconds;
    use crate::directorates::registry::limits::RegistryLimits;
    use crate::directorates::registry::store::FileRegistry;
    let _only = super::station::M_CHARGE.lock().await;
    let told = |tag: &'static str, window: Option<Seconds>| async move {
        let root = tempfile::tempdir().unwrap();
        let mut state = kit(root.path(), tag, &format!("stn-{tag}"), ("", true), "");
        let mut registry = RegistryLimits::default();
        registry.stations.gone_dark_after = Seconds(Duration::from_millis(10));
        state.intake = Arc::new(
            FileRegistry::builder(root.path().join("registry-dark"))
                .limits(registry)
                .build(),
        );
        if let Some(window) = window {
            let mut limits = state.station.limits().clone();
            limits.head_of_station.dark_window = window;
            state.station = state.station.clone().into_builder().limits(limits).build();
        }
        state.intake.check_in("away", Default::default()).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        charges::wake_text(&state, "m").await
    };
    assert_eq!(
        crate::station::limits::HeadOfStationLimits::default().dark_window,
        Seconds::new(86_400),
        "today's default"
    );
    let text = told("e9", None).await;
    assert!(text.contains("station-dark"), "{text}");
    let text = told("e10", Some(Seconds(Duration::from_millis(50)))).await;
    assert!(
        !text.contains("station-dark"),
        "a Station dark for longer than the window is not looked for: {text}"
    );
}
