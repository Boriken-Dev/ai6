//! The record of a pool with one more account in it, as a sign-in adds it.
//!
//! The gateway judges the draft against the policy before anybody signs in, and the Station writes the record: both
//! make it here.

use guatiao::{List, Map, Value};

use crate::directorates::m::config::StoredRecord;
use crate::directorates::registry::accounts::AccountRef;
use crate::station::renewer::Harness;

/// The Operation entry that opens a new pool to every one.
pub const EVERY_OPERATION: &str = "*";

/// The account's table while nobody has signed in: a harness login, which needs no setting, so what can be wrong with a
/// record that holds it is the pool, the names and the number of Runs.
#[must_use]
pub fn stand_in(handler: &str) -> Map {
    let file = Harness::named(handler).map_or("login.json", Harness::file);
    Map::from_iter([
        ("kind", Value::from("harness-login")),
        ("files", Value::from(List::from_iter([file]))),
    ])
}

/// `stored`, or without one a new pool of `handler` open to `operations`, and with `outside_operations` to what is in
/// no Operation too, with the account `body` in it, which at most `runs` Runs use at once.
///
/// # Errors
///
/// A sentence when the account is there already, or a new pool would name no Operation.
pub fn pool_with(
    stored: Option<&StoredRecord>,
    account: &AccountRef,
    handler: &str,
    operations: &[String],
    outside_operations: bool,
    runs: Option<u64>,
    mut body: Map,
) -> Result<StoredRecord, String> {
    let mut record = match stored {
        Some(record) => record.clone(),
        None => {
            let mut made = StoredRecord::new().with("handler", handler);
            // A pool that names no Operation is open to every one, so that is only made when it is asked for.
            if !operations.iter().any(|id| id == EVERY_OPERATION) {
                if operations.is_empty() {
                    return Err("a new pool names the Operations it is open to".to_owned());
                }
                made.insert(
                    "operations",
                    Value::from(List::from_iter(operations.iter().map(String::as_str))),
                );
                if outside_operations {
                    made.insert("outside_operations", Value::from(true));
                }
            }
            made
        }
    };
    if let Some(runs) = runs {
        body.set("max_concurrent", runs);
    }
    let mut accounts: Map = record
        .remove("account")
        .and_then(|accounts| accounts.try_into().ok())
        .unwrap_or_default();
    if accounts.get(&account.account).is_some() {
        return Err(format!("{account} is there already"));
    }
    accounts.set(&account.account, body);
    record.insert("account", accounts);
    Ok(record)
}

/// The names of the accounts of the pool `record`.
#[must_use]
pub fn account_names(record: &StoredRecord) -> Vec<String> {
    record
        .get("account")
        .and_then(guatiao::TryAsRef::<Map>::try_as_ref)
        .into_iter()
        .flat_map(|accounts| accounts.iter())
        .map(|entry| entry.key().to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::q::inline_seal::pool_sealing;

    #[test]
    fn a_new_pool_names_its_operations_and_only_a_star_opens_it_to_every_one() {
        let account = AccountRef::new("team", "one");
        let make = |operations: &[&str]| {
            let operations: Vec<String> = operations.iter().map(|id| (*id).to_owned()).collect();
            pool_with(
                None,
                &account,
                "claude",
                &operations,
                false,
                Some(2),
                stand_in("claude"),
            )
        };
        assert!(make(&[]).is_err(), "no Operation is not every Operation");
        let named = make(&["G", "P"]).unwrap();
        assert_eq!(pool_sealing(&named).unwrap().operations, ["G", "P"]);
        assert_eq!(account_names(&named), ["one"]);
        assert!(
            pool_sealing(&make(&["*"]).unwrap())
                .unwrap()
                .operations
                .is_empty()
        );
        let outside = pool_with(
            None,
            &account,
            "claude",
            &["G".to_owned()],
            true,
            None,
            stand_in("claude"),
        )
        .unwrap();
        let outside = pool_sealing(&outside).unwrap();
        assert!(outside.outside_operations);
        assert!(outside.secret_operations().is_empty(), "M must lease it");
        // An account there is stays as it is.
        let again = pool_with(
            Some(&named),
            &account,
            "claude",
            &[],
            false,
            None,
            stand_in("claude"),
        );
        assert_eq!(again.unwrap_err(), "team/one is there already");
        let second = AccountRef::new("team", "two");
        let both = pool_with(
            Some(&named),
            &second,
            "claude",
            &[],
            false,
            None,
            stand_in("claude"),
        )
        .unwrap();
        assert_eq!(account_names(&both), ["one", "two"]);
        assert_eq!(pool_sealing(&both).unwrap().operations, ["G", "P"]);
    }
}
