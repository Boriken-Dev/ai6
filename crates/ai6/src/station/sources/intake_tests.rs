//! A Source's items as Reports for the charge: what is filed and told, what becomes a brief, and
//! that nothing becomes one by itself.

use std::sync::Mutex;

use guatiao::library::ProviderError;

use super::*;
use crate::directorates::m::reports::ReportSettings;
use crate::directorates::registry::reports::{ReportFilter, ReportScope, ReportState};
use crate::directorates::registry::runs::NewRun;
use crate::directorates::registry::source_items::{
    ITEM_KIND, ItemDecision, ItemVerdict, decide_item,
};
use crate::directorates::registry::sources::{SourceBatch, SourceItem};
use crate::directorates::registry::store::FileRegistry;
use crate::directorates::registry::suite::{Store, backend_tests};

/// Serves the items it is set to, every poll.
struct Items(Mutex<Vec<SourceItem>>);

impl Items {
    fn of(items: Vec<SourceItem>) -> Self {
        Self(Mutex::new(items))
    }

    fn set(&self, items: Vec<SourceItem>) {
        *self.0.lock().unwrap() = items;
    }
}

impl Source for Items {
    fn poll(&self, _request: SourcePoll) -> Result<SourceBatch, ProviderError> {
        Ok(SourceBatch {
            items: self.0.lock().unwrap().clone(),
            cursor: None,
            retry_after_secs: None,
        })
    }
}

fn item(id: &str, body: &str) -> SourceItem {
    SourceItem {
        id: id.to_owned(),
        title: format!("Item {id}"),
        body: body.to_owned(),
        url: Some(format!("https://example.invalid/{id}")),
        labels: vec!["bug".to_owned()],
        author: Some("reporter".to_owned()),
        updated: "2026-01-01T00:00:00Z".to_owned(),
        code: None,
        code_tag: None,
        event: None,
    }
}

/// The notices a charge was told, as (instance, body, key).
type Told = Mutex<Vec<(String, String, String)>>;

fn recorder(told: &Told) -> impl Fn(&str, &str, &str) -> Result<(), String> + '_ {
    move |instance, body, key| {
        told.lock()
            .unwrap()
            .push((instance.to_owned(), body.to_owned(), key.to_owned()));
        Ok(())
    }
}

fn poll(registry: &FileRegistry, source: &Items, intake: &Intake<'_>) -> PollSummary {
    poll_source(
        registry,
        "station-a",
        ("G", "github"),
        false,
        source,
        &Reopening::never(),
        intake,
    )
    .unwrap()
}

fn reports(registry: &FileRegistry) -> Vec<Report> {
    registry
        .reports(
            &ReportFilter::all()
                .in_scope(ReportScope::Operation("G".to_owned()))
                .of_kind(ITEM_KIND),
        )
        .unwrap()
}

fn setup() -> SourceSetup {
    SourceSetup::stand_in("github")
}

fn decide(registry: &FileRegistry, report: &str, verdict: ItemVerdict, by: &str) {
    decide_item(
        registry,
        &ItemDecision::new(
            "G",
            report,
            verdict,
            "from the item",
            by,
            unix_seconds() as f64,
        ),
        &ReportSettings::default(),
    )
    .unwrap();
}

#[test]
fn a_new_item_is_a_report_the_charge_is_told_of_and_no_brief_exists() {
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let told = Told::default();
    let notify = recorder(&told);
    let intake = Intake {
        mode: SourceIntake::Charge,
        notify: Some(&notify),
        role: None,
        events: &[],
    };
    let source = Items::of(vec![item("o/r#1", "It fails.")]);

    let summary = poll(&registry, &source, &intake);
    assert_eq!((summary.reported, summary.queued), (1, 0));
    assert!(
        registry.list_new().unwrap().is_empty(),
        "an item queues nothing until it is decided"
    );
    let found = reports(&registry);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].filer.source_key(), "source:github");
    assert!(found[0].untrusted());
    assert_eq!(found[0].text, "It fails.");
    let told_now = told.lock().unwrap().clone();
    assert_eq!(told_now.len(), 1);
    assert_eq!(told_now[0].0, "github");
    let notice: serde_json::Value = serde_json::from_str(&told_now[0].1).unwrap();
    assert_eq!(notice["source_item"]["change"], "new");
    assert_eq!(notice["source_item"]["report"], found[0].id.as_str());
    assert_eq!(notice["source_item"]["item"], "o/r#1");
    assert_eq!(
        notice["source_item"]["url"],
        "https://example.invalid/o/r#1"
    );
}

#[test]
fn a_changed_item_reaches_the_charge_again_and_an_unchanged_one_does_not() {
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let told = Told::default();
    let notify = recorder(&told);
    let intake = Intake {
        mode: SourceIntake::Charge,
        notify: Some(&notify),
        role: None,
        events: &[],
    };
    let source = Items::of(vec![item("o/r#1", "It fails.")]);
    poll(&registry, &source, &intake);
    let unchanged = poll(&registry, &source, &intake);
    assert_eq!((unchanged.reported, unchanged.unchanged), (0, 1));
    assert_eq!(told.lock().unwrap().len(), 1, "unchanged: not told again");

    source.set(vec![item("o/r#1", "It fails on macOS.")]);
    poll(&registry, &source, &intake);
    source.set(vec![item("o/r#1", "It fails on macOS and Windows.")]);
    poll(&registry, &source, &intake);
    poll(&registry, &source, &intake);
    let found = reports(&registry);
    assert_eq!(found.len(), 1, "changed twice is still one Report");
    assert_eq!(found[0].text, "It fails on macOS and Windows.");
    let told_now = told.lock().unwrap().clone();
    assert_eq!(told_now.len(), 3, "told of the new item and of each change");
    let changes: Vec<String> = told_now
        .iter()
        .map(|(_, body, _)| {
            serde_json::from_str::<serde_json::Value>(body).unwrap()["source_item"]["change"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(changes, ["new", "changed", "changed"]);
    let keys: BTreeSet<_> = told_now.iter().map(|(_, _, key)| key.clone()).collect();
    assert_eq!(keys.len(), 3, "each version is its own Cable");
    assert!(registry.list_new().unwrap().is_empty());
}

/// Decides the item Report `report` a `mission`, naming `role` when given.
fn decide_mission(registry: &FileRegistry, report: &str, role: Option<&str>) {
    use crate::directorates::registry::assessments::{Assessment, Context, Verdict, assess};
    let settings = ReportSettings::default();
    let own = ReportScope::Operation("G".to_owned());
    let reads = |scope: &ReportScope| *scope == own;
    assess(
        registry,
        &Assessment::new(
            report,
            Verdict::Mission { mission: None },
            "it is work",
            "charge:operation:G",
            unix_seconds() as f64,
        )
        .role(role),
        &Context::within(&settings, &reads),
    )
    .unwrap();
}

fn queued_role(registry: &FileRegistry, item: &str) -> Option<String> {
    let found: Vec<_> = registry
        .list_new()
        .unwrap()
        .into_iter()
        .filter(|brief| brief.id == item)
        .collect();
    assert_eq!(found.len(), 1, "{item} is queued once: {found:?}");
    found[0].role.clone()
}

#[test]
fn an_assessed_item_queues_with_the_assessments_role_else_the_operations_intake_role() {
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let intake = Intake {
        mode: SourceIntake::Charge,
        notify: None,
        role: Some("analyst"),
        events: &[],
    };
    let source = Items::of(vec![item("o/r#1", "Named."), item("o/r#2", "Not named.")]);
    poll(&registry, &source, &intake);
    let found = reports(&registry);
    let id = |item: &str| {
        found
            .iter()
            .find(|report| report.item.as_ref().is_some_and(|i| i.id == item))
            .unwrap()
            .id
            .clone()
    };
    decide_mission(&registry, &id("o/r#1"), Some("reviewer"));
    decide_mission(&registry, &id("o/r#2"), None);
    poll(&registry, &source, &intake);
    assert_eq!(
        queued_role(&registry, "o/r#1").as_deref(),
        Some("reviewer"),
        "the assessment's role first"
    );
    assert_eq!(
        queued_role(&registry, "o/r#2").as_deref(),
        Some("analyst"),
        "else the Operation's"
    );

    // A role the queued brief has stays over the default, when the item changes.
    source.set(vec![
        item("o/r#1", "Named, and edited."),
        item("o/r#2", "Not named, and edited."),
    ]);
    let other = Intake {
        mode: SourceIntake::Charge,
        notify: None,
        role: Some("someone-else"),
        events: &[],
    };
    poll(&registry, &source, &other);
    assert_eq!(queued_role(&registry, "o/r#1").as_deref(), Some("reviewer"));
    assert_eq!(queued_role(&registry, "o/r#2").as_deref(), Some("analyst"));

    // With neither, the run takes none.
    let plain = Items::of(vec![item("o/r#3", "Neither.")]);
    let bare = Intake::held();
    poll(&registry, &plain, &bare);
    let three = reports(&registry)
        .into_iter()
        .find(|report| report.item.as_ref().is_some_and(|i| i.id == "o/r#3"))
        .unwrap();
    decide_mission(&registry, &three.id, None);
    poll(&registry, &plain, &bare);
    assert_eq!(queued_role(&registry, "o/r#3"), None);
}

#[test]
fn a_duplicate_and_a_no_action_leave_no_brief_and_record_the_decision() {
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let intake = Intake::held();
    let source = Items::of(vec![item("o/r#1", "Same."), item("o/r#2", "Question.")]);
    poll(&registry, &source, &intake);
    let found = reports(&registry);
    let id = |item: &str| {
        found
            .iter()
            .find(|report| report.item.as_ref().is_some_and(|i| i.id == item))
            .unwrap()
            .id
            .clone()
    };
    decide(
        &registry,
        &id("o/r#1"),
        ItemVerdict::Duplicate {
            of: "G-github-o_r_9".to_owned(),
        },
        "charge:operation:G",
    );
    decide(
        &registry,
        &id("o/r#2"),
        ItemVerdict::NoAction,
        "charge:operation:G",
    );
    let polled = setup();
    let queued = settle_items(&registry, "station-a", "G", &[&polled], &Intake::held());
    assert_eq!(queued, 0);
    assert!(
        registry.list_new().unwrap().is_empty(),
        "no Mission, no brief"
    );
    for report in reports(&registry) {
        assert_eq!(report.state, ReportState::Closed);
    }
    let audited = registry
        .audit_records()
        .unwrap()
        .into_iter()
        .filter(|record| record.action == "report.assess")
        .count();
    assert_eq!(audited, 2);
}

#[test]
fn a_mission_decision_is_queued_by_the_desk_and_tied_to_its_report() {
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let told = Told::default();
    let notify = recorder(&told);
    let intake = Intake {
        mode: SourceIntake::Charge,
        notify: Some(&notify),
        role: None,
        events: &[],
    };
    let source = Items::of(vec![item("o/r#1", "It fails.")]);
    poll(&registry, &source, &intake);
    let id = reports(&registry)[0].id.clone();
    decide(&registry, &id, ItemVerdict::Mission, "charge:operation:G");
    assert!(
        registry.list_new().unwrap().is_empty(),
        "deciding records; the Station that polls queues"
    );

    let polled = setup();
    assert_eq!(
        settle_items(&registry, "station-a", "G", &[&polled], &intake),
        1
    );
    let queued = registry.list_new().unwrap();
    assert_eq!(queued.len(), 1);
    assert!(queued[0].body.contains("It fails."));
    let mission = registry
        .resolve_mission(queued[0].shown_handle().as_str())
        .unwrap()
        .unwrap()
        .mission_id;
    let report = registry.report(&id).unwrap().unwrap();
    assert!(report.about_mission(&mission), "{:?}", report.links);
    assert_eq!(report.state, ReportState::Assessed);
    let links = registry.issue_links(&mission).unwrap();
    assert!(
        links
            .iter()
            .any(|link| link.tracker == "github" && link.item == "o/r#1"),
        "the Mission is linked to the item"
    );
    // Nothing more to queue; a second pass changes nothing.
    assert_eq!(
        settle_items(&registry, "station-a", "G", &[&polled], &intake),
        0
    );

    // The item changes while its brief waits: the brief is amended, the charge told.
    source.set(vec![item("o/r#1", "It fails on macOS.")]);
    let changed = poll(&registry, &source, &intake);
    assert_eq!(changed.updated, 1);
    assert!(registry.list_new().unwrap()[0].body.contains("on macOS"));
    assert_eq!(reports(&registry).len(), 1);
    let told_now = told.lock().unwrap().clone();
    assert!(told_now.last().unwrap().1.contains("\"changed\""));
}

#[test]
fn with_no_charge_the_items_wait_and_a_persons_decision_applies() {
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let intake = Intake::held();
    let source = Items::of(vec![item("o/r#1", "It fails.")]);
    poll(&registry, &source, &intake);
    poll(&registry, &source, &intake);
    let polled = setup();
    assert_eq!(
        settle_items(&registry, "station-a", "G", &[&polled], &intake),
        0
    );
    assert!(
        registry.list_new().unwrap().is_empty(),
        "nothing becomes a Mission by itself"
    );
    let open = reports(&registry);
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].state, ReportState::Open);

    decide(&registry, &open[0].id, ItemVerdict::Mission, "person-1");
    assert_eq!(
        settle_items(&registry, "station-a", "G", &[&polled], &intake),
        1
    );
    assert_eq!(registry.list_new().unwrap().len(), 1);
    let audit = registry
        .audit_records()
        .unwrap()
        .into_iter()
        .find(|record| record.action == "report.assess")
        .unwrap();
    assert_eq!(audit.actor, "person-1");
}

#[test]
fn a_deferred_item_is_told_to_the_charge_again_when_it_is_due() {
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let told = Told::default();
    let notify = recorder(&told);
    let intake = Intake {
        mode: SourceIntake::Charge,
        notify: Some(&notify),
        role: None,
        events: &[],
    };
    let source = Items::of(vec![item("o/r#1", "After the release.")]);
    poll(&registry, &source, &intake);
    let id = reports(&registry)[0].id.clone();
    // Decided a while ago for a time that has since passed; the clock is not waited on.
    let then = unix_seconds() as f64 - 100.0;
    decide_item(
        &registry,
        &ItemDecision::new(
            "G",
            &id,
            ItemVerdict::Later { until: then + 50.0 },
            "after the release",
            "charge:operation:G",
            then,
        ),
        &ReportSettings::default(),
    )
    .unwrap();
    assert!(told.lock().unwrap().len() == 1, "deciding tells nobody");
    let polled = setup();
    settle_items(&registry, "station-a", "G", &[&polled], &intake);
    let told_now = told.lock().unwrap().clone();
    assert_eq!(told_now.len(), 2);
    assert!(told_now[1].1.contains("\"due\""), "{}", told_now[1].1);
    assert_eq!(
        registry.report(&id).unwrap().unwrap().state,
        ReportState::Open
    );
}

#[test]
fn a_direct_intake_is_a_reported_non_default_and_a_charge_one_is_not() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("operations.toml"),
        "[operation.G]\nintake = \"direct\"\nsources = { fake = { ids = [] } }\n\
         [operation.H]\nsources = { fake = { ids = [] } }\n\
         [operation.I]\nintake = \"direct\"\n",
    )
    .unwrap();
    let roster = Roster::read_dir(dir.path()).unwrap();
    assert_eq!(roster.operation("H").unwrap().intake, SourceIntake::Charge);
    let notices = intake_non_defaults(&roster);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].path, "intake");
    assert_eq!(notices[0].scope.as_deref(), Some("Operation \"G\""));
    assert_eq!(notices[0].value.as_deref(), Some("\"direct\""));
}

#[test]
fn a_poll_that_cannot_deliver_an_item_fails_at_deliver_and_keeps_its_cursor() {
    /// Serves one item and a cursor past it.
    struct Cursored;
    impl Source for Cursored {
        fn poll(&self, _request: SourcePoll) -> Result<SourceBatch, ProviderError> {
            Ok(SourceBatch {
                items: vec![item("o/r#1", "Fine.")],
                cursor: Some("2026-02-02T00:00:00Z".to_owned()),
                retry_after_secs: None,
            })
        }
    }
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let poll = || {
        poll_source(
            &registry,
            "station-a",
            ("G", "github"),
            false,
            &Cursored,
            &Reopening::never(),
            &Intake::direct(),
        )
    };
    poll().unwrap();
    assert!(registry.source_cursor("G", "github").unwrap().is_some());
    // The queued brief becomes unreadable (a directory where its file was), so the Registry
    // cannot take the item again.
    let queued = registry.list_new().unwrap();
    let path = state
        .path()
        .join("new")
        .join(format!("{}.json", queued[0].key()));
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    registry
        .set_source_cursor("G", "github", "2026-01-01T00:00:00Z")
        .unwrap();

    let failure = poll().unwrap_err();
    assert_eq!(failure.step, PollStep::Deliver, "{failure}");
    assert!(failure.error.contains("o/r#1"), "{failure}");
    assert_eq!(
        registry.source_cursor("G", "github").unwrap().as_deref(),
        Some("2026-01-01T00:00:00Z"),
        "the cursor does not pass an item that was not taken"
    );
}

/// Queues `item` (an item with a label), claims its brief and finishes it as `ok` says; the
/// brief's state is then `done` or `failed`.
fn run_to_the_end(registry: &dyn RegistryBackend, ok: bool) {
    let lease = registry
        .claim_with_lease(
            None,
            "station-a",
            crate::DEFAULT_LEASE,
            crate::LeaseMeta::default(),
        )
        .unwrap()
        .expect("the item's brief is queued");
    let brief = registry.read_claimed(lease.key()).unwrap().unwrap();
    registry
        .finish(&brief, &crate::MissionOutcome::bare(ok), ok, None, None)
        .unwrap();
}

fn poll_with(registry: &dyn RegistryBackend, source: &Items, retakes: u64) -> PollSummary {
    poll_source(
        registry,
        "station-a",
        ("G", "github"),
        false,
        source,
        &Reopening {
            retakes,
            ..Reopening::never()
        },
        &Intake::direct(),
    )
    .unwrap()
}

#[test]
fn a_failed_mission_of_a_still_labeled_item_is_queued_again_within_its_retakes() {
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let source = Items::of(vec![item("o/r#1", "Fix it.")]);
    assert_eq!(poll_with(&registry, &source, 1).queued, 1);
    run_to_the_end(&registry, false);

    // The item still reads the same, with its label: the failed Mission is taken again once.
    let again = poll_with(&registry, &source, 1);
    assert_eq!((again.reopened, again.skipped), (1, 0), "{again:?}");
    assert_eq!(registry.list_new().unwrap().len(), 1);
    run_to_the_end(&registry, false);

    // That was the one retake: the item stays failed.
    let stays = poll_with(&registry, &source, 1);
    assert_eq!((stays.reopened, stays.skipped), (0, 1), "{stays:?}");
    assert!(registry.list_new().unwrap().is_empty());

    // An operator who raises the count gets another.
    let more = poll_with(&registry, &source, 2);
    assert_eq!(more.reopened, 1, "{more:?}");
}

#[test]
fn retakes_zero_leaves_a_failed_item_failed() {
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let source = Items::of(vec![item("o/r#1", "Fix it.")]);
    poll_with(&registry, &source, 0);
    run_to_the_end(&registry, false);
    let summary = poll_with(&registry, &source, 0);
    assert_eq!((summary.reopened, summary.skipped), (0, 1));
    assert!(registry.list_new().unwrap().is_empty());
}

#[test]
fn a_done_mission_is_not_retaken() {
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let source = Items::of(vec![item("o/r#1", "Fix it.")]);
    poll_with(&registry, &source, 5);
    run_to_the_end(&registry, true);
    let summary = poll_with(&registry, &source, 5);
    assert_eq!((summary.reopened, summary.skipped), (0, 1));
    assert!(registry.list_new().unwrap().is_empty());
}

backend_tests!(an_operator_retake_requeues_once_per_failed_run);

/// Opens the `number`th Run of `mission` (`run-<number>`) and fails the Mission's brief; the
/// Run's ID.
fn fail_after_run(registry: &dyn RegistryBackend, mission: &str, number: u32) -> String {
    let run = NewRun::builder(format!("run-{number}"), mission, "station-a")
        .operation("G")
        .number(number, (number > 1).then(|| format!("run-{}", number - 1)))
        .build();
    let opened = registry
        .open_run(run, std::time::Duration::from_secs(60))
        .unwrap();
    run_to_the_end(registry, false);
    opened.id
}

/// A Mission a Source queued in Operation `G` whose first Run failed: its key and that Run's ID.
pub(crate) fn failed_source_mission(registry: &dyn RegistryBackend) -> (String, String) {
    let source = Items::of(vec![item("o/r#1", "Fix it.")]);
    assert_eq!(poll_with(registry, &source, 0).queued, 1);
    let key = registry.list_new().unwrap()[0].key();
    let run = fail_after_run(registry, &key, 1);
    (key, run)
}

fn retaken(registry: &dyn RegistryBackend, mission: &str, by: &str) -> Result<(), String> {
    retaken_run(registry, mission, by, None)
}

fn retaken_run(
    registry: &dyn RegistryBackend,
    mission: &str,
    by: &str,
    run: Option<&str>,
) -> Result<(), String> {
    let ask = RetakeAsk {
        by,
        actor: &format!("{by} via key k1"),
        station: "station-a",
        run,
    };
    retake_by_operator(registry, "G", mission, &ask, false)
}

fn an_operator_retake_requeues_once_per_failed_run(store: &dyn Store) {
    let handle = store.handle();
    let registry: &dyn RegistryBackend = handle.as_ref();
    let source = Items::of(vec![item("o/r#1", "Fix it.")]);
    // The Source never retakes by itself here, so every retake below is an operator's.
    assert_eq!(poll_with(registry, &source, 0).queued, 1);
    let key = registry.list_new().unwrap()[0].key();
    let filed = |key: &str| registry.filed_brief(key).unwrap().unwrap();

    // A Mission that has not run is not retaken.
    let early = retaken(registry, &key, "ada").unwrap_err();
    assert!(early.contains("no Run"), "{early}");

    let first_run = fail_after_run(registry, &key, 1);
    retaken(registry, &key, "ada").unwrap();
    assert_eq!(registry.list_new().unwrap().len(), 1, "queued once");
    let marked = filed(&key).brief.data;
    let first = marked.operator_retakes.unwrap();
    assert_eq!(
        (first.count, first.last.run.as_str()),
        (1, first_run.as_str())
    );
    assert_eq!(first.last.by, "ada");
    assert_eq!(
        marked.retakes, None,
        "an operator retake is not the Source's own"
    );
    let audited: Vec<_> = registry
        .list_audit(100)
        .unwrap()
        .into_iter()
        .filter(|record| record.action == "mission.retaken")
        .collect();
    assert_eq!(audited.len(), 1);
    assert_eq!(audited[0].actor, "ada via key k1");
    assert_eq!(
        audited[0].resource.as_deref(),
        Some("station:station-a"),
        "the row names the Station that acted"
    );

    // The same failed Run again, by someone else or the same person, is refused naming the first.
    for by in ["grace", "ada"] {
        let refused = retaken(registry, &key, by).unwrap_err();
        assert!(
            refused.contains(&first_run) && refused.contains("already retaken by ada"),
            "{refused}"
        );
    }
    assert_eq!(registry.list_new().unwrap().len(), 1, "still queued once");

    // The retaken Mission fails in its next Run: that Run may be retaken, once, however many
    // ask at once.
    let second_run = fail_after_run(registry, &key, 2);
    // An ask for the first Run that arrives only now is not one for the second.
    assert_eq!(
        retaken_run(registry, &key, "grace", Some(&first_run)).unwrap_err(),
        crate::wire::controls::ENDED_RUN
    );
    assert!(registry.list_new().unwrap().is_empty());
    let (other, third) = (store.handle(), store.handle());
    let answers: Vec<Result<(), String>> = std::thread::scope(|scope| {
        let asking = [(other, "ada"), (third, "grace")]
            .into_iter()
            .map(|(registry, by)| {
                let key = key.clone();
                let run = second_run.clone();
                scope.spawn(move || retaken_run(registry.as_ref(), &key, by, Some(&run)))
            })
            .collect::<Vec<_>>();
        asking
            .into_iter()
            .map(|asking| asking.join().unwrap())
            .collect()
    });
    let made = answers.iter().filter(|answer| answer.is_ok()).count();
    assert_eq!(
        made, 1,
        "exactly one of two asks at once retakes: {answers:?}"
    );
    let refused = answers
        .iter()
        .find_map(|answer| answer.as_ref().err())
        .unwrap();
    assert!(
        refused.contains(&second_run) && refused.contains("already retaken by"),
        "{refused}"
    );
    assert_eq!(registry.list_new().unwrap().len(), 1);
    let second = filed(&key).brief.data.operator_retakes.unwrap();
    assert_eq!(
        (second.count, second.last.run.as_str()),
        (2, second_run.as_str())
    );

    // The Source's own retakes are counted apart: its one is still there to take, and the
    // operator's count survives it.
    fail_after_run(registry, &key, 3);
    let automatic = poll_with(registry, &source, 1);
    assert_eq!(automatic.reopened, 1, "{automatic:?}");
    let after = filed(&key).brief.data;
    assert_eq!(after.retakes, Some(1));
    assert_eq!(after.operator_retakes.map(|retakes| retakes.count), Some(2));
}

/// A notifier that fails while `healthy` is clear, as a charge no Agent can receive for does.
fn flaky<'a>(
    healthy: &'a std::sync::atomic::AtomicBool,
    told: &'a Told,
) -> impl Fn(&str, &str, &str) -> Result<(), String> + 'a {
    move |instance, body, key| {
        if !healthy.load(std::sync::atomic::Ordering::Acquire) {
            return Err("no charge Agent may receive it".to_owned());
        }
        told.lock()
            .unwrap()
            .push((instance.to_owned(), body.to_owned(), key.to_owned()));
        Ok(())
    }
}

#[test]
fn an_item_whose_notice_failed_is_told_again_on_the_next_tick_and_only_once() {
    use crate::bounds::TimeLimit;
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let healthy = std::sync::atomic::AtomicBool::new(false);
    let told = Told::default();
    let notify = flaky(&healthy, &told);
    let intake = Intake {
        mode: SourceIntake::Charge,
        notify: Some(&notify),
        role: None,
        events: &[],
    };
    let source = Items::of(vec![item("o/r#1", "It fails.")]);
    poll(&registry, &source, &intake);
    assert!(told.lock().unwrap().is_empty());
    let found = reports(&registry);
    assert!(found[0].untold.is_some(), "the failure is on the Report");
    assert!(
        found[0]
            .untold_reason
            .as_deref()
            .is_some_and(|why| why.contains("no charge Agent")),
        "{:?}",
        found[0].untold_reason
    );

    // A tick while it is still unavailable tries again and keeps it untold.
    let later = unix_seconds() as f64 + 5.0;
    let every = TimeLimit::secs(1);
    assert_eq!(retell_untold(&registry, "G", &intake, every, later), 1);
    assert!(reports(&registry)[0].untold.is_some());
    assert!(told.lock().unwrap().is_empty());

    // The charge becomes available: the next tick tells it, once, and clears the mark.
    healthy.store(true, std::sync::atomic::Ordering::Release);
    assert_eq!(
        retell_untold(&registry, "G", &intake, every, later + 5.0),
        1
    );
    assert_eq!(told.lock().unwrap().len(), 1);
    assert_eq!(reports(&registry)[0].untold, None);
    assert_eq!(reports(&registry)[0].untold_reason, None);
    assert_eq!(
        retell_untold(&registry, "G", &intake, every, later + 10.0),
        0
    );
    assert_eq!(told.lock().unwrap().len(), 1, "told only once");
}

#[test]
fn a_retry_untold_every_of_none_leaves_the_failed_notice_for_the_next_change() {
    use crate::bounds::TimeLimit;
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let healthy = std::sync::atomic::AtomicBool::new(false);
    let told = Told::default();
    let notify = flaky(&healthy, &told);
    let intake = Intake {
        mode: SourceIntake::Charge,
        notify: Some(&notify),
        role: None,
        events: &[],
    };
    let source = Items::of(vec![item("o/r#1", "It fails.")]);
    poll(&registry, &source, &intake);
    healthy.store(true, std::sync::atomic::Ordering::Release);
    let later = unix_seconds() as f64 + 600.0;
    assert_eq!(
        retell_untold(&registry, "G", &intake, TimeLimit::UNBOUNDED, later),
        0
    );
    assert!(told.lock().unwrap().is_empty(), "nothing retried");
    assert!(reports(&registry)[0].untold.is_some());

    // A change to the item is told, and that clears the mark.
    source.set(vec![item("o/r#1", "It fails on macOS.")]);
    poll(&registry, &source, &intake);
    assert_eq!(told.lock().unwrap().len(), 1);
    assert_eq!(reports(&registry)[0].untold, None);
}

/// Polls `item` as a charge's `mission` decision, queues it, runs its Mission to a failure and
/// deletes it, and returns the Mission's key and its Report's ID.
fn retire(registry: &FileRegistry, source: &Items, intake: &Intake<'_>) -> (String, String) {
    poll(registry, source, intake);
    let id = reports(registry)[0].id.clone();
    decide(registry, &id, ItemVerdict::Mission, "charge:operation:G");
    assert_eq!(
        settle_items(registry, "station-a", "G", &[&setup()], intake),
        1
    );
    let key = registry.list_new().unwrap()[0].key();
    run_to_the_end(registry, false);
    registry.delete_mission(&key, None).unwrap();
    (key, id)
}

#[test]
fn a_follow_up_of_a_retired_item_gets_a_new_key() {
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let intake = Intake {
        mode: SourceIntake::Charge,
        notify: None,
        role: None,
        events: &[],
    };
    let source = Items::of(vec![item("o/r#1", "It fails.")]);
    let (key, report) = retire(&registry, &source, &intake);

    // The item changes after its Mission was deleted: that is said, once, and nothing is queued.
    source.set(vec![item("o/r#1", "It fails again.")]);
    for _ in 0..2 {
        let polled = poll(&registry, &source, &intake);
        assert_eq!((polled.retired, polled.queued, polled.reopened), (1, 0, 0));
    }
    assert!(registry.list_new().unwrap().is_empty());
    let marks = |registry: &FileRegistry| {
        registry
            .report(&report)
            .unwrap()
            .unwrap()
            .links
            .iter()
            .filter(|link| link.id == format!("retired:{key}"))
            .count()
    };
    assert_eq!(marks(&registry), 1, "the Report says it, once");

    // A follow-up is a Mission of its own on the say of someone, and never the deleted one.
    let changed = item("o/r#1", "It fails again.");
    let ids = ("G", "github");
    let new =
        source_items::follow_up_retired(&registry, "station-a", ids, &changed, "person-1").unwrap();
    assert_ne!(new, key);
    let queued = registry.list_new().unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].key(), new);
    assert!(
        queued[0].shown_handle().ends_with("-2"),
        "{}",
        queued[0].shown_handle()
    );
    assert!(registry.mission_deleted(&key).unwrap());
    assert!(registry.filed_brief(&key).unwrap().is_none());
    assert!(
        registry
            .report(&report)
            .unwrap()
            .unwrap()
            .about_mission(&new)
    );
    assert!(
        registry
            .audit_records()
            .unwrap()
            .iter()
            .any(|record| record.action == "mission.followed_up"
                && record.actor == "person-1"
                && record.target.starts_with(&new)),
    );
    let polled = poll(&registry, &source, &intake);
    assert_eq!(polled.retired, 1, "the tombstone is not revived");

    // Only a deleted Mission is followed up this way.
    let live = item("o/r#2", "Another.");
    let error = source_items::follow_up_retired(&registry, "station-a", ids, &live, "person-1")
        .unwrap_err();
    assert!(
        error.to_string().contains("no Mission to follow up"),
        "{error}"
    );
}

#[test]
fn a_decided_item_whose_mission_was_deleted_is_not_claimed_as_dispatched() {
    let state = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(state.path());
    let intake = Intake {
        mode: SourceIntake::Charge,
        notify: None,
        role: None,
        events: &[],
    };
    let second = item("o/r#2", "It fails.");
    let source = Items::of(vec![second.clone()]);
    poll(&registry, &source, &intake);
    let report = reports(&registry)[0].id.clone();
    decide(
        &registry,
        &report,
        ItemVerdict::Mission,
        "charge:operation:G",
    );
    // The item's Mission was made and deleted before the desk got to the decision.
    registry
        .ingest_source_item_as("G", "github", &second, "station-a", IntakeRoles::default())
        .unwrap();
    run_to_the_end(&registry, false);
    let key = registry
        .entered_mission_id(&crate::directorates::registry::sources::source_entry(
            "G", "github", &second,
        ))
        .unwrap()
        .unwrap();
    registry.delete_mission(&key, None).unwrap();

    assert_eq!(
        settle_items(&registry, "station-a", "G", &[&setup()], &intake),
        0
    );
    let waiting = source_items::awaiting_queue(&registry, "G").unwrap();
    assert_eq!(
        waiting.len(),
        1,
        "no Mission is claimed for it: {waiting:?}"
    );
    assert!(!waiting[0].about_mission(&key));
    assert!(
        waiting[0]
            .links
            .iter()
            .any(|link| link.id == format!("retired:{key}"))
    );
}
