//! Who decides a green ink request: the Operation's charge by default, a person where the
//! Operation or the profile in use asks for one, and what an expired request does.

use std::path::Path;
use std::sync::Arc;

use super::*;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::m::policies::{PoliciesRecord, PolicyLayers};
use crate::directorates::m::roster::Roster;
use crate::directorates::registry::approvals::{
    ApprovalRequest, ApprovalStatus, Decision, OnExpiry,
};
use crate::station::server::green_ink::{Asked, Desk};
use crate::station::server::tests::test_state;
use crate::{ActionScope, MissionId, RunId};

const AGENTS: &str = "[agent.007]\nhandler = \"mock-recorder\"\nclearance = \"field\"\n\
     [agent.chief]\nhandler = \"mock-recorder\"\nclearance = \"00\"\n";
const CHARGE: &str = "[charge.\"operation:G\"]\nagent = \"chief\"\n";

/// A Station under `profile` whose Operation `G` has `settings` and, when `charge`, a charge.
fn station(root: &Path, settings: &str, profile: &str, charge: bool) -> DaemonState {
    let mut state = test_state(root, &format!("clearance = \"00\"\n{settings}"), AGENTS);
    if charge {
        std::fs::write(root.join("charges.toml"), CHARGE).unwrap();
        state.roster = Arc::new(Roster::read_dir(root).unwrap());
    }
    state.config.use_policy(
        PolicyLayers::fresh()
            .unwrap()
            .with_record(PoliciesRecord {
                using: profile.to_owned(),
                ..PoliciesRecord::default()
            })
            .unwrap()
            .effective()
            .unwrap(),
    );
    state
}

fn asked(kind: &str, target: &str) -> Asked {
    Asked {
        operation: "G".to_owned(),
        mission: "mission-1".to_owned(),
        run: "provider-id-direct".to_owned(),
        agent: "007".to_owned(),
        kind: kind.to_owned(),
        target: target.to_owned(),
        reason: "the checks are green".to_owned(),
        links: Vec::new(),
        options: Vec::new(),
        form: None,
        recommended: None,
        on_expiry: None,
        idempotency_key: format!("{kind}-{target}"),
        exposed: false,
    }
}

/// The pending request an Agent's step of `kind` files.
fn filed(state: &DaemonState, kind: &str, target: &str) -> ApprovalRequest {
    filed_by(state, "mission-1", kind, target)
}

/// As [`filed`], for the Mission `mission`: a Mission has one open request at a time.
fn filed_by(state: &DaemonState, mission: &str, kind: &str, target: &str) -> ApprovalRequest {
    let mut step = asked(kind, target);
    step.mission = mission.to_owned();
    let answer = Desk::new(state.clone()).request(step).unwrap();
    assert_eq!(answer.status, "pending", "{kind} {target}");
    let id = answer.request_id.expect("a request was filed");
    match state
        .intake
        .approval("G", &id, state.clock.now() as f64)
        .unwrap()
    {
        Some(ApprovalStatus::Pending(request)) => request,
        other => panic!("{other:?}"),
    }
}

fn charge_desk(state: &DaemonState) -> DecisionDesk {
    DecisionDesk::new(
        state.clone(),
        "G".to_owned(),
        "chief".to_owned(),
        "charge--operation-G".to_owned(),
    )
}

#[test]
fn a_request_goes_to_the_operations_charge_unless_the_profile_or_the_operation_asks_for_a_person() {
    let person_release = "[operation.G.green_ink]\nperson = [\"release\"]\n";
    for (profile, settings, charge, kind, target, by_charge) in [
        ("default", "", true, "merge", "PR 7", true),
        ("open", "", true, "merge", "PR 7", true),
        // Today's behaviour: every request waits for a person.
        ("attended", "", true, "merge", "PR 7", false),
        // The Operation asks a person for releases, and only for them.
        (
            "default",
            person_release,
            true,
            "release",
            "tag v1.2.0",
            false,
        ),
        ("default", person_release, true, "merge", "PR 7", true),
        // An account change is a person's, and an Operation with no charge has no one else.
        ("default", "", true, "clearance", "007 to 00", false),
        ("default", "", false, "merge", "PR 7", false),
    ] {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), settings, profile, charge);
        let request = filed(&state, kind, target);
        assert_eq!(request.charge, by_charge, "{profile} {kind} {settings:?}");
    }
}

#[test]
fn the_charge_approves_a_merge_with_no_person_and_it_is_audited_and_a_person_kind_is_not_its_to_decide()
 {
    let root = tempfile::tempdir().unwrap();
    let state = station(
        root.path(),
        "[operation.G.green_ink]\nperson = [\"release\"]\n",
        "default",
        true,
    );
    let merge = filed(&state, "merge", "PR 7");
    let release = filed_by(&state, "mission-2", "release", "tag v1.2.0");
    let desk = charge_desk(&state);

    // A decision needs its reason, and a request for a person is not the charge's.
    assert!(
        desk.decide_green_ink(&merge.id, 1, "approve", " ", None)
            .is_err()
    );
    let refused = desk
        .decide_green_ink(&release.id, 1, "approve", "it looks fine", None)
        .unwrap_err();
    assert!(refused.contains("waits for a person"), "{refused}");

    desk.decide_green_ink(&merge.id, 1, "approve", "the diff matches the brief", None)
        .unwrap();
    let Some(ApprovalStatus::Decided(approval)) = state
        .intake
        .approval("G", &merge.id, state.clock.now() as f64)
        .unwrap()
    else {
        panic!("the merge is decided")
    };
    assert_eq!(approval.decision, Decision::Approved);
    assert_eq!(approval.signer, "charge:operation:G");
    assert_eq!(approval.note.as_deref(), Some("the diff matches the brief"));
    assert!(approval.expires_at.is_some_and(|at| at > approval.at));
    let audit = state.intake.audit_records().unwrap();
    assert!(
        audit
            .iter()
            .any(|entry| entry.action == "green_ink.charge_approved"
                && entry.actor == "charge:operation:G"
                && entry.target.contains(&merge.id)),
        "{audit:?}"
    );

    // The release still waits for a person, and a refusal tells the Agent why.
    assert!(matches!(
        state
            .intake
            .approval("G", &release.id, state.clock.now() as f64)
            .unwrap(),
        Some(ApprovalStatus::Pending(_))
    ));
    let second = filed(&state, "merge", "PR 8");
    desk.decide_green_ink(&second.id, 1, "reject", "the checks have not run", None)
        .unwrap();
    let Some(ApprovalStatus::Decided(rejected)) = state
        .intake
        .approval("G", &second.id, state.clock.now() as f64)
        .unwrap()
    else {
        panic!("the second merge is decided")
    };
    assert_eq!(rejected.decision, Decision::Rejected);
    assert_eq!(rejected.note.as_deref(), Some("the checks have not run"));
}

#[test]
fn under_the_attended_profile_the_charge_decides_nothing() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), "", "attended", true);
    let merge = filed(&state, "merge", "PR 7");
    let refused = charge_desk(&state)
        .decide_green_ink(&merge.id, 1, "approve", "it looks fine", None)
        .unwrap_err();
    assert!(refused.contains("waits for a person"), "{refused}");
    assert!(matches!(
        state
            .intake
            .approval("G", &merge.id, state.clock.now() as f64)
            .unwrap(),
        Some(ApprovalStatus::Pending(_))
    ));
}

#[test]
fn an_expired_request_is_asked_again_by_default_and_parked_under_attended() {
    for (profile, mode) in [
        ("default", OnExpiry::ReAsk),
        ("open", OnExpiry::ReAsk),
        ("attended", OnExpiry::Park),
    ] {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), "", profile, true);
        assert_eq!(filed(&state, "merge", "PR 7").on_expiry, mode, "{profile}");
    }
}

/// A request that expired a minute ago after being asked again `re_asks` times.
fn expired(state: &DaemonState, key: &str, re_asks: u32, charge: bool) -> ApprovalRequest {
    let now = state.clock.now() as f64;
    let mut request = ApprovalRequest::try_new(
        "G",
        MissionId::try_new("mission-1").unwrap(),
        RunId::try_new("provider-id-remote").unwrap(),
        "007",
        ActionScope::try_new("merge", "PR 9").unwrap(),
        "the reason",
        key,
        &Default::default(),
    )
    .unwrap()
    .expiring(now - 120.0, std::time::Duration::from_secs(60));
    request.re_asks = re_asks;
    request.charge = charge;
    state.intake.request_approval(&request).unwrap();
    request
}

#[test]
fn a_request_that_stays_parked_after_its_re_asks_goes_to_the_charge_and_then_to_m() {
    let events = |state: &DaemonState, scope: ChargeScope, waited: f64| {
        super::super::unanswered_green_ink(state, &scope, waited)
            .into_iter()
            .map(|event| event.key.unwrap_or_default())
            .collect::<Vec<_>>()
    };
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), "", "default", true);
    let asks = state.station.limits().approvals.re_asks;
    assert!(asks.allows(1), "a request is asked again at least once");
    // One still to be asked again is not told: the expiry handles it.
    let early = expired(&state, "early", 0, true);
    assert!(events(&state, ChargeScope::Operation("G".to_owned()), 600.0).is_empty());
    let spent = u32::try_from(asks.or_max()).unwrap();
    let parked = expired(&state, "parked", spent, true);
    let _ = early;

    // The Operation's charge is told at once, with the request it was to decide.
    let to_charge = events(&state, ChargeScope::Operation("G".to_owned()), 600.0);
    assert_eq!(to_charge.len(), 1, "{to_charge:?}");
    assert!(to_charge[0].contains(&parked.id), "{to_charge:?}");
    // M's charge is told once the request has stood parked for its `stuck_blocked_after`.
    assert!(events(&state, ChargeScope::M, 600.0).is_empty());
    let to_m = events(&state, ChargeScope::M, 30.0);
    assert_eq!(to_m.len(), 1, "{to_m:?}");

    // One that expired longer ago than `[charges] unanswered_window` is not looked for.
    let mut short = state.clone();
    let mut limits = short.station.limits().clone();
    limits.charges.unanswered_window = crate::Seconds::new(30);
    short.station = short.station.clone().into_builder().limits(limits).build();
    assert!(events(&short, ChargeScope::Operation("G".to_owned()), 600.0).is_empty());

    // An Operation with no charge goes to M at once: it never parks unseen.
    let other = tempfile::tempdir().unwrap();
    let bare = station(other.path(), "", "default", false);
    expired(&bare, "bare", spent, false);
    assert_eq!(events(&bare, ChargeScope::M, 600.0).len(), 1);
}

/// A brief of Operation `G` that vetting holds with `findings`.
fn held(
    state: &DaemonState,
    id: &str,
    findings: Vec<crate::directorates::m::vetting::Finding>,
) -> String {
    let mut queued = crate::directorates::registry::suite::brief(id);
    queued.operation = Some("G".to_owned());
    queued.title = format!("title of {id}");
    state.intake.submit_brief(&queued).unwrap();
    let key = queued.key();
    let vetting = crate::directorates::m::vetting::Vetting::from_findings(findings);
    assert!(
        state
            .intake
            .hold_brief("G", &key, &vetting, 1.0)
            .unwrap()
            .is_some()
    );
    key
}

#[test]
fn the_charge_releases_a_duplicate_held_brief_and_settles_a_landed_one_and_leaves_screening_to_a_person()
 {
    use crate::directorates::m::vetting::{Finding, FindingKind};
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), "", "default", true);
    let duplicate = held(
        &state,
        "dup",
        vec![Finding::new(FindingKind::Duplicate, "the same title is queued").related("brief-9")],
    );
    let landed = held(
        &state,
        "landed",
        vec![Finding::new(FindingKind::Landed, "merged pull 4 holds it").related("main")],
    );
    let screened = held(
        &state,
        "screened",
        vec![Finding::new(
            FindingKind::Screening,
            "an invisible character",
        )],
    );
    let desk = charge_desk(&state);

    // It reads the proof first, and what is a person's is marked so.
    let listed = desk.held(None).unwrap();
    assert!(listed.contains("merged pull 4 holds it"), "{listed}");
    assert!(listed.contains("\"yours\": false"), "{listed}");
    assert!(
        desk.release_held_brief(&duplicate, " ").is_err(),
        "a reason is needed"
    );

    let refused = desk
        .release_held_brief(&screened, "it looks fine")
        .unwrap_err();
    assert!(refused.contains("a person decides"), "{refused}");
    let refused = desk.settle_held_brief(&duplicate, "it landed").unwrap_err();
    assert!(refused.contains("not held for work"), "{refused}");

    desk.release_held_brief(&duplicate, "brief-9 is another repository's")
        .unwrap();
    desk.settle_held_brief(&landed, "the pull is merged on main")
        .unwrap();
    let held_now: Vec<String> = state
        .intake
        .held_briefs("G", 10)
        .unwrap()
        .iter()
        .map(|held| held.brief.key())
        .collect();
    assert_eq!(held_now, [screened], "only the screening hold is left");
    let filed = state.intake.filed_brief(&landed).unwrap().unwrap();
    assert_eq!(filed.state, crate::BriefState::Done);
    let audit = state.intake.audit_records().unwrap();
    for (action, target) in [
        ("mission.brief.released", &duplicate),
        ("mission.brief.confirmed", &landed),
    ] {
        assert!(
            audit.iter().any(|entry| entry.action == action
                && entry.actor == "charge:operation:G"
                && &entry.target == target),
            "{action}: {audit:?}"
        );
    }
}

#[test]
fn held_briefs_stay_with_a_person_where_the_operation_or_the_profile_says_so() {
    use crate::directorates::m::vetting::{Finding, FindingKind};
    for (profile, settings) in [
        ("attended", ""),
        (
            "default",
            "[operation.G.vetting]\ncharge_settles_held = false\n",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), settings, profile, true);
        let key = held(
            &state,
            "dup",
            vec![Finding::new(
                FindingKind::Duplicate,
                "the same title is queued",
            )],
        );
        let refused = charge_desk(&state)
            .release_held_brief(&key, "not a repeat")
            .unwrap_err();
        assert!(refused.contains("to a person"), "{profile}: {refused}");
        assert_eq!(
            state.intake.held_briefs("G", 10).unwrap().len(),
            1,
            "{profile}"
        );
    }
}

#[test]
fn the_station_ships_proposal_and_issue_create_authorisations_unless_the_profile_ships_none() {
    for (profile, settings, shipped) in [
        ("default", "", true),
        ("open", "", true),
        ("attended", "", false),
        (
            "default",
            "[operation.G.vetting]\nshipped_class_days = 0\n",
            false,
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), settings, profile, true);
        crate::station::server::green_ink::ensure_shipped_classes(&state);
        crate::station::server::green_ink::ensure_shipped_classes(&state);
        let classes = state.intake.class_authorizations("G").unwrap();
        let mut kinds: Vec<&str> = classes
            .iter()
            .flat_map(|class| class.kinds.iter().map(String::as_str))
            .collect();
        kinds.sort_unstable();
        let wanted: &[&str] = if shipped {
            &["issue-create", "proposal"]
        } else {
            &[]
        };
        assert_eq!(kinds, wanted, "{profile} {settings:?}: given once each");
        assert!(
            classes
                .iter()
                .all(|class| class.signer == "ai6:shipped" && class.agents == ["*"]),
            "{classes:?}"
        );
    }
}

#[test]
fn the_charge_signs_the_revision_it_read_and_not_one_it_did_not() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), "", "default", true);
    let merge = filed(&state, "merge", "PR 7");
    let now = state.clock.now() as f64;
    let told = || {
        crate::station::server::charges::green_ink_requests(
            &state,
            &ChargeScope::Operation("G".to_owned()),
            "G",
        )
    };
    let first = told();
    assert_eq!(first.len(), 1);
    // It read revision 1 (PR 7); the Agent was sent back and asked again as PR 8.
    for amendment in [
        crate::Amendment::Rework {
            by: "ana".to_owned(),
            revision: 1,
            note: "change it".to_owned(),
            at: now,
        },
        crate::Amendment::Revise(crate::Revising::new(
            merge.run.clone(),
            "the merge is ready",
            "PR 8",
            Vec::new(),
            now + 1.0,
            now + 3_600.0,
        )),
    ] {
        state
            .intake
            .amend_approval("G", &merge.id, &amendment, now + 1.0)
            .unwrap();
        if matches!(amendment, crate::Amendment::Rework { .. }) {
            assert!(
                told().is_empty(),
                "it waits for its Agent, not for the charge"
            );
        }
    }
    let again = told();
    assert_eq!(again.len(), 1);
    assert_ne!(again[0].key, first[0].key, "a new revision is told afresh");
    let desk = charge_desk(&state);
    let refused = desk
        .decide_green_ink(&merge.id, 1, "approve", "the diff matches the brief", None)
        .unwrap_err();
    assert!(refused.contains("revision 2 waits now"), "{refused}");
    assert!(matches!(
        state
            .intake
            .approval("G", &merge.id, state.clock.now() as f64)
            .unwrap(),
        Some(ApprovalStatus::Pending(_))
    ));
    desk.decide_green_ink(&merge.id, 2, "approve", "PR 8 matches the brief", None)
        .unwrap();
    let Some(ApprovalStatus::Decided(approval)) = state
        .intake
        .approval("G", &merge.id, state.clock.now() as f64)
        .unwrap()
    else {
        panic!("the merge is decided")
    };
    assert_eq!(approval.request.revision, 2);
}
