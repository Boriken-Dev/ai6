//! What a Mission's Run waits for once its harness has stopped: a check of its result, by a
//! charge or by a person, or the end of a usage limit. Made once here, so that every view says the
//! same.

use std::cell::OnceCell;
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::backend::RegistryBackend;
use super::charges::ChargeRecord;
use super::runs::{RunRecord, RunStatus, holds_verification};
use crate::Degradation;
use crate::directorates::m::charges::{ChargeScope, M_SCOPE};
use crate::directorates::m::roster::Roster;
use crate::wire::times::moment;

/// The audit action of a Mission sent up from the charge that had it.
pub(crate) const HANDOFF: &str = "mission.handoff";

/// How many hand-offs are looked through, newest first.
pub(crate) const HANDOFFS_READ: usize = 500;

/// Who a Mission is sent up to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Handoff {
    /// M's charge.
    M,
    /// A person.
    Person,
}

impl Handoff {
    /// The target of the audit record that sends `run` up.
    pub(crate) fn target(self, run: &RunRecord) -> String {
        let to = match self {
            Self::M => "m",
            Self::Person => "person",
        };
        format!("{} {} {to}", run.mission_id, run.id)
    }
}

/// What a Run waits for.
#[non_exhaustive]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
)]
#[serde(rename_all = "lowercase")]
#[map(rename_all = "lowercase")]
pub enum RunWaitKind {
    /// It ended, and its result waits to be checked.
    Check,
    /// It is parked, and goes on by itself.
    Parked,
}

/// Who checks a Run that ended.
#[non_exhaustive]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
)]
#[serde(rename_all = "lowercase")]
#[map(rename_all = "lowercase")]
pub enum RunChecker {
    /// A charge, at its next turn.
    Charge,
    /// A person: no charge can.
    Person,
}

/// What a Mission's Run waits for, from whom, since and until when.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, guatiao::Schema)]
pub struct RunWait {
    /// The Run's UID.
    pub run_id: String,
    /// What it waits for.
    pub kind: RunWaitKind,
    /// Who checks it; absent for a parked Run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<RunChecker>,
    /// Since when, as Unix seconds, when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
    /// When a parked Run goes on, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<f64>,
    /// All of it in a sentence, which every view shows; a time in it reads `N (Unix seconds)`.
    pub words: String,
}

/// What the Registry holds that says who can check a Run.
#[derive(Default)]
struct Checkers {
    charges: Vec<ChargeRecord>,
    degraded: Vec<(String, Vec<Degradation>)>,
    handed: BTreeSet<String>,
}

/// Says what Missions' Runs wait for, reading who can check one only once, and only when one waits
/// for it.
pub struct RunWaits<'a> {
    registry: &'a dyn RegistryBackend,
    now: f64,
    roster: Option<&'a Roster>,
    checkers: OnceCell<Checkers>,
}

impl<'a> RunWaits<'a> {
    /// What Runs in `registry` wait for at `now`, in Unix seconds.
    pub fn new(registry: &'a dyn RegistryBackend, now: f64) -> Self {
        Self {
            registry,
            now,
            roster: None,
            checkers: OnceCell::new(),
        }
    }

    /// Takes the charge that keeps each Run's Operation from `roster`, an ancestor's where the
    /// Operation has none of its own; without it only the Operation's own charge is one.
    #[must_use]
    pub fn roster(mut self, roster: Option<&'a Roster>) -> Self {
        self.roster = roster;
        self
    }

    /// What the Mission whose Runs are `runs` waits for: a check of the newest Run that ended
    /// without a verdict, though a later one was lost, else its newest Run's limit. `None` for one
    /// that works, or has nothing left to wait for.
    pub fn of(&self, runs: &[RunRecord]) -> Option<RunWait> {
        let newest = |runs: &mut dyn Iterator<Item = &'_ RunRecord>| -> Option<RunRecord> {
            runs.max_by_key(|run| run.number).cloned()
        };
        if let Some(run) = newest(&mut runs.iter().filter(|run| holds_verification(run))) {
            return run.verdict.is_none().then(|| self.check(&run));
        }
        newest(&mut runs.iter())
            .filter(|run| run.status == RunStatus::Parked)
            .map(|run| parked(&run))
    }

    fn check(&self, run: &RunRecord) -> RunWait {
        let (by, who) = match self.checker(run) {
            Ok(scope) => (RunChecker::Charge, format!("by the charge `{scope}`")),
            Err(why) => (RunChecker::Person, format!("by a person: {why}")),
        };
        let since = since(run);
        RunWait {
            run_id: run.id.clone(),
            kind: RunWaitKind::Check,
            by: Some(by),
            since,
            until: None,
            words: format!(
                "run {} ended and waits for a check{} {who}",
                run.number,
                since_words(since)
            ),
        }
    }

    /// The scope of the charge that checks `run`, or why none can.
    fn checker(&self, run: &RunRecord) -> Result<String, String> {
        let known = self.checkers.get_or_init(|| self.read());
        if let Some(advised) = &run.recommendation {
            return Err(format!(
                "{} advises `{}`, which a person confirms or not",
                advised.by,
                ai6_diptel::word_of(&advised.verdict)
            ));
        }
        if known.handed.contains(&Handoff::Person.target(run)) {
            return Err(
                "its charge redispatched the Mission as often as it may and sent it up".to_owned(),
            );
        }
        let Some(operation) = &run.operation else {
            return known.able(M_SCOPE, self.now).map_err(|(why, _)| why);
        };
        if known.handed.contains(&Handoff::M.target(run)) {
            return known.able(M_SCOPE, self.now).map_err(|(why, _)| why);
        }
        let keeper = self
            .roster
            .and_then(|roster| roster.charge_keeper(operation));
        let own = ChargeScope::Operation(keeper.unwrap_or(operation).to_owned()).to_string();
        // M's charge covers for a charge nothing runs, and not for one that is only out of room.
        known.able(&own, self.now).or_else(|(why, unkept)| {
            if unkept && let Ok(scope) = known.able(M_SCOPE, self.now) {
                return Ok(scope);
            }
            Err(why)
        })
    }

    /// What cannot be read leaves the check with a person, who sees it whatever a charge does.
    fn read(&self) -> Checkers {
        let unread = |what: &str, error: std::io::Error| {
            tracing::warn!("who checks a Mission: {what} not read: {error}");
        };
        Checkers {
            charges: self.registry.charges().unwrap_or_else(|error| {
                unread("charges", error);
                Vec::new()
            }),
            degraded: self
                .registry
                .stations(std::time::Duration::MAX)
                .unwrap_or_else(|error| {
                    unread("Stations", error);
                    Vec::new()
                })
                .into_iter()
                .map(|record| {
                    let degraded = record.check_in().degraded.clone();
                    (record.station().to_owned(), degraded)
                })
                .collect(),
            handed: self
                .registry
                .list_audit_by_action(HANDOFF, HANDOFFS_READ)
                .unwrap_or_else(|error| {
                    unread("hand-offs", error);
                    Vec::new()
                })
                .into_iter()
                .map(|record| record.target)
                .collect(),
        }
    }
}

impl Checkers {
    /// `scope` when its charge can take a turn; else why not, and whether nothing runs it at all.
    fn able(&self, scope: &str, now: f64) -> Result<String, (String, bool)> {
        let Some(charge) = self
            .charges
            .iter()
            .find(|charge| charge.scope == scope && charge.lease_expires >= now)
        else {
            return Err((format!("no Station runs the charge `{scope}`"), true));
        };
        let trouble = self
            .degraded
            .iter()
            .filter(|(station, _)| *station == charge.station)
            .flat_map(|(_, degraded)| degraded)
            .filter(|found| found.subject == scope)
            .find_map(|found| match found.kind.as_str() {
                "charge-limit" => Some((
                    format!(
                        "the charge `{scope}` is out of quota, and takes it only when it has room \
                         again"
                    ),
                    false,
                )),
                "charge" => Some((format!("the turns of the charge `{scope}` fail"), false)),
                "charge-unstartable" => Some((
                    format!("the Agent of the charge `{scope}` cannot be started"),
                    true,
                )),
                _ => None,
            });
        trouble.map_or_else(|| Ok(scope.to_owned()), Err)
    }
}

fn since(run: &RunRecord) -> Option<u64> {
    run.result.as_ref().and_then(|result| result.since)
}

fn since_words(since: Option<u64>) -> String {
    since.map_or_else(String::new, |at| format!(" since {}", moment(at as f64)))
}

fn parked(run: &RunRecord) -> RunWait {
    let since = since(run);
    let until = run.parked_until.filter(|until| *until > 0.0);
    let reason = run
        .result
        .as_ref()
        .and_then(|result| result.reason.as_deref())
        .unwrap_or("its Station recorded no reason");
    RunWait {
        run_id: run.id.clone(),
        kind: RunWaitKind::Parked,
        by: None,
        since,
        until,
        words: format!(
            "run {} is parked{}: {reason}{}",
            run.number,
            since_words(since),
            until.map_or_else(String::new, |at| format!("; it goes on at {}", moment(at)))
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::backend::*;
    use super::super::runs::{MissionVerdict, NewRun, OutcomeVerdict, RunResult, RunUpdate};
    use super::super::store::{AuditRecord, FileRegistry};
    use super::*;
    use crate::directorates::m::mission::MissionState;

    const NOW: f64 = 1_790_000_000.0;

    fn ended(registry: &FileRegistry) -> RunRecord {
        let opened = registry
            .open_run(
                NewRun::builder("run-1", "mission-1", "station-1")
                    .operation("G")
                    .build(),
                Duration::from_secs(600),
            )
            .unwrap();
        let mut run = registry
            .update_run(
                "run-1",
                "station-1",
                opened.fence,
                RunUpdate::default().result(RunResult::new(MissionState::Verifying)),
            )
            .unwrap();
        run.result.as_mut().unwrap().since = Some(1_789_999_000);
        run
    }

    fn charge(registry: &FileRegistry, scope: &str) {
        registry
            .claim_charge(scope, "001", "station-1", Duration::from_secs(600))
            .unwrap();
    }

    fn check_in(registry: &FileRegistry, kind: &str, scope: &str) {
        let check_in = crate::wire::CheckIn {
            degraded: vec![Degradation::new(
                kind,
                scope,
                "pool/secret-name",
                Vec::new(),
            )],
            ..Default::default()
        };
        registry.check_in("station-1", check_in).unwrap();
    }

    fn said(registry: &FileRegistry, run: &RunRecord) -> RunWait {
        let now = super::super::store::unix_time().unwrap();
        RunWaits::new(registry, now)
            .of(std::slice::from_ref(run))
            .expect("it waits")
    }

    #[test]
    fn a_run_that_ended_waits_for_its_charge_and_for_a_person_when_no_charge_can() {
        let root = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(root.path());
        let run = ended(&registry);
        let none = said(&registry, &run);
        assert_eq!(none.by, Some(RunChecker::Person));
        assert_eq!(
            none.words,
            "run 1 ended and waits for a check since 1789999000 (Unix seconds) by a person: no \
             Station runs the charge `operation:G`"
        );

        charge(&registry, "operation:G");
        let kept = said(&registry, &run);
        assert_eq!(kept.by, Some(RunChecker::Charge));
        assert!(
            kept.words.ends_with("by the charge `operation:G`"),
            "{}",
            kept.words
        );

        check_in(&registry, "charge-limit", "operation:G");
        let full = said(&registry, &run);
        assert_eq!(full.by, Some(RunChecker::Person));
        assert!(full.words.contains("out of quota"), "{}", full.words);
        assert!(!full.words.contains("secret-name"), "{}", full.words);
        // M's charge does not cover for one that only waits for room.
        charge(&registry, "m");
        assert_eq!(said(&registry, &run).by, Some(RunChecker::Person));
        check_in(&registry, "charge-unstartable", "operation:G");
        assert!(said(&registry, &run).words.ends_with("by the charge `m`"));
    }

    #[test]
    fn a_run_sent_up_or_advised_on_waits_for_a_person_and_one_decided_for_nobody() {
        let root = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(root.path());
        let mut run = ended(&registry);
        charge(&registry, "operation:G");
        let verdict =
            MissionVerdict::new(OutcomeVerdict::Confirmed, "charge:operation:G", NOW, None);
        run.recommendation = Some(verdict.clone());
        let advised = said(&registry, &run);
        assert_eq!(advised.by, Some(RunChecker::Person));
        assert!(advised.words.contains("`confirmed`"), "{}", advised.words);

        run.recommendation = None;
        registry
            .record_audit(&AuditRecord {
                id: uuid::Uuid::new_v4().to_string(),
                actor: "charge:operation:G".to_owned(),
                action: HANDOFF.to_owned(),
                operation: "G".to_owned(),
                resource: None,
                target: Handoff::Person.target(&run),
                at: NOW,
            })
            .unwrap();
        assert!(said(&registry, &run).words.contains("sent it up"));

        run.verdict = Some(verdict);
        assert_eq!(RunWaits::new(&registry, NOW).of(&[run]), None);
    }

    #[test]
    fn a_parked_run_says_why_and_when_it_goes_on_and_a_lost_one_does_not_hide_a_check() {
        let root = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(root.path());
        let run = ended(&registry);
        let mut lost = run.clone();
        (lost.id, lost.number, lost.status) = ("run-2".to_owned(), 2, RunStatus::Lost);
        let waits = RunWaits::new(&registry, NOW);
        assert_eq!(waits.of(&[run.clone(), lost]).unwrap().run_id, "run-1");

        let mut parked = run;
        parked.status = RunStatus::Parked;
        parked.parked_until = Some(NOW + 60.0);
        parked.result = Some(RunResult::new(MissionState::Parked).reason(Some(
            "the usage limit of account pool/one is reached".to_owned(),
        )));
        let wait = waits.of(&[parked]).unwrap();
        assert_eq!(
            (wait.kind, wait.until),
            (RunWaitKind::Parked, Some(NOW + 60.0))
        );
        assert_eq!(
            wait.words,
            "run 1 is parked: the usage limit of account pool/one is reached; it goes on at \
             1790000060 (Unix seconds)"
        );
    }
}
