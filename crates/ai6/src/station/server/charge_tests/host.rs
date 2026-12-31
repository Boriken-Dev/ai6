//! M repairs another Station's host through its node: reads, restarts, and waits for a person's
//! decision on what the profile holds; no other charge has these tools.

use std::sync::Mutex;

use serde_json::{Value, json};

use super::decides::Tools;
use super::keep::seed_dark;
use super::station::{
    M_CHARGE, acting, answered, call, forget_answers, headquarters_until, heard, kit, names_of,
    station_key,
};
use super::*;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::m::policies::EffectivePolicy;
use crate::directorates::q::transport::{Output, RunSpec};
use crate::directorates::registry::repair_requests::RepairRequestStore as _;
use crate::station::node::host::HostRun;
use crate::station::node::host::tests::{chosen, holding_policy};

/// A host that runs nothing: it records the commands it was asked and answers with `stdout`.
struct Recorded {
    ran: Mutex<Vec<(String, Vec<String>)>>,
    stdout: &'static str,
}

impl Recorded {
    fn new(stdout: &'static str) -> Arc<Self> {
        Arc::new(Self {
            ran: Mutex::default(),
            stdout,
        })
    }

    fn ran(&self) -> Vec<(String, Vec<String>)> {
        self.ran.lock().unwrap().clone()
    }
}

impl HostRun for Recorded {
    fn run(&self, station: &str, spec: &RunSpec) -> Result<Output, String> {
        // Reading a manifest to show the approver is not one of the acts under test.
        if spec.argv.get(3).map(String::as_str) == Some("manifest") {
            let read = crate::station::node::repair::Report::Manifest(
                crate::station::node::repair::ManifestReport {
                    release: "r9".to_owned(),
                    sha256: "ab".repeat(32),
                    files: 1,
                    summary: "release r9; 1 files:\n  cd bin/ai6".to_owned(),
                },
            );
            return Ok(Output {
                code: Some(0),
                stdout: guatiao::Bytes(serde_json::to_vec(&read).unwrap()),
                ..Output::default()
            });
        }
        self.ran
            .lock()
            .unwrap()
            .push((station.to_owned(), spec.argv.clone()));
        Ok(Output {
            code: Some(0),
            stdout: guatiao::Bytes(self.stdout.as_bytes().to_vec()),
            ..Output::default()
        })
    }
}

/// The JSON a fenced tool answer holds.
pub(super) fn data(answer: &str) -> Value {
    let (start, end) = (answer.find('{').unwrap(), answer.rfind('}').unwrap());
    serde_json::from_str(&answer[start..=end]).unwrap_or_else(|error| panic!("{error}: {answer}"))
}

/// M's charge on a Station with a dark Mission: it is woken once for it, and `handle` acts then.
async fn m_acts(
    tag: &str,
    station: &str,
    host: Arc<Recorded>,
    policy: Option<Arc<EffectivePolicy>>,
    handle: impl Fn(&Tools, &str, &DaemonState) + Send + Sync + 'static,
) -> (DaemonState, String, tempfile::TempDir) {
    let root = tempfile::tempdir().unwrap();
    let state = kit(
        root.path(),
        tag,
        station,
        ("stuck_run_lost_after = 0\n", true),
        "",
    );
    state.plugins.set_host_run(host);
    if let Some(policy) = policy {
        state.config.set_effective_policy(policy);
    }
    let m_key = charges::run_key(&ChargeScope::M);
    forget_answers(&m_key);
    let (key, acting_state) = (m_key.clone(), state.clone());
    let done = std::sync::atomic::AtomicBool::new(false);
    acting(m_key.clone(), move |tools, event| {
        if event["kind"] == "stuck" && !done.swap(true, std::sync::atomic::Ordering::SeqCst) {
            handle(tools, &key, &acting_state);
        }
    });
    seed_dark(&state, &names_of(tag), &format!("{tag}-dark"));
    (state, m_key, root)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_reads_a_dark_stations_logs_through_its_node() {
    let _only = M_CHARGE.lock().await;
    let host = Recorded::new("ai6: the check-in failed\nai6: giving up");
    let (state, m_key, _root) = m_acts("h1", "stn-h1", host.clone(), None, |tools, key, _| {
        call(
            tools,
            key,
            "station_logs",
            json!({
                "station": "dark-one", "lines": 5, "unit": "node", "since": 600,
                "contains": "check-in",
            }),
        );
        call(
            tools,
            key,
            "station_host_status",
            json!({"station": "dark-one"}),
        );
    })
    .await;
    headquarters_until(&state, "M reads the log and the status", || {
        !answered(&m_key, "station_host_status").is_empty()
    })
    .await;
    let logs = &answered(&m_key, "station_logs")[0];
    assert!(
        logs.contains("<ai6-data") && logs.contains("giving up"),
        "{logs}"
    );
    assert_eq!(data(logs)["outcome"], "ran");
    let ran = host.ran();
    assert_eq!(ran[0].0, "dark-one");
    assert_eq!(
        ran[0].1,
        [
            "ai6",
            "theater",
            "repair",
            "logs",
            "--lines",
            "5",
            "--unit",
            "node",
            "--since",
            "600",
            "--contains=check-in",
        ]
        .map(str::to_owned)
    );
    assert_eq!(ran[1].1[3], "status");
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_checks_another_station_by_its_check_in_and_its_host() {
    let _only = M_CHARGE.lock().await;
    let host = Recorded::new("policy \"none\": layers install");
    let (state, m_key, _root) = m_acts("h9", "stn-h9", host.clone(), None, |tools, key, state| {
        let check_in = crate::wire::CheckIn {
            build: Some("v0.1.0-3-ga1b2c3d4e5f6".to_owned()),
            degraded: vec![crate::directorates::m::placement::Degradation::new(
                "source-poll",
                "G/tracker",
                "poll failed: 503",
                Vec::new(),
            )],
            ..Default::default()
        };
        state.intake.check_in("other-one", check_in).unwrap();
        for station in ["other-one", "nowhere"] {
            call(tools, key, "station_check", json!({ "station": station }));
        }
    })
    .await;
    headquarters_until(&state, "M checks both", || {
        answered(&m_key, "station_check").len() == 2
    })
    .await;
    let answers = answered(&m_key, "station_check");
    let checked = data(&answers[0]);
    assert_eq!(checked["built"]["commit"], "a1b2c3d4e5f6");
    assert_eq!(checked["health"][0]["reason"], "poll failed: 503");
    assert_eq!(checked["configuration"]["asked"]["outcome"], "ran");
    assert!(answers[1].contains("unknown Station"), "{}", answers[1]);
    let ran = host.ran();
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert_eq!(
        (ran[0].0.as_str(), ran[0].1[3].as_str()),
        ("other-one", "config-check")
    );
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_restarts_a_dark_station_audited_as_charge_m() {
    let _only = M_CHARGE.lock().await;
    let host = Recorded::new("{\"ok\":true}");
    let (state, m_key, _root) = m_acts("h2", "stn-h2", host.clone(), None, |tools, key, _| {
        call(
            tools,
            key,
            "station_repair",
            json!({"station": "dark-one", "verb": "restart", "reason": "no check-in"}),
        );
    })
    .await;
    headquarters_until(&state, "M restarts it", || {
        !answered(&m_key, "station_repair").is_empty()
    })
    .await;
    assert_eq!(
        data(&answered(&m_key, "station_repair")[0])["outcome"],
        "ran"
    );
    assert_eq!(host.ran()[0].1[3], "restart");
    let acts = state
        .intake
        .list_audit_by_action(crate::station::node::audit::ACT_ACTION, 20)
        .unwrap();
    let ours: Vec<_> = acts
        .iter()
        .filter(|record| record.actor == "charge:m")
        .collect();
    assert_eq!(ours.len(), 1, "{acts:?}");
    assert_eq!(ours[0].resource.as_deref(), Some("station:dark-one"));
    assert!(ours[0].target.contains("verb=restart"), "{ours:?}");
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_install_waits_for_a_persons_decision_under_a_profile_that_holds_it() {
    let _only = M_CHARGE.lock().await;
    let host = Recorded::new("{\"ok\":true}");
    let install = |extra: Value| {
        let mut args = json!({
            "station": "dark-one", "verb": "install", "release": "r9",
            "manifest": "/srv/r9.json", "manifest_sha256": "ab".repeat(32),
            "reason": "the fix is in r9",
        });
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        args
    };
    let (state, m_key, _root) = m_acts(
        "h3",
        "stn-h3",
        host.clone(),
        Some(holding_policy()),
        move |tools, key, state| {
            let waiting = call(tools, key, "station_repair", install(json!({})));
            let id = data(&waiting)["request"]["id"].as_str().unwrap().to_owned();
            // A person decides it, as the gateway would.
            state
                .intake
                .decide_repair_request(
                    &id,
                    "person:ana",
                    true,
                    None,
                    crate::station::node::local::unix_now(),
                )
                .unwrap();
            call(
                tools,
                key,
                "station_repair",
                install(json!({"request": id})),
            );
        },
    )
    .await;
    headquarters_until(&state, "M asks twice", || {
        answered(&m_key, "station_repair").len() == 2
    })
    .await;
    let answers = answered(&m_key, "station_repair");
    let waiting = data(&answers[0]);
    assert_eq!(waiting["outcome"], "waiting");
    assert_eq!(waiting["request"]["state"], "pending");
    assert!(
        waiting["rule"]
            .as_str()
            .unwrap()
            .contains("repair.unattended"),
        "{waiting}"
    );
    assert_eq!(data(&answers[1])["outcome"], "ran");
    let ran = host.ran();
    assert_eq!(ran.len(), 1, "only the approved ask ran: {ran:?}");
    assert_eq!(ran[0].1[3], "install");
    charges::close_all(&state).await;
}

/// M's `station_host_exec` on another Station runs unattended under the `default` profile, audited
/// first as `charge:m`; `power` stays a verb the profile holds for a person.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m_runs_a_command_on_another_stations_host_unattended_under_the_default_profile() {
    let _only = M_CHARGE.lock().await;
    let host = Recorded::new("Linux");
    let (state, m_key, _root) = m_acts("h6", "stn-h6", host.clone(), None, |tools, key, _| {
        call(
            tools,
            key,
            "station_host_exec",
            json!({"station": "dark-one", "argv": ["uname", "-a"]}),
        );
    })
    .await;
    headquarters_until(&state, "M runs the command", || {
        !answered(&m_key, "station_host_exec").is_empty()
    })
    .await;
    let answer = &answered(&m_key, "station_host_exec")[0];
    assert_eq!(data(answer)["outcome"], "ran", "{answer}");
    assert_eq!(host.ran()[0].1, ["uname", "-a"].map(str::to_owned));
    let acts = state
        .intake
        .list_audit_by_action(crate::station::node::audit::ACT_ACTION, 20)
        .unwrap();
    assert!(
        acts.iter().any(|record| record.actor == "charge:m"
            && record.resource.as_deref() == Some("station:dark-one")
            && record.target.contains("verb=exec")),
        "the act was audited first: {acts:?}"
    );
    assert!(state.intake.repair_requests().unwrap().is_empty());
    let policy = crate::directorates::m::policies::PolicyLayers::fresh()
        .unwrap()
        .effective()
        .unwrap();
    assert!(matches!(
        policy.judge_station_repair("power").unwrap(),
        crate::directorates::m::policies::RepairWay::Decide(_)
    ));
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_profile_that_refuses_restart_refuses_it_naming_the_rule() {
    let _only = M_CHARGE.lock().await;
    let host = Recorded::new("");
    let profile = chosen(&["status", "logs", "restart"], &["status", "logs"]);
    let (state, m_key, _root) = m_acts(
        "h4",
        "stn-h4",
        host.clone(),
        Some(profile),
        |tools, key, _| {
            call(
                tools,
                key,
                "station_repair",
                json!({"station": "dark-one", "verb": "restart"}),
            );
        },
    )
    .await;
    headquarters_until(&state, "M is refused", || {
        !answered(&m_key, "station_repair").is_empty()
    })
    .await;
    let answer = &answered(&m_key, "station_repair")[0];
    let refused = data(answer);
    assert_eq!(refused["outcome"], "refused");
    let reason = refused["reason"].as_str().unwrap();
    assert!(
        reason.contains("careful") && reason.contains("repair.permitted"),
        "{answer}"
    );
    assert!(host.ran().is_empty());
    charges::close_all(&state).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_station_charge_has_no_host_tools() {
    let _only = M_CHARGE.lock().await;
    let host = Recorded::new("");
    let (state, m_key, _root) = m_acts("h5", "stn-h5", host, None, |_, _, _| {}).await;
    let st_key = station_key("stn-h5");
    acting(st_key.clone(), |_, _| {});
    // A Mission of this Station's own wakes its charge.
    super::keep::seed(&state, &names_of("h5"), "stn-h5", "h5-own", "lost");
    headquarters_until(&state, "both charges are woken", || {
        !heard(&st_key, "stuck").is_empty() && !heard(&m_key, "stuck").is_empty()
    })
    .await;
    let names = |key: &str| super::station::TOOL_NAMES.lock().unwrap()[key].clone();
    for tool in [
        "station_host_status",
        "station_host_exec",
        "station_host_read",
        "station_host_write",
        "station_host_list",
        "station_host_terminal",
        "station_repair",
    ] {
        assert!(names(&m_key).contains(&tool.to_owned()), "M has {tool}");
        assert!(
            !names(&st_key).contains(&tool.to_owned()),
            "a Station's charge has {tool}"
        );
    }
    // A Station's charge acts on its own host and Theaters, never M's: it has the host_* tools
    // and M, who reaches other Stations' hosts instead, has none of them.
    for tool in [
        "host_exec",
        "host_read",
        "host_write",
        "host_list",
        "host_terminal",
    ] {
        assert!(
            names(&st_key).contains(&tool.to_owned()),
            "a Station's charge has no {tool}"
        );
        assert!(!names(&m_key).contains(&tool.to_owned()), "M has {tool}");
    }
    charges::close_all(&state).await;
}
