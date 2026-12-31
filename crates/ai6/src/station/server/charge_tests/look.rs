//! A charge finds out why something fails from its tools alone: `station_check` names what fails and
//! `station_logs` reads what the Station's service wrote about it.

use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use super::host::data;
use super::station::{acting, answered, call, forget_answers, kit, station_key, wake};
use super::*;
use crate::directorates::q::transport::{Output, RunSpec};
use crate::directorates::registry::reports::{ReportFilter, ReportScope};
use crate::directorates::registry::sources::SourceBatch;
use crate::station::limits::NodeLimits;
use crate::station::node::host::{HostRun, LogRead};
use crate::station::node::repair::{CheckRun, LogText, ServiceControl};
use crate::station::sources::SourceDesk;
use crate::{Source, SourcePoll};

/// What the tracker refuses every poll with.
const REASON: &str = "401: the token of bot-7 expired";

/// What the Station's service wrote.
const JOURNAL: &str = "ai6: Station started\n\
                       ai6: Source R7/tracker: 401: the token of bot-7 expired\n\
                       ai6: checked in";

struct Refusing;

impl Source for Refusing {
    fn poll(&self, _request: SourcePoll) -> Result<SourceBatch, ProviderError> {
        Err(ProviderError::new(
            guatiao::Status::GUATIAO_ERR_UNSUPPORTED,
            REASON,
        ))
    }
}

/// This Station's own host: its service manager answers from `JOURNAL`.
struct Own;

impl HostRun for Own {
    fn run(&self, station: &str, _spec: &RunSpec) -> Result<Output, String> {
        Err(format!("no command runs on {station} here"))
    }

    fn own_service(&self, _limits: &NodeLimits) -> Arc<dyn ServiceControl> {
        Arc::new(Self)
    }
}

impl ServiceControl for Own {
    fn restart(&self, _unit: &str) -> Result<(), String> {
        Err("not asked for here".to_owned())
    }

    fn restart_after_answer(&self, _unit: &str) -> Result<(), String> {
        Err("not asked for here".to_owned())
    }

    fn active(&self, _unit: &str) -> Result<bool, String> {
        Ok(true)
    }

    fn logs(&self, _unit: &str, read: &LogRead) -> Result<LogText, String> {
        let text = read.contains.clone().unwrap_or_default();
        let lines: Vec<&str> = JOURNAL
            .lines()
            .filter(|line| line.contains(&text))
            .collect();
        Ok(LogText::new(lines.join("\n")))
    }

    fn config_check(&self, _binary: &Path) -> Result<CheckRun, String> {
        Err("not asked for here".to_owned())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_finds_the_reason_of_a_failing_source_from_its_tools_alone() {
    let root = tempfile::tempdir().unwrap();
    let (tag, station) = ("r7", "stn-r7");
    let sources = "sources = { tracker = { provider = \"tracker\", interval_secs = 3600 } }\n";
    let state = kit(root.path(), tag, station, ("", false), sources);
    state.plugins.set_host_run(Arc::new(Own));
    let polled = state.clone();
    tokio::task::spawn_blocking(move || {
        let desk = SourceDesk::new("test", Default::default()).board(polled.charges.polls.clone());
        let build = |_: &str,
                     _: &crate::station::sources::SourceSettings|
         -> Result<Box<dyn Source>, String> { Ok(Box::new(Refusing)) };
        let no_tracker =
            |_: &str, _: &crate::station::sources::SourceSettings| Err("no tracker".to_owned());
        desk.run_with(&polled.roster, polled.intake.as_ref(), &build, &no_tracker);
    })
    .await
    .unwrap();

    let key = station_key(station);
    forget_answers(&key);
    let charge = key.clone();
    acting(key.clone(), move |tools, event| {
        if event["kind"] != "control" {
            return;
        }
        // It is told only that nothing arrives, and names no Source of its own knowledge.
        let checked = data(&call(tools, &charge, "station_check", json!({})));
        let failing = checked["sources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|source| source["state"] == "failed")
            .unwrap_or_else(|| panic!("no Source fails: {checked}"));
        let name = failing["source"].as_str().unwrap();
        let log = data(&call(
            tools,
            &charge,
            "station_logs",
            json!({ "contains": name, "since": 3600 }),
        ));
        call(
            tools,
            &charge,
            "notify_person",
            json!({
                "title": format!("Source {name} brings nothing"),
                "text": format!("{}\n\nIts log: {}", failing["failed"]["error"], log["text"]),
            }),
        );
        // Another Station is not its to look at.
        call(
            tools,
            &charge,
            "station_logs",
            json!({ "station": "elsewhere" }),
        );
    });
    charges::tend(&state, false, true).await;
    wake(
        &state,
        &format!("station:{station}"),
        "no new issue has arrived",
    );
    tend_until(&state, "the charge tells a person why", || {
        answered(&key, "station_logs").len() == 2
    })
    .await;

    let reports = state
        .intake
        .reports(&ReportFilter::all().in_scope(ReportScope::Station(station.to_owned())))
        .unwrap();
    let told = format!("{reports:?}");
    assert!(
        told.contains("R7/tracker") && told.contains(REASON),
        "{told}"
    );

    let checked = data(&answered(&key, "station_check")[0]);
    assert_eq!(checked["built"]["build"], env!("AI6_BUILD"));
    assert!(
        checked["health"]
            .as_array()
            .unwrap()
            .iter()
            .any(|found| found["kind"] == "source-poll"),
        "{checked}"
    );
    assert!(
        checked["libraries"]["providers"].is_array(),
        "it lists what is loaded: {checked}"
    );
    let logs = answered(&key, "station_logs");
    let read: Value = data(&logs[0]);
    assert_eq!(read["text"].as_str().unwrap().lines().count(), 1, "{read}");
    assert!(logs[1].contains("only M's charge"), "{}", logs[1]);

    // The reading is in the audit log, as every act on a host is; the refused one never ran.
    let acts = state
        .intake
        .list_audit_by_action(crate::station::node::audit::ACT_ACTION, 20)
        .unwrap();
    assert_eq!(acts.len(), 1, "{acts:?}");
    assert_eq!(acts[0].actor, format!("charge:station:{station}"));
    assert!(acts[0].target.contains("verb=logs"), "{acts:?}");
    charges::close_all(&state).await;
}
