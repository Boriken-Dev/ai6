//! A brief row that does not read: listed, shown by the columns that do, and settled in one
//! transaction, with the history beside it left as it was.

use std::io;
use std::time::Duration;

use coqui_db::Value;

use super::SqlRegistry;
use super::moves_tests::{insert, int, raw};
use super::tests::on_each_database;
use crate::directorates::registry::backend::*;
use crate::directorates::registry::brief_data::LeaseMeta;
use crate::directorates::registry::mend::{KeptRecord, KeptValue};
use crate::directorates::registry::suite::brief;

const LONG: Duration = Duration::from_secs(3_600);

fn spoil(location: &str, key: &str) {
    insert(
        &raw(location),
        "UPDATE ai6_rec_briefs SET brief_tags = $1 WHERE key = $2",
        &[Value::Bytes(b"\xff".to_vec()), key.into()],
    );
}

fn titled(id: &str, operation: &str) -> crate::directorates::registry::store::Brief {
    let mut made = brief(id);
    made.title = format!("Title of {id}");
    made.operation = Some(operation.to_owned());
    made.agent = Some("007".to_owned());
    made
}

#[test]
fn a_row_that_does_not_read_is_listed_shown_by_its_columns_and_settled_whole() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        for id in ["a", "b"] {
            registry.submit_brief(&titled(id, "G")).unwrap();
        }
        registry
            .claim_with_lease(Some("manual--a"), "s-1", LONG, LeaseMeta::default())
            .unwrap()
            .unwrap();
        assert_eq!(
            registry.unreadable_briefs(10).unwrap(),
            Vec::<String>::new()
        );
        spoil(location, "manual--a");
        assert_eq!(registry.unreadable_briefs(10).unwrap(), ["manual--a"]);
        assert_eq!(registry.unreadable_briefs(0).unwrap(), Vec::<String>::new());

        let glance = registry.glance_at_brief("manual--a").unwrap().unwrap();
        assert!(!glance.reads && glance.reason.is_some());
        assert_eq!(glance.state.as_deref(), Some("claimed"));
        assert_eq!(glance.title.as_deref(), Some("Title of a"));
        assert_eq!(glance.operation.as_deref(), Some("G"));
        assert_eq!(glance.agent.as_deref(), Some("007"));
        assert_eq!(glance.claims, Some(1));
        assert_eq!(glance.claimed_by.as_deref(), Some("s-1"));
        assert!(
            registry
                .glance_at_brief("manual--b")
                .unwrap()
                .unwrap()
                .reads
        );
        assert_eq!(registry.glance_at_brief("manual--none").unwrap(), None);

        // A record that reads is refused, and so is one nobody stored.
        let mut nothing = |_: &KeptRecord| Ok(());
        let refused = registry
            .settle_unreadable_brief("manual--b", "ada", "why", 5.0, &mut nothing)
            .unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
        let missing = registry
            .settle_unreadable_brief("manual--none", "ada", "why", 5.0, &mut nothing)
            .unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);

        // Keeping fails: nothing changes.
        let mut fails = |_: &KeptRecord| Err(io::Error::other("no room"));
        registry
            .settle_unreadable_brief("manual--a", "ada", "why", 5.0, &mut fails)
            .unwrap_err();
        assert_eq!(registry.unreadable_briefs(10).unwrap(), ["manual--a"]);
        assert!(registry.audit_records().unwrap().is_empty());

        // Settled: what was stored is handed over as it was.
        let mut kept = None;
        let settled = registry
            .settle_unreadable_brief(
                "manual--a",
                "ada",
                "a column did not read",
                5.0,
                &mut |held| {
                    kept = Some(held.clone());
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(settled.was.as_deref(), Some("claimed"));
        assert_eq!(settled.now, "failed");
        let kept = kept.unwrap();
        let column = |name: &str| kept.columns.iter().find(|column| column.name == name);
        assert_eq!(
            column("brief_title").unwrap().value,
            KeptValue::Text("Title of a".to_owned())
        );
        assert!(matches!(
            column("brief_tags").unwrap().value,
            KeptValue::Bytes(_) | KeptValue::Text(_)
        ));
        assert_eq!(
            column("state").unwrap().value,
            KeptValue::Text("claimed".to_owned())
        );

        assert!(registry.unreadable_briefs(10).unwrap().is_empty());
        let filed = registry.filed_brief("manual--a").unwrap().unwrap();
        assert_eq!(filed.state, crate::BriefState::Failed);
        assert_eq!(filed.brief.title, "Title of a");
        assert_eq!(filed.brief.operation.as_deref(), Some("G"));
        assert_eq!(filed.runs, 1, "its claims are counted still");
        let outcome = filed.outcome.unwrap();
        assert_eq!(outcome.reason(), Some("a column did not read"));
        assert!(registry.lease("manual--a").unwrap().is_none());
        assert!(registry.leases().unwrap().is_empty());
        // The other brief is as it was, and the audit log names who did it.
        assert_eq!(
            registry.filed_brief("manual--b").unwrap().unwrap().state,
            crate::BriefState::New
        );
        let audit = registry.audit_records().unwrap();
        assert_eq!(audit.len(), 1);
        assert_eq!(audit[0].action, "registry.brief_settled");
        assert_eq!(audit[0].actor, "ada");
        assert_eq!(audit[0].resource.as_deref(), Some("mission:manual--a"));
        // Once settled it is a record like any other: a second settle is refused.
        let again = registry
            .settle_unreadable_brief("manual--a", "ada", "why", 6.0, &mut nothing)
            .unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::InvalidInput);
        let sql = "SELECT count(*) FROM ai6_rec_briefs";
        assert_eq!(int(&raw(location), sql), 2);
    });
}

#[test]
fn a_record_whose_operation_or_key_is_broken_too_is_settled_and_audited() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        for id in ["a", "b"] {
            registry.submit_brief(&titled(id, "G")).unwrap();
            spoil(location, &format!("manual--{id}"));
        }
        let long = "x".repeat(5_000);
        for sql in [
            format!("UPDATE ai6_rec_briefs SET brief_operation = '{long}' WHERE key = 'manual--a'"),
            "UPDATE ai6_rec_briefs SET key = 'a key/that is none' WHERE key = 'manual--b'"
                .to_owned(),
        ] {
            insert(&raw(location), &sql, &[]);
        }
        for key in ["manual--a", "a key/that is none"] {
            assert!(!registry.glance_at_brief(key).unwrap().unwrap().reads);
            let settled = registry
                .settle_unreadable_brief(key, "ada", "why", 5.0, &mut |_| Ok(()))
                .unwrap();
            assert_eq!(settled.now, "failed", "{key}");
        }
        assert!(registry.unreadable_briefs(10).unwrap().is_empty());
        let audit = registry.audit_records().unwrap();
        let mut named: Vec<_> = audit
            .iter()
            .map(|entry| (entry.target.as_str(), entry.operation.as_str()))
            .collect();
        named.sort_unstable();
        assert_eq!(named, [("a key/that is none", "G"), ("manual--a", "")]);
    });
}

#[test]
fn two_stations_settling_one_record_settle_it_once() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let other = SqlRegistry::open(location).unwrap();
        registry.submit_brief(&titled("a", "G")).unwrap();
        spoil(location, "manual--a");
        let outcomes: Vec<io::Result<_>> = std::thread::scope(|scope| {
            let one = scope.spawn(|| {
                registry.settle_unreadable_brief("manual--a", "ada", "why", 5.0, &mut |_| Ok(()))
            });
            let two = scope.spawn(|| {
                other.settle_unreadable_brief("manual--a", "bea", "why", 5.0, &mut |_| Ok(()))
            });
            vec![one.join().unwrap(), two.join().unwrap()]
        });
        assert_eq!(outcomes.iter().filter(|done| done.is_ok()).count(), 1);
        let refused = outcomes
            .iter()
            .find_map(|done| done.as_ref().err())
            .unwrap();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(registry.audit_records().unwrap().len(), 1);
    });
}
