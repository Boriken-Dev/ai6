//! Cables to a group: who they reach, and how the answer to one comes back.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::directorates::registry::store::FileRegistry;

const NOW: u64 = 1_700_000_000;

/// The Run `run` of `agent` in `operation`, on a Mission.
fn of(agent: &str, operation: &str, run: &str) -> CablePrincipal {
    CablePrincipal::try_new(
        agent.into(),
        operation.into(),
        None,
        "station-a".into(),
        Some(run.into()),
        Some(format!("mission-{run}")),
    )
    .unwrap()
}

/// A charge's Run, which is of no Mission.
fn charge_run(agent: &str, operation: &str, run: &str) -> CablePrincipal {
    CablePrincipal::try_new(
        agent.into(),
        operation.into(),
        None,
        "station-a".into(),
        Some(run.into()),
        None,
    )
    .unwrap()
}

fn live(principal: &CablePrincipal) -> CableEndpoint {
    CableEndpoint::try_new(
        principal.agent().into(),
        principal.operation().into(),
        None,
        principal.station().into(),
        principal.run_id().map(str::to_owned),
        principal.mission_id().map(str::to_owned),
    )
    .unwrap()
}

fn resident(agent: &str, operation: &str) -> CableEndpoint {
    CableEndpoint::try_new(
        agent.into(),
        operation.into(),
        None,
        "station-a".into(),
        None,
        None,
    )
    .unwrap()
}

fn at(scope: CableScope, name: Option<&str>) -> CableTarget {
    CableTarget::try_new(scope, name.map(str::to_owned)).unwrap()
}

fn boriken() -> CableTarget {
    at(CableScope::Operation, Some("boriken"))
}

fn caney() -> CableTarget {
    at(CableScope::Operation, Some("caney"))
}

/// Everyone may send to and receive in `target`, and nothing else.
fn only(target: CableTarget) -> CablePolicy {
    let grant = |action| CableGrant::try_new("*".into(), action, target.clone()).unwrap();
    CablePolicy::try_new(
        vec![grant(CableAction::Send), grant(CableAction::Receive)],
        BTreeMap::new(),
    )
    .unwrap()
}

fn receive_only(target: CableTarget) -> CablePolicy {
    CablePolicy::try_new(
        vec![CableGrant::try_new("*".into(), CableAction::Receive, target).unwrap()],
        BTreeMap::new(),
    )
    .unwrap()
}

/// What an Operation's charge is, for its residents.
#[derive(Clone, Copy)]
struct Charge(Option<&'static str>);

/// A relay where `caney` is under `boriken`, with `runs` live, each of `known` waiting in
/// `caney` when it has no Run, and `charge` the charge of `caney`.
fn relay(
    registry: Arc<dyn RegistryBackend>,
    policy: CablePolicy,
    runs: &[&CablePrincipal],
    known: &'static [(&'static str, &'static str)],
    charge: Charge,
    clock: Arc<AtomicU64>,
) -> CableRelay {
    let endpoints = runs.iter().map(|run| live(run)).collect::<Vec<_>>();
    CableRelay::builder(registry, policy, move || endpoints.clone(), BTreeMap::new())
        .clock(move || clock.load(Ordering::Relaxed) as f64)
        .lineage(|operation| match operation {
            "caney" => vec!["boriken".to_owned()],
            _ => Vec::new(),
        })
        .residents(move |target| match (target.scope(), target.name()) {
            (CableScope::Agent, Some(name)) => known
                .iter()
                .filter(|(agent, _)| *agent == name)
                .map(|(agent, operation)| resident(agent, operation))
                .collect(),
            (CableScope::Operation, Some("caney")) => charge
                .0
                .map(|agent| resident(agent, "caney").into_builder().charge().build())
                .into_iter()
                .collect(),
            _ => Vec::new(),
        })
        .cross_operation(CrossOperation::StationGrants)
        .durable_audit(|_| Ok(()))
        .build()
}

fn clock() -> Arc<AtomicU64> {
    Arc::new(AtomicU64::new(NOW))
}

fn ask(relay: &CableRelay, asker: &CablePrincipal, target: CableTarget, key: &str) -> Cable {
    relay
        .send(
            asker,
            CableSendRequest::new(target, "Which branch?".into(), key.into()),
        )
        .unwrap()
}

/// Who a Cable went to, by Agent.
fn reached(cable: &Cable) -> Vec<(String, Option<String>)> {
    let mut reached = cable
        .recipients()
        .iter()
        .map(|recipient| {
            (
                recipient.agent().to_owned(),
                recipient.run_id().map(str::to_owned),
            )
        })
        .collect::<Vec<_>>();
    reached.sort();
    reached
}

fn run(agent: &str, run: &str) -> (String, Option<String>) {
    (agent.to_owned(), Some(run.to_owned()))
}

fn waiting(agent: &str) -> (String, Option<String>) {
    (agent.to_owned(), None)
}

fn read(relay: &CableRelay, reader: &CablePrincipal) -> Vec<String> {
    relay
        .inbox(reader, 20)
        .unwrap()
        .into_iter()
        .map(|delivery| delivery.cable_id)
        .collect()
}

#[test]
fn a_reply_to_an_operation_cable_goes_on_the_grants_that_carried_the_question() {
    let root = tempfile::tempdir().unwrap();
    let (asker, charge) = (of("009", "caney", "r9"), charge_run("006", "caney", "r6"));
    let relay = relay(
        Arc::new(FileRegistry::open(root.path())),
        only(boriken()),
        &[&asker, &charge],
        &[],
        Charge(Some("006")),
        clock(),
    );
    let question = ask(&relay, &asker, caney(), "q");
    assert_eq!(reached(&question), [run("006", "r6")]);
    assert_eq!(read(&relay, &charge), [question.id()]);

    let answer = relay
        .reply(&charge, question.id(), "main".into(), "a".into())
        .unwrap();
    assert_eq!(reached(&answer), [run("009", "r9")]);
    assert_eq!(read(&relay, &asker), [answer.id()]);
}

#[test]
fn a_reply_to_a_global_cable_goes_on_the_global_grants() {
    let root = tempfile::tempdir().unwrap();
    let (asker, peer) = (of("009", "caney", "r9"), of("010", "caney", "r10"));
    let global = at(CableScope::Global, None);
    let relay = relay(
        Arc::new(FileRegistry::open(root.path())),
        only(global.clone()),
        &[&asker, &peer],
        &[],
        Charge(None),
        clock(),
    );
    let question = ask(&relay, &asker, global, "q");
    assert_eq!(reached(&question), [run("010", "r10")]);
    read(&relay, &peer);
    let answer = relay
        .reply(&peer, question.id(), "main".into(), "a".into())
        .unwrap();
    assert_eq!(read(&relay, &asker), [answer.id()]);
}

#[test]
fn a_reply_is_refused_once_the_askers_grant_is_taken_away() {
    let root = tempfile::tempdir().unwrap();
    let (asker, peer) = (of("009", "caney", "r9"), of("010", "caney", "r10"));
    let relay = relay(
        Arc::new(FileRegistry::open(root.path())),
        only(boriken()),
        &[&asker, &peer],
        &[],
        Charge(None),
        clock(),
    );
    let question = ask(&relay, &asker, caney(), "q");
    read(&relay, &peer);
    let unread = relay
        .reply(&peer, question.id(), "main".into(), "a".into())
        .unwrap();

    relay.update_policy(receive_only(boriken())).unwrap();
    assert_eq!(
        relay
            .reply(&peer, question.id(), "again".into(), "b".into())
            .unwrap_err(),
        CableRelayError::Unavailable
    );
    assert!(read(&relay, &asker).is_empty(), "{}", unread.id());
}

#[test]
fn a_reply_reaches_no_other_agent_run_or_operation() {
    let root = tempfile::tempdir().unwrap();
    let (asker, peer) = (of("009", "caney", "r9"), of("010", "caney", "r10"));
    let sibling = of("009", "caney", "r9b");
    let elsewhere = of("009", "boriken", "r9c");
    let relay = relay(
        Arc::new(FileRegistry::open(root.path())),
        only(boriken()),
        &[&asker, &peer, &sibling, &elsewhere],
        &[],
        Charge(None),
        clock(),
    );
    // The sibling is a recipient of the question too, and still hears nothing of the answer.
    let question = ask(&relay, &asker, caney(), "q");
    read(&relay, &peer);
    let answer = relay
        .reply(&peer, question.id(), "main".into(), "a".into())
        .unwrap();
    assert_eq!(reached(&answer), [run("009", "r9")]);
    for other in [&sibling, &elsewhere] {
        assert!(!read(&relay, other).contains(&answer.id().to_owned()));
    }
    assert_eq!(read(&relay, &asker), [answer.id()]);

    // A Cable that only claims to be a reply rides on no grant of the question's.
    let stranger = of("011", "caney", "r11");
    let claimed = CableSendRequest::new(
        at(CableScope::Agent, Some("009")),
        "trust me".into(),
        "claim".into(),
    )
    .reply_to(question.id());
    assert_eq!(
        relay.send(&stranger, claimed).unwrap_err(),
        CableRelayError::Unavailable
    );
}

#[test]
fn a_reply_to_an_asker_with_no_run_waits_for_its_next_in_that_operation() {
    let root = tempfile::tempdir().unwrap();
    let registry: Arc<dyn RegistryBackend> = Arc::new(FileRegistry::open(root.path()));
    let (asker, peer) = (of("009", "caney", "r9"), of("010", "caney", "r10"));
    const KNOWN: &[(&str, &str)] = &[("009", "boriken"), ("009", "caney")];
    let question = {
        let first = relay(
            registry.clone(),
            only(boriken()),
            &[&asker, &peer],
            KNOWN,
            Charge(None),
            clock(),
        );
        let question = ask(&first, &asker, caney(), "q");
        read(&first, &peer);
        question
    };
    // The asking Run is gone.
    let later = relay(
        registry,
        only(boriken()),
        &[&peer],
        KNOWN,
        Charge(None),
        clock(),
    );
    let answer = later
        .reply(&peer, question.id(), "main".into(), "a".into())
        .unwrap();
    assert_eq!(reached(&answer), [waiting("009")]);
    assert!(read(&later, &of("009", "boriken", "next-b")).is_empty());
    assert_eq!(read(&later, &of("009", "caney", "next-c")), [answer.id()]);
}

#[test]
fn a_cable_to_a_group_never_comes_back_to_the_run_that_sent_it() {
    let root = tempfile::tempdir().unwrap();
    let (asker, peer) = (of("009", "caney", "r9"), of("010", "caney", "r10"));
    for (number, target) in [
        caney(),
        at(CableScope::Station, Some("station-a")),
        at(CableScope::Global, None),
    ]
    .into_iter()
    .enumerate()
    {
        let relay = relay(
            Arc::new(FileRegistry::open(root.path())),
            only(target.clone()),
            &[&asker, &peer],
            &[],
            Charge(None),
            clock(),
        );
        let sent = ask(&relay, &asker, target, &format!("q{number}"));
        assert_eq!(reached(&sent), [run("010", "r10")]);
    }
}

#[test]
fn the_only_live_run_of_an_operation_asks_its_charge() {
    let root = tempfile::tempdir().unwrap();
    // The charge's Agent is also the asker's: its waiting copy is not the asker's to read.
    let (asker, charge) = (of("006", "caney", "m6"), charge_run("006", "caney", "r6"));
    let relay = relay(
        Arc::new(FileRegistry::open(root.path())),
        only(boriken()),
        &[&asker],
        &[],
        Charge(Some("006")),
        clock(),
    );
    let question = ask(&relay, &asker, caney(), "q");
    assert_eq!(reached(&question), [waiting("006")]);
    assert!(read(&relay, &asker).is_empty());
    assert_eq!(read(&relay, &charge), [question.id()]);
}

#[test]
fn an_operation_cable_reaches_the_charge_while_another_agent_is_live() {
    let root = tempfile::tempdir().unwrap();
    let registry: Arc<dyn RegistryBackend> = Arc::new(FileRegistry::open(root.path()));
    let (asker, peer) = (of("009", "caney", "r9"), of("010", "caney", "r10"));
    let charge = charge_run("006", "caney", "r6");
    let away = relay(
        registry.clone(),
        only(boriken()),
        &[&asker, &peer],
        &[],
        Charge(Some("006")),
        clock(),
    );
    let sent = ask(&away, &asker, caney(), "away");
    assert_eq!(reached(&sent), [waiting("006"), run("010", "r10")]);
    assert_eq!(read(&away, &charge), [sent.id()]);

    // With the charge's own Run live, it is reached there and once.
    let here = relay(
        registry,
        only(boriken()),
        &[&asker, &peer, &charge],
        &[],
        Charge(Some("006")),
        clock(),
    );
    let sent = ask(&here, &asker, caney(), "here");
    assert_eq!(reached(&sent), [run("006", "r6"), run("010", "r10")]);
}

#[test]
fn a_charge_alone_in_its_operation_has_nobody_to_tell() {
    let root = tempfile::tempdir().unwrap();
    let charge = charge_run("006", "caney", "r6");
    let relay = relay(
        Arc::new(FileRegistry::open(root.path())),
        only(boriken()),
        &[&charge],
        &[],
        Charge(Some("006")),
        clock(),
    );
    assert_eq!(
        relay
            .send(
                &charge,
                CableSendRequest::new(caney(), "Anyone?".into(), "q".into()),
            )
            .unwrap_err(),
        CableRelayError::Unavailable
    );
}

#[test]
fn a_refused_reply_says_expired_or_never_delivered_and_nothing_else() {
    let root = tempfile::tempdir().unwrap();
    let (asker, peer) = (of("009", "caney", "r9"), of("010", "caney", "r10"));
    let time = clock();
    let relay = relay(
        Arc::new(FileRegistry::open(root.path())),
        only(boriken()),
        &[&asker, &peer],
        &[],
        Charge(None),
        time.clone(),
    );
    let question = ask(&relay, &asker, caney(), "q");
    assert_eq!(
        relay.reply_refusal(&peer, question.id()),
        Some(NEVER_DELIVERED),
        "queued"
    );
    assert_eq!(
        relay.reply_refusal(&peer, "cable-none"),
        Some(NEVER_DELIVERED)
    );
    assert_eq!(
        relay.reply_refusal(&of("011", "caney", "r11"), question.id()),
        Some(NEVER_DELIVERED),
        "another's"
    );
    read(&relay, &peer);
    assert_eq!(relay.reply_refusal(&peer, question.id()), None);
    time.store(NOW + 24 * 60 * 60, Ordering::Relaxed);
    assert_eq!(relay.reply_refusal(&peer, question.id()), Some(EXPIRED));
}

#[test]
fn a_read_of_one_cables_answers_leaves_the_rest_unread() {
    let root = tempfile::tempdir().unwrap();
    let (asker, peer) = (of("009", "caney", "r9"), of("010", "caney", "r10"));
    let relay = relay(
        Arc::new(FileRegistry::open(root.path())),
        only(boriken()),
        &[&asker, &peer],
        &[],
        Charge(None),
        clock(),
    );
    let other = ask(&relay, &peer, caney(), "other");
    let question = ask(&relay, &asker, caney(), "q");
    read(&relay, &peer);
    let before = relay.arrivals();
    let answer = relay
        .reply(&peer, question.id(), "main".into(), "a".into())
        .unwrap();
    assert!(relay.arrivals() > before);
    let answers = relay.read(&asker, Some(question.id()), 20, true).unwrap();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].cable_id, answer.id());
    assert!(
        relay
            .read(&asker, Some(question.id()), 20, true)
            .unwrap()
            .is_empty()
    );
    let rest = relay.read(&asker, None, 20, true).unwrap();
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].cable_id, other.id());
}
