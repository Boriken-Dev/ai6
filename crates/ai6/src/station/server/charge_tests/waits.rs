//! A charge whose every route is out at limits that name their end waits for the first of them, not
//! the doubling wait, says so as one item for a person, and wakes early when something frees it.

use super::keep::{marks_of, reloadable, route_the_agent, turn_lines};
use super::*;
use crate::directorates::m::placement::Degradation;
use crate::directorates::registry::accounts::AccountRef;

/// The route of `tag`'s charge Agent that names `model`, as its own account is marked.
fn account_of(state: &DaemonState, tag: &str, model: &str) -> AccountRef {
    let (operation, agent_id) = names(tag);
    let agent = state.roster.agent(Some(&operation), &agent_id).unwrap();
    let route = agent
        .route_list()
        .into_iter()
        .find(|route| route.model.as_deref() == Some(model))
        .unwrap();
    AccountRef::new(routes::implicit_pool(&agent_id, &route).id(), "login")
}

/// Marks the account of the route naming `model` limited until `until`, as a Run that hit the limit
/// would.
fn limit_route(state: &DaemonState, tag: &str, model: &str, until: f64) {
    state
        .intake
        .limit_account_for(
            &account_of(state, tag, model),
            Some(until),
            Duration::from_secs(60),
            Duration::from_secs(8 * 86_400),
            unix_now(),
        )
        .unwrap();
}

fn limit_items(state: &DaemonState) -> Vec<Degradation> {
    health::degradations(state)
        .into_iter()
        .filter(|found| found.kind == "charge-limit")
        .collect()
}

/// Until the turn is refused and over: a check-in passes over a charge that is still busy with it.
async fn refused_turn(state: &DaemonState, tag: &str) {
    tend_until(state, "the refused turn", || {
        !state.charges.busy_of(&scope(tag))
            && turn_lines(state, tag)
                .iter()
                .any(|line| line.contains("took no turn"))
    })
    .await;
}

/// A Station whose charge Agent lists a route per model of `models`, marked `a`, `b`, ...
fn routed(root: &Path, tag: &str, models: &[&str]) -> DaemonState {
    let mut state = station(root, tag, "test", "", "");
    let marks = ["a", "b", "c"];
    let listed: Vec<(&str, &str)> = models.iter().copied().zip(marks).collect();
    route_the_agent(root, &format!("k{tag}"), &listed);
    reloadable(root, &mut state);
    state
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_charges_turn_took_counts_on_its_account_and_on_the_charge() {
    let root = tempfile::tempdir().unwrap();
    let tag = "took";
    let state = routed(root.path(), tag, &["name-one"]);
    let mut spend = coqui_acp_api::Spend::new("run");
    (spend.input, spend.output, spend.cache_read) = (700, 30, 9_000);
    let mut ending = AgentEvent::new("completed", None);
    let mut report = coqui_acp_api::UsageReport::new();
    report.spend = Some(spend);
    ending.report = Some(report);
    ENDINGS.lock().unwrap().insert(key(tag), ending);
    charges::tend(&state, false, true).await;
    control(&state, tag, "one");
    tend_until(&state, "the turn", || turns(&state, tag) == 1).await;
    ENDINGS.lock().unwrap().remove(&key(tag));
    let kept = record(&state, tag).spent;
    assert_eq!(kept.len(), 1, "{kept:?}");
    let spent = kept[0].spent;
    assert_eq!(
        (spent.input, spent.output, spent.cache_read),
        (700, 30, 9_000)
    );
    let ran_on = account_of(&state, tag, "name-one");
    let account = state
        .intake
        .accounts()
        .unwrap()
        .into_iter()
        .find(|found| found.account == ran_on)
        .unwrap();
    assert_eq!(account.daily_tokens.values().sum::<u64>(), 730);
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_with_every_route_out_waits_for_the_earliest_end_and_says_which_account() {
    let root = tempfile::tempdir().unwrap();
    let tag = "w1";
    let state = routed(root.path(), tag, &["name-one", "name-two"]);
    let now = unix_now();
    limit_route(&state, tag, "name-one", now + 7_200.0);
    limit_route(&state, tag, "name-two", now + 3_600.0);
    charges::tend(&state, false, true).await;
    control(&state, tag, "one");
    refused_turn(&state, tag).await;
    let wait = state.charges.retry_wait_of(&scope(tag)).unwrap();
    assert!(
        (3_570.0..=3_602.0).contains(&wait),
        "it waits for the earlier end, not the doubling five seconds: {wait}"
    );
    let found = limit_items(&state);
    assert_eq!(found.len(), 1, "{found:?}");
    let item = &found[0];
    assert_eq!(item.subject, scope(tag));
    assert!(
        item.reason.contains("name-two"),
        "the account: {}",
        item.reason
    );
    assert!(
        item.reason.contains(&format!("{:.0}", now + 3_600.0)),
        "until when: {}",
        item.reason
    );
    assert!(
        item.depends.iter().any(|line| line.contains("decides")),
        "what waits meanwhile: {:?}",
        item.depends
    );
    // Nothing asks again while it waits.
    tend_for(&state, 50).await;
    assert_eq!(turns(&state, tag), 0);
    assert_eq!(
        turn_lines(&state, tag)
            .iter()
            .filter(|line| line.contains("took no turn"))
            .count(),
        1
    );
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_with_one_of_two_routes_out_takes_the_other_and_waits_for_nothing() {
    let root = tempfile::tempdir().unwrap();
    let tag = "w2";
    let state = routed(root.path(), tag, &["name-one", "name-two"]);
    limit_route(&state, tag, "name-one", unix_now() + 3_600.0);
    let marks = marks_of(tag);
    charges::tend(&state, false, true).await;
    control(&state, tag, "one");
    tend_until(&state, "its turn", || turns(&state, tag) == 1).await;
    assert_eq!(*marks.lock().unwrap(), ["b"]);
    assert!(limit_items(&state).is_empty());
    assert_eq!(
        state.charges.retry_wait_of(&scope(tag)),
        Some(0.0),
        "no wait at all"
    );
    TURNS.lock().unwrap().remove(&key(tag));
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_limit_that_names_its_end_holds_the_charge_until_that_end() {
    let root = tempfile::tempdir().unwrap();
    let tag = "w3";
    let state = routed(root.path(), tag, &["name-one"]);
    let end = unix_now() as i64 + 1_800;
    let mut hit = coqui_acp_api::LimitHit::new(0).continuable(true);
    hit.resets_at = Some(end);
    let mut limited = AgentEvent::new("limit", Some("You've hit your usage limit.".to_owned()));
    limited.limit = Some(hit);
    ENDINGS.lock().unwrap().insert(key(tag), limited);
    charges::tend(&state, false, true).await;
    control(&state, tag, "one");
    tend_until(&state, "the limited turn", || turns(&state, tag) == 1).await;
    ENDINGS.lock().unwrap().remove(&key(tag));
    let wait = state.charges.retry_wait_of(&scope(tag)).unwrap();
    assert!(
        (1_780.0..=1_800.0).contains(&wait),
        "the provider's own end: {wait}"
    );
    let logged = record(&state, tag)
        .logbook
        .into_iter()
        .find(|entry| entry.kind == "limited")
        .expect("the logbook says the account was marked");
    assert!(logged.text.contains(&end.to_string()), "{}", logged.text);
    assert!(logged.text.contains("named its end"), "{}", logged.text);
    assert_eq!(limit_items(&state).len(), 1);
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_limit_with_no_end_of_its_own_waits_the_operation_s_fallback_and_says_it_was_not_named() {
    let root = tempfile::tempdir().unwrap();
    let tag = "w4";
    let mut state = station_with(
        root.path(),
        tag,
        "test",
        "",
        "",
        &Extra {
            operation: "limit_fallback_secs = 900\n",
            ..Extra::default()
        },
    );
    route_the_agent(root.path(), &format!("k{tag}"), &[("name-one", "a")]);
    reloadable(root.path(), &mut state);
    // A time written only in the provider's words has no zone: it is not read.
    ENDINGS.lock().unwrap().insert(
        key(tag),
        AgentEvent::new(
            "limit",
            Some("try again at Dec 26th, 2026 5:04 PM".to_owned()),
        ),
    );
    charges::tend(&state, false, true).await;
    control(&state, tag, "one");
    tend_until(&state, "the limited turn", || turns(&state, tag) == 1).await;
    ENDINGS.lock().unwrap().remove(&key(tag));
    let wait = state.charges.retry_wait_of(&scope(tag)).unwrap();
    assert!((880.0..=900.0).contains(&wait), "the fallback: {wait}");
    let logged = record(&state, tag)
        .logbook
        .into_iter()
        .find(|entry| entry.kind == "limited")
        .unwrap();
    assert!(logged.text.contains("named no end"), "{}", logged.text);
    assert!(logged.text.contains("no zone"), "{}", logged.text);
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failure_that_is_no_limit_keeps_the_doubling_wait_on_a_routed_agent() {
    let root = tempfile::tempdir().unwrap();
    let tag = "w5";
    let state = routed(root.path(), tag, &["name-one", "name-two"]);
    FAILING.lock().unwrap().insert(key(tag));
    charges::tend(&state, false, true).await;
    control(&state, tag, "one");
    tend_until(&state, "the failed turn", || turns(&state, tag) == 1).await;
    FAILING.lock().unwrap().remove(&key(tag));
    let wait = state.charges.retry_wait_of(&scope(tag)).unwrap();
    assert!((3.0..=5.0).contains(&wait), "today's first wait: {wait}");
    assert!(limit_items(&state).is_empty());
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_route_added_during_the_wait_lets_the_charge_wake_at_once() {
    let root = tempfile::tempdir().unwrap();
    let tag = "w6";
    let mut state = routed(root.path(), tag, &["name-one", "name-two"]);
    let now = unix_now();
    limit_route(&state, tag, "name-one", now + 7_200.0);
    limit_route(&state, tag, "name-two", now + 3_600.0);
    charges::tend(&state, false, true).await;
    control(&state, tag, "one");
    refused_turn(&state, tag).await;
    assert_eq!(limit_items(&state).len(), 1);

    // A third route is added: the roster changes while the charge waits.
    let file = root.path().join("agents.toml");
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str(&format!(
        "\n[[agent.k{tag}.route]]\nhandler = \"mock-charge\"\nmodel = \"name-three\"\n\
         env = {{ ROUTE = \"c\" }}\n"
    ));
    std::fs::write(&file, text).unwrap();
    let marks = marks_of(tag);
    reloadable(root.path(), &mut state);
    charges::tend(&state, false, true).await;
    assert_eq!(
        state.charges.retry_wait_of(&scope(tag)),
        Some(0.0),
        "the wait ended"
    );
    assert!(limit_items(&state).is_empty(), "the item ended by itself");
    control(&state, tag, "two");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while turns(&state, tag) == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "no turn on the new route: {:?}",
            turn_lines(&state, tag)
        );
        charges::tend(&state, false, true).await;
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(
        marks.lock().unwrap().iter().all(|mark| mark == "c"),
        "only the route that was added has room"
    );
    TURNS.lock().unwrap().remove(&key(tag));
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lifted_limit_and_a_moved_end_change_the_wait_without_asking_the_service() {
    let root = tempfile::tempdir().unwrap();
    let tag = "w7";
    let state = routed(root.path(), tag, &["name-one", "name-two"]);
    let now = unix_now();
    limit_route(&state, tag, "name-one", now + 7_200.0);
    limit_route(&state, tag, "name-two", now + 3_600.0);
    charges::tend(&state, false, true).await;
    control(&state, tag, "one");
    refused_turn(&state, tag).await;

    // The earlier end moves behind the other account's: the wait follows the marks.
    limit_route(&state, tag, "name-two", now + 9_000.0);
    charges::tend(&state, false, true).await;
    let wait = state.charges.retry_wait_of(&scope(tag)).unwrap();
    assert!((7_100.0..=7_202.0).contains(&wait), "{wait}");

    // Lifted, a route has room, so the charge may wake.
    state
        .intake
        .clear_account_limit(&account_of(&state, tag, "name-two"))
        .unwrap();
    charges::tend(&state, false, true).await;
    assert_eq!(state.charges.retry_wait_of(&scope(tag)), Some(0.0));
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restarted_station_keeps_waiting_for_the_end_and_names_it_again() {
    let root = tempfile::tempdir().unwrap();
    let tag = "w8";
    let before = routed(root.path(), tag, &["name-one", "name-two"]);
    let now = unix_now();
    limit_route(&before, tag, "name-one", now + 7_200.0);
    limit_route(&before, tag, "name-two", now + 3_600.0);
    charges::tend(&before, false, true).await;
    control(&before, tag, "one");
    refused_turn(&before, tag).await;
    assert!(
        record(&before, tag).failing.unwrap().retry_after > now + 3_000.0,
        "the wait is in the record"
    );
    drop(before);

    let mut after = station(root.path(), tag, "test", "", "");
    route_the_agent(
        root.path(),
        &format!("k{tag}"),
        &[("name-one", "a"), ("name-two", "b")],
    );
    reloadable(root.path(), &mut after);
    charges::tend(&after, false, true).await;
    let wait = after.charges.retry_wait_of(&scope(tag)).unwrap();
    assert!(wait > 3_000.0, "held back: {wait}");
    let found = limit_items(&after);
    assert_eq!(found.len(), 1, "the item is back: {found:?}");
    assert!(found[0].reason.contains("name-two"), "{}", found[0].reason);
    charges::close_all(&after).await;
}
