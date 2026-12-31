//! Who runs what: that a brief has one holder at a time however many Stations claim, that a subtree
//! stays within its cap, and that a holder whose lease went to another writes nothing. The last case
//! takes a thousand random steps by several Stations and compares each answer with a small model of
//! the rules.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Barrier, Mutex};
use std::time::Duration;

use super::brief_data::LeaseMeta;
use super::mission_ids::MissionEntry;
use super::outcome::MissionOutcome;
use super::runs::{BriefGeneration, FinalReport, NewRun, RunError, RunUpdate};
use super::store::{Brief, Lease, LeaseRecovery};
use super::subtree::{LeaseClaim, SubtreeCap, SubtreeGuard};
use super::suite::{Store, TestRegistry, backend_tests, brief, lapse};
use crate::directorates::m::vetting::{Finding, FindingKind, Vetting, VettingVerdict};

backend_tests!(
    two_stations_never_hold_one_mission,
    eight_stations_never_hold_one_mission,
    a_subtree_at_its_cap_is_skipped_by_every_claimer,
    a_lapsed_lease_is_taken_up_once,
    a_holder_whose_lease_was_taken_over_writes_nothing,
    a_finished_brief_is_claimed_again_and_files_its_next_end,
    mission_ids_are_given_once_and_never_again_after_a_delete,
    a_thousand_random_steps_answer_as_the_rules_say,
);

/// Longer than any test runs.
const LONG: Duration = Duration::from_secs(3_600);

fn of(id: &str, operation: &str) -> Brief {
    Brief {
        operation: Some(operation.to_owned()),
        ..brief(id)
    }
}

fn meta(operation: &str, key: &str) -> LeaseMeta {
    LeaseMeta {
        operation: Some(operation.to_owned()),
        mission_id: Some(key.to_owned()),
        ..LeaseMeta::default()
    }
}

fn cap(ancestor: &str, under: &[&str], limit: usize) -> SubtreeCap {
    SubtreeCap {
        ancestor: ancestor.to_owned(),
        operations: under.iter().map(|one| (*one).to_owned()).collect(),
        limit,
    }
}

/// Runs `work` for each of `count` Stations at once, each on a handle of its own.
fn together<T: Send>(
    store: &dyn Store,
    count: usize,
    work: impl Fn(&dyn TestRegistry, String) -> T + Sync,
) -> Vec<T> {
    let handles: Vec<Arc<dyn TestRegistry>> = (0..count).map(|_| store.handle()).collect();
    let barrier = Barrier::new(count);
    std::thread::scope(|scope| {
        let stations: Vec<_> = handles
            .iter()
            .enumerate()
            .map(|(n, handle)| {
                let (barrier, work) = (&barrier, &work);
                scope.spawn(move || {
                    barrier.wait();
                    work(handle.as_ref(), format!("station-{n}"))
                })
            })
            .collect();
        stations
            .into_iter()
            .map(|station| station.join().unwrap())
            .collect()
    })
}

fn one_holder(store: &dyn Store, stations: usize) {
    let registry = store.handle();
    let missions = 12;
    for n in 0..missions {
        registry.submit_brief(&of(&format!("{n:02}"), "G")).unwrap();
    }
    // Half of them name the Mission they want, so that all want the same.
    let taken = together(store, stations, |registry, station| {
        let mut mine = Vec::new();
        for n in 0..missions {
            let key = format!("manual--{n:02}");
            let named = (n % 2 == 0).then_some(key.as_str());
            if let LeaseClaim::Leased(lease) = registry
                .claim_with_lease_within(
                    named,
                    &station,
                    LONG,
                    meta("G", &key),
                    &SubtreeGuard::default(),
                )
                .unwrap()
            {
                assert_eq!(lease.station(), station);
                assert_eq!(lease.number(), 1, "claimed once");
                // What one holds is its own, whoever else claims meanwhile.
                assert!(registry.renew(lease.key(), &station, LONG).unwrap());
                mine.push(lease.key().to_owned());
            }
        }
        mine
    });
    let all: Vec<&String> = taken.iter().flatten().collect();
    let distinct: BTreeSet<&String> = all.iter().copied().collect();
    assert_eq!(all.len(), distinct.len(), "no Mission has two holders");
    let held: BTreeMap<String, String> = registry
        .leases()
        .unwrap()
        .into_iter()
        .map(|lease| (lease.key().to_owned(), lease.station().to_owned()))
        .collect();
    assert_eq!(held.len(), all.len());
    for (n, mine) in taken.iter().enumerate() {
        for key in mine {
            assert_eq!(held[key], format!("station-{n}"), "{key}");
        }
    }
}

fn two_stations_never_hold_one_mission(store: &dyn Store) {
    one_holder(store, 2);
}

fn eight_stations_never_hold_one_mission(store: &dyn Store) {
    one_holder(store, 8);
}

fn a_subtree_at_its_cap_is_skipped_by_every_claimer(store: &dyn Store) {
    let registry = store.handle();
    for n in 0..9 {
        let under = ["A", "B", "Q"][n % 3];
        registry
            .submit_brief(&of(&format!("{n:02}"), under))
            .unwrap();
    }
    let guard = SubtreeGuard {
        caps: vec![cap("P", &["P", "A", "B"], 2)],
        waiting: BTreeSet::new(),
    };
    let none = SubtreeGuard::default();
    let running = |registry: &dyn TestRegistry| {
        registry
            .leases()
            .unwrap()
            .iter()
            .filter(|lease| matches!(lease.meta().operation.as_deref(), Some("A" | "B")))
            .count()
    };
    let claims = together(store, 8, |registry, station| {
        let (mut leased, mut refused) = (0, 0);
        for n in 0..9 {
            let operation = ["A", "B", "Q"][n % 3];
            let key = format!("manual--{n:02}");
            let within = if operation == "Q" { &none } else { &guard };
            match registry
                .claim_with_lease_within(Some(&key), &station, LONG, meta(operation, &key), within)
                .unwrap()
            {
                LeaseClaim::Leased(_) => leased += 1,
                LeaseClaim::Capped(refusal) => {
                    assert_eq!((refusal.ancestor.as_str(), refusal.limit), ("P", 2));
                    assert_eq!(refusal.running, 2, "full, and never more than full");
                    refused += 1;
                }
                LeaseClaim::Empty => {}
            }
            assert!(running(registry) <= 2, "never over the cap");
        }
        (leased, refused)
    });
    assert_eq!(running(registry.as_ref()), 2, "the cap is reached");
    let leased: usize = claims.iter().map(|(leased, _)| leased).sum();
    assert_eq!(leased, 2 + 3, "and what is under no cap all runs");
    assert!(
        claims.iter().all(|(_, refused)| *refused > 0),
        "every claimer was told: {claims:?}"
    );

    // A lapsed lease keeps its place until somebody takes it up: its Run may go on.
    let held = registry
        .leases()
        .unwrap()
        .into_iter()
        .find(|lease| lease.meta().operation.as_deref() == Some("A"))
        .expect("one of A runs");
    let lapsed = lapse(registry.as_ref(), held.key(), held.station());
    let waiting = registry
        .list_new()
        .unwrap()
        .into_iter()
        .find(|brief| brief.operation.as_deref() == Some("B"))
        .expect("one of B waits");
    let claim = || {
        registry
            .claim_with_lease_within(
                Some(&waiting.key()),
                "station-9",
                LONG,
                meta("B", &waiting.key()),
                &guard,
            )
            .unwrap()
    };
    assert!(matches!(claim(), LeaseClaim::Capped(_)));
    assert_eq!(
        registry.recover(&lapsed, 1, "hq").unwrap(),
        Some(LeaseRecovery::Failed)
    );
    assert!(
        matches!(claim(), LeaseClaim::Leased(_)),
        "its place is free"
    );
}

fn a_lapsed_lease_is_taken_up_once(store: &dyn Store) {
    let registry = store.handle();
    for round in 0..6 {
        let key = format!("manual--{round}");
        registry.submit_brief(&of(&round.to_string(), "G")).unwrap();
        registry
            .claim_with_lease(Some(&key), "gone", LONG, meta("G", &key))
            .unwrap()
            .unwrap();
        let lapsed = lapse(registry.as_ref(), &key, "gone");
        // The Headquarters of a moment ago and the one of now: one hands it over, one queues it.
        let took = together(store, 8, |registry, station| {
            if station.ends_with(['0', '2', '4', '6']) {
                registry.recover(&lapsed, 5, &station).unwrap().is_some()
            } else {
                registry
                    .hand_over(&lapsed, &station, LONG, LeaseMeta::default())
                    .unwrap()
                    .is_some()
            }
        });
        assert_eq!(took.iter().filter(|took| **took).count(), 1, "{took:?}");
        let state = registry.filed_brief(&key).unwrap().unwrap();
        let lease = registry.lease(&key).unwrap();
        match state.state.as_str() {
            "new" => assert_eq!(lease, None),
            "claimed" => {
                let lease = lease.expect("handed over");
                assert_eq!(lease.number(), lapsed.number(), "it is the same claim");
                assert_eq!(lease.meta(), lapsed.meta());
            }
            other => panic!("{other}"),
        }
        assert!(
            registry
                .expired()
                .unwrap()
                .iter()
                .all(|lease| lease.key() != key)
        );
    }
}

fn a_finished_brief_is_claimed_again_and_files_its_next_end(store: &dyn Store) {
    let registry = store.handle();
    registry.submit_brief(&of("again", "G")).unwrap();
    let key = "manual--again".to_owned();
    let reclaim = |station: &str| {
        registry
            .reclaim_finished(&key, station, LONG, meta("G", &key))
            .unwrap()
    };
    assert_eq!(reclaim("station-a"), None, "queued, not finished");
    for (round, ok) in [false, true, false].into_iter().enumerate() {
        let lease = if round == 0 {
            registry
                .claim_with_lease(Some(&key), "station-a", LONG, meta("G", &key))
                .unwrap()
                .unwrap()
        } else {
            reclaim("station-a").expect("finished, so claimed again")
        };
        assert_eq!(lease.number(), u32::try_from(round).unwrap() + 1);
        assert_eq!(reclaim("station-b"), None, "claimed, not finished");
        let claimed = registry.filed_brief(&key).unwrap().unwrap();
        assert_eq!(claimed.state, crate::BriefState::Claimed);
        assert_eq!(claimed.outcome, None);
        let brief = registry.read_claimed(&key).unwrap().unwrap();
        let outcome = MissionOutcome::bare(ok);
        assert!(
            registry
                .finish(&brief, &outcome, ok, None, Some("station-a"))
                .unwrap()
        );
        let filed = registry.filed_brief(&key).unwrap().unwrap();
        assert_eq!(
            filed.state,
            if ok {
                crate::BriefState::Done
            } else {
                crate::BriefState::Failed
            }
        );
        assert_eq!(filed.outcome, Some(outcome));
    }
}

fn a_holder_whose_lease_was_taken_over_writes_nothing(store: &dyn Store) {
    let registry = store.handle();
    registry.submit_brief(&of("window", "G")).unwrap();
    let key = "manual--window".to_owned();
    let claim = |station: &str| {
        registry
            .claim_with_lease(Some(&key), station, LONG, meta("G", &key))
            .unwrap()
            .unwrap()
    };
    let open = |lease: &Lease, run: &str, number: u32| {
        let before = (number > 1).then(|| "run-a".to_owned());
        let new = NewRun::builder(run, &key, lease.station())
            .number(number, before)
            .brief(BriefGeneration::of(lease))
            .build();
        registry.open_run(new, LONG)
    };
    let first = claim("station-a");
    let run = open(&first, "run-a", 1).unwrap();
    let lapsed = lapse(registry.as_ref(), &key, "station-a");
    assert_eq!(
        registry.recover(&lapsed, 5, "hq").unwrap(),
        Some(LeaseRecovery::Requeued)
    );
    let second = claim("station-b");
    assert_eq!(second.number(), 2, "another claim of the same Mission");
    let theirs = open(&second, "run-b", 2).unwrap();
    let claimed = registry.read_claimed(&key).unwrap().unwrap();
    let before = (
        registry.lease(&key).unwrap(),
        registry.filed_brief(&key).unwrap(),
        registry.runs().unwrap(),
    );

    // The brief.
    let done = MissionOutcome::bare(true);
    assert!(!registry.renew(&key, "station-a", LONG).unwrap());
    assert!(
        !registry
            .finish(&claimed, &done, true, Some(b"mine"), Some("station-a"))
            .unwrap()
    );
    assert!(
        !registry
            .finish_run(&claimed, &done, true, None, Some("station-a"), "run-a")
            .unwrap()
    );
    for old in [&first, &lapsed] {
        assert_eq!(registry.recover(old, 5, "station-a").unwrap(), None);
        assert_eq!(
            registry
                .hand_over(old, "station-a", LONG, LeaseMeta::default())
                .unwrap(),
            None
        );
    }
    // The Run it opened, and one it would open now.
    let moved = |error: &RunError| matches!(error, RunError::BriefMoved { .. });
    let refused = registry
        .update_run("run-a", "station-a", run.fence, RunUpdate::default())
        .unwrap_err();
    assert!(moved(&refused), "{refused}");
    let refused = registry
        .renew_run("run-a", "station-a", run.fence, LONG)
        .unwrap_err();
    assert!(moved(&refused), "{refused}");
    let refused = open(&first, "run-late", 3).unwrap_err();
    assert!(moved(&refused), "{refused}");
    // The final report of the Run that took its place.
    let report = FinalReport {
        run_id: "run-b".to_owned(),
        mission_id: key.clone(),
        text: "mine".to_owned(),
        at: 1_766_000_000.0,
    };
    registry
        .file_final_report(&report, "station-a", run.fence)
        .unwrap_err();
    assert_eq!(registry.final_report("run-b").unwrap(), None);

    assert_eq!(registry.lease(&key).unwrap(), before.0);
    assert_eq!(registry.filed_brief(&key).unwrap(), before.1);
    assert_eq!(registry.runs().unwrap(), before.2);
    // The one that took over writes all of it.
    registry
        .renew_run("run-b", "station-b", theirs.fence, LONG)
        .unwrap();
    registry
        .file_final_report(&report, "station-b", theirs.fence)
        .unwrap();
    assert!(
        registry
            .finish_run(&claimed, &done, true, None, Some("station-b"), "run-b")
            .unwrap()
    );
    assert_eq!(registry.lease(&key).unwrap(), None);
}

fn mission_ids_are_given_once_and_never_again_after_a_delete(store: &dyn Store) {
    let registry = store.handle();
    let given = Mutex::new(Vec::new());
    let enter = |registry: &dyn TestRegistry, id: &str| {
        let entry = MissionEntry::person(Some("G"));
        let brief = registry.enter_brief(&of(id, "G"), &entry).unwrap();
        given
            .lock()
            .unwrap()
            .push((brief.key(), brief.handle.clone().unwrap()));
        brief
    };
    together(store, 8, |registry, station| {
        for n in 0..5 {
            enter(registry, &format!("{station}-{n}"));
        }
        // The same entry by all of them is one Mission.
        let entry = MissionEntry::sleeper("G", "nightly", "w1");
        registry.allot_mission_id(&entry).unwrap();
    });
    // The newest goes, so its number is the one that would come again.
    let last = enter(registry.as_ref(), "last");
    registry
        .finish(&last, &MissionOutcome::bare(false), false, None, None)
        .unwrap();
    registry.delete_mission(&last.key(), None).unwrap();
    assert!(registry.mission_deleted(&last.key()).unwrap());
    let next = enter(registry.as_ref(), "next");
    let refused = registry.rename_mission(&next.key(), last.handle.as_deref().unwrap());
    assert_eq!(
        refused.unwrap_err().kind(),
        std::io::ErrorKind::AlreadyExists,
        "a deleted Mission keeps its handle"
    );
    let given = given.into_inner().unwrap();
    assert_eq!(given.len(), 42);
    let distinct = |of: fn(&(String, String)) -> &String| -> usize {
        given.iter().map(of).collect::<BTreeSet<_>>().len()
    };
    assert_eq!(distinct(|(key, _)| key), 42);
    assert_eq!(distinct(|(_, handle)| handle), 42);
}

/// A fixed sequence of numbers, so that a step that fails fails again.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_f767_814f);
        usize::try_from(self.0 >> 40).unwrap() % sides
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> Option<&'a T> {
        (!from.is_empty()).then(|| &from[self.roll(from.len())])
    }
}

/// A brief as the rules have it.
#[derive(Debug, Clone)]
struct Kept {
    brief: Brief,
    state: &'static str,
    claims: u32,
    lease: Option<Lease>,
    lapsed: bool,
    cancelled: bool,
    ended: Option<MissionOutcome>,
    cleared: bool,
}

/// The rules: what a queue of briefs and their leases answers.
#[derive(Default)]
struct Model(BTreeMap<String, Kept>);

impl Model {
    fn keys(&self, state: &str) -> Vec<String> {
        self.0
            .iter()
            .filter(|(_, kept)| kept.state == state)
            .map(|(key, _)| key.clone())
            .collect()
    }

    fn queue(&self) -> Vec<String> {
        let mut queued = self.keys("new");
        queued.sort_by(|a, b| {
            let (left, right) = (&self.0[a].brief, &self.0[b].brief);
            (right.priority, &left.created, a).cmp(&(left.priority, &right.created, b))
        });
        queued
    }

    fn running(&self, cap: &SubtreeCap, waiting: &BTreeSet<String>) -> usize {
        self.0
            .iter()
            .filter(|(key, kept)| {
                kept.state == "claimed"
                    && kept.lease.is_some()
                    && !waiting.contains(*key)
                    && cap
                        .operations
                        .contains(kept.brief.operation.as_deref().unwrap())
            })
            .count()
    }

    fn leases(&self) -> Vec<Lease> {
        self.0
            .values()
            .filter_map(|kept| kept.lease.clone())
            .collect()
    }

    fn end(&mut self, key: &str, ok: bool, outcome: MissionOutcome) {
        let kept = self.0.get_mut(key).unwrap();
        kept.state = if ok { "done" } else { "failed" };
        kept.lease = None;
        kept.lapsed = false;
        kept.cancelled = false;
        kept.ended = Some(outcome);
    }
}

fn a_thousand_random_steps_answer_as_the_rules_say(store: &dyn Store) {
    const STATIONS: [&str; 4] = ["s-0", "s-1", "s-2", "s-3"];
    const OPERATIONS: [&str; 4] = ["A", "B", "P", "Q"];
    let handles: Vec<Arc<dyn TestRegistry>> = STATIONS.iter().map(|_| store.handle()).collect();
    let mut dice = Dice(20_261_224);
    let mut model = Model::default();
    let mut remembered: Vec<Lease> = Vec::new();
    for step in 0..1_000 {
        let at = dice.roll(STATIONS.len());
        let (registry, station) = (&handles[at], STATIONS[at]);
        let mut any: Vec<String> = model.0.keys().cloned().collect();
        // Most steps are on a Mission that has not ended.
        if dice.roll(4) != 0 {
            any.retain(|key| !matches!(model.0[key].state, "done" | "failed"));
        }
        let some_key = dice.pick(&any).cloned();
        match dice.roll(20) {
            0..=2 => {
                let operation = OPERATIONS[dice.roll(OPERATIONS.len())];
                let mut brief = of(&format!("{step:04}"), operation);
                brief.priority = i64::try_from(dice.roll(3)).unwrap() - 1;
                brief.created = format!("2026-12-{:02}T00:00:00Z", 1 + dice.roll(4));
                registry.submit_brief(&brief).unwrap();
                let kept = Kept {
                    brief: brief.clone(),
                    state: "new",
                    claims: 0,
                    lease: None,
                    lapsed: false,
                    cancelled: false,
                    ended: None,
                    cleared: false,
                };
                model.0.insert(brief.key(), kept);
            }
            3..=8 => {
                let named = if dice.roll(2) == 0 { None } else { some_key };
                let waiting: BTreeSet<String> = model
                    .keys("claimed")
                    .into_iter()
                    .filter(|_| dice.roll(4) == 0)
                    .collect();
                let guard = SubtreeGuard {
                    caps: match dice.roll(3) {
                        0 => Vec::new(),
                        1 => vec![cap("P", &["P", "A", "B"], 3)],
                        _ => vec![cap("A", &["A"], 1), cap("P", &["P", "A", "B"], 4)],
                    },
                    waiting,
                };
                let first = match &named {
                    Some(key) => model.queue().into_iter().find(|queued| queued == key),
                    None => model.queue().into_iter().next(),
                };
                let full = guard
                    .caps
                    .iter()
                    .map(|cap| (cap, model.running(cap, &guard.waiting)))
                    .find(|(cap, running)| *running >= cap.limit)
                    .map(|(cap, running)| (cap.ancestor.clone(), cap.limit, running));
                let about = first.as_ref().map_or_else(LeaseMeta::default, |key| {
                    meta(model.0[key].brief.operation.as_deref().unwrap(), key)
                });
                let claim = registry
                    .claim_with_lease_within(named.as_deref(), station, LONG, about.clone(), &guard)
                    .unwrap();
                match (claim, first, full) {
                    (LeaseClaim::Empty, None, _) => {}
                    (LeaseClaim::Capped(refusal), Some(_), Some(full)) => {
                        let said = (refusal.ancestor, refusal.limit, refusal.running);
                        assert_eq!(said, full, "step {step}");
                    }
                    (LeaseClaim::Leased(lease), Some(key), None) => {
                        let kept = model.0.get_mut(&key).unwrap();
                        kept.claims += 1;
                        kept.state = "claimed";
                        kept.lapsed = false;
                        assert_eq!(
                            (lease.key(), lease.station(), lease.number(), lease.meta()),
                            (key.as_str(), station, kept.claims, &about),
                            "step {step}"
                        );
                        remembered.push(lease.clone());
                        kept.lease = Some(lease);
                    }
                    (claim, first, full) => {
                        panic!("step {step}: {claim:?} for {first:?}, full {full:?}")
                    }
                }
            }
            9 => {
                let Some(key) = some_key else { continue };
                let kept = model.0.get_mut(&key).unwrap();
                let mine = kept
                    .lease
                    .as_ref()
                    .is_some_and(|lease| lease.station() == station);
                assert_eq!(registry.renew(&key, station, LONG).unwrap(), mine);
                if mine {
                    kept.lapsed = false;
                    kept.lease = registry.lease(&key).unwrap();
                }
            }
            10 | 11 => {
                // A Station goes dark with one of its claims.
                let live: Vec<Lease> = model
                    .0
                    .values()
                    .filter(|kept| !kept.lapsed)
                    .filter_map(|kept| kept.lease.clone())
                    .collect();
                let Some(lease) = dice.pick(&live) else {
                    continue;
                };
                let lapsed = lapse(registry.as_ref(), lease.key(), lease.station());
                let kept = model.0.get_mut(lease.key()).unwrap();
                kept.lapsed = true;
                kept.lease = Some(lapsed.clone());
                remembered.push(lapsed);
            }
            12..=14 => {
                // Many of the leases somebody read are not the one of now.
                let recent = &remembered[remembered.len().saturating_sub(8)..];
                let Some(lease) = dice.pick(recent).cloned() else {
                    continue;
                };
                let kept = &model.0[lease.key()];
                let takes = kept.lapsed && kept.lease.as_ref() == Some(&lease);
                if dice.roll(2) == 0 {
                    let recovered = registry.recover(&lease, 2, "hq").unwrap();
                    let wanted = takes.then_some(if lease.number() < 2 {
                        LeaseRecovery::Requeued
                    } else {
                        LeaseRecovery::Failed
                    });
                    assert_eq!(recovered, wanted, "step {step}");
                    if recovered == Some(LeaseRecovery::Failed) {
                        let filed = registry.filed_brief(lease.key()).unwrap().unwrap();
                        let outcome = filed.outcome.expect("a lost outcome");
                        assert!(outcome.is_lost());
                        model.end(lease.key(), false, outcome);
                    } else if takes {
                        let kept = model.0.get_mut(lease.key()).unwrap();
                        kept.state = "new";
                        kept.lease = None;
                        kept.lapsed = false;
                    }
                } else {
                    let handed = registry
                        .hand_over(&lease, station, LONG, LeaseMeta::default())
                        .unwrap();
                    assert_eq!(handed.is_some(), takes, "step {step}");
                    if let Some(handed) = handed {
                        assert_eq!(handed.number(), lease.number());
                        let kept = model.0.get_mut(lease.key()).unwrap();
                        kept.lapsed = false;
                        kept.lease = Some(handed);
                    }
                }
            }
            15 | 16 => {
                let Some(key) = dice.pick(&model.keys("claimed")).cloned() else {
                    continue;
                };
                let kept = model.0[&key].clone();
                let holder = kept.lease.as_ref().map(|lease| lease.station().to_owned());
                let station = match &holder {
                    Some(holder) if dice.roll(3) != 0 => holder.as_str(),
                    _ => station,
                };
                let mine = kept
                    .lease
                    .as_ref()
                    .is_some_and(|lease| lease.station() == station);
                let ok = dice.roll(2) == 0;
                let outcome = if ok {
                    MissionOutcome::bare(true)
                } else {
                    MissionOutcome::failed(format!("step {step}"))
                };
                let filed = registry
                    .finish(&kept.brief, &outcome, ok, None, Some(station))
                    .unwrap();
                assert_eq!(filed, mine, "step {step}");
                if filed {
                    model.end(&key, ok, outcome);
                }
            }
            17 => {
                let Some(key) = some_key else { continue };
                let kept = model.0.get_mut(&key).unwrap();
                let claimed = kept.state == "claimed";
                assert_eq!(registry.request_cancel(&key, 5.5).unwrap(), claimed);
                kept.cancelled |= claimed;
            }
            18 => {
                let Some(key) = some_key else { continue };
                let kept = model.0.get_mut(&key).unwrap();
                let operation = kept.brief.operation.clone().unwrap();
                let vetting = Vetting {
                    verdict: VettingVerdict::Hold,
                    findings: vec![Finding::new(FindingKind::Rate, "too many")],
                };
                if kept.state == "held" {
                    let back = if dice.roll(2) == 0 {
                        registry.requeue_held(&operation, &key).unwrap()
                    } else {
                        kept.cleared = true;
                        registry
                            .release_held(&operation, &key, "ada", 7.25)
                            .unwrap()
                            .key()
                            == key
                    };
                    assert!(back, "step {step}");
                    kept.state = "new";
                } else {
                    let held = registry
                        .hold_brief(&operation, &key, &vetting, 6.5)
                        .unwrap();
                    assert_eq!(held.is_some(), kept.state == "new", "step {step}");
                    if held.is_some() {
                        kept.state = "held";
                    }
                }
            }
            _ => {
                let Some(key) = some_key else { continue };
                let again = registry.requeue_failed(&key, &Clone::clone).unwrap();
                let kept = model.0.get_mut(&key).unwrap();
                let failed = kept.state == "failed";
                assert_eq!(
                    matches!(again, super::store::Reentry::Queued(_)),
                    failed,
                    "step {step}"
                );
                if failed {
                    kept.state = "new";
                    kept.claims = 0;
                    kept.ended = None;
                }
            }
        }
        compare(&model, handles[(at + 1) % handles.len()].as_ref(), step);
    }
    let ended = model.keys("done").len() + model.keys("failed").len();
    assert!(ended > 50, "the steps went somewhere: {ended} ended");
}

/// What another Station reads after a step is what the rules say.
fn compare(model: &Model, registry: &dyn TestRegistry, step: usize) {
    let queue: Vec<String> = registry
        .list_new()
        .unwrap()
        .iter()
        .map(Brief::key)
        .collect();
    assert_eq!(queue, model.queue(), "step {step}");
    assert_eq!(registry.leases().unwrap(), model.leases(), "step {step}");
    let expired: Vec<Lease> = registry.expired().unwrap();
    let lapsed: Vec<Lease> = model
        .0
        .values()
        .filter(|kept| kept.lapsed)
        .filter_map(|kept| kept.lease.clone())
        .collect();
    assert_eq!(expired, lapsed, "step {step}");
    let cancelled: Vec<String> = registry.cancel_requests().unwrap().into_keys().collect();
    let asked: Vec<String> = model
        .0
        .iter()
        .filter(|(_, kept)| kept.cancelled && kept.state == "claimed")
        .map(|(key, _)| key.clone())
        .collect();
    assert_eq!(cancelled, asked, "step {step}");
    if step % 25 != 24 {
        return;
    }
    for (key, kept) in &model.0 {
        let filed = registry.filed_brief(key).unwrap().unwrap();
        assert_eq!(
            (
                filed.state.as_str(),
                filed.runs,
                &filed.outcome,
                &filed.brief
            ),
            (kept.state, kept.claims, &kept.ended, &kept.brief),
            "step {step}: {key}"
        );
        if kept.cleared && !matches!(kept.state, "done" | "failed") {
            assert!(registry.clearance(key).unwrap().is_some(), "{key}");
        }
    }
}
