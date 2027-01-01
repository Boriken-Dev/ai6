//! M heals a dark Station through its node, and M's charge moves with the Headquarters lease.
//!
//! The node here is a stand-in for a Station's host: it answers the verbs of `ai6 theater repair`
//! and, for the verbs named in `revives`, writes the Station's check-in into the Registry the way
//! a Station that came back would.

use std::sync::Mutex;

use serde_json::json;

use super::decides::Tools;
use super::host::data;
use super::keep::seed_dark;
use super::station::{
    M_CHARGE, acting, answered, call, forget_answers, headquarters_until, kit, names_of, turns_of,
    wake,
};
use super::*;
use crate::bounds::Seconds;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::m::policies::facts::RepairFacts;
use crate::directorates::q::transport::{Output, RunSpec};
use crate::directorates::registry::reports::{ReportFilter, ReportScope, ReportState};
use crate::station::node::host::HostRun;
use crate::station::node::host::tests::chosen;
use crate::station::node::repair::{LogsReport, MoveReport, Report, RestartReport, StatusReport};

/// The Station that is dark.
const DARK: &str = "dark-one";

/// A Station's host, as its node answers for it.
struct Node {
    intake: Arc<dyn crate::directorates::registry::backend::RegistryBackend>,
    /// The verbs after which the Station checks in again.
    revives: &'static [&'static str],
    /// A rollback that finds nothing to go back to.
    no_release_before: bool,
    /// The host cannot be reached.
    unreachable: bool,
    ran: Mutex<Vec<String>>,
    /// The arguments of each command, in order.
    asked: Mutex<Vec<Vec<String>>>,
}

impl Node {
    fn new(state: &DaemonState, revives: &'static [&'static str]) -> Arc<Self> {
        Arc::new(Self {
            intake: state.intake.clone(),
            revives,
            no_release_before: false,
            unreachable: false,
            ran: Mutex::default(),
            asked: Mutex::default(),
        })
    }

    fn verbs(&self) -> Vec<String> {
        self.ran.lock().unwrap().clone()
    }
}

impl HostRun for Node {
    fn run(&self, _station: &str, spec: &RunSpec) -> Result<Output, String> {
        if self.unreachable {
            return Err("the node is not linked".to_owned());
        }
        let verb = spec.argv[3].clone();
        self.ran.lock().unwrap().push(verb.clone());
        self.asked.lock().unwrap().push(spec.argv.clone());
        let mut code: i64 = 0;
        let report = match verb.as_str() {
            "status" => Report::Status(StatusReport {
                station_unit: "ai6.service".to_owned(),
                node_unit: "ai6-node.service".to_owned(),
                station_active: Some(false),
                last_check_in: None,
                install_dir: None,
                current: Some("r2".to_owned()),
                node: Some("r2".to_owned()),
                releases: vec!["r1".to_owned(), "r2".to_owned()],
                problems: Vec::new(),
            }),
            "logs" => Report::Logs(LogsReport {
                unit: "ai6.service".to_owned(),
                lines: 40,
                text: "ai6: starting\nai6: the process was killed".to_owned(),
                truncated: false,
            }),
            "restart" => Report::Restart(RestartReport {
                unit: "ai6.service".to_owned(),
            }),
            "rollback" => {
                code = i64::from(self.no_release_before);
                Report::Rollback(MoveReport {
                    ok: !self.no_release_before,
                    release: "r1".to_owned(),
                    previous: Some("r2".to_owned()),
                    rolled_back: false,
                    current: Some("r1".to_owned()),
                    node_moved: true,
                    pruned: Vec::new(),
                    reason: self
                        .no_release_before
                        .then(|| "no release before r2 is installed".to_owned()),
                    restart_node: false,
                })
            }
            other => return Err(format!("the stand-in node has no verb {other}")),
        };
        if self.revives.contains(&verb.as_str()) {
            // A Station's check-in is later than the one it made before it died.
            std::thread::sleep(std::time::Duration::from_millis(30));
            self.intake
                .check_in(DARK, Default::default())
                .map_err(|error| error.to_string())?;
        }
        Ok(Output {
            code: Some(code),
            stdout: guatiao::Bytes(serde_json::to_vec(&report).unwrap()),
            ..Output::default()
        })
    }
}

/// M's charge on a Station that waits one second for a check-in after each step, with a Station
/// `DARK` that checked in once and then went quiet: M is woken once, and `handle` acts then.
async fn m_heals(
    tag: &str,
    node: impl FnOnce(&DaemonState) -> Arc<Node>,
    policy: Option<Arc<crate::directorates::m::policies::EffectivePolicy>>,
    handle: impl Fn(&Tools, &str) + Send + Sync + 'static,
) -> (DaemonState, String, Arc<Node>, tempfile::TempDir) {
    m_heals_with(tag, |_| {}, node, policy, handle).await
}

/// [`m_heals`] on a Station whose limits `change` sets.
async fn m_heals_with(
    tag: &str,
    change: impl FnOnce(&mut crate::station::limits::StationLimits),
    node: impl FnOnce(&DaemonState) -> Arc<Node>,
    policy: Option<Arc<crate::directorates::m::policies::EffectivePolicy>>,
    handle: impl Fn(&Tools, &str) + Send + Sync + 'static,
) -> (DaemonState, String, Arc<Node>, tempfile::TempDir) {
    let root = tempfile::tempdir().unwrap();
    let mut state = kit(
        root.path(),
        tag,
        &format!("stn-{tag}"),
        ("stuck_run_lost_after = 0\n", true),
        "",
    );
    let mut limits = state.station.limits().clone();
    limits.node.health_wait = Seconds::new(1);
    change(&mut limits);
    state.station = state.station.clone().into_builder().limits(limits).build();
    let node = node(&state);
    state.plugins.set_host_run(node.clone());
    if let Some(policy) = policy {
        state.config.set_effective_policy(policy);
    }
    state.intake.check_in(DARK, Default::default()).unwrap();
    let m_key = charges::run_key(&ChargeScope::M);
    forget_answers(&m_key);
    let key = m_key.clone();
    let done = std::sync::atomic::AtomicBool::new(false);
    acting(m_key.clone(), move |tools, event| {
        if event["kind"] == "stuck" && !done.swap(true, std::sync::atomic::Ordering::SeqCst) {
            handle(tools, &key);
        }
    });
    seed_dark(&state, &names_of(tag), &format!("{tag}-dark"));
    (state, m_key, node, root)
}

fn heal(tools: &Tools, key: &str) {
    call(
        tools,
        key,
        "station_heal",
        json!({"station": DARK, "reason": "no check-in"}),
    );
}

/// The `station-dark` Reports of M's scope.
fn reports(state: &DaemonState) -> Vec<crate::directorates::registry::reports::Report> {
    state
        .intake
        .reports(&ReportFilter {
            scope: Some(ReportScope::M),
            kind: Some("station-dark".to_owned()),
            ..ReportFilter::default()
        })
        .unwrap()
}

fn audited(state: &DaemonState, action: &str) -> Vec<String> {
    state
        .intake
        .list_audit_by_action(action, 50)
        .unwrap()
        .into_iter()
        .filter(|record| record.actor == "charge:m")
        .map(|record| record.target)
        .collect()
}

/// A Station whose process was killed is restarted by M through its node, checks in again, and the
/// Report that says so closes itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_restarts_a_killed_station_through_its_node_and_the_report_closes_when_it_checks_in() {
    let _only = M_CHARGE.lock().await;
    let (state, m_key, node, _root) =
        m_heals("g1", |state| Node::new(state, &["restart"]), None, heal).await;
    headquarters_until(&state, "M heals it", || {
        !answered(&m_key, "station_heal").is_empty()
    })
    .await;
    let healed = data(&answered(&m_key, "station_heal")[0]);
    assert_eq!(healed["result"], "restarted", "{healed}");
    assert_eq!(node.verbs(), ["status", "logs", "restart"]);

    // Each step is audited first as M's own act, the heal around them.
    let acts = audited(&state, crate::station::node::audit::ACT_ACTION);
    for verb in ["status", "logs", "restart"] {
        assert!(
            acts.iter()
                .any(|target| target.contains(&format!("verb={verb}"))),
            "{verb}: {acts:?}"
        );
    }
    assert_eq!(audited(&state, "station.heal.begin").len(), 1);
    assert_eq!(audited(&state, "station.heal.end").len(), 1);

    // The Report says what was done, and is closed by the Station's own check-in.
    let filed = reports(&state);
    assert_eq!(filed.len(), 1, "{filed:?}");
    assert!(filed[0].title.contains("restarted"), "{}", filed[0].title);
    assert!(filed[0].text.contains("restart: ran"), "{}", filed[0].text);
    assert!(filed[0].text.contains("the process was killed"));
    assert_eq!(filed[0].state, ReportState::Closed, "{filed:?}");
    let note = filed[0]
        .resolution
        .as_ref()
        .and_then(|resolution| resolution.note.clone())
        .unwrap_or_default();
    assert!(note.contains("checked in again"), "{note}");
    charges::close_all(&state).await;
}

/// A restart after which the Station does not check in is followed by a rollback to the release
/// before, which does bring it back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_rolls_a_station_back_when_the_restart_does_not_bring_it_back() {
    let _only = M_CHARGE.lock().await;
    let (state, m_key, node, _root) =
        m_heals("g2", |state| Node::new(state, &["rollback"]), None, heal).await;
    headquarters_until(&state, "M heals it", || {
        !answered(&m_key, "station_heal").is_empty()
    })
    .await;
    let healed = data(&answered(&m_key, "station_heal")[0]);
    assert_eq!(healed["result"], "rolled_back", "{healed}");
    assert_eq!(healed["release"], "r1");
    assert_eq!(node.verbs(), ["status", "logs", "restart", "rollback"]);
    let acts = audited(&state, crate::station::node::audit::ACT_ACTION);
    assert!(
        acts.iter().any(|target| target.contains("verb=rollback")),
        "{acts:?}"
    );
    let filed = reports(&state);
    assert_eq!(filed.len(), 1, "{filed:?}");
    assert!(
        filed[0].title.contains("rolled back to r1"),
        "{}",
        filed[0].title
    );
    assert!(filed[0].text.contains("did not check in within 1s"));
    assert_eq!(filed[0].state, ReportState::Closed);
    charges::close_all(&state).await;
}

/// A Station that stays dark through the restart and the rollback leaves an open Report that says
/// so; its later check-in closes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_station_that_stays_dark_keeps_its_report_open_until_it_checks_in() {
    let _only = M_CHARGE.lock().await;
    let (state, m_key, node, _root) = m_heals(
        "g3",
        |state| {
            let mut node = Node::new(state, &[]);
            Arc::get_mut(&mut node).unwrap().no_release_before = true;
            node
        },
        None,
        heal,
    )
    .await;
    headquarters_until(&state, "M heals it", || {
        !answered(&m_key, "station_heal").is_empty()
    })
    .await;
    let healed = data(&answered(&m_key, "station_heal")[0]);
    assert_eq!(healed["result"], "dark", "{healed}");
    assert!(
        healed["why"]
            .as_str()
            .unwrap()
            .contains("no release before r2"),
        "{healed}"
    );
    assert_eq!(node.verbs(), ["status", "logs", "restart", "rollback"]);
    let filed = reports(&state);
    assert_eq!(filed.len(), 1);
    assert_eq!(filed[0].state, ReportState::Open);
    assert!(filed[0].title.contains("is dark and is not healed"));

    // The Station comes back by itself; the next pass of M's charge closes the Report.
    std::thread::sleep(std::time::Duration::from_millis(30));
    state.intake.check_in(DARK, Default::default()).unwrap();
    headquarters_until(&state, "the Report closes", || {
        reports(&state)[0].state == ReportState::Closed
    })
    .await;
    charges::close_all(&state).await;
}

/// A host M cannot reach ends the heal as any other: its end is audited and its Report filed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_that_is_not_reached_ends_the_heal_with_a_report() {
    let _only = M_CHARGE.lock().await;
    let (state, m_key, node, _root) = m_heals(
        "g19",
        |state| {
            let mut node = Node::new(state, &[]);
            Arc::get_mut(&mut node).unwrap().unreachable = true;
            node
        },
        None,
        heal,
    )
    .await;
    headquarters_until(&state, "M heals it", || {
        !answered(&m_key, "station_heal").is_empty()
    })
    .await;
    let healed = data(&answered(&m_key, "station_heal")[0]);
    assert_eq!(healed["result"], "dark", "{healed}");
    assert!(
        healed["why"]
            .as_str()
            .unwrap()
            .contains("the node is not linked"),
        "{healed}"
    );
    assert!(node.verbs().is_empty());
    assert_eq!(audited(&state, "station.heal.begin").len(), 1);
    let ended = audited(&state, "station.heal.end");
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert!(ended[0].contains("dark"), "{ended:?}");
    let filed = reports(&state);
    assert_eq!(filed.len(), 1);
    assert_eq!(filed[0].state, ReportState::Open);
    charges::close_all(&state).await;
}

/// A restart the profile holds for a person ends the heal at a request, and the Report says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_the_profile_holds_ends_the_heal_at_a_request() {
    let _only = M_CHARGE.lock().await;
    let (state, m_key, node, _root) = m_heals(
        "g4",
        |state| Node::new(state, &["restart"]),
        Some(chosen(&["status", "logs"], &RepairFacts::VERBS)),
        heal,
    )
    .await;
    headquarters_until(&state, "M heals it", || {
        !answered(&m_key, "station_heal").is_empty()
    })
    .await;
    let healed = data(&answered(&m_key, "station_heal")[0]);
    assert_eq!(healed["result"], "dark", "{healed}");
    assert!(
        healed["why"]
            .as_str()
            .unwrap()
            .contains("restart waits for a person's decision")
    );
    // The profile takes status and logs and holds restart: the host was asked no further.
    assert_eq!(node.verbs(), ["status", "logs"]);
    let filed = reports(&state);
    assert_eq!(filed.len(), 1);
    assert_eq!(filed[0].state, ReportState::Open);
    charges::close_all(&state).await;
}

/// A heal whose waits outlast the call answers that it goes on, within the time the call has; the
/// next call for that Station reads how that heal ended rather than starting another.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_heal_that_outlasts_its_call_answers_healing_and_the_next_call_reads_its_outcome() {
    let _only = M_CHARGE.lock().await;
    let shared: Arc<std::sync::OnceLock<DaemonState>> = Arc::default();
    let answers: Arc<Mutex<Vec<(String, std::time::Duration)>>> = Arc::default();
    let (slot, said) = (shared.clone(), answers.clone());
    let (state, _m_key, node, _root) = m_heals(
        "g7",
        |state| Node::new(state, &["rollback"]),
        None,
        move |_tools, _key| {
            let state = loop {
                if let Some(state) = slot.get() {
                    break state.clone();
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            };
            let desk =
                crate::station::server::charges::keep::AreaDesk::new(state, ChargeScope::M, "m-g7");
            let pace = (
                std::time::Duration::from_secs(1),
                std::time::Duration::from_millis(20),
            );
            for within in [
                std::time::Duration::from_millis(100),
                std::time::Duration::from_secs(20),
            ] {
                let started = std::time::Instant::now();
                let answer = desk
                    .heal_answering(DARK, "no check-in", pace, within)
                    .unwrap_or_else(|refused| refused);
                said.lock().unwrap().push((answer, started.elapsed()));
            }
        },
    )
    .await;
    shared.set(state.clone()).ok();
    headquarters_until(&state, "M heals it", || answers.lock().unwrap().len() == 2).await;
    let answers = answers.lock().unwrap().clone();
    let first = data(&answers[0].0);
    assert_eq!(first["result"], "healing", "{first}");
    assert!(
        answers[0].1 < std::time::Duration::from_secs(1),
        "the first call answered after {:?}",
        answers[0].1
    );
    let second = data(&answers[1].0);
    assert_eq!(second["result"], "rolled_back", "{second}");
    // One heal ran: the second call read the first heal's outcome.
    assert_eq!(node.verbs(), ["status", "logs", "restart", "rollback"]);
    assert_eq!(audited(&state, "station.heal.begin").len(), 1);
    charges::close_all(&state).await;
}

/// Only M's charge heals a Station.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_station_charge_does_not_heal_another_station() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let state = kit(root.path(), "g5", "stn-g5", ("", true), "");
    charges::tend(&state, true, true).await;
    let desk = crate::station::server::charges::keep::AreaDesk::new(
        state.clone(),
        ChargeScope::Station("stn-g5".to_owned()),
        "sg5",
    );
    let refused = desk.heal_station(DARK, "").unwrap_err();
    assert!(refused.contains("only M's charge"), "{refused}");
    charges::close_all(&state).await;
}

/// When the Headquarters Station dies, the Headquarters lease moves to another Station and M's
/// charge, its lease lapsed, is taken up there: it resumes the Run it had and takes the next turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_charge_moves_to_the_station_that_takes_the_headquarters_lease() {
    let _only = M_CHARGE.lock().await;
    let root = tempfile::tempdir().unwrap();
    let tag = "g6";
    let lease = ("lease = 1\n", true);
    let first = kit(root.path(), tag, "station-a", lease, "");
    let second = kit(root.path(), tag, "station-b", lease, "");
    let ttl = std::time::Duration::from_secs(60);
    assert!(first.intake.elect("station-a", ttl).unwrap());
    assert!(!second.intake.elect("station-b", ttl).unwrap());

    // a is Headquarters and keeps M's charge; b, which is not, does not take it.
    charges::tend(&first, true, true).await;
    wake(&first, "m", "on a");
    headquarters_until(&first, "a turn of M on a", || turns_of(&first, "m") == 1).await;
    let run = first
        .intake
        .charge("m")
        .unwrap()
        .unwrap()
        .provider_id
        .unwrap();
    charges::tend(&second, false, true).await;
    assert!(!second.charges.is_live("m"), "b is not Headquarters");
    // a renews nothing meanwhile, so M's charge lease lapses; b still may not take it, since only
    // the Headquarters Station keeps M's charge.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    charges::tend(&second, false, true).await;
    assert!(
        !second.charges.is_live("m"),
        "a lapsed lease is not b's to take unless b is Headquarters"
    );

    // a dies: it renews nothing, and its Headquarters lease runs out.
    charges::close_all(&first).await;
    assert!(
        first
            .intake
            .elect("station-a", std::time::Duration::from_nanos(1))
            .unwrap()
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while !second.intake.elect("station-b", ttl).unwrap() {
        assert!(Instant::now() < deadline, "b never took the lease");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let lease = second.intake.headquarters().unwrap().unwrap();
    assert_eq!((lease.station(), lease.term()), ("station-b", 2));

    // b, now Headquarters, takes M's charge once a's charge lease lapses, and resumes its Run.
    headquarters_until(&second, "b takes M's charge", || {
        second.charges.is_live("m")
    })
    .await;
    let moved = second.intake.charge("m").unwrap().unwrap();
    assert_eq!((moved.station.as_str(), moved.fence), ("station-b", 2));
    wake(&second, "m", "on b");
    headquarters_until(&second, "a turn of M on b", || turns_of(&second, "m") == 2).await;
    let resumed: Vec<_> = calls(&charges::run_key(&ChargeScope::M))
        .into_iter()
        .filter(|call| call.how == "resume" && call.text.contains("on b"))
        .collect();
    assert_eq!(resumed.len(), 1, "{resumed:?}");
    assert_eq!(resumed[0].run, run, "b resumes the Run a had");

    // a comes back, is not Headquarters, and lets M's charge go.
    assert!(!first.intake.elect("station-a", ttl).unwrap());
    charges::tend(&first, false, true).await;
    assert!(!first.charges.is_live("m"));
    assert_eq!(
        first.intake.charge("m").unwrap().unwrap().station,
        "station-b"
    );
    charges::close_all(&second).await;
    // The Run name of M's charge is the same in every test: leave no resume for one that counts them.
    forget_calls(&charges::run_key(&ChargeScope::M));
}

/// A heal asks the node for `[charges] heal_log_lines` lines, and its Report shows the last
/// `heal_report_lines` of them and how many it left out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_heal_reads_and_reports_the_lines_of_log_the_settings_say() {
    let _only = M_CHARGE.lock().await;
    let (state, m_key, node, _root) = m_heals_with(
        "g8",
        |limits| {
            limits.charges.heal_log_lines = 7;
            limits.charges.heal_report_lines = crate::Limit::at(1);
        },
        |state| Node::new(state, &["restart"]),
        None,
        heal,
    )
    .await;
    headquarters_until(&state, "M heals it", || {
        !answered(&m_key, "station_heal").is_empty()
    })
    .await;
    let asked = node.asked.lock().unwrap().clone();
    let logs = asked.iter().find(|argv| argv[3] == "logs").unwrap();
    assert!(
        logs.iter()
            .any(|argument| argument == "7" || argument.ends_with("=7")),
        "{logs:?}"
    );
    let filed = reports(&state);
    assert!(
        filed[0]
            .text
            .contains("log, last lines (1 before them left out):\nai6: the process was killed"),
        "{}",
        filed[0].text
    );
    assert!(
        !filed[0].text.contains("ai6: starting"),
        "{}",
        filed[0].text
    );
    charges::close_all(&state).await;
}

/// `station_heal` answers after `[charges] heal_answer_wait` while the heal goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_heal_tool_call_waits_as_long_as_the_setting_says() {
    let _only = M_CHARGE.lock().await;
    let (state, m_key, node, _root) = m_heals_with(
        "g9",
        |limits| {
            limits.charges.heal_answer_wait = Seconds(std::time::Duration::from_millis(100));
        },
        |state| Node::new(state, &["rollback"]),
        None,
        heal,
    )
    .await;
    headquarters_until(&state, "the call answers", || {
        !answered(&m_key, "station_heal").is_empty()
    })
    .await;
    let first = data(&answered(&m_key, "station_heal")[0]);
    assert_eq!(first["result"], "healing", "{first}");
    headquarters_until(&state, "the heal ends", || {
        audited(&state, "station.heal.end").len() == 1
    })
    .await;
    assert_eq!(node.verbs(), ["status", "logs", "restart", "rollback"]);
    charges::close_all(&state).await;
}
