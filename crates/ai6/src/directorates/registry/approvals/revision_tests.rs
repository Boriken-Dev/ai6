//! A signature names what was read: a ruling carries the revision the person read, and the
//! Registry refuses it, in the transaction or under the lock that settles it, when another
//! revision waits or the request waits for its Agent.

use std::io;
use std::sync::{Arc, Barrier};
use std::time::Duration;

use super::*;
use crate::directorates::registry::suite::{Store, backend_tests};

const NOW: f64 = 1_800_000_000.0;
const HOUR: Duration = Duration::from_secs(3600);

backend_tests!(
    a_ruling_on_another_revision_is_refused_and_says_which_waits,
    a_request_sent_back_and_never_revised_is_signed_by_no_one,
    every_change_a_person_sees_makes_a_new_revision,
    a_decided_request_names_who_decided_it_to_a_late_signer,
    a_rearmed_request_keeps_its_revision,
    a_rearmed_request_is_what_the_person_read_but_for_its_deadline,
    two_people_signing_at_once_have_one_winner,
    an_agent_revising_while_a_person_signs_is_never_signed_over,
);

fn request(key: &str, kind: &str, target: &str) -> ApprovalRequest {
    ApprovalRequest::try_new(
        "G",
        MissionId::try_new("mission-1").unwrap(),
        RunId::try_new("provider-id-1").unwrap(),
        "007",
        ActionScope::try_new(kind, target).unwrap(),
        "the release is ready",
        key,
        &ApprovalLimits::default(),
    )
    .unwrap()
    .expiring(NOW, HOUR)
}

fn send_back(registry: &dyn ApprovalStore, id: &str, revision: u32, at: f64) -> io::Result<()> {
    registry
        .amend_approval(
            "G",
            id,
            &Amendment::Rework {
                by: "ana".into(),
                revision,
                note: "change it".into(),
                at,
            },
            at,
        )
        .map(drop)
}

fn revise(registry: &dyn ApprovalStore, id: &str, revising: Revising, at: f64) -> ApprovalRequest {
    registry
        .amend_approval("G", id, &Amendment::Revise(revising), at)
        .unwrap()
}

fn next(target: &str, at: f64) -> Revising {
    Revising::new(
        RunId::try_new("provider-id-2").unwrap(),
        "the release is ready",
        target,
        Vec::new(),
        at,
        at + 3600.0,
    )
}

fn stale(error: &io::Error) -> &StaleRevision {
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists, "{error}");
    StaleRevision::of(error).unwrap_or_else(|| panic!("a refusal that names the revision: {error}"))
}

fn a_ruling_on_another_revision_is_refused_and_says_which_waits(store: &dyn Store) {
    let registry = store.handle();
    let asked = request("revs-1", "merge", "PR 42");
    registry.request_approval(&asked).unwrap();
    send_back(&*registry, &asked.id, 1, NOW + 1.0).unwrap();
    let revised = revise(&*registry, &asked.id, next("PR 43", NOW + 2.0), NOW + 2.0);
    assert_eq!(revised.revision, 2);

    // Somebody read revision 1 (PR 42) while another sent it back: nothing is signed.
    for ruling in [
        Ruling::approve("bo", 1, NOW + 3.0, NOW + 600.0),
        Ruling::reject("bo", 1, NOW + 3.0, None),
    ] {
        let refused = registry
            .decide_approval("G", &asked.id, &ruling)
            .unwrap_err();
        let stale = stale(&refused);
        assert_eq!((stale.signed, stale.waiting), (1, 2));
        assert_eq!(stale.awaiting, Awaiting::Person);
        assert_eq!(stale.revised_by, "007");
        assert_eq!(stale.revised_at, NOW + 2.0);
        assert!(stale.decided.is_none());
        assert!(
            refused.to_string().contains("revision 2 waits now"),
            "{refused}"
        );
    }
    // Nothing from the future either.
    let ahead = registry
        .decide_approval(
            "G",
            &asked.id,
            &Ruling::approve("bo", 3, NOW + 3.0, NOW + 600.0),
        )
        .unwrap_err();
    assert_eq!(stale(&ahead).waiting, 2);
    assert!(matches!(
        registry.approval("G", &asked.id, NOW + 4.0).unwrap(),
        Some(ApprovalStatus::Pending(_))
    ));

    // Nor may notes or a message go to a revision that was not read.
    let note = Amendment::Rework {
        by: "bo".into(),
        revision: 1,
        note: "stale note".into(),
        at: NOW + 4.0,
    };
    let refused = registry
        .amend_approval("G", &asked.id, &note, NOW + 4.0)
        .unwrap_err();
    assert_eq!(stale(&refused).waiting, 2);
    let say = Amendment::Say {
        by: "bo".into(),
        revision: 1,
        text: "stale".into(),
        at: NOW + 4.0,
    };
    assert_eq!(
        stale(
            &registry
                .amend_approval("G", &asked.id, &say, NOW + 4.0)
                .unwrap_err()
        )
        .signed,
        1
    );

    // The revision that waits is signed, and the record keeps it.
    let signed = registry
        .decide_approval(
            "G",
            &asked.id,
            &Ruling::approve("bo", 2, NOW + 5.0, NOW + 600.0),
        )
        .unwrap();
    assert_eq!(signed.request.revision, 2);
    assert_eq!(signed.request.scope.target, "PR 43");
}

fn a_request_sent_back_and_never_revised_is_signed_by_no_one(store: &dyn Store) {
    let registry = store.handle();
    let asked = request("revs-2", "merge", "PR 42");
    registry.request_approval(&asked).unwrap();
    send_back(&*registry, &asked.id, 1, NOW + 1.0).unwrap();
    // Nobody can have read the next revision, because there is none yet.
    for ruling in [
        Ruling::approve("bo", 1, NOW + 2.0, NOW + 600.0),
        Ruling::reject("bo", 1, NOW + 2.0, None),
        Ruling::approve("bo", 2, NOW + 2.0, NOW + 600.0),
    ] {
        let refused = registry
            .decide_approval("G", &asked.id, &ruling)
            .unwrap_err();
        let stale = stale(&refused);
        assert_eq!((stale.waiting, stale.awaiting), (1, Awaiting::Agent));
        assert!(refused.to_string().contains("sent back"), "{refused}");
    }
    // Talking to the Agent about the revision it holds is still allowed.
    registry
        .amend_approval(
            "G",
            &asked.id,
            &Amendment::Say {
                by: "ana".into(),
                revision: 1,
                text: "any news?".into(),
                at: NOW + 3.0,
            },
            NOW + 3.0,
        )
        .unwrap();
    assert!(matches!(
        registry.approval("G", &asked.id, NOW + 4.0).unwrap(),
        Some(ApprovalStatus::Pending(request)) if request.awaiting == Awaiting::Agent
    ));
}

fn every_change_a_person_sees_makes_a_new_revision(store: &dyn Store) {
    let registry = store.handle();
    let asked = request("revs-3", "push", "origin:refs/heads/main");
    registry.request_approval(&asked).unwrap();
    let option = |id: &str, target: &str| ApprovalOption::new(id, id, "", target);
    let schema = serde_json::from_value(serde_json::json!({
        "type": "object",
        "properties": {"note": {"type": "string", "title": "Note"}},
    }))
    .unwrap();
    let changes: Vec<(&str, Revising)> = vec![
        (
            "options",
            next("origin:refs/heads/main", NOW + 10.0)
                .options(vec![option("a", "origin:refs/heads/main")]),
        ),
        (
            "recommendation",
            next("origin:refs/heads/main", NOW + 20.0)
                .options(vec![option("a", "origin:refs/heads/main")])
                .recommending(Some("a".to_owned()), OnExpiry::Park),
        ),
        (
            "what happens on expiry",
            next("origin:refs/heads/main", NOW + 30.0)
                .options(vec![option("a", "origin:refs/heads/main")])
                .recommending(Some("a".to_owned()), OnExpiry::ReAsk),
        ),
        (
            "form",
            next("origin:refs/heads/main", NOW + 40.0)
                .options(vec![option("a", "origin:refs/heads/main")])
                .recommending(Some("a".to_owned()), OnExpiry::ReAsk)
                .form(Some(schema)),
        ),
        (
            "form dropped",
            next("origin:refs/heads/main", NOW + 50.0)
                .options(vec![option("a", "origin:refs/heads/main")])
                .recommending(Some("a".to_owned()), OnExpiry::ReAsk)
                .form(None),
        ),
        (
            "nothing but the time",
            next("origin:refs/heads/main", NOW + 60.0)
                .options(vec![option("a", "origin:refs/heads/main")])
                .recommending(Some("a".to_owned()), OnExpiry::ReAsk)
                .form(None),
        ),
    ];
    let mut waiting = 1;
    for (what, revising) in changes {
        let at = revising.at;
        send_back(&*registry, &asked.id, waiting, at - 1.0).unwrap();
        let revised = revise(&*registry, &asked.id, revising, at);
        waiting += 1;
        assert_eq!(revised.revision, waiting, "a change of the {what}");
        // A person who read the revision before it was changed signs nothing.
        let refused = registry
            .decide_approval(
                "G",
                &asked.id,
                &Ruling::reject("bo", waiting - 1, at + 1.0, None),
            )
            .unwrap_err();
        assert_eq!(stale(&refused).waiting, waiting, "a change of the {what}");
    }
}

fn a_decided_request_names_who_decided_it_to_a_late_signer(store: &dyn Store) {
    let registry = store.handle();
    let asked = request("revs-4", "merge", "PR 42");
    registry.request_approval(&asked).unwrap();
    registry
        .decide_approval("G", &asked.id, &Ruling::reject("ana", 1, NOW + 1.0, None))
        .unwrap();
    // The same person's same decision of the same revision returns the record; another is refused
    // with who decided and how.
    registry
        .decide_approval("G", &asked.id, &Ruling::reject("ana", 1, NOW + 2.0, None))
        .unwrap();
    let second = registry
        .decide_approval("G", &asked.id, &Ruling::reject("bo", 1, NOW + 2.5, None))
        .unwrap_err();
    assert_eq!(
        stale(&second).to_string(),
        "the request was already rejected by ana"
    );
    let late = registry
        .decide_approval(
            "G",
            &asked.id,
            &Ruling::approve("bo", 1, NOW + 3.0, NOW + 60.0),
        )
        .unwrap_err();
    let decided = stale(&late).decided.clone().expect("who decided it");
    assert_eq!(
        (decided.by.as_str(), decided.decision),
        ("ana", Decision::Rejected)
    );
    assert_eq!(decided.at, NOW + 1.0);
    // Repeating it on another revision is not the same decision.
    let elsewhere = registry
        .decide_approval("G", &asked.id, &Ruling::reject("ana", 2, NOW + 4.0, None))
        .unwrap_err();
    assert_eq!(stale(&elsewhere).waiting, 1);
}

fn a_rearmed_request_keeps_its_revision(store: &dyn Store) {
    let registry = store.handle();
    let asked = request("revs-5", "merge", "PR 42");
    registry.request_approval(&asked).unwrap();
    send_back(&*registry, &asked.id, 1, NOW + 1.0).unwrap();
    let revised = revise(&*registry, &asked.id, next("PR 43", NOW + 2.0), NOW + 2.0);
    let later = revised.expires_at + 10.0;
    assert!(registry.pending_approvals("G", later).unwrap().is_empty());
    let rearming = Rearming::new("person-m", later, None);
    let reopened = registry
        .rearm_approval("G", &asked.id, &rearming, later + 3600.0)
        .unwrap();
    // Nothing a person reads changed but the deadline: the same revision, and revision 2 signs.
    assert_eq!(reopened.revision, 2);
    let refused = registry
        .decide_approval(
            "G",
            &asked.id,
            &Ruling::approve("bo", 1, later, later + 60.0),
        )
        .unwrap_err();
    assert_eq!(stale(&refused).waiting, 2);
    let signed = registry
        .decide_approval(
            "G",
            &asked.id,
            &Ruling::approve("bo", 2, later, later + 60.0),
        )
        .unwrap();
    assert_eq!(signed.request.revision, 2);
}

fn a_rearmed_request_is_what_the_person_read_but_for_its_deadline(store: &dyn Store) {
    let registry = store.handle();
    let option = |id: &str, target: &str| ApprovalOption::new(id, id, "", target);
    let asked = request("revs-5b", "push", "origin:refs/heads/main")
        .options(vec![
            option("a", "origin:refs/heads/main"),
            option("b", "origin:refs/heads/next"),
        ])
        .recommending(Some("b".to_owned()), OnExpiry::ReAsk);
    registry.request_approval(&asked).unwrap();
    send_back(&*registry, &asked.id, 1, NOW + 1.0).unwrap();
    let revised = revise(
        &*registry,
        &asked.id,
        next("origin:refs/heads/main", NOW + 2.0)
            .options(vec![option("a", "origin:refs/heads/main")])
            .recommending(Some("a".to_owned()), OnExpiry::Park),
        NOW + 2.0,
    );
    let later = revised.expires_at + 10.0;
    let Some(ApprovalStatus::Decided(expired)) = registry.approval("G", &asked.id, later).unwrap()
    else {
        panic!("the request expired");
    };
    let reopened = registry
        .rearm_approval(
            "G",
            &asked.id,
            &Rearming::new("person-m", later, None),
            later + 3600.0,
        )
        .unwrap();
    // Every field a person sees stays: the options, the recommendation, what happens on expiry,
    // the form, the target, the thread and the revision. Only the deadline and the mark of the
    // re-arming differ.
    let shown = |request: &ApprovalRequest| {
        let mut shown = serde_json::to_value(request).unwrap();
        let fields = shown.as_object_mut().unwrap();
        for moved in ["expires_at", "rearmed", "re_asks"] {
            fields.remove(moved);
        }
        shown
    };
    assert_eq!(shown(&reopened), shown(&expired.request));
    assert_eq!(reopened.revision, 2);
    assert_eq!(reopened.options.len(), 1);
    assert_eq!(reopened.on_expiry, OnExpiry::Park);
    assert!(reopened.expires_at > expired.request.expires_at);
}

fn two_people_signing_at_once_have_one_winner(store: &dyn Store) {
    for round in 0..8 {
        let registry = store.handle();
        let asked = request(&format!("revs-6-{round}"), "merge", "PR 42");
        registry.request_approval(&asked).unwrap();
        let barrier = Arc::new(Barrier::new(2));
        let people = [("ana", true), ("bo", false)].map(|(person, approves)| {
            let (registry, barrier, id) = (store.handle(), barrier.clone(), asked.id.clone());
            std::thread::spawn(move || {
                barrier.wait();
                let ruling = if approves {
                    Ruling::approve(person, 1, NOW + 1.0, NOW + 600.0)
                } else {
                    Ruling::reject(person, 1, NOW + 1.0, None)
                };
                registry.decide_approval("G", &id, &ruling)
            })
        });
        let results = people.map(|person| person.join().unwrap());
        let won = results.iter().filter(|result| result.is_ok()).count();
        assert_eq!(won, 1, "round {round}: {results:?}");
        let refused = results
            .iter()
            .find_map(|result| result.as_ref().err())
            .unwrap();
        let decided = stale(refused)
            .decided
            .clone()
            .expect("the loser is told who won");
        let record = results.iter().flatten().next().unwrap();
        assert_eq!(decided.by, record.signer);
        assert_eq!(record.request.revision, 1);
    }
}

fn an_agent_revising_while_a_person_signs_is_never_signed_over(store: &dyn Store) {
    for round in 0..12 {
        let registry = store.handle();
        let asked = request(&format!("revs-7-{round}"), "merge", "PR 42");
        registry.request_approval(&asked).unwrap();
        let barrier = Arc::new(Barrier::new(2));
        // The person read revision 1 (PR 42) and signs it.
        let person = {
            let (registry, barrier, id) = (store.handle(), barrier.clone(), asked.id.clone());
            std::thread::spawn(move || {
                barrier.wait();
                registry.decide_approval(
                    "G",
                    &id,
                    &Ruling::approve("bo", 1, NOW + 5.0, NOW + 600.0),
                )
            })
        };
        // Somebody else sends it back, and the Agent asks again as PR 43.
        let agent = {
            let (registry, barrier, id) = (store.handle(), barrier.clone(), asked.id.clone());
            std::thread::spawn(move || {
                barrier.wait();
                send_back(&*registry, &id, 1, NOW + 1.0)?;
                registry
                    .amend_approval(
                        "G",
                        &id,
                        &Amendment::Revise(next("PR 43", NOW + 2.0)),
                        NOW + 2.0,
                    )
                    .map(drop)
            })
        };
        let signed = person.join().unwrap();
        let revised = agent.join().unwrap();
        match (&signed, &revised) {
            // The signature came first: it is for what was read, and the Agent's turn found it
            // decided.
            (Ok(approval), Err(error)) => {
                assert_eq!(error.kind(), io::ErrorKind::AlreadyExists, "round {round}");
                assert_eq!(approval.request.revision, 1);
                assert_eq!(approval.request.scope.target, "PR 42");
            }
            // The Agent was first: the signature was refused, and revision 2 still waits.
            (Err(error), Ok(())) => {
                assert_eq!(stale(error).signed, 1, "round {round}");
                let Some(ApprovalStatus::Pending(waiting)) =
                    registry.approval("G", &asked.id, NOW + 6.0).unwrap()
                else {
                    panic!("round {round}: revision 2 waits");
                };
                assert_eq!(
                    (waiting.revision, waiting.scope.target.as_str()),
                    (2, "PR 43")
                );
            }
            other => panic!("round {round}: {other:?}"),
        }
    }
}
