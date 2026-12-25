//! What reading the sealed values that share a prefix asks of a database far away.

use std::collections::BTreeMap;

use super::SqlRegistry;
use super::moves_tests::statements_of;
use super::tests::on_each_database;
use crate::directorates::registry::sealed::{
    SealedCopy, SealedExpect, SealedStore as _, StationSealingKey,
};

const NOW: f64 = 1_790_000_000.0;

fn copies(tag: &str) -> BTreeMap<String, SealedCopy> {
    BTreeMap::from([(
        "station-a".to_owned(),
        SealedCopy {
            key: "00".to_owned(),
            sealed: tag.to_owned(),
        },
    )])
}

#[test]
fn the_sealed_values_that_share_a_prefix_are_read_in_one_statement_as_each_is_read_alone() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        for name in [
            "secret-revoked/b/2",
            "secret-revoked/a/1",
            "secret-revoked/a/2",
            "secret-revoked/c/3",
            "secret-revoked/d/4",
            "secret-value/x",
            "login/p/a",
            "secret-revoked_/not-this",
        ] {
            registry
                .store_sealed(name, &copies(name), "w", SealedExpect::Absent, NOW)
                .unwrap();
        }
        let mut together = Vec::new();
        let asked = statements_of(&registry, || {
            together = registry
                .sealed_values_with_prefix("secret-revoked/")
                .unwrap();
        });
        assert_eq!(asked, 1, "it was one for the names and one for each value");
        let mut alone = Vec::new();
        for name in registry
            .sealed_names_with_prefix("secret-revoked/")
            .unwrap()
        {
            alone.push(registry.sealed_value(&name).unwrap().unwrap());
        }
        assert_eq!(together.len(), 5);
        assert_eq!(together, alone);
        assert!(
            registry
                .sealed_values_with_prefix("no-such/")
                .unwrap()
                .is_empty()
        );
    });
}

#[cfg(feature = "station-tls")]
#[test]
fn a_station_that_publishes_the_key_it_published_before_writes_nothing() {
    use crate::station::identity::{open_identity, sign_sealing_key};
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let identity = open_identity(dir.path()).unwrap();
        let signed = |key: &str| sign_sealing_key(&identity, "far", key, dir.path()).unwrap();
        let first = signed("key-one");
        registry.publish_sealing_key(&first).unwrap();
        // The identity signs the key again at each start, and the signatures differ.
        let again = signed("key-one");
        assert_ne!(again.signature, first.signature);
        let revision = clock_revision(&registry);
        let asked = statements_of(&registry, || {
            registry.publish_sealing_key(&again).unwrap();
        });
        assert_eq!(asked, 1, "it was a write in a transaction of its own");
        assert_eq!(clock_revision(&registry), revision);
        assert_eq!(registry.sealing_key("far").unwrap(), Some(first.clone()));
        // A key that differs, or an identity that does, is written.
        let rotated = signed("key-two");
        registry.publish_sealing_key(&rotated).unwrap();
        assert_eq!(registry.sealing_key("far").unwrap(), Some(rotated.clone()));
        // A signature somebody changed in the database proves nothing: the next start heals it.
        let mut changed = rotated.clone();
        changed.signature = first.signature.clone();
        registry
            .write(|tx, _| {
                tx.execute(
                    "UPDATE ai6_sealing_keys SET record = $1 WHERE station = $2",
                    &[
                        serde_json::to_string(&changed).unwrap().into(),
                        "far".into(),
                    ],
                )
            })
            .unwrap();
        assert_eq!(registry.sealing_key("far").unwrap(), Some(changed));
        let healed = signed("key-two");
        registry.publish_sealing_key(&healed).unwrap();
        assert_eq!(registry.sealing_key("far").unwrap(), Some(healed));
        let other_identity = StationSealingKey::new("far", "key-two".to_owned()).signed(
            "other-cert".to_owned(),
            1027,
            "signature-four".to_owned(),
        );
        registry.publish_sealing_key(&other_identity).unwrap();
        assert_eq!(registry.sealing_key("far").unwrap(), Some(other_identity));
        let unsigned = StationSealingKey::new("far", "key-two".to_owned());
        registry.publish_sealing_key(&unsigned).unwrap();
        assert_eq!(registry.sealing_key("far").unwrap(), Some(unsigned));
    });
}

/// What the Registry's clock reads now: a write that changes something moves it.
fn clock_revision(registry: &SqlRegistry) -> i64 {
    registry
        .db
        .read(|tx| {
            tx.query_opt(
                "SELECT revision FROM ai6_clock WHERE name = $1",
                &["registry".into()],
            )?
            .ok_or_else(|| std::io::Error::other("no clock row"))?
            .int(0)
        })
        .unwrap()
}
