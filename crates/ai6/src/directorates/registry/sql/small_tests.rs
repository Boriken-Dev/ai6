//! The move and tables of holds, API keys and Sleeper authorizations.

use std::io;

use super::moves_tests::{
    columns, has_table, insert, int, make_earlier, make_version_4, raw, statements_of, text,
};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry};
use crate::directorates::m::roster::RouteRef;
use crate::directorates::registry::api_keys::ApiKeyRecord;
use crate::directorates::registry::backend::*;
use crate::directorates::registry::holds::RosterHold;
use crate::directorates::registry::sleepers::{FireRequest, SleeperAuthorization, SleeperMark};

/// Digits below the microsecond, as a Station's clock gives them.
const AT: f64 = 1_766_000_000.123_456_7;

fn holds() -> Vec<RosterHold> {
    let route = |pool: Option<&str>| {
        RouteRef::new("claude", Some("opus".to_owned()), pool.map(str::to_owned))
    };
    [None, Some(route(None)), Some(route(Some("team")))]
        .into_iter()
        .map(|route| {
            let mut hold = RosterHold::new("G", "007", route, "over \"its\" limit", "ada", AT);
            hold.approval = hold.route.is_some().then(|| "green-ink-1".to_owned());
            hold
        })
        .collect()
}

fn insert_hold(database: &coqui_db::Database, hold: &RosterHold) {
    insert(
        database,
        "INSERT INTO ai6_roster_holds (operation, agent, route, record, revision) \
         VALUES ($1, $2, $3, $4, 1)",
        &[
            hold.operation.as_str().into(),
            hold.agent.as_str().into(),
            RosterHold::route_key(hold.route.as_ref()).into(),
            serde_json::to_string(hold).unwrap().into(),
        ],
    );
}

#[test]
fn holds_move_whole_and_a_lifted_one_stays_lifted() {
    on_each_database(|location| {
        make_version_4(location);
        let mut holds = holds();
        for hold in &holds {
            insert_hold(&raw(location), hold);
        }
        holds.sort_by_key(|hold| RosterHold::route_key(hold.route.as_ref()));
        let registry = SqlRegistry::open(location).unwrap();
        assert!(!has_table(&raw(location), "ai6_roster_holds"));
        assert_eq!(registry.holds("G").unwrap(), holds);
        assert!(registry.holds("H").unwrap().is_empty());
        let lifted = holds.remove(1);
        let route = lifted.route.clone();
        let found = registry.lift_hold("G", "007", route.as_ref()).unwrap();
        assert_eq!(found, Some(lifted));
        assert_eq!(
            registry.lift_hold("G", "007", route.as_ref()).unwrap(),
            None
        );
        holds[0].reason = "another".to_owned();
        registry.put_hold(&holds[0]).unwrap();
        assert_eq!(registry.holds("G").unwrap(), holds);
        drop(registry);
        SqlOptions::default().move_back(location).unwrap();
        let count = "SELECT count(*) FROM ai6_roster_holds";
        assert_eq!(int(&raw(location), count), 2);
        for hold in &holds {
            let route = RosterHold::route_key(hold.route.as_ref());
            let asked = format!("SELECT record FROM ai6_roster_holds WHERE route = '{route}'");
            assert_eq!(text(location, &asked), serde_json::to_string(hold).unwrap());
        }
        let again = SqlRegistry::open(location).unwrap();
        assert_eq!(again.holds("G").unwrap(), holds);
    });
}

/// Keys of two people: one that never ends, one that ends in a moment, one never used.
fn keys() -> Vec<ApiKeyRecord> {
    let key = |id: &str, owner: &str, n: f64| {
        let scopes = vec!["mission.read".to_owned(), "é".to_owned()];
        ApiKeyRecord::new(
            id,
            format!("uk-{id}"),
            owner,
            "Ada \"A\"",
            "ci",
            scopes,
            AT + n,
        )
    };
    let mut ends = key("k-2", "ada", 1.0);
    ends.expires_at = Some(AT + 60.000_000_3);
    ends.last_used_at = Some(AT + 2.000_000_4);
    let mut never = key("k-1", "ada", 1.0);
    never.expires_at = Some(1.0e12);
    vec![never, ends, key("k-0", "bob", 2.0)]
}

fn insert_key(database: &coqui_db::Database, key: &ApiKeyRecord) {
    insert(
        database,
        "INSERT INTO ai6_api_keys (id, owner, record, revision) VALUES ($1, $2, $3, 1)",
        &[
            key.id.as_str().into(),
            key.owner.as_str().into(),
            serde_json::to_string(key).unwrap().into(),
        ],
    );
}

#[test]
fn an_api_key_ends_when_it_did_and_a_removed_one_stays_removed() {
    on_each_database(|location| {
        make_version_4(location);
        let keys = keys();
        for key in &keys {
            insert_key(&raw(location), key);
        }
        let registry = SqlRegistry::open(location).unwrap();
        for key in &keys {
            let found = registry.api_key(&key.id).unwrap().unwrap();
            // The end of one that says "never" is the last second of the years kept.
            let ends = key.expires_at.map(|at| at.min(253_402_300_799.0).to_bits());
            assert_eq!(found.expires_at.map(f64::to_bits), ends);
            let found = ApiKeyRecord {
                expires_at: key.expires_at,
                ..found
            };
            assert_eq!(found, *key);
        }
        let ids = |owner: Option<&str>| -> Vec<String> {
            let keys = registry.api_keys(owner).unwrap();
            keys.into_iter().map(|key| key.id).collect()
        };
        assert_eq!(ids(None), ["k-1", "k-2", "k-0"], "oldest first");
        assert_eq!(ids(Some("ada")), ["k-1", "k-2"]);
        // Used again within the minute is no write; later is one.
        assert!(!registry.touch_api_key("k-2", AT + 30.0, 60.0).unwrap());
        assert!(registry.touch_api_key("k-2", AT + 90.5, 60.0).unwrap());
        assert_eq!(
            registry.api_key("k-2").unwrap().unwrap().last_used_at,
            Some(AT + 90.5)
        );
        assert!(registry.remove_api_key("k-1").unwrap().is_some());
        assert!(registry.api_key("k-1").unwrap().is_none());
        let sent = statements_of(&registry, || {
            registry.api_key("k-2").unwrap();
        });
        assert_eq!(sent, 1);
        drop(registry);
        SqlOptions::default().move_back(location).unwrap();
        let count = "SELECT count(*) FROM ai6_api_keys WHERE id = 'k-1'";
        assert_eq!(int(&raw(location), count), 0);
        let held = text(location, "SELECT record FROM ai6_api_keys WHERE id = 'k-0'");
        assert_eq!(held, serde_json::to_string(&keys[2]).unwrap());
    });
}

fn approvals() -> [SleeperAuthorization; 2] {
    let bare = SleeperAuthorization {
        fingerprint: "f0".to_owned(),
        authorized_by: "ada".to_owned(),
        at: 1_766_000_000,
        mark: None,
        disabled: false,
        fire_request: None,
    };
    let full = SleeperAuthorization {
        mark: Some(SleeperMark {
            since: 1_765_000_000,
            window: 1_766_000_060,
            settled: true,
            why: Some("a Run \"was\" in flight".to_owned()),
        }),
        disabled: true,
        fire_request: Some(FireRequest {
            label: "manual-1".to_owned(),
            by: "bob".to_owned(),
            at: 1_766_000_001,
            supersede: true,
        }),
        ..bare.clone()
    };
    [bare, full]
}

#[test]
fn a_sleeper_s_approval_moves_with_its_mark_and_its_waiting_request() {
    on_each_database(|location| {
        make_version_4(location);
        let [bare, full] = approvals();
        for (name, approval) in [("bare", &bare), ("full", &full)] {
            insert(
                &raw(location),
                "INSERT INTO ai6_sleeper_authorizations VALUES ('G', $1, $2, 1)",
                &[name.into(), serde_json::to_string(approval).unwrap().into()],
            );
        }
        let registry = SqlRegistry::open(location).unwrap();
        let found = |name: &str| registry.sleeper_authorization("G", name).unwrap();
        assert_eq!(
            (found("bare"), found("full")),
            (Some(bare), Some(full.clone()))
        );
        assert_eq!(found("none"), None);
        let mark = SleeperMark::new(1, 2);
        assert!(registry.mark_sleeper("G", "bare", &mark).unwrap());
        assert!(!registry.mark_sleeper("G", "none", &mark).unwrap());
        assert!(
            registry
                .set_sleeper_fire_request("G", "full", None)
                .unwrap()
        );
        assert!(
            registry
                .set_sleeper_disabled("G", "full", false, "ada", 5)
                .unwrap()
        );
        let wanted = SleeperAuthorization {
            disabled: false,
            fire_request: None,
            ..full
        };
        assert_eq!(found("full"), Some(wanted.clone()));
        assert!(registry.revoke_sleeper("G", "bare").unwrap());
        let told = registry.timeline_events("G").unwrap();
        let told: Vec<&str> = told.iter().map(|event| event.action.as_str()).collect();
        assert_eq!(told, ["enabled", "revoked"]);
        drop(registry);
        SqlOptions::default().move_back(location).unwrap();
        let count = "SELECT count(*) FROM ai6_sleeper_authorizations";
        assert_eq!(int(&raw(location), count), 1);
        let held = text(location, "SELECT record FROM ai6_sleeper_authorizations");
        assert_eq!(held, serde_json::to_string(&wanted).unwrap());
    });
}

#[test]
fn one_that_does_not_read_stops_the_start_by_name_and_is_not_quoted() {
    on_each_database(|location| {
        make_earlier(location);
        for (table, values) in [
            ("ai6_roster_holds", "('a-1', 'b', 'c', $1, 1)"),
            ("ai6_api_keys", "('a-1', 'b', $1, 1)"),
            ("ai6_sleeper_authorizations", "('a-1', 'b', $1, 1)"),
        ] {
            insert(
                &raw(location),
                &format!("INSERT INTO {table} VALUES {values}"),
                &[r#"{"at":"hunter2","hunter2":1}"#.into()],
            );
            let refused = SqlRegistry::open(location).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            let said = refused.to_string();
            assert!(said.contains("\"a-1\"") && said.contains(table), "{said}");
            assert!(!said.contains("hunter2"), "{said}");
            insert(&raw(location), &format!("DELETE FROM {table}"), &[]);
        }
        SqlRegistry::open(location).unwrap();
    });
}

#[test]
fn each_has_a_column_for_each_field() {
    on_each_database(|location| {
        SqlRegistry::open(location).unwrap();
        for (table, wanted) in [
            (
                "ai6_rec_roster_holds",
                "agent approval at at_nsec by operation reason route_handler route_key route_model \
                 route_pool",
            ),
            (
                "ai6_rec_api_keys",
                "account created_at created_at_nsec expires_at expires_at_nsec id last_used_at \
                 last_used_at_nsec name owner owner_name scopes",
            ),
            (
                "ai6_rec_sleeper_authorizations",
                "at authorized_by disabled fingerprint fire_request_at fire_request_by \
                 fire_request_label fire_request_supersede mark_settled mark_since mark_why \
                 mark_window name operation",
            ),
        ] {
            let wanted: Vec<&str> = wanted.split_whitespace().collect();
            assert_eq!(columns(&raw(location), table), wanted);
        }
    });
}
