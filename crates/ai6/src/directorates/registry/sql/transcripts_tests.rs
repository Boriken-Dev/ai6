//! What people and Agents said, moved: Moneypenny's log, the Runs' contexts and the Run ledgers. A
//! refusal quotes none of it, and what is left of each goes back as it was.

use std::io;

use super::moves_tests::{
    columns, has_table, insert, int, is_instant, make_earlier, make_version_4, raw, statements_of,
    text,
};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry};
use crate::bounds::Limit;
use crate::directorates::m::roster::RouteRef;
use crate::directorates::registry::accounts::AccountRef;
use crate::directorates::registry::assistant_log::{
    AssistantLogEntry, AssistantLogEvent, AssistantTurn,
};
use crate::directorates::registry::backend::*;
use crate::directorates::registry::contexts::{ContextOwner, ContextSource, RunContext};
use crate::directorates::registry::ledgers::LedgerWrite;
use crate::directorates::registry::limits::RegistryLimits;

/// Kept to the microsecond, so this is what a record gives back.
const AT: f64 = 1_766_000_000.25;

/// What no message may say.
const SECRET: &str = "hunter2";

fn entry(n: u32, event: AssistantLogEvent) -> AssistantLogEntry {
    let mut entry = AssistantLogEntry::new("c-1", "ada", event, "said \"é\"\n", AT + f64::from(n));
    entry.id = format!("entry-{n:05}");
    entry
}

/// An entry of each shape: with data whose numbers, nulls and names must come back as they were.
fn entries() -> Vec<AssistantLogEntry> {
    let of = |kind: &str, data: serde_json::Value| -> AssistantLogEvent {
        let entry = serde_json::json!({
            "id": "e", "conversation": "c", "person": "p", "at": 1.0, "kind": kind, "data": data,
        });
        serde_json::from_value::<AssistantLogEntry>(entry)
            .unwrap()
            .event
    };
    let odd = serde_json::json!({
        "whole": 1, "real": 1.0, "small": 1e-7, "large": u64::MAX, "below": i64::MIN,
        "none": null, "": [[], {}, [null, true, "é\u{1}"]], "z": 0.1, "a": "b",
    });
    let full = AssistantTurn {
        station: Some("hq".to_owned()),
        run: Some("r-1".to_owned()),
        agent: Some("M".to_owned()),
        route: Some(RouteRef::new(
            "claude",
            Some("opus".to_owned()),
            Some("team".to_owned()),
        )),
        account: Some(AccountRef::new("team", "alice")),
        model: Some("opus-4".to_owned()),
        tokens: Some(12_345),
        cost_micro_usd: Some(0),
    };
    vec![
        entry(0, AssistantLogEvent::Moneypenny),
        entry(
            1,
            of("tool_call", serde_json::json!({"arguments": odd.clone()})),
        )
        .turn(full)
        .spent(7, 9),
        entry(2, of("a_kind_of_later", odd)).turn(AssistantTurn::default()),
        entry(3, AssistantLogEvent::Person(None)),
        entry(
            4,
            of(
                "source",
                serde_json::json!({
                    "source": "stations", "scope": {"station_id": "hq"}, "ok": false,
                    "reason": "Station away",
                }),
            ),
        ),
    ]
}

fn insert_entry(database: &coqui_db::Database, entry: &AssistantLogEntry) {
    let record = serde_json::to_string(entry).unwrap();
    insert(
        database,
        "INSERT INTO ai6_assistant_log \
         (id, conversation, person, at_micros, bytes, entry, revision) \
         VALUES ($1, $2, $3, $4, $5, $6, 1)",
        &[
            entry.id.as_str().into(),
            entry.conversation.as_str().into(),
            entry.person.as_str().into(),
            i64::try_from(entry.micros()).unwrap().into(),
            record.len().into(),
            record.into(),
        ],
    );
}

fn context(run: &str, owner: ContextOwner, content: String) -> RunContext {
    RunContext {
        run: run.to_owned(),
        owner,
        station: "hq".to_owned(),
        handler: "claude".to_owned(),
        format: "claude-code-jsonl".to_owned(),
        source: ContextSource::Harness,
        filed_at: AT,
        cut_from: Some(9_000_000),
        content,
    }
}

fn of_conversation() -> ContextOwner {
    ContextOwner::Conversation {
        conversation: "c-1".to_owned(),
    }
}

fn of_mission() -> ContextOwner {
    ContextOwner::Mission {
        operation: "G".to_owned(),
        mission: "m-1".to_owned(),
    }
}

fn insert_context(database: &coqui_db::Database, context: &RunContext) {
    insert(
        database,
        "INSERT INTO ai6_run_contexts \
         (run, conversation, operation, filed_micros, record, content, revision) \
         VALUES ($1, $2, $3, $4, $5, $6, 1)",
        &[
            context.run.as_str().into(),
            context.conversation().unwrap_or_default().into(),
            context.operation().unwrap_or_default().into(),
            context.micros().into(),
            serde_json::to_string(context).unwrap().into(),
            context.content.as_str().into(),
        ],
    );
}

const HEADER: &str = r#"{"format":"coqui-acp-history","version":1,"id":"5f0f6d6e-3f3c-4f1a-8a52-1c1e6f0b9a77","origin":{"harness":"ai6"}}"#;

fn prompt(text: &str) -> String {
    format!(
        r#"{{"method":"session/prompt","params":{{"prompt":[{{"text":"{text}","type":"text"}}]}}}}"#
    )
}

/// A ledger of `lines`, whose first `cut` went, as the builds before kept it.
fn insert_ledger(database: &coqui_db::Database, mission: &str, cut: i64, lines: &[String]) {
    let bytes: usize = lines.iter().map(|line| line.len() + 1).sum();
    insert(
        database,
        "INSERT INTO ai6_run_ledgers \
         (mission, operation, header, updated_micros, cut, next_seq, bytes, revision) \
         VALUES ($1, 'G', $2, 1766000000250000, $3, $4, $5, 1)",
        &[
            mission.into(),
            HEADER.into(),
            cut.into(),
            (cut + i64::try_from(lines.len()).unwrap()).into(),
            bytes.into(),
        ],
    );
    for (seq, line) in (cut..).zip(lines) {
        insert(
            database,
            "INSERT INTO ai6_run_ledger_lines (mission, seq, line, revision) \
             VALUES ($1, $2, $3, 1)",
            &[mission.into(), seq.into(), line.as_str().into()],
        );
    }
}

fn with_limits(location: &str, change: impl FnOnce(&mut RegistryLimits)) -> SqlRegistry {
    let mut limits = RegistryLimits::default();
    change(&mut limits);
    let options = SqlOptions::default().into_builder().limits(limits).build();
    options.open_sql_registry(location).unwrap()
}

#[test]
fn entries_of_every_shape_move_whole_and_back() {
    on_each_database(|location| {
        make_version_4(location);
        let mut entries = entries();
        for entry in &entries {
            insert_entry(&raw(location), entry);
        }
        // With the spacing of another writer: its text and its size stay.
        let spaced = r#"{"id":"entry-00009", "conversation":"c-2","person":"bob","at":5.5,"kind":"moneypenny"}"#;
        insert(
            &raw(location),
            "INSERT INTO ai6_assistant_log VALUES ('entry-00009', 'c-2', 'bob', 5500000, 86, $1, 1)",
            &[spaced.into()],
        );
        let registry = SqlRegistry::open(location).unwrap();
        assert!(!has_table(&raw(location), "ai6_assistant_log"));
        assert_eq!(registry.assistant_log("c-1").unwrap(), entries);
        let listed = registry.assistant_conversations(None).unwrap();
        assert_eq!(listed.len(), 2);
        let size: usize = entries
            .iter()
            .map(|entry| serde_json::to_vec(entry).unwrap().len())
            .sum();
        assert_eq!(
            (listed[0].bytes, listed[0].entries, listed[0].last_at),
            (size as u64, 5, AT + 4.0)
        );
        assert_eq!((listed[1].bytes, listed[1].first_at), (86, 5.5));
        let added = entry(20, AssistantLogEvent::Tools);
        registry.log_assistant_entry(&added).unwrap();
        entries.push(added);
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        let of = |id: &str, column: &str| {
            format!("SELECT {column} FROM ai6_assistant_log WHERE id = '{id}'")
        };
        assert_eq!(text(location, &of("entry-00009", "entry")), spaced);
        for entry in &entries {
            let wanted = serde_json::to_string(entry).unwrap();
            assert_eq!(text(location, &of(&entry.id, "entry")), wanted);
            let database = raw(location);
            let numbers =
                ["bytes", "at_micros"].map(|column| int(&database, &of(&entry.id, column)));
            let micros = i64::try_from(entry.micros()).unwrap();
            assert_eq!(numbers, [i64::try_from(wanted.len()).unwrap(), micros]);
        }
        let again = SqlRegistry::open(location).unwrap();
        assert_eq!(again.assistant_log("c-1").unwrap(), entries);
    });
}

#[test]
fn what_is_pruned_from_the_log_goes_from_the_kept_log() {
    on_each_database(|location| {
        make_version_4(location);
        for entry in &entries() {
            insert_entry(&raw(location), entry);
        }
        let registry = SqlRegistry::open(location).unwrap();
        let kept = || {
            int(
                &raw(location),
                "SELECT count(*) FROM ai6_kept_assistant_log",
            )
        };
        let removed = registry.prune_assistant_log(Some(AT + 1.0), Limit::UNBOUNDED);
        assert_eq!((removed.unwrap(), kept()), (1, 4));
        let newest = registry.assistant_log("c-1").unwrap().pop().unwrap();
        let size = serde_json::to_vec(&newest).unwrap().len() as u64;
        let removed = registry.prune_assistant_log(None, Limit::at(size));
        assert_eq!((removed.unwrap(), kept()), (3, 1));
        assert_eq!(registry.assistant_log("c-1").unwrap(), [newest]);
    });
}

#[test]
fn contexts_move_whole_and_back_and_the_deleted_ones_do_not() {
    on_each_database(|location| {
        make_version_4(location);
        // More than is read at once, twice.
        let long = format!("{{\"é\":\"{}\"}}\n", "line ".repeat(400_000));
        let whole = context("r-1", of_conversation(), long.clone());
        let bare = RunContext {
            cut_from: None,
            source: ContextSource::Events,
            ..context("r-2", of_mission(), String::new())
        };
        let gone = context("r-3", of_conversation(), long);
        for context in [&whole, &bare, &gone] {
            insert_context(&raw(location), context);
        }
        // Room for two: filing the fourth takes the two filed first.
        let registry = with_limits(location, |limits| limits.contexts.records = Limit::at(3));
        assert_eq!(registry.run_context("r-1").unwrap(), Some(whole.clone()));
        assert_eq!(registry.run_context("r-2").unwrap(), Some(bare.clone()));
        let mut later = context("r-4", of_mission(), "later".to_owned());
        later.filed_at = AT + 1.0;
        registry.file_run_context(&later).unwrap();
        assert_eq!(registry.run_context("r-1").unwrap(), None);
        let left = "SELECT count(*) FROM ai6_kept_run_contexts";
        assert_eq!(int(&raw(location), left), 2);
        // The same Run's context again: only its content is another.
        let again = context("r-3", of_conversation(), "again".to_owned());
        registry.file_run_context(&again).unwrap();
        assert_eq!(
            registry.conversation_contexts("c-1").unwrap(),
            std::slice::from_ref(&again)
        );
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        for wanted in [&bare, &again, &later] {
            for (column, held) in [
                ("record", serde_json::to_string(wanted).unwrap()),
                ("content", wanted.content.clone()),
                (
                    "operation",
                    wanted.operation().unwrap_or_default().to_owned(),
                ),
                (
                    "conversation",
                    wanted.conversation().unwrap_or_default().to_owned(),
                ),
            ] {
                let asked = format!(
                    "SELECT {column} FROM ai6_run_contexts WHERE run = '{}'",
                    wanted.run
                );
                assert_eq!(text(location, &asked), held, "{} of {}", column, wanted.run);
            }
        }
        let count = "SELECT count(*) FROM ai6_run_contexts";
        assert_eq!(int(&raw(location), count), 3);
    });
}

#[test]
fn ledgers_move_whole_go_on_and_go_back() {
    on_each_database(|location| {
        make_version_4(location);
        // Two Missions whose lines are told apart, each turn of one line, one cut before.
        let lines = |of: &str, count: usize| -> Vec<String> {
            (0..count)
                .map(|n| prompt(&format!("{of} {n} {}", "é".repeat(n % 40))))
                .collect()
        };
        let (long, short) = (lines("long", 1_205), lines("short", 3));
        insert_ledger(&raw(location), "m-long", 5, &long);
        insert_ledger(&raw(location), "m-short", 0, &short);
        let of_each_kind = "SELECT count(*) FROM ai6_rec_run_ledger_lines WHERE opens_turn";
        let registry = SqlRegistry::open(location).unwrap();
        if location.starts_with("postgres") {
            assert_eq!(int(&raw(location), of_each_kind), 1_208);
        }
        let read = registry.run_ledger("m-long").unwrap().unwrap();
        assert_eq!((read.cut, read.updated_at), (5, AT));
        assert_eq!((read.header.as_str(), &read.lines), (HEADER, &long));
        assert_eq!(
            registry.run_ledger("m-short").unwrap().unwrap().lines,
            short
        );
        drop(registry);

        // A bound that holds the last 200 lines: the next write cuts what the move brought.
        let added = [prompt("added")];
        let bound: usize = long[1_006..]
            .iter()
            .chain(&added)
            .map(|line| line.len() + 1)
            .sum();
        let registry = with_limits(location, |limits| {
            limits.ledgers.ledger_bytes = Limit::at(bound as u64);
        });
        let write = LedgerWrite::new("m-long", "G", HEADER, &added, AT + 1.0);
        registry.append_run_ledger(&write).unwrap();
        let read = registry.run_ledger("m-long").unwrap().unwrap();
        assert_eq!((read.cut, read.lines.len()), (5 + 1_006, 200));
        let kept = "SELECT count(*) FROM ai6_kept_run_ledger_lines WHERE mission = 'm-long'";
        assert_eq!(
            int(&raw(location), kept),
            199,
            "what was cut went there too"
        );
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        let database = raw(location);
        let of =
            |column: &str| format!("SELECT {column} FROM ai6_run_ledgers WHERE mission = 'm-long'");
        let counters = ["cut", "next_seq", "bytes", "updated_micros"]
            .map(|column| int(&database, &of(column)));
        let held = i64::try_from(bound).unwrap();
        assert_eq!(counters, [1_011, 1_211, held, 1_766_000_001_250_000]);
        let line = "SELECT line FROM ai6_run_ledger_lines WHERE mission = 'm-long' AND seq = 1210";
        assert_eq!(text(location, line), added[0]);
        let again = SqlRegistry::open(location).unwrap();
        assert_eq!(again.run_ledger("m-long").unwrap(), Some(read));
    });
}

#[test]
fn a_transcript_that_does_not_read_stops_the_start_by_name_and_is_not_quoted() {
    on_each_database(|location| {
        make_earlier(location);
        let entry = format!(r#"{{"id":"e-1","at":"{SECRET}"}}"#);
        let other = format!(
            r#"{{"id":"{SECRET}","conversation":"c","person":"p","at":1.0,"kind":"tools"}}"#
        );
        let context = format!(r#"{{"run":"r-1","{SECRET}":1}}"#);
        for (table, key, planted) in [
            (
                "ai6_assistant_log",
                "e-1",
                "VALUES ('e-1', 'c', 'p', 1, 1, $1, 1)",
            ),
            (
                "ai6_run_contexts",
                "r-1",
                "VALUES ('r-1', 'c', '', 1, $1, 'hunter2', 1)",
            ),
        ]
        .into_iter()
        .flat_map(|(table, key, values)| {
            let texts = if key == "e-1" {
                vec![&entry, &other]
            } else {
                vec![&context]
            };
            texts
                .into_iter()
                .map(move |text| (table, key, (values, text)))
        }) {
            let (values, text) = planted;
            insert(
                &raw(location),
                &format!("INSERT INTO {table} {values}"),
                &[text.as_str().into()],
            );
            let refused = SqlRegistry::open(location).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            let said = refused.to_string();
            assert!(said.contains(key) && said.contains(table), "{said}");
            assert!(!said.contains(SECRET), "{said}");
            let reading = SqlOptions::default().into_builder().migrate(false).build();
            let found = reading.rows_to_move(location).unwrap().unwrap();
            assert!(!format!("{found:?}").contains(SECRET), "{found:?}");
            insert(&raw(location), &format!("DELETE FROM {table}"), &[]);
        }
        SqlRegistry::open(location).unwrap();
    });
}

#[test]
fn each_transcript_table_has_a_column_for_each_field() {
    on_each_database(|location| {
        SqlRegistry::open(location).unwrap();
        let database = raw(location);
        for (table, wanted, at) in [
            (
                "ai6_rec_assistant_log",
                "at bytes conversation cut_from data id kind person spent_micro_usd spent_tokens \
                 text turn_account_account turn_account_pool turn_agent turn_cost_micro_usd \
                 turn_model turn_noted turn_route_handler turn_route_model turn_route_pool \
                 turn_run turn_station turn_tokens",
                "at",
            ),
            (
                "ai6_rec_run_contexts",
                "content conversation cut_from filed_at format handler mission operation run \
                 source station",
                "filed_at",
            ),
            (
                "ai6_rec_run_ledgers",
                "cut header mission next_seq operation updated_at written",
                "updated_at",
            ),
        ] {
            let wanted: Vec<&str> = wanted.split_whitespace().collect();
            assert_eq!(columns(&database, table), wanted, "{table}");
            assert!(is_instant(&database, table, at), "{table}");
        }
        assert_eq!(
            columns(&database, "ai6_rec_run_ledger_lines"),
            ["line", "mission", "opens_turn", "seq", "start"]
        );
    });
}

#[test]
fn a_write_past_a_ledger_s_bound_asks_a_few_questions_however_long_it_is() {
    on_each_database(|location| {
        let registry = with_limits(location, |limits| {
            limits.ledgers.ledger_bytes = Limit::at(30_000);
        });
        let first: Vec<String> = (0..400).map(|n| prompt(&format!("first {n}"))).collect();
        let write = LedgerWrite::new("m-1", "G", HEADER, &first, AT);
        registry.append_run_ledger(&write).unwrap();
        let next = [prompt("next")];
        let write = LedgerWrite::new("m-1", "G", HEADER, &next, AT + 1.0);
        let sent = statements_of(&registry, || registry.append_run_ledger(&write).unwrap());
        assert!(sent <= 11, "{sent}");
        assert!(registry.run_ledger("m-1").unwrap().unwrap().cut > 0);
    });
}

#[cfg(feature = "sqlite")]
#[test]
fn a_read_of_what_was_said_uses_an_index() {
    let store = crate::directorates::registry::suite::SqliteStore::new();
    let location = store.location();
    SqlRegistry::open(&location).unwrap();
    for (sql, wanted) in [
        (
            "SELECT id FROM ai6_rec_assistant_log WHERE conversation = 'c' ORDER BY at, id",
            "(conversation=?)",
        ),
        (
            "SELECT conversation, min(at), sum(bytes) FROM ai6_rec_assistant_log \
             WHERE person = 'p' GROUP BY conversation",
            "COVERING INDEX",
        ),
        (
            "SELECT run FROM ai6_rec_run_contexts WHERE conversation = 'c' ORDER BY filed_at, run",
            "(conversation=?)",
        ),
        (
            "SELECT seq FROM ai6_rec_run_ledger_lines WHERE mission = 'm' AND opens_turn = 1 \
             AND start >= 5 ORDER BY start LIMIT 1",
            "(mission=? AND opens_turn=? AND start>?)",
        ),
    ] {
        let plan = super::moves_tests::plan_of(&location, sql, &[]);
        assert!(
            plan.contains("SEARCH") && plan.contains(wanted) && !plan.contains("TEMP B-TREE"),
            "{sql}: {plan}"
        );
    }
}
