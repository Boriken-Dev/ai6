//! What reading several source cursors asks of a database far away.

use super::SqlRegistry;
use super::moves_tests::statements_of;
use super::tests::on_each_database;
use crate::directorates::registry::sources::SourceStore as _;

#[test]
fn the_cursors_of_several_providers_are_read_in_one_statement_as_each_is_read_alone() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        registry.set_source_cursor("op", "a", "1").unwrap();
        registry.set_source_cursor("op", "c", "3").unwrap();
        registry.set_source_cursor("other", "b", "9").unwrap();
        let providers = ["c", "b", "a", "a"];
        let mut together = Vec::new();
        let asked = statements_of(&registry, || {
            together = registry.source_cursors_of("op", &providers).unwrap();
        });
        assert_eq!(asked, 1, "it was one for each provider");
        let alone: Vec<_> = providers
            .iter()
            .map(|provider| registry.source_cursor("op", provider).unwrap())
            .collect();
        assert_eq!(together, alone);
        assert_eq!(
            together,
            [
                Some("3".to_owned()),
                None,
                Some("1".to_owned()),
                Some("1".to_owned())
            ]
        );
        assert!(registry.source_cursors_of("op", &[]).unwrap().is_empty());
    });
}
