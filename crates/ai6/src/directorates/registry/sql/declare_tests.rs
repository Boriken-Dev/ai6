//! Declaring a Station's pool accounts in one write: what it asks of a database far away, and
//! that it leaves in the Registry what declaring them one by one does.

use super::SqlRegistry;
use super::moves_tests::{insert, raw, statements_of};
use super::tests::on_each_database;
use crate::directorates::registry::accounts::{
    AccountProfile, AccountRef, AccountState, AccountStore,
};
use crate::directorates::registry::store::FileRegistry;

fn profile(operations: &[&str]) -> AccountProfile {
    serde_json::from_value(serde_json::json!({
        "handler": "claude", "kind": "claude-oauth-token", "operations": operations,
        "priority": 0, "max_concurrent": null
    }))
    .unwrap()
}

/// `count` accounts of the pool `pool`, open to `operations`.
fn declared(pool: &str, count: usize, operations: &[&str]) -> Vec<(AccountRef, AccountProfile)> {
    (0..count)
        .map(|number| {
            (
                AccountRef::new(pool, format!("a{number:03}")),
                profile(operations),
            )
        })
        .collect()
}

fn held(registry: &dyn AccountStore) -> Vec<AccountState> {
    let mut held = registry.accounts().unwrap();
    held.sort_by(|a, b| a.account.cmp(&b.account));
    held
}

#[test]
fn a_station_that_declares_the_same_accounts_again_writes_nothing_and_asks_a_count_that_does_not_grow()
 {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let few = declared("few", 2, &["G"]);
        let many = declared("many", 40, &["G"]);
        for batch in [&few, &many] {
            assert!(
                registry
                    .declare_accounts("station-a", batch)
                    .iter()
                    .all(Result::is_ok)
            );
        }
        let again = |batch: &Vec<(AccountRef, AccountProfile)>| {
            statements_of(&registry, || {
                assert!(
                    registry
                        .declare_accounts("station-a", batch)
                        .iter()
                        .all(Result::is_ok)
                );
            })
        };
        let (small, large) = (again(&few), again(&many));
        eprintln!("declared again: {small} statements for 2 accounts, {large} for 40");
        // The write's own begin and end, the hold of the table, and the one read of the rows.
        assert_eq!(small, large, "the count follows the accounts");
        assert!(large <= 8, "{large} statements");
    });
}

#[test]
fn only_an_account_whose_profile_changed_is_written() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let mut batch = declared("team", 30, &["G"]);
        registry.declare_accounts("station-a", &batch);
        let unchanged = statements_of(&registry, || {
            registry.declare_accounts("station-a", &batch);
        });
        batch[7].1 = profile(&["G", "H"]);
        let one = statements_of(&registry, || {
            assert!(
                registry
                    .declare_accounts("station-a", &batch)
                    .iter()
                    .all(Result::is_ok)
            );
        });
        // One write of a record is its own few statements, not the thirty.
        assert!(
            one > unchanged && one <= unchanged + 6,
            "{one} and {unchanged}"
        );
        let seven = held(&registry)
            .into_iter()
            .find(|state| state.account == batch[7].0)
            .unwrap();
        assert_eq!(seven.profiles["station-a"].operations, ["G", "H"]);
    });
}

#[test]
fn declaring_together_leaves_what_declaring_one_by_one_leaves() {
    on_each_database(|location| {
        let together = SqlRegistry::open(location).unwrap();
        let folder = tempfile::tempdir().unwrap();
        let alone = FileRegistry::open(folder.path());
        let mut batch = declared("team", 6, &["G"]);
        batch.extend(declared("other", 3, &["H", "J"]));
        // Another Station's profile of the same account stays beside this Station's.
        for store in [&together as &dyn AccountStore, &alone] {
            store
                .declare_account(&batch[1].0, "station-b", &profile(&["K"]))
                .unwrap();
        }
        assert!(
            together
                .declare_accounts("station-a", &batch)
                .iter()
                .all(Result::is_ok)
        );
        for (account, profile) in &batch {
            alone
                .declare_account(account, "station-a", profile)
                .unwrap();
        }
        let strip = |states: Vec<AccountState>| {
            states
                .into_iter()
                .map(|state| (state.account, state.profiles))
                .collect::<Vec<_>>()
        };
        assert_eq!(strip(held(&together)), strip(held(&alone)));
    });
}

#[test]
fn an_account_that_cannot_be_declared_is_its_own_error_and_the_others_are_declared() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let mut batch = declared("team", 3, &["G"]);
        batch.insert(1, (AccountRef::new("not a pool", "a"), profile(&["G"])));
        let answers = registry.declare_accounts("station-a", &batch);
        assert_eq!(answers.len(), 4);
        assert!(answers[1].is_err());
        assert!(
            answers
                .iter()
                .enumerate()
                .all(|(index, answer)| index == 1 || answer.is_ok())
        );
        assert_eq!(held(&registry).len(), 3);
    });
}

#[test]
fn a_stored_account_that_does_not_read_keeps_none_of_the_others_out() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let batch = declared("team", 3, &["G"]);
        let first = registry.declare_accounts("station-a", &batch[..1]);
        assert!(first.iter().all(Result::is_ok));
        insert(
            &raw(location),
            "UPDATE ai6_rec_accounts SET profiles = $1 WHERE account = $2",
            &[
                coqui_db::Value::Bytes(b"\xff".to_vec()),
                batch[0].0.account.as_str().into(),
            ],
        );
        let answers = registry.declare_accounts("station-b", &batch);
        assert!(answers[0].is_err());
        assert!(answers[1].is_ok() && answers[2].is_ok());
    });
}
