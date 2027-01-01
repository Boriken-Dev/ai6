// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Every kind of stored record, as a newer version left it: read past the field this version does not know, or refused.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::accounts::{AccountProfile, AccountRef};
use super::agent_links::AgentLinkRecord;
use super::agent_records::{AgentOutcome, AgentOutcomeReport};
use super::api_keys::ApiKeyRecord;
use super::assistant_log::{AssistantLogEntry, AssistantLogEvent};
use super::contexts::{ContextOwner, ContextSource, RunContext};
use super::holds::RosterHold;
use super::ledgers::LedgerWrite;
use super::logbook::StationReport;
use super::mission_issues::{
    IssueLink, IssueProposal, IssueQuestion, IssueReply, OutboxEntry, OutboxKind, QuestionState,
    ReplyState,
};
use super::mission_waits::{MissionWait, MissionWaitKind};
use super::newer::{DOCUMENTS, KINDS, Kind, Newer};
use super::oo_preferences::OoPreferences;
use super::principals::PrincipalRecord;
use super::suite::{Store, TestRegistry, backend_tests};
use super::timeline::TimelineEvent;
use crate::bounds::Limit;
use crate::directorates::m::review::ReviewGate;
use crate::directorates::medical::usage::UsageTotals;

/// The name of the field a newer version stored, and what it holds: neither is to be said anywhere but the name.
const FIELD: &str = "of_a_newer_version";
const HELD: &str = "what-only-the-record-may-say";

/// What a record is worth in the tests of every kind: two of them, `a-1` and `b-1`, stored; the ones a list or a read
/// still finds; and `a-1` written again.
struct Exercise {
    store: fn(&dyn TestRegistry),
    found: fn(&dyn TestRegistry) -> Vec<String>,
    again: fn(&dyn TestRegistry),
}

/// A standing order.
fn order() -> super::sleepers::Sleeper {
    serde_json::from_value(json!({"schedule": "0 7 * * *", "title": "t", "prompt": "p"})).unwrap()
}

/// Links an issue to each of the two Missions, which its comments, questions and replies need.
fn linked(registry: &dyn TestRegistry) {
    for mission in ["a-1", "b-1"] {
        let link: IssueLink = serde_json::from_value(json!({
            "operation": "G", "mission_id": mission, "tracker": "github", "item": "o/r#1",
            "relation": "source", "state": "active", "linked_by": "m", "linked_at": 1.0,
        }))
        .unwrap();
        registry.link_issue(&link).unwrap();
    }
}

fn question(mission: &str, entry: &str) -> IssueQuestion {
    IssueQuestion {
        id: String::new(),
        mission_id: mission.to_owned(),
        tracker: "github".to_owned(),
        item: "o/r#1".to_owned(),
        entry: entry.to_owned(),
        asked_at: 1.0,
        expires_at: 9.0,
        state: QuestionState::Open,
    }
}

fn reply(mission: &str, id: &str) -> IssueReply {
    IssueReply {
        id: id.to_owned(),
        mission_id: mission.to_owned(),
        tracker: "github".to_owned(),
        item: "o/r#1".to_owned(),
        author_id: "maint".to_owned(),
        author: "Maint".to_owned(),
        body: "yes".to_owned(),
        created: "t".to_owned(),
        state: ReplyState::Pending,
        operator: false,
        dropped: None,
    }
}

/// How the kinds that are read past are stored, listed and written again. A kind this does not name stops the build.
fn exercise(kind: Kind) -> Option<Exercise> {
    const AT: f64 = 1_798_000_000.0;
    let named = |store, found, again| {
        Some(Exercise {
            store,
            found,
            again,
        })
    };
    match kind {
        Kind::Account => named(
            |registry| {
                for name in ["a-1", "b-1"] {
                    let account = AccountRef::new("p", name);
                    let profile = AccountProfile {
                        handler: "claude".to_owned(),
                        kind: "claude-oauth-token".to_owned(),
                        provider: None,
                        settings: crate::provider_settings::ChosenSettings::new(),
                        notices: Vec::new(),
                        operations: vec!["G".to_owned()],
                        priority: 1,
                        max_concurrent: None,
                        off: false,
                        labels: std::collections::BTreeMap::new(),
                        sealed_login: false,
                        login: None,
                    };
                    registry.declare_account(&account, "hq", &profile).unwrap();
                }
            },
            |registry| {
                let states = registry.accounts().unwrap();
                states
                    .into_iter()
                    .map(|state| state.account.account)
                    .collect()
            },
            |registry| {
                let account = AccountRef::new("p", "a-1");
                registry.limit_account(&account, AT * 2.0).unwrap();
            },
        ),
        Kind::Context => named(
            |registry| {
                for run in ["a-1", "b-1"] {
                    registry.file_run_context(&context(run, AT)).unwrap();
                }
            },
            |registry| {
                ["a-1", "b-1"]
                    .into_iter()
                    .filter(|run| matches!(registry.run_context(run), Ok(Some(_))))
                    .map(str::to_owned)
                    .collect()
            },
            |registry| {
                registry
                    .file_run_context(&context("a-1", AT + 1.0))
                    .unwrap()
            },
        ),
        Kind::AssistantLog => named(
            |registry| {
                for (id, at) in [("a-1", AT), ("b-1", AT + 1.0)] {
                    registry.log_assistant_entry(&said(id, at)).unwrap();
                }
            },
            |registry| {
                let entries = registry.assistant_log("c").unwrap();
                entries.into_iter().map(|entry| entry.id).collect()
            },
            |registry| registry.log_assistant_entry(&said("a-1", AT)).unwrap(),
        ),
        Kind::AgentRecord => named(
            |registry| {
                for agent in ["a-1", "b-1"] {
                    registry
                        .record_agent_outcome(&outcome(agent, "one"))
                        .unwrap();
                }
            },
            |registry| {
                let records = registry.agent_records().unwrap();
                records.into_iter().map(|record| record.agent).collect()
            },
            |registry| {
                registry
                    .record_agent_outcome(&outcome("a-1", "two"))
                    .unwrap();
            },
        ),
        Kind::Usage => named(
            |registry| {
                for mission in ["a-1", "b-1"] {
                    spend(registry, mission);
                }
            },
            |registry| {
                ["a-1", "b-1"]
                    .into_iter()
                    .filter(|mission| {
                        matches!(registry.mission_usage(Some("G"), mission), Ok(Some(_)))
                    })
                    .map(str::to_owned)
                    .collect()
            },
            |registry| spend(registry, "a-1"),
        ),
        Kind::Timeline => named(
            |registry| {
                for action in ["a-1", "b-1"] {
                    registry
                        .record_event(&TimelineEvent::new("lifecycle", action, "G", AT))
                        .unwrap();
                }
            },
            |registry| {
                let events = registry.timeline_events("G").unwrap();
                events.into_iter().map(|event| event.action).collect()
            },
            |_| {},
        ),
        Kind::Logbook => named(
            |registry| {
                for station in ["a-1", "b-1"] {
                    registry
                        .file_station_report(&StationReport::new(station, "fine", AT as i64))
                        .unwrap();
                }
            },
            |registry| {
                ["a-1", "b-1"]
                    .into_iter()
                    .filter(|station| registry.logbook(station).is_ok_and(|book| !book.is_empty()))
                    .map(str::to_owned)
                    .collect()
            },
            |registry| {
                registry
                    .file_station_report(&StationReport::new("a-1", "still", AT as i64 + 1))
                    .unwrap();
            },
        ),
        Kind::Ledger => named(
            |registry| {
                for mission in ["a-1", "b-1"] {
                    append(registry, mission, AT);
                }
            },
            |registry| {
                ["a-1", "b-1"]
                    .into_iter()
                    .filter(|mission| matches!(registry.run_ledger(mission), Ok(Some(_))))
                    .map(str::to_owned)
                    .collect()
            },
            |registry| append(registry, "a-1", AT + 1.0),
        ),
        Kind::Audit => named(
            |registry| {
                for id in ["a-1", "b-1"] {
                    let entry = json!({
                        "id": id, "actor": "ada", "action": "mission.create", "operation": "G", "target": "m", "at": AT,
                    });
                    registry
                        .record_audit(&serde_json::from_value(entry).unwrap())
                        .unwrap();
                }
            },
            |registry| {
                let records = registry.audit_records().unwrap();
                records.into_iter().map(|record| record.id).collect()
            },
            |_| {},
        ),
        Kind::IssueLinks => named(
            linked,
            |registry| {
                let links = registry.active_issue_links().unwrap();
                links.into_iter().map(|link| link.mission_id).collect()
            },
            |registry| registry.set_issue_branch("a-1", Some("work")).unwrap(),
        ),
        Kind::IssueOutbox => named(
            |registry| {
                linked(registry);
                for mission in ["a-1", "b-1"] {
                    let entry = OutboxEntry::new(
                        "G",
                        mission,
                        "github",
                        "o/r#1",
                        OutboxKind::Comment,
                        "m",
                        1.0,
                    );
                    registry.queue_outbox(&entry).unwrap();
                }
            },
            |registry| {
                let entries = registry.outbox_entries(None).unwrap();
                entries.into_iter().map(|entry| entry.mission_id).collect()
            },
            |registry| {
                let entries = registry.outbox_entries(Some("a-1")).unwrap();
                registry
                    .begin_outbox_send(&entries[0].id, 1, AT)
                    .unwrap()
                    .expect("the entry is due");
            },
        ),
        Kind::IssueQuestions => named(
            |registry| {
                linked(registry);
                for mission in ["a-1", "b-1"] {
                    registry
                        .ask_issue_question(&question(mission, "ox-1"))
                        .unwrap();
                }
            },
            |registry| {
                let questions = registry.open_issue_questions().unwrap();
                let missions: BTreeSet<_> = questions
                    .into_iter()
                    .map(|question| question.mission_id)
                    .collect();
                missions.into_iter().collect()
            },
            |registry| {
                // An issue has one open question at a time.
                let first = registry.issue_questions("a-1").unwrap().remove(0);
                assert!(
                    registry
                        .settle_issue_question("a-1", &first.id, QuestionState::Expired)
                        .unwrap()
                );
                registry
                    .ask_issue_question(&question("a-1", "ox-2"))
                    .unwrap();
            },
        ),
        Kind::IssueReplies => named(
            |registry| {
                linked(registry);
                for mission in ["a-1", "b-1"] {
                    assert!(registry.store_issue_reply(&reply(mission, "c-1")).unwrap());
                }
            },
            |registry| {
                let replies = registry.pending_issue_replies().unwrap();
                let missions: BTreeSet<_> =
                    replies.into_iter().map(|reply| reply.mission_id).collect();
                missions.into_iter().collect()
            },
            |registry| {
                assert!(registry.store_issue_reply(&reply("a-1", "c-2")).unwrap());
            },
        ),
        Kind::IssueProposal => named(
            |registry| {
                for mission in ["a-1", "b-1"] {
                    let proposal: IssueProposal = serde_json::from_value(json!({
                        "id": "", "operation": "G", "mission_id": mission, "proposer": "agent:007",
                        "specs": [{"tracker": "github", "title": "One"}], "state": "pending", "at": 1.0,
                    }))
                    .unwrap();
                    registry.propose_issues(&proposal).unwrap();
                }
            },
            |registry| {
                let proposals = registry.issue_proposals(None).unwrap();
                proposals
                    .into_iter()
                    .map(|proposal| proposal.mission_id)
                    .collect()
            },
            |registry| {
                let proposals = registry.issue_proposals(Some("a-1")).unwrap();
                registry
                    .decide_issue_proposal(&proposals[0].id, false, "ada", false)
                    .unwrap();
            },
        ),
        Kind::MissionReview => named(
            |registry| {
                for mission in ["a-1", "b-1"] {
                    registry
                        .put_mission_review(&super::reviews::review_for_test(mission))
                        .unwrap()
                        .unwrap();
                }
            },
            |registry| {
                ["a-1", "b-1"]
                    .into_iter()
                    .filter(|mission| {
                        registry
                            .mission_reviews(mission)
                            .is_ok_and(|all| all.len() == 1)
                    })
                    .map(str::to_owned)
                    .collect()
            },
            |registry| {
                let review = registry
                    .mission_review("a-1", ReviewGate::Output)
                    .unwrap()
                    .unwrap();
                registry.put_mission_review(&review).unwrap().unwrap();
            },
        ),
        Kind::MissionWait => named(
            |registry| {
                for mission in ["a-1", "b-1"] {
                    registry.keep_mission_wait(&wait(mission)).unwrap();
                }
            },
            |registry| {
                let waits = registry
                    .station_mission_waits("hq", MissionWaitKind::ALL[0])
                    .unwrap();
                waits.into_iter().map(|wait| wait.mission_id).collect()
            },
            |registry| registry.keep_mission_wait(&wait("a-1")).unwrap(),
        ),
        Kind::SourceCursor => named(
            |registry| {
                for provider in ["a-1", "b-1"] {
                    registry.set_source_cursor("G", provider, "one").unwrap();
                }
            },
            |registry| {
                ["a-1", "b-1"]
                    .into_iter()
                    .filter(|provider| matches!(registry.source_cursor("G", provider), Ok(Some(_))))
                    .map(str::to_owned)
                    .collect()
            },
            |registry| registry.set_source_cursor("G", "a-1", "two").unwrap(),
        ),
        Kind::Station => named(
            |registry| {
                for station in ["a-1", "b-1"] {
                    registry
                        .check_in(station, crate::wire::CheckIn::default())
                        .unwrap();
                }
            },
            |registry| {
                let stations = registry.stations(Duration::from_secs(600)).unwrap();
                stations
                    .into_iter()
                    .map(|record| record.station().to_owned())
                    .collect()
            },
            |registry| {
                // A Station says all of itself each time; what it was told by a newer one it says again.
                let mut stations = registry.stations(Duration::from_secs(600)).unwrap();
                stations.retain(|record| record.station() == "a-1");
                let check_in = stations.remove(0).into_check_in();
                registry.check_in("a-1", check_in).unwrap();
            },
        ),
        Kind::Sleeper => named(
            |registry| {
                for name in ["a-1", "b-1"] {
                    registry
                        .authorize_sleeper("G", name, &order(), "ada", 1_798_000_000)
                        .unwrap();
                }
            },
            |registry| {
                let approved =
                    |name: &&str| matches!(registry.sleeper_authorization("G", name), Ok(Some(_)));
                let names = ["a-1", "b-1"].into_iter().filter(approved);
                names.map(str::to_owned).collect()
            },
            |registry| {
                assert!(
                    registry
                        .set_sleeper_disabled("G", "a-1", true, "ada", 1_798_000_001)
                        .unwrap()
                );
            },
        ),
        Kind::TrialSuite => named(
            |registry| {
                for id in ["a-1", "b-1"] {
                    let mut suite: Value = serde_json::from_str(include_str!(
                        "../../../../../examples/trials/suite.json"
                    ))
                    .unwrap();
                    suite["id"] = json!(id);
                    registry
                        .put_trial_suite("G", &serde_json::from_value(suite).unwrap())
                        .unwrap();
                }
            },
            |registry| {
                let suites = registry.trial_suites("G").unwrap();
                suites.into_iter().map(|suite| suite.id).collect()
            },
            |_| {},
        ),
        Kind::Principal => named(
            |registry| {
                for id in ["a-1", "b-1"] {
                    registry
                        .note_principal(&PrincipalRecord::new(id, id, AT))
                        .unwrap();
                }
            },
            |registry| {
                let people = registry.principals().unwrap();
                people.into_iter().map(|person| person.id).collect()
            },
            |registry| {
                assert!(
                    registry
                        .note_principal(&PrincipalRecord::new("a-1", "Ada", AT * 1.1))
                        .unwrap()
                );
            },
        ),
        Kind::OoPreferences => named(
            |registry| {
                for person in ["a-1", "b-1"] {
                    registry
                        .put_oo_preferences(person, &OoPreferences::read(r#"{"version":1}"#))
                        .unwrap();
                }
            },
            |registry| {
                ["a-1", "b-1"]
                    .into_iter()
                    .filter(|person| matches!(registry.oo_preferences(person), Ok(Some(_))))
                    .map(str::to_owned)
                    .collect()
            },
            |registry| {
                registry
                    .put_oo_preferences("a-1", &OoPreferences::read(r#"{"version":1}"#))
                    .unwrap();
            },
        ),
        Kind::AgentLink => named(
            |registry| {
                for id in ["a-1", "b-1"] {
                    let link = AgentLinkRecord::new(id, "ada", "laptop", format!("peer-{id}"), AT);
                    registry.bind_agent_link(&link, Limit::at(5)).unwrap();
                    registry.confirm_agent_link(id, AT + 1.0).unwrap();
                }
            },
            |registry| {
                let links = registry.agent_links(Some("ada")).unwrap();
                links.into_iter().map(|link| link.link_id).collect()
            },
            |registry| {
                registry
                    .revoke_agent_link("a-1", AT + 2.0)
                    .unwrap()
                    .unwrap();
            },
        ),
        Kind::ApiKey => named(
            |registry| {
                for id in ["a-1", "b-1"] {
                    registry.put_api_key(&api_key(id, AT)).unwrap();
                }
            },
            |registry| {
                let keys = registry.api_keys(Some("ada")).unwrap();
                keys.into_iter().map(|key| key.id).collect()
            },
            |registry| {
                assert!(registry.touch_api_key("a-1", AT + 90.0, 60.0).unwrap());
            },
        ),
        Kind::Hold => named(
            |registry| {
                for agent in ["a-1", "b-1"] {
                    registry.put_hold(&hold(agent, AT)).unwrap();
                }
            },
            |registry| {
                let holds = registry.holds("G").unwrap();
                holds.into_iter().map(|hold| hold.agent).collect()
            },
            |registry| registry.put_hold(&hold("a-1", AT + 1.0)).unwrap(),
        ),
        Kind::StationStop => named(
            |registry| {
                for station in ["a-1", "b-1"] {
                    stop(registry, station);
                }
            },
            |registry| {
                let stops = registry.station_stops().unwrap();
                stops.into_iter().map(|stop| stop.station).collect()
            },
            |registry| stop(registry, "a-1"),
        ),
        // A sign-in has a test of its own, and so has a final report, which only its Run's Station files. A referral is
        // read by one name, and so is the opening of a Report.
        Kind::AccessToken | Kind::FinalReport | Kind::Referral | Kind::ReportOpening => None,
        Kind::AgentLinkCode
        | Kind::Factor
        | Kind::ClearanceGrant
        | Kind::ClassAuthorization
        | Kind::Approval
        | Kind::AgentRole
        | Kind::Configuration
        | Kind::Quarantine
        | Kind::Control
        | Kind::Brief
        | Kind::Run
        | Kind::Charge
        | Kind::Report
        | Kind::Cable
        | Kind::Mail
        | Kind::Sealed
        | Kind::SealingKey
        | Kind::Lease
        | Kind::MissionId
        | Kind::StationSettings
        | Kind::CableQuotas
        | Kind::IssueCursors
        | Kind::AccessTokenDigests
        | Kind::Cancels
        | Kind::Frames
        | Kind::Codes
        | Kind::Factors
        | Kind::Marks => None,
    }
}

fn context(run: &str, at: f64) -> RunContext {
    let owner = ContextOwner::Conversation {
        conversation: "c".into(),
    };
    RunContext::new(
        run,
        owner,
        "hq",
        "acp",
        "events",
        ContextSource::Events,
        at,
        "{}\n".to_owned(),
    )
}

fn said(id: &str, at: f64) -> AssistantLogEntry {
    let mut entry = AssistantLogEntry::new("c", "ada", AssistantLogEvent::Moneypenny, "Two.", at);
    entry.id = id.to_owned();
    entry
}

fn outcome(agent: &str, key: &str) -> AgentOutcomeReport {
    AgentOutcomeReport::new(agent, Some("G".into()), AgentOutcome::Failed, key, 1.0)
}

fn spend(registry: &dyn TestRegistry, mission: &str) {
    let delta = UsageTotals {
        input: 10,
        cost_micro_usd: 5,
        ..UsageTotals::default()
    };
    registry
        .record_usage(Some("G"), mission, "run", &delta, 1_798_000_000)
        .unwrap();
}

fn append(registry: &dyn TestRegistry, mission: &str, at: f64) {
    let header = r#"{"schema":"ledger","version":1}"#;
    let line = [r#"{"kind":"text","text":"a"}"#.to_owned()];
    registry
        .append_run_ledger(&LedgerWrite::new(mission, "G", header, &line, at))
        .unwrap();
}

fn wait(mission: &str) -> MissionWait {
    MissionWait::new(mission, MissionWaitKind::ALL[0], "hq", "one", "waits")
}

fn api_key(id: &str, at: f64) -> ApiKeyRecord {
    let scopes = vec!["config.manage@config:plugin".to_owned()];
    ApiKeyRecord::new(id, format!("uk-{id}"), "ada", "Ada", "deploy", scopes, at)
}

fn hold(agent: &str, at: f64) -> RosterHold {
    RosterHold::new("G", agent, None, "failing", "m", at)
}

fn stop(registry: &dyn TestRegistry, station: &str) {
    registry
        .stop_station(station, Some(Duration::from_secs(600)), "upgrade", "ada")
        .unwrap();
}

/// `text`, a stored record or a list of them, as a newer version would have stored it: with one more field.
fn newer(text: &str) -> String {
    let mut record: Value = serde_json::from_str(text).unwrap();
    match &mut record {
        Value::Array(entries) => {
            for entry in entries {
                entry[FIELD] = json!(HELD);
            }
        }
        record => record[FIELD] = json!(HELD),
    }
    record.to_string()
}

/// The stored texts of `kind`, by what each holds of `a-1` and `b-1`; none where each field has a column.
fn texts(registry: &dyn TestRegistry, kind: Kind) -> Vec<String> {
    let mut texts = Vec::new();
    registry.change_stored(kind, &mut |_, text| {
        texts.push(text.to_owned());
        text.to_owned()
    });
    texts
}

/// `found`, unless it is `expected`: then what of `kind` failed.
fn same<T: PartialEq + std::fmt::Debug>(
    kind: Kind,
    found: T,
    expected: T,
    says: &str,
) -> Result<(), String> {
    if found == expected {
        return Ok(());
    }
    Err(format!("{kind:?} {says}: {found:?}, not {expected:?}"))
}

/// Stores two records of `kind`, puts a field of a newer version in each, writes them again, and spoils one.
fn read_past_kept_and_listed(
    kind: Kind,
    exercise: &Exercise,
    store: &dyn Store,
) -> Result<(), String> {
    let registry = store.handle();
    let registry = registry.as_ref();
    let both = || vec!["a-1".to_owned(), "b-1".to_owned()];
    (exercise.store)(registry);
    same(
        kind,
        sorted((exercise.found)(registry)),
        both(),
        "is not found",
    )?;
    let records = registry.change_stored(kind, &mut |_, text| newer(text));
    if records == 0 {
        let columns = kind.tables().is_empty() && !registry.stores_indented_json();
        return same(kind, columns, true, "has records nobody found");
    }
    same(kind, records, 2, "has other records")?;
    same(
        kind,
        sorted((exercise.found)(registry)),
        both(),
        "is not read past a field it does not know",
    )?;

    (exercise.again)(registry);
    let left = texts(registry, kind);
    let kept = left.iter().filter(|text| text.contains(HELD)).count();
    let whole = matches!(
        kind,
        Kind::Context
            | Kind::AssistantLog
            | Kind::MissionWait
            | Kind::SourceCursor
            | Kind::Hold
            | Kind::StationStop
    );
    same(
        kind,
        kept,
        if whole { 1 } else { 2 },
        "does not keep the field",
    )?;

    let spoiled = registry.change_stored(kind, &mut |place, text| {
        if place.contains("b-1") || text.contains("b-1") {
            "{".to_owned()
        } else {
            text.to_owned()
        }
    });
    same(kind, spoiled, 2, "has other records")?;
    same(
        kind,
        sorted((exercise.found)(registry)),
        // Preferences that cannot be read are kept as they are, and answer with their defaults.
        if kind == Kind::OoPreferences {
            both()
        } else {
            vec!["a-1".to_owned()]
        },
        "takes its list with it",
    )
}

fn a_field_a_newer_version_stored_is_read_past_and_one_unreadable_record_hides_no_other(
    new: fn() -> Box<dyn Store>,
) {
    let mut asked = 0;
    let mut failed = Vec::new();
    for entry in KINDS {
        let Some(exercise) = exercise(entry.kind) else {
            continue;
        };
        asked += 1;
        failed.extend(read_past_kept_and_listed(entry.kind, &exercise, new().as_ref()).err());
    }
    assert!(
        failed.is_empty(),
        "{} of {asked} kinds:\n{}",
        failed.len(),
        failed.join("\n")
    );
    let said = super::newer::said();
    assert!(
        said.iter()
            .any(|line| line.starts_with("person \"") && line.ends_with("cannot be read")),
        "{said:?}"
    );
    assert!(
        said.iter().any(|line| line.contains(FIELD)),
        "a field that is read past is named: {said:?}"
    );
    assert!(!said.iter().any(|line| line.contains(HELD)), "{said:?}");
}

#[test]
fn every_kind_on_file() {
    a_field_a_newer_version_stored_is_read_past_and_one_unreadable_record_hides_no_other(|| {
        Box::new(super::suite::FileStore::new())
    });
}

#[cfg(feature = "sqlite")]
#[test]
fn every_kind_on_sqlite() {
    a_field_a_newer_version_stored_is_read_past_and_one_unreadable_record_hides_no_other(|| {
        Box::new(super::suite::SqliteStore::new())
    });
}

#[cfg(feature = "postgres")]
#[test]
fn every_kind_on_postgres() {
    if super::suite::PostgresStore::new().is_none() {
        return;
    }
    a_field_a_newer_version_stored_is_read_past_and_one_unreadable_record_hides_no_other(|| {
        Box::new(super::suite::PostgresStore::new().expect("a PostgreSQL server"))
    });
}

/// Whether `T` refuses a record for a field it does not know. A record of nothing but such a field is refused for it by a
/// strict type, and for what is missing by one that reads past it.
fn refuses<T: DeserializeOwned>() -> bool {
    serde_json::from_value::<T>(json!({ FIELD: 1 }))
        .err()
        .is_some_and(|error| error.to_string().contains("unknown field"))
}

/// What a stored type is called, and whether it refuses a field it does not know.
type Refusal = (&'static str, fn() -> bool);

#[test]
fn a_record_that_says_what_is_allowed_is_refused_for_a_field_this_version_does_not_know() {
    use super::{
        approvals, charges, clearance, controls, factors, reports, runs, sealed, store, vetting,
    };
    for entry in KINDS {
        let strict: &[Refusal] = match entry.kind {
            Kind::AgentLinkCode => &[("code", refuses::<super::agent_links::StoredCode>)],
            Kind::Factor => &[("document", refuses::<factors::Stored>)],
            Kind::ClearanceGrant => &[("grant", refuses::<clearance::ClearanceGrant>)],
            Kind::ClassAuthorization => {
                &[("authorization", refuses::<approvals::ClassAuthorization>)]
            }
            Kind::Approval => &[
                ("request", refuses::<approvals::ApprovalRequest>),
                ("decision", refuses::<approvals::Approval>),
            ],
            Kind::AgentRole => &[("role", refuses::<crate::directorates::m::roster::AgentRole>)],
            Kind::Quarantine => &[("quarantine", refuses::<super::quarantine::Quarantine>)],
            Kind::Control => &[("control", refuses::<controls::ControlRecord>)],
            Kind::Brief => &[
                ("brief", refuses::<store::Brief>),
                ("proposal", refuses::<store::MissionProposal>),
                ("held", refuses::<vetting::HeldBrief>),
                ("clearance", refuses::<vetting::Clearance>),
            ],
            Kind::Run => &[
                ("run", refuses::<runs::RunRecord>),
                ("launch", refuses::<runs::RunLaunch>),
                ("start", refuses::<runs::RunStart>),
            ],
            Kind::Charge => &[("charge", refuses::<charges::ChargeRecord>)],
            Kind::Report => &[
                ("report", refuses::<reports::Report>),
                ("source", refuses::<reports::ReportSource>),
                ("clearance", refuses::<reports::ReportClearance>),
            ],
            Kind::Cable => &[("cable", refuses::<super::cables::Cable>)],
            Kind::Mail => &[("mail", refuses::<super::gateway_relay::GatewayMail>)],
            Kind::Sealed => &[("value", refuses::<sealed::SealedRecord>)],
            Kind::SealingKey => &[("key", refuses::<sealed::StationSealingKey>)],
            Kind::Lease => &[
                ("brief", refuses::<store::LeaseRecord>),
                ("named", refuses::<store::NamedLeaseFile>),
                ("headquarters", refuses::<store::HeadquartersLeaseFile>),
            ],
            Kind::MissionId => &[("issued", refuses::<store::IssuedId>)],
            Kind::StationSettings => &[("settings", refuses::<store::StationSettingsFile>)],
            // Each family is read by its own type, which `m::config` tests.
            Kind::Configuration => &[],
            kind => {
                assert!(
                    !matches!(entry.newer, Newer::Refused(_)),
                    "{kind:?} is refused by the table and by no type here"
                );
                continue;
            }
        };
        assert!(
            matches!(entry.newer, Newer::Refused(why) if !why.is_empty()),
            "{:?} is refused, and the table says otherwise",
            entry.kind
        );
        for (part, refused) in strict {
            assert!(
                refused(),
                "{:?} reads past a field in its {part}",
                entry.kind
            );
        }
    }
}

/// The folders and files the sources of the file Registry name in its root.
fn folders(source: &str) -> BTreeSet<String> {
    let code = source
        .split("\n#[cfg(test)]\nmod tests {")
        .next()
        .unwrap_or_default();
    let code: String = code.split_whitespace().collect();
    ["root.join(\"", "root().join(\"", "relay_root().join(\""]
        .into_iter()
        .flat_map(|call| code.split(call).skip(1).collect::<Vec<_>>())
        .filter_map(|rest| rest.split('"').next())
        .map(str::to_owned)
        .collect()
}

/// Of `kept`, what no kind of [`KINDS`] names.
fn unsaid(
    kept: &BTreeSet<String>,
    said: impl Fn(&super::newer::Entry) -> &'static [&'static str],
) -> Vec<String> {
    kept.iter()
        .filter(|name| {
            !KINDS
                .iter()
                .any(|entry| said(entry).contains(&name.as_str()))
        })
        .cloned()
        .collect()
}

#[test]
fn every_kind_of_stored_record_says_what_a_field_of_a_newer_version_does() {
    let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/directorates/registry");
    let mut files = BTreeSet::new();
    for entry in std::fs::read_dir(sources).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        if name.ends_with(".rs") && !name.ends_with("_tests.rs") && name != "suite.rs" {
            files.extend(folders(&std::fs::read_to_string(&path).unwrap()));
        }
    }
    assert!(
        files.contains("principals") && files.contains("cables"),
        "{files:?}"
    );
    assert_eq!(
        unsaid(&files, |entry| entry.files),
        Vec::<String>::new(),
        "the file Registry keeps these, and no kind in `newer::KINDS` names them: say there whether a field of a newer \
         version is read past and kept, or refuses the record"
    );

    let tables: BTreeSet<String> = include_str!("sql/schema/sqlite.catalog.txt")
        .lines()
        .filter_map(|line| line.strip_prefix("column "))
        .filter_map(|line| line.split_whitespace().next())
        // A column for each field, whose version the database says; the configuration, a kind of its own; and what
        // coqui-db keeps for itself.
        .filter(|table| {
            table.starts_with("ai6_")
                && !table.starts_with("ai6_rec_")
                && !table.starts_with("ai6_config_")
        })
        .map(str::to_owned)
        .collect();
    assert!(tables.contains("ai6_principals"), "{tables:?}");
    assert_eq!(
        unsaid(&tables, |entry| entry.tables),
        Vec::<String>::new(),
        "the SQL Registry keeps these tables, and no kind in `newer::KINDS` names them"
    );

    for entry in KINDS {
        for name in entry.files {
            assert!(
                files.contains(*name),
                "{:?} names {name}, which nothing keeps",
                entry.kind
            );
        }
        for name in entry.tables {
            assert!(
                tables.contains(*name),
                "{:?} names {name}, which is no table",
                entry.kind
            );
        }
    }
    let new =
        folders("impl FileRegistry { fn place(&self) { self.root\n    .join(\"dead-drops\") } }");
    assert_eq!(unsaid(&new, |entry| entry.files), ["dead-drops"]);
}

fn a_link_a_newer_version_wrote_more_in_gives_no_tools_and_is_revoked(store: &dyn Store) {
    let registry = store.handle();
    let registry = registry.as_ref();
    let exercise = exercise(Kind::AgentLink).unwrap();
    (exercise.store)(registry);
    assert!(registry.agent_link("a-1").unwrap().unwrap().may_use_tools());
    registry.change_stored(Kind::AgentLink, &mut |_, text| newer(text));
    let link = registry.agent_link("a-1").unwrap().unwrap();
    assert!(link.is_newer() && !link.may_use_tools());
    let known = registry.agent_link_for_peer("peer-a-1").unwrap().unwrap();
    assert!(!known.may_use_tools());
    // Nobody else's link is kept from being made, and this one still counts for its person.
    let other = AgentLinkRecord::new("c-1", "ada", "desk", "peer-c-1", 1_798_000_000.0);
    let bound = registry.bind_agent_link(&other, Limit::at(2)).unwrap();
    assert_eq!(bound, super::agent_links::AgentLinkBind::PersonFull);
    let bound = registry.bind_agent_link(&other, Limit::at(3)).unwrap();
    assert_eq!(bound, super::agent_links::AgentLinkBind::Bound);
    let revoked = registry.revoke_agent_link("a-1", 1_798_000_009.0).unwrap();
    assert!(revoked.unwrap().revoked());
}

fn a_key_a_newer_version_wrote_more_in_lets_nobody_in_and_is_removed(store: &dyn Store) {
    let registry = store.handle();
    let registry = registry.as_ref();
    registry
        .put_api_key(&api_key("a-1", 1_798_000_000.0))
        .unwrap();
    assert!(
        registry
            .api_key("a-1")
            .unwrap()
            .unwrap()
            .admits_at(1_798_000_001.0)
    );
    if registry.change_stored(Kind::ApiKey, &mut |_, text| newer(text)) == 0 {
        return;
    }
    assert!(
        !registry
            .api_key("a-1")
            .unwrap()
            .unwrap()
            .admits_at(1_798_000_001.0)
    );
    assert_eq!(registry.api_keys(Some("ada")).unwrap().len(), 1);
    assert!(registry.remove_api_key("a-1").unwrap().is_some());
    assert!(registry.api_key("a-1").unwrap().is_none());
}

fn a_sign_in_a_newer_version_wrote_more_in_lets_nobody_in_and_is_revoked(store: &dyn Store) {
    let registry = store.handle();
    let registry = registry.as_ref();
    let now = crate::directorates::registry::store::unix_time().unwrap();
    let record = super::store::access_token_for_test(now);
    registry.store_access_token(&record).unwrap();
    assert!(
        registry
            .find_access_token(record.digest())
            .unwrap()
            .is_some()
    );
    if registry.change_stored(Kind::AccessToken, &mut |_, text| newer(text)) == 0 {
        return;
    }
    assert!(
        registry
            .find_access_token(record.digest())
            .unwrap()
            .is_none()
    );
    assert!(registry.login_by_id(record.token_id()).unwrap().is_none());
    assert_eq!(
        registry
            .revoke_person_logins(record.person_id(), &[])
            .unwrap(),
        1
    );
    let left = texts(registry, Kind::AccessToken);
    assert!(
        left.iter()
            .all(|text| text.contains(HELD) && text.contains("revoked_at")),
        "the newer version sees it revoked, with its own field: {left:?}"
    );
    assert!(!registry.revoke_access_token(record.token_id()).unwrap());
}

fn a_second_factor_that_cannot_be_read_is_not_none(store: &dyn Store) {
    let registry = store.handle();
    let registry = registry.as_ref();
    for key in ["a-1", "b-1"] {
        registry
            .factor_update("totp", key, &mut |_| {
                Ok(super::factors::FactorChange::Put("{}".to_owned()))
            })
            .unwrap();
    }
    let changed = registry.change_stored(Kind::Factor, &mut |_, text| {
        if text.contains("a-1") {
            newer(text)
        } else {
            text.to_owned()
        }
    });
    if changed == 0 {
        return;
    }
    assert!(registry.factor_get("totp", "a-1").is_err());
    let write = registry.factor_update("totp", "a-1", &mut |held| {
        panic!("nothing decides on what cannot be read: {held:?}")
    });
    assert!(write.is_err());
    let listed = registry.factor_documents("totp").unwrap();
    assert_eq!(listed, [("b-1".to_owned(), "{}".to_owned())]);
}

fn a_final_report_of_a_newer_version_is_read(store: &dyn Store) {
    let registry = store.handle();
    let registry = registry.as_ref();
    let run = super::runs::NewRun::builder("a-1", "m-1", "s-1")
        .number(1, None)
        .build();
    let opened = registry
        .open_run_at(run, Duration::from_secs(60), 1.0)
        .unwrap();
    let report = super::runs::FinalReport::new("a-1", "m-1", "done", 2.0, Limit::at(64));
    registry
        .file_final_report(&report, &opened.station, opened.fence)
        .unwrap();
    registry.change_stored(Kind::FinalReport, &mut |_, text| newer(text));
    assert_eq!(registry.final_report("a-1").unwrap(), Some(report));
}

backend_tests!(
    a_link_a_newer_version_wrote_more_in_gives_no_tools_and_is_revoked,
    a_key_a_newer_version_wrote_more_in_lets_nobody_in_and_is_removed,
    a_sign_in_a_newer_version_wrote_more_in_lets_nobody_in_and_is_revoked,
    a_second_factor_that_cannot_be_read_is_not_none,
    a_final_report_of_a_newer_version_is_read,
);

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort_unstable();
    names.dedup();
    names
}

/// The families of documents `source` keeps: what a constant holds that is named a family, or that is handed to a store
/// of documents. `known` holds the constants of the other files, for one that is imported.
fn families(source: &str, known: &std::collections::BTreeMap<String, String>) -> BTreeSet<String> {
    let own = constants(source);
    let value = |name: &str| own.get(name).or_else(|| known.get(name)).cloned();
    let mut found: BTreeSet<String> = own
        .iter()
        .filter(|(name, _)| name.ends_with("FAMILY"))
        .map(|(_, value)| value.clone())
        .collect();
    for call in ["factor_", "doc_", "RegistryTable::"] {
        for (at, _) in source.match_indices(call) {
            let Some((_, rest)) = source[at..].split_once('(') else {
                continue;
            };
            let named = rest
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .filter(|word| !word.is_empty())
                .take(4)
                .find(|word| {
                    word.len() > 1 && word.chars().all(|c| c.is_ascii_uppercase() || c == '_')
                });
            found.extend(named.and_then(value));
        }
    }
    found
}

/// Each `const NAME: &str = "value"` of `source`.
fn constants(source: &str) -> std::collections::BTreeMap<String, String> {
    source
        .split("const ")
        .skip(1)
        .filter_map(|rest| {
            let (name, rest) = rest.split_once(": &str =")?;
            let value = rest.trim_start().strip_prefix('"')?.split('"').next()?;
            Some((name.to_owned(), value.to_owned()))
        })
        .collect()
}

/// The sources under `folder` that are no tests, each without its own tests.
fn sources_in(folder: &Path, into: &mut Vec<String>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        if name.contains("tests") || name == "suite.rs" || name == "newer.rs" {
            continue;
        }
        if path.is_dir() {
            sources_in(&path, into);
        } else if name.ends_with(".rs") {
            let text = std::fs::read_to_string(&path).unwrap();
            let own = text.split("\nmod tests {").next().unwrap();
            into.push(own.to_owned());
        }
    }
}

#[test]
fn every_family_of_documents_says_what_a_field_of_a_newer_version_does() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = Vec::new();
    sources_in(&here.join("src"), &mut sources);
    let gateway = here.join("../universal-exports/src");
    let whole = gateway.is_dir();
    if whole {
        sources_in(&gateway, &mut sources);
    }
    let known = sources.iter().flat_map(|text| constants(text)).collect();
    let kept: BTreeSet<String> = sources
        .iter()
        .flat_map(|text| families(text, &known))
        .collect();
    let said: BTreeSet<String> = DOCUMENTS
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect();
    assert_eq!(said.len(), DOCUMENTS.len(), "a family is named twice");
    assert_eq!(
        kept.difference(&said).collect::<Vec<_>>(),
        Vec::<&String>::new(),
        "these families of documents are kept, and `newer::DOCUMENTS` does not name them: say there whether a field of a \
         newer version is read past, or refuses the document"
    );
    if whole {
        assert_eq!(
            said.difference(&kept).collect::<Vec<_>>(),
            Vec::<&String>::new(),
            "`newer::DOCUMENTS` names these, and nothing keeps them"
        );
    }
    let new =
        "const DROPS: &str = \"dead-drops\"; fn f() { store.factor_update(DROPS, key, edit) }";
    assert_eq!(
        families(new, &known).into_iter().collect::<Vec<_>>(),
        ["dead-drops"]
    );
}

#[test]
fn a_document_that_says_what_is_allowed_is_refused_for_a_field_this_version_does_not_know() {
    use super::{node_grants, pins, repair_requests};
    for (name, refused) in [
        ("pins", refuses::<pins::AccountPins>()),
        ("station_nodes", refuses::<node_grants::StationNode>()),
        ("node_grants", refuses::<node_grants::NodeGrant>()),
        ("bohio_keys", refuses::<node_grants::BohioKey>()),
        ("node_people", refuses::<node_grants::HostAnswer>()),
        (
            "repair_requests",
            refuses::<repair_requests::RepairRequest>(),
        ),
    ] {
        assert!(
            refused,
            "{name} is read past a field this version does not know"
        );
        let entry = DOCUMENTS.iter().find(|(family, _)| *family == name);
        assert!(matches!(entry, Some((_, Newer::Refused(_)))), "{name}");
    }
}
