//! What writing several audit entries asks of a database far away.

use super::SqlRegistry;
use super::moves_tests::statements_of;
use super::tests::on_each_database;
use crate::directorates::registry::store::{AuditRecord, AuditStore as _, record_audits_or_each};

fn entry(id: usize) -> AuditRecord {
    AuditRecord {
        id: format!("batch-{id}"),
        actor: "far".to_owned(),
        action: "secret.trust.outside_policy".to_owned(),
        operation: String::new(),
        resource: Some("station:far".to_owned()),
        target: format!("finding {id}"),
        at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64(),
    }
}

#[test]
fn audit_entries_written_together_are_one_transaction_and_all_or_none() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let one = statements_of(&registry, || registry.record_audits(&[entry(0)]).unwrap());
        let ten: Vec<AuditRecord> = (1..=10).map(entry).collect();
        let together = statements_of(&registry, || registry.record_audits(&ten).unwrap());
        // Beside the transaction that one entry takes, each further entry is its own insert.
        assert!(
            together <= one + 9,
            "ten entries took {together} statements, one took {one}"
        );
        let alone = statements_of(&registry, || {
            for id in 11..=20 {
                registry.record_audit(&entry(id)).unwrap();
            }
        });
        assert!(
            together < alone,
            "together {together} statements, one by one {alone}"
        );
        assert_eq!(registry.list_audit(500).unwrap().len(), 21);
        // One that is refused stores none of the others.
        let refused = [entry(30), entry(0)];
        assert_eq!(
            registry.record_audits(&refused).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(registry.list_audit(500).unwrap().len(), 21);
        registry.record_audits(&[]).unwrap();
    });
}

#[test]
fn an_entry_that_cannot_be_written_keeps_none_of_the_others_out() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let mut entries: Vec<AuditRecord> = (40..=42).map(entry).collect();
        entries[1].target = "x".repeat(1 << 20);
        assert!(registry.record_audits(&entries).is_err());
        assert!(registry.list_audit(500).unwrap().is_empty());
        record_audits_or_each(&registry, &entries);
        let mut held: Vec<String> = registry
            .list_audit(500)
            .unwrap()
            .into_iter()
            .map(|one| one.id)
            .collect();
        held.sort();
        assert_eq!(held, ["batch-40", "batch-42"]);
    });
}
