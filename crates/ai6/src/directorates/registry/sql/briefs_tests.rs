//! The move of the briefs, their leases and the Mission ids, and their tables. What a queue answers
//! is tested with the file Registry beside it (`claims_tests`, `store`, `mission_ids`).

use std::io;
use std::time::Duration;

use coqui_db::Value;

use super::moves_tests::{
    columns, has_table, insert, int, make_earlier, make_version_5, raw, statements_of,
};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry};
use crate::directorates::m::vetting::content_digest;
use crate::directorates::registry::backend::*;
use crate::directorates::registry::bona_fides::{Origin, Provenance};
use crate::directorates::registry::brief_data::LeaseMeta;
use crate::directorates::registry::mission_ids::MissionEntry;
use crate::directorates::registry::outcome::MissionOutcome;
use crate::directorates::registry::purge::kinds;
use crate::directorates::registry::store::{Brief, BriefSearch, LeaseRecovery, MissionProposal};
use crate::directorates::registry::subtree::{LeaseClaim, SubtreeCap, SubtreeGuard};
use crate::directorates::registry::suite::{brief, lapse};

/// Digits below the microsecond, as a Station's clock gives them.
const AT: f64 = 1_766_000_000.123_456_7;
const LONG: Duration = Duration::from_secs(3_600);

/// A state, the text of a brief and the columns beside them.
type Planted<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);

/// A brief with every field one can hold.
fn full(id: &str) -> Brief {
    let value = serde_json::json!({
        "title": "Résumé \"quoted\"\n", "body": "line\ttwo", "id": id,
        "mission_id": format!("uid-{id}"), "handle": format!("G-{id}"), "name": "named",
        "source": "source:github", "operation": "G", "agent": "007", "role": "developer",
        "tags": ["a", "é"], "stations": ["s-1"],
        "web": {"policy": "limited", "hosts": ["*.example.org"]},
        "priority": -3, "url": "https://tracker.example/7",
        "data": {
            "ai6_trial": {"suite": "s", "case": "c", "role": "developer",
                "route": {"handler": "claude", "model": "opus"}, "commit": null,
                "budget": {"turns": 3, "tokens": 9000, "estimate_micro_usd": 5, "seconds": 60},
                "grader": {"file": "out.txt", "equals": "ok"}},
            "asked_at": 1_764_547_200, "assigned_loadouts": [], "compartment": "KESTREL",
            "deliverables": ["branch"], "exposure": ["cable:008"],
            "follow_up": {"tracker": "github", "item": "o/r#31"}, "from_operation": "H",
            "loadouts": ["l-1"],
            "mission_review": {"mission": "m-1", "gate": "output", "iteration": 1, "round": 2,
                "seat": 0},
            "operator_retakes": {"count": 2, "last": {"run": "r", "by": "ada", "at": 7}},
            "retakes": 2, "review": {"plan": "one", "output": "two"},
            "sleeper": {"operation": "G", "name": "nightly", "window": "20261025T0300Z",
                "manual": {"by": "ana"}, "standing": true,
                "sweep": {"source": "gh", "listed": 3, "left_out": 1,
                    "through": {"updated": "u", "item": "i"}}},
            "source": {"provider": "github", "item": "o/r#7", "operation": "G",
                "fingerprint": "f1"},
            "vetting_review": {"brief": {"key": "k", "digest": "sha256:d"}},
            "zz": {"nested": [1, 2.5, 1.0, null, -7, 18_446_744_073_709_551_615_u64, "é"]}
        },
        "created": "2026-12-01T00:00:00Z", "version": 1
    });
    serde_json::from_value(value).unwrap()
}

fn json(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value).unwrap()
}

/// A row of `ai6_briefs` as the build before writes one; `set` gives the columns beside the brief.
fn insert_brief(database: &coqui_db::Database, brief: &Brief, state: &str, set: &[(&str, Value)]) {
    let names: String = set.iter().map(|(name, _)| format!(", {name}")).collect();
    let marks: String = (0..set.len()).map(|n| format!(", ${}", n + 4)).collect();
    let mut params: Vec<Value> = vec![brief.key().into(), state.into(), json(brief).into()];
    params.extend(set.iter().map(|(_, value)| value.clone()));
    insert(
        database,
        &format!("INSERT INTO ai6_briefs (key, state, brief{names}) VALUES ($1, $2, $3{marks})"),
        &params,
    );
}

fn insert_lease(database: &coqui_db::Database, key: &str, station: &str, expires: f64, meta: &str) {
    insert(
        database,
        "INSERT INTO ai6_brief_leases (key, station, expires, number, meta, revision) \
         VALUES ($1, $2, $3, 2, $4, 31)",
        &[key.into(), station.into(), expires.into(), meta.into()],
    );
}

fn provenance(brief: &Brief) -> Provenance {
    Provenance::new(Origin::Source, brief, "hq", 1_764_547_201)
        .principal("github")
        .reference("o/r#7")
        .item_url(Some("https://tracker.example/7".to_owned()))
}

fn vetting() -> serde_json::Value {
    serde_json::json!({"verdict": "hold", "findings": [
        {"kind": "rate", "detail": "too many"}, {"kind": "duplicate", "detail": "as m-1", "related": "m-1"}]})
}

const META: &str = r#"{"agent":"007","mission_id":"uid-claimed","operation":"G","role":null}"#;

/// A brief in each state with all a row holds, and one with nothing it can do without.
fn fill(location: &str) {
    let database = raw(location);
    let null = Value::Null;
    let new = full("new");
    insert_brief(
        &database,
        &new,
        "new",
        &[
            ("provenance", json(&provenance(&new)).into()),
            ("revision", 11_i64.into()),
        ],
    );
    insert_brief(
        &database,
        &brief("bare"),
        "new",
        &[("revision", 12_i64.into())],
    );
    let held = full("held");
    let kept = serde_json::json!({"operation": "G", "brief": held, "vetting": vetting(),
        "held_at": AT, "eligible_at": AT + 60.3});
    let cleared = serde_json::json!({"kinds": ["duplicate", "rate"], "digest": content_digest(&held),
        "by": "ada", "at": AT});
    insert_brief(
        &database,
        &held,
        "held",
        &[
            ("held", kept.to_string().into()),
            ("clearance", cleared.to_string().into()),
            ("provenance", json(&provenance(&held)).into()),
            ("revision", 13_i64.into()),
        ],
    );
    let claimed = full("claimed");
    insert_brief(
        &database,
        &claimed,
        "claimed",
        &[
            ("claims", 2_i64.into()),
            ("provenance", json(&provenance(&claimed)).into()),
            ("cancel_requested_at", (AT + 1.5).into()),
            ("revision", 31_i64.into()),
        ],
    );
    insert_lease(&database, "uid-claimed", "s-1", AT + 60.3, META);
    // Left on a brief that is gone.
    insert_lease(&database, "uid-gone", "s-1", AT, "{}");
    let done = full("done");
    let outcome = serde_json::json!({"state": "done", "mission_id": "uid-done",
        "run_ids": ["r-1"], "agent": null, "branch": "b", "cancel_requested_at": 12.5});
    insert_brief(
        &database,
        &done,
        "done",
        &[
            ("claims", 1_i64.into()),
            ("outcome", outcome.to_string().into()),
            ("transcript", Value::Bytes(b"said \xff\x00".to_vec())),
            ("finished_provenance", json(&provenance(&done)).into()),
            ("report_attempts", 1_i64.into()),
            // What the hold it was released from left behind.
            ("held", kept.to_string().into()),
            ("revision", 14_i64.into()),
        ],
    );
    let failed = brief("failed");
    insert_brief(
        &database,
        &failed,
        "failed",
        &[
            ("outcome", null),
            ("reported", 1_i64.into()),
            ("revision", 15_i64.into()),
        ],
    );
}

/// Every row of the tables the build before wrote, as its database holds it.
fn rows_of_before(location: &str) -> Vec<String> {
    let mut rows = Vec::new();
    for table in [
        "ai6_briefs",
        "ai6_brief_leases",
        "ai6_mission_ids",
        "ai6_mission_counters",
        "ai6_mission_tombstones",
        "ai6_mission_proposals",
        "ai6_source_cursors",
    ] {
        for row in raw(location)
            .read_statement(&format!("SELECT * FROM {table} ORDER BY 1, 2"), &[])
            .unwrap()
            .rows
        {
            rows.push(format!("{table}: {:?}", row.into_values()));
        }
    }
    rows
}

#[test]
fn each_brief_moves_with_every_field_and_back_as_it_was() {
    on_each_database(|location| {
        make_version_5(location);
        fill(location);
        let before = rows_of_before(location);
        let registry = SqlRegistry::open(location).unwrap();
        for id in ["new", "held", "claimed", "done"] {
            let filed = registry.filed_brief(&format!("uid-{id}")).unwrap().unwrap();
            let spent = Brief {
                provenance: None,
                ..filed.brief.clone()
            };
            assert_eq!(json(&spent), json(&full(id)), "{id}");
            assert_eq!(filed.state.as_str(), id);
            let came = filed.brief.provenance;
            // A finished brief answers with the provenance it came with, as the files do.
            assert_eq!(came, Some(provenance(&spent)), "{id}");
        }
        let queue: Vec<String> = registry
            .list_new()
            .unwrap()
            .iter()
            .map(Brief::key)
            .collect();
        assert_eq!(queue, ["manual--bare", "uid-new"]);
        let [lease]: [_; 1] = registry.leases().unwrap().try_into().unwrap();
        assert_eq!((lease.key(), lease.station()), ("uid-claimed", "s-1"));
        assert_eq!(lease.expires().to_bits(), (AT + 60.3).to_bits());
        assert_eq!((lease.number(), json(lease.meta())), (2, META.to_owned()));
        assert_eq!(registry.lease("uid-gone").unwrap(), None);
        let cancelled = registry.cancel_requests().unwrap();
        assert_eq!(cancelled["uid-claimed"].to_bits(), (AT + 1.5).to_bits());
        let [held]: [_; 1] = registry.held_briefs("G", 10).unwrap().try_into().unwrap();
        assert_eq!(held.held_at.to_bits(), AT.to_bits());
        assert_eq!(held.eligible_at, Some(AT + 60.3));
        assert_eq!(serde_json::to_value(&held.vetting).unwrap(), vetting());
        assert_eq!(json(&held.brief), json(&full("held")));
        let clearance = registry.clearance("uid-held").unwrap().unwrap();
        assert_eq!((clearance.by.as_str(), clearance.at), ("ada", AT));
        assert_eq!(clearance.kinds_for(&held.brief).len(), 2);
        let [owed]: [_; 1] = registry
            .unreported_source_briefs()
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(owed.brief.provenance, Some(provenance(&full("done"))));
        assert!(owed.ok && owed.outcome.agent().is_none());
        assert_eq!(owed.outcome.as_ended().unwrap().agent, Some(None), "a null");
        // The newest change first, as the clock of the build before numbered them.
        let found = registry
            .search_briefs(
                &BriefSearch {
                    scan: crate::bounds::Limit::at(1),
                    ..BriefSearch::default()
                },
                9,
            )
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].state, crate::BriefState::Claimed);
        let database = raw(location);
        assert_eq!(
            int(&database, "SELECT count(*) FROM ai6_rec_brief_transcripts"),
            1
        );
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        let mut whole = before.clone();
        whole.retain(|row| !row.contains("uid-gone"));
        assert_eq!(rows_of_before(location), whole, "each text as it was");
        assert!(!has_table(&database, "ai6_kept_briefs"));
        assert_eq!(int(&database, "SELECT count(*) FROM ai6_rec_briefs"), 0);
    });
}

#[test]
fn what_was_done_since_a_move_goes_back_with_it() {
    on_each_database(|location| {
        make_version_5(location);
        fill(location);
        let database = raw(location);
        for (name, last) in [("g", 7_i64), ("h", 1)] {
            insert(
                &database,
                "INSERT INTO ai6_mission_counters (name, last, revision) VALUES ($1, $2, 1)",
                &[name.into(), last.into()],
            );
        }
        insert(
            &database,
            "INSERT INTO ai6_mission_ids (folded, handle, mission_id, entry, revision) \
             VALUES ('g-claimed', 'G-claimed', 'uid-claimed', 'an entry', 1)",
            &[],
        );
        let registry = SqlRegistry::open(location).unwrap();
        // Ended, with a transcript; taken; let go; renamed, so that its entry moves; new; deleted.
        let claimed = registry.read_claimed("uid-claimed").unwrap().unwrap();
        registry
            .rename_mission("uid-claimed", "Another-name")
            .unwrap();
        let lost = MissionOutcome::failed("no");
        assert!(
            registry
                .finish(&claimed, &lost, false, Some(b"log"), Some("s-1"))
                .unwrap()
        );
        let lease = registry
            .claim_with_lease(Some("uid-new"), "s-2", LONG, LeaseMeta::mission("uid-new"))
            .unwrap()
            .unwrap();
        registry.release_held("G", "uid-held", "bob", 9.5).unwrap();
        let entered = registry
            .enter_brief(&brief("person"), &MissionEntry::person(Some("G")))
            .unwrap();
        assert_eq!(entered.handle.as_deref(), Some("G-8"), "the count goes on");
        let entered = entered.key();
        registry.delete_mission("uid-done", None).unwrap();
        registry.set_source_cursor("G", "github", "c-1").unwrap();
        let answers = |registry: &SqlRegistry| {
            let filed: Vec<_> = ["uid-claimed", "uid-new", "uid-held", entered.as_str()]
                .map(|key| registry.filed_brief(key).unwrap().unwrap())
                .into();
            (
                filed,
                registry.leases().unwrap(),
                registry.resolve_mission("another-NAME").unwrap(),
                registry.resolve_mission("G-claimed").unwrap(),
                registry.source_cursor_updated("G", "github").unwrap(),
                registry.mission_deleted("uid-done").unwrap(),
                registry.filed_brief("uid-done").unwrap(),
            )
        };
        let before = answers(&registry);
        assert_eq!(before.1, [lease]);
        assert!(before.5 && before.6.is_none());
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        let rows = rows_of_before(location);
        assert!(
            !rows
                .iter()
                .any(|row| row.contains("ai6_briefs") && row.contains("uid-done"))
        );
        assert_eq!(
            int(
                &database,
                "SELECT count(*) FROM ai6_mission_ids WHERE entry IS NOT NULL"
            ),
            1
        );
        assert_eq!(
            int(
                &database,
                "SELECT count(*) FROM ai6_briefs WHERE key = 'uid-claimed' AND state = 'failed' \
                 AND provenance IS NULL AND finished_provenance IS NOT NULL \
                 AND transcript IS NOT NULL"
            ),
            1
        );
        let again = SqlRegistry::open(location).unwrap();
        assert_eq!(answers(&again), before);
        let next = again
            .enter_brief(&brief("later"), &MissionEntry::person(Some("G")))
            .unwrap();
        assert_eq!(next.handle.as_deref(), Some("G-9"));
    });
}

#[test]
fn a_row_that_does_not_read_stops_the_start_by_name_and_is_not_quoted() {
    on_each_database(|location| {
        make_earlier(location);
        let database = raw(location);
        let good = json(&full("x"));
        let key = "uid-x";
        let other = json(&full("y")).replace("uid-y", "uid-x");
        let held = serde_json::json!({"operation": "G", "brief": serde_json::from_str::<serde_json::Value>(&other).unwrap(),
            "vetting": vetting(), "held_at": 1.0});
        let origin = json(&provenance(&full("x")));
        let bad_title = good.replacen("\"priority\":-3", "\"priority\":\"hunter2\"", 1);
        let bad_key = good.replacen("uid-x", "hunter2", 1);
        let bad_data = good.replacen("\"retakes\":2", "\"retakes\":\"hunter2\"", 1);
        let planted: [Planted<'_>; 10] = [
            ("new", &bad_title, &[]),
            ("new", &bad_key, &[]),
            ("new", &bad_data, &[]),
            ("hunter2", &good, &[]),
            ("done", &good, &[("outcome", r#"{"state":"hunter2"}"#)]),
            ("new", &good, &[("provenance", r#"{"origin":"hunter2"}"#)]),
            (
                "new",
                &good,
                &[("provenance", &origin), ("finished_provenance", &origin)],
            ),
            ("held", &good, &[("held", r#"{"operation":"hunter2"}"#)]),
            ("held", &good, &[("held", &held.to_string())]),
            ("new", &good, &[("clearance", r#"{"by":"hunter2"}"#)]),
        ];
        let refused = |table: &str| {
            let refused = SqlRegistry::open(location).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            let said = refused.to_string();
            assert!(said.contains(table), "{said}");
            assert!(!said.contains("hunter2"), "{said}");
            said
        };
        for (state, brief, set) in planted {
            let mut row = vec![("revision", Value::from(1_i64))];
            row.extend(set.iter().map(|(name, text)| (*name, Value::from(*text))));
            let names: String = row.iter().map(|(name, _)| format!(", {name}")).collect();
            let marks: String = (0..row.len()).map(|n| format!(", ${}", n + 4)).collect();
            let mut params: Vec<Value> = vec![key.into(), state.into(), brief.into()];
            params.extend(row.into_iter().map(|(_, value)| value));
            insert(
                &database,
                &format!(
                    "INSERT INTO ai6_briefs (key, state, brief{names}) VALUES ($1, $2, $3{marks})"
                ),
                &params,
            );
            let said = refused("ai6_briefs");
            assert!(said.contains("\"uid-x\""), "{said}");
            insert(&database, "DELETE FROM ai6_briefs", &[]);
        }
        for (station, meta) in [("  ", "{}"), ("s-1", r#"{"agent":["hunter2"]}"#)] {
            insert_lease(&database, key, station, 5.0, meta);
            assert!(refused("ai6_brief_leases").contains("\"uid-x\""));
            insert(&database, "DELETE FROM ai6_brief_leases", &[]);
        }
        for (table, planted) in [
            (
                "ai6_mission_ids",
                "INSERT INTO ai6_mission_ids (folded, handle, mission_id, revision) \
                 VALUES ('g-1', 'hunter2', 'm', 1)",
            ),
            (
                "ai6_mission_counters",
                "INSERT INTO ai6_mission_counters (name, last, revision) VALUES ('g', -1, 1)",
            ),
            (
                "ai6_mission_proposals",
                "INSERT INTO ai6_mission_proposals (operation, id, state, proposal, created_at, \
                 revision) VALUES ('G', 'p', 'pending', '{\"id\":\"hunter2\"}', 1.0, 1)",
            ),
            (
                "ai6_source_cursors",
                "INSERT INTO ai6_source_cursors (operation, provider, cursor, updated, revision) \
                 VALUES ('G', 'github', 'hunter2', 9.0e14, 1)",
            ),
        ] {
            insert(&database, planted, &[]);
            refused(table);
            insert(&database, &format!("DELETE FROM {table}"), &[]);
        }
        SqlRegistry::open(location).unwrap();
    });
}

fn proposal(id: &str) -> MissionProposal {
    let mut proposal = MissionProposal::try_new(
        "G",
        "m-1".parse().unwrap(),
        "007",
        "r-1".parse().unwrap(),
        id,
        Brief {
            handle: None,
            role: None,
            ..full(id)
        },
        &crate::directorates::registry::limits::RegistryLimits::default().proposals,
    )
    .unwrap();
    proposal.created_at = AT;
    proposal.parent_role(Some("lead".to_owned()))
}

#[test]
fn proposals_move_with_their_briefs_and_keep_what_was_decided() {
    on_each_database(|location| {
        make_version_5(location);
        let database = raw(location);
        let vetted = MissionProposal {
            vetting: Some(serde_json::from_value(vetting()).unwrap()),
            ..proposal("one")
        };
        for (state, proposal) in [
            ("pending", vetted.clone()),
            ("pending", proposal("two")),
            ("rejected", proposal("three")),
        ] {
            insert(
                &database,
                "INSERT INTO ai6_mission_proposals (operation, id, state, proposal, created_at, \
                 revision) VALUES ('G', $1, $2, $3, $4, 1)",
                &[
                    proposal.id.as_str().into(),
                    state.into(),
                    json(&proposal).into(),
                    proposal.created_at.into(),
                ],
            );
        }
        let before = rows_of_before(location);
        let registry = SqlRegistry::open(location).unwrap();
        let mut waiting = registry.list_mission_proposals("G", 10).unwrap();
        waiting.sort_by_key(|proposal| proposal.id != vetted.id);
        assert_eq!(waiting, [vetted.clone(), proposal("two")]);
        assert_eq!(
            registry.list_mission_proposals("G", 1).unwrap().len(),
            1,
            "no more than asked for"
        );
        let refused = registry
            .promote_mission_proposal("G", &proposal("three").id, "hq")
            .unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
        drop(registry);
        SqlOptions::default().move_back(location).unwrap();
        assert_eq!(rows_of_before(location), before);

        let registry = SqlRegistry::open(location).unwrap();
        let promoted = registry
            .promote_mission_proposal("G", &vetted.id, "hq")
            .unwrap();
        drop(registry);
        SqlOptions::default().move_back(location).unwrap();
        let approved = "SELECT count(*) FROM ai6_mission_proposals WHERE state = 'approved'";
        assert_eq!(int(&database, approved), 1);
        let registry = SqlRegistry::open(location).unwrap();
        let again = registry
            .promote_mission_proposal("G", &vetted.id, "hq")
            .unwrap();
        assert_eq!(again, promoted, "approved once");
    });
}

#[test]
fn a_brief_has_a_column_for_each_field_and_no_text_of_a_record() {
    on_each_database(|location| {
        SqlRegistry::open(location).unwrap();
        let database = raw(location);
        let held = columns(&database, "ai6_rec_briefs");
        for column in [
            "state",
            "brief_title",
            "brief_operation",
            "brief_priority",
            "brief_data_compartment",
            "brief_data_source_item",
            "provenance_origin",
            "claims",
            "lease_station",
            "lease_expires",
            "lease_operation",
            "held_operation",
            "clearance_by",
            "cancel_requested_at",
            "reported",
        ] {
            assert!(held.iter().any(|name| name == column), "{column}: {held:?}");
        }
        for gone in [
            "brief",
            "held",
            "clearance",
            "provenance",
            "transcript",
            "meta",
        ] {
            assert!(!held.iter().any(|name| name == gone), "{gone}");
        }
        for table in ["ai6_briefs", "ai6_brief_leases", "ai6_mission_ids"] {
            assert!(!has_table(&database, table), "{table}");
        }
    });
}

#[cfg(feature = "sqlite")]
#[test]
fn a_claim_and_the_rounds_of_a_station_read_indexes_and_no_brief() {
    use super::moves_tests::plan_of;
    let store = crate::directorates::registry::suite::SqliteStore::new();
    let location = store.location();
    SqlRegistry::open(&location).unwrap();
    // What the store asks, its columns aside.
    for (asked, wanted, covered) in [
        (
            "SELECT lease_operation, lease_mission_id FROM ai6_rec_briefs \
             WHERE lease_station IS NOT NULL AND lease_operation IS NOT NULL \
             AND ?1 = 'claimed'",
            "INDEX",
            true,
        ),
        (
            "SELECT count(*) FROM ai6_rec_briefs WHERE state = ?1",
            "(state=?)",
            true,
        ),
        (
            "SELECT key FROM ai6_rec_briefs WHERE held_operation = ?1 AND state = 'held' \
             ORDER BY held_at, held_at_nsec, key",
            "(held_operation=?)",
            false,
        ),
        (
            "SELECT key FROM ai6_rec_briefs WHERE brief_operation = ?1 \
             ORDER BY brief_created DESC, key DESC LIMIT 5",
            "(brief_operation=?)",
            false,
        ),
        (
            "SELECT key FROM ai6_rec_briefs WHERE (state = 'done' OR state = 'failed') \
             AND reported = 0 AND report_attempts < ?1 ORDER BY key",
            "(reported=?",
            false,
        ),
        (
            "SELECT mission_id FROM ai6_rec_mission_ids WHERE entry = ?1",
            "(entry=?)",
            false,
        ),
    ] {
        let plan = plan_of(&location, asked, &[Value::from("claimed")]);
        assert!(
            plan.contains(wanted) && (covered || plan.contains("SEARCH")),
            "{asked}: {plan}"
        );
        assert!(plan.contains("COVERING") || !covered, "{asked}: {plan}");
    }
}

/// Every claim is held off while another is made, so each round trip counts.
#[test]
fn a_claim_and_a_renewal_send_the_statements_they_need() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        for n in 0..30 {
            registry.submit_brief(&brief(&format!("{n:02}"))).unwrap();
        }
        let guard = SubtreeGuard {
            caps: vec![SubtreeCap {
                ancestor: "P".to_owned(),
                operations: ["P".to_owned()].into(),
                limit: 50,
            }],
            ..SubtreeGuard::default()
        };
        let sent = statements_of(&registry, || {
            let claim = registry
                .claim_with_lease_within(
                    Some("manual--07"),
                    "s-1",
                    LONG,
                    LeaseMeta::default(),
                    &guard,
                )
                .unwrap();
            assert!(matches!(claim, LeaseClaim::Leased(_)));
        });
        eprintln!("a claim within a cap: {sent}");
        assert!(sent <= 9, "{sent}");
        let sent = statements_of(&registry, || {
            assert!(registry.renew("manual--07", "s-1", LONG).unwrap());
        });
        eprintln!("a renewal: {sent}");
        assert!(sent <= 6, "{sent}");
        let sent = statements_of(&registry, || {
            registry.leases().unwrap();
        });
        assert_eq!(sent, 1);
        let sent = statements_of(&registry, || {
            registry.expired().unwrap();
        });
        assert_eq!(sent, 1);
    });
}

/// A search looks at the briefs changed last, and a Station renews each of its leases all day.
#[test]
fn a_renewal_and_a_hand_over_are_no_change_of_the_brief() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        for id in ["running", "newer"] {
            registry.submit_brief(&brief(id)).unwrap();
        }
        let key = "manual--running";
        let newest = || {
            let search = BriefSearch {
                scan: crate::bounds::Limit::at(1),
                ..BriefSearch::default()
            };
            let found = registry.search_briefs(&search, 9).unwrap();
            assert_eq!(found.len(), 1);
            found[0].brief.key()
        };
        assert_eq!(newest(), "manual--newer");
        let claim = registry.claim_with_lease(Some(key), "s-1", LONG, LeaseMeta::default());
        assert!(claim.unwrap().is_some());
        assert_eq!(newest(), key);
        registry.submit_brief(&brief("newest")).unwrap();
        assert!(registry.renew(key, "s-1", LONG).unwrap());
        assert_eq!(newest(), "manual--newest");
        let lapsed = lapse(&registry, key, "s-1");
        let handed = registry.hand_over(&lapsed, "s-2", LONG, LeaseMeta::default());
        assert!(handed.unwrap().is_some());
        assert_eq!(newest(), "manual--newest");
    });
}

#[test]
fn a_brief_that_stops_reading_is_passed_over_and_the_others_run() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        for id in ["a", "b", "c"] {
            registry.submit_brief(&brief(id)).unwrap();
        }
        let spoil = |key: &str| {
            insert(
                &raw(location),
                "UPDATE ai6_rec_briefs SET brief_tags = $1 WHERE key = $2",
                &[Value::Bytes(b"\xff".to_vec()), key.into()],
            );
        };
        spoil("manual--a");
        let keys: Vec<String> = registry
            .list_new()
            .unwrap()
            .iter()
            .map(Brief::key)
            .collect();
        assert_eq!(keys, ["manual--b", "manual--c"]);
        let claim = |key| {
            registry
                .claim_with_lease(key, "s-1", LONG, LeaseMeta::default())
                .unwrap()
        };
        assert_eq!(claim(Some("manual--a")), None);
        assert_eq!(claim(None).unwrap().key(), "manual--b");
        // A claimed one is renewed, cancelled, and queued again when its Station is gone.
        assert_eq!(claim(None).unwrap().key(), "manual--c");
        spoil("manual--c");
        assert!(registry.renew("manual--c", "s-1", LONG).unwrap());
        assert!(registry.request_cancel("manual--c", 5.0).unwrap());
        assert_eq!(registry.leases().unwrap().len(), 2);
        let lapsed = lapse(&registry, "manual--c", "s-1");
        assert_eq!(registry.recover(&lapsed, 1, "hq").unwrap(), None);
        assert_eq!(
            registry.recover(&lapsed, 9, "hq").unwrap(),
            Some(LeaseRecovery::Requeued)
        );
        assert_eq!(
            registry.filed_brief("manual--c").unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    });
}

#[test]
fn a_mission_deleted_since_the_move_is_nowhere_but_in_the_book() {
    on_each_database(|location| {
        make_version_5(location);
        fill(location);
        let registry = SqlRegistry::open(location).unwrap();
        let database = raw(location);
        let kept = "SELECT count(*) FROM ai6_kept_briefs WHERE key = 'uid-done'";
        assert_eq!(int(&database, kept), 1);
        let removed = registry.delete_mission("uid-done", None).unwrap();
        assert_eq!(int(&database, kept), 0);
        assert_eq!(
            int(&database, "SELECT count(*) FROM ai6_rec_brief_transcripts"),
            0
        );
        assert_eq!(removed.count(kinds::BRIEFS), 1);
        assert_eq!(removed.count(kinds::TOMBSTONES), 1);
        drop(registry);
        SqlOptions::default().move_back(location).unwrap();
        assert!(
            !rows_of_before(location)
                .iter()
                .any(|row| row.contains("ai6_briefs") && row.contains("uid-done"))
        );
        let again = SqlRegistry::open(location).unwrap();
        assert!(again.mission_deleted("uid-done").unwrap());
    });
}

/// More rows than a page of a move.
const HANDLES: i64 = 1_203;

#[test]
fn a_move_from_schema_5_that_is_killed_changes_nothing_and_processes_together_move_once() {
    on_each_database(|location| {
        make_version_5(location);
        fill(location);
        for n in 0..HANDLES {
            insert(
                &raw(location),
                "INSERT INTO ai6_mission_ids (folded, handle, mission_id, entry, revision) \
                 VALUES ($1, $2, $3, $4, 1)",
                &[
                    format!("g-{n}").into(),
                    format!("G-{n}").into(),
                    format!("m-{n}").into(),
                    (n % 2 == 0)
                        .then(|| format!("source\u{1f}G\u{1f}{n}"))
                        .into(),
                ],
            );
        }
        let before = rows_of_before(location);
        super::moves_tests::killed_at(location, 1_100);
        assert_eq!(rows_of_before(location), before);
        let database = raw(location);
        let version = "SELECT max(version) FROM ai6_schema";
        assert_eq!(int(&database, version), 5);
        assert!(
            has_table(&database, "ai6_kept_timeline"),
            "what 5 kept stays"
        );
        assert!(!has_table(&database, "ai6_kept_briefs"));

        super::moves_tests::opened_together(location);
        assert_eq!(int(&database, version), super::db::SCHEMA_VERSION);
        assert!(
            !has_table(&database, "ai6_kept_timeline"),
            "and goes with 6"
        );
        let registry = SqlRegistry::open(location).unwrap();
        assert_eq!(registry.leases().unwrap().len(), 1);
        let entry = MissionEntry::source("G", "7", "8", None, None);
        assert_eq!(registry.entered_mission_id(&entry).unwrap(), None);
        assert_eq!(
            registry.resolve_mission("g-1202").unwrap().unwrap().handle,
            "G-1202"
        );
        drop(registry);
        SqlOptions::default().move_back(location).unwrap();
        assert_eq!(int(&database, version), 5);
        let mut whole = before.clone();
        whole.retain(|row| !row.contains("uid-gone"));
        assert_eq!(rows_of_before(location), whole);
    });
}
