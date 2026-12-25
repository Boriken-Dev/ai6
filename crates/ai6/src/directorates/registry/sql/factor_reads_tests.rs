//! What reading the documents of several factor families asks of a database far away.

use super::SqlRegistry;
use super::moves_tests::statements_of;
use super::tests::on_each_database;
use crate::directorates::registry::factors::{FactorChange, FactorStore};
use crate::directorates::registry::node_grants::NodeGrantStore;

#[test]
fn the_documents_of_several_families_are_read_in_one_statement_as_each_family_reads_them() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        for (family, key) in [("one", "b"), ("one", "a"), ("two", "c"), ("three", "d")] {
            registry
                .factor_update(family, key, &mut |_| {
                    Ok(FactorChange::Put(format!("{family}/{key}")))
                })
                .unwrap();
        }
        let families = ["two", "empty", "one", "one"];
        let mut together = Vec::new();
        let asked = statements_of(&registry, || {
            together = registry.factor_documents_of(&families).unwrap();
        });
        assert_eq!(asked, 1);
        let alone: Vec<_> = families
            .iter()
            .map(|family| registry.factor_documents(family).unwrap())
            .collect();
        assert_eq!(together, alone);
        assert_eq!(together[2].len(), 2);
        assert!(registry.factor_documents_of(&["../x"]).is_err());
    });
}

#[test]
fn a_read_of_the_documents_the_nodes_answer_by_asks_one_statement() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let asked = statements_of(&registry, || {
            registry.host_documents().unwrap();
        });
        assert_eq!(asked, 1, "it was four, one for each family");
    });
}
