//! Where a record names a secret, and who may be given one that was moved out of an account pool.
//!
//! A credential the gateway moved out of a pool ([`super::inline_seal`]) belongs to the pool, account and setting it
//! came from. Its `[secret.<name>]` record says so (`moved_from`), and lists in `named_by` every other place a person
//! with the right to the secret named it. A Station gives the value to those places alone.

use std::fmt;

use super::inline_seal::{Mark, escaped, unescaped};
use crate::directorates::m::config::ConfigRecord;

/// One place of a stored record that names a secret, written `<family>:<scope>/<key>/<step>/...` with `%` and `/` in a
/// part as `%25` and `%2F`: an entry of a secret's `named_by`.
///
/// The steps are the keys and list positions that lead to the name. In a pool they are the account and the setting
/// (its keys joined with `.`), so the place a credential was moved from is written as its `moved_from` mark is, or the
/// account alone for the secret its `secret` names.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SecretPlace {
    /// The record's family.
    pub record: ConfigRecord,
    /// The record's configuration scope: `global` or `station:<id>`.
    pub scope: String,
    /// The record's key.
    pub key: String,
    /// What leads to the name in the record.
    pub steps: Vec<String>,
}

impl fmt::Display for SecretPlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}/{}",
            self.record.name(),
            escaped(&self.scope),
            escaped(&self.key)
        )?;
        self.steps
            .iter()
            .try_for_each(|step| write!(f, "/{}", escaped(step)))
    }
}

impl SecretPlace {
    /// The place `text` writes; `None` for anything that is none.
    pub fn parse(text: &str) -> Option<Self> {
        let (family, rest) = text.split_once(':')?;
        let mut parts = rest.split('/').map(unescaped);
        Some(Self {
            record: ConfigRecord::from_name(family)?,
            scope: parts.next()?,
            key: parts.next()?,
            steps: parts.collect(),
        })
    }

    /// Whether `other` is a place of the same record.
    pub fn same_record(&self, other: &Self) -> bool {
        (self.record, &self.scope, &self.key) == (other.record, &other.scope, &other.key)
    }
}

/// Who a secret is leased or read for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretUser<'a> {
    /// The setting `key` of an account of a pool; no key for the secret the account's `secret` names.
    Account {
        /// The pool.
        pool: &'a str,
        /// The account.
        account: &'a str,
        /// The credential's setting.
        key: Option<&'a str>,
    },
    /// A record of a family: an Agent for its routes, a loadout, an overlay, a secret provider.
    Record(ConfigRecord, &'a str),
}

/// What a `[secret.<name>]` record says of who may be given a value moved out of a pool.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct MovedValue {
    /// The place it was moved from; `None` for a mark that cannot be read, which is nobody's.
    pub(super) from: Option<Mark>,
    /// The other places a person with the right to it named it.
    pub(super) named_by: Vec<SecretPlace>,
}

impl MovedValue {
    /// Whether `user` is the place the value came from or one it was named at since. The configuration scope is not
    /// asked: a Station reads the global records and its own.
    pub(super) fn serves(&self, user: SecretUser<'_>) -> bool {
        match user {
            SecretUser::Account { pool, account, key } => {
                self.from.as_ref().is_some_and(|from| {
                    from.pool == pool
                        && from.account == account
                        && key.is_some_and(|key| same_setting(&from.key, key))
                }) || self.named_by.iter().any(|place| {
                    place.record == ConfigRecord::Pool
                        && place.key == pool
                        && match (place.steps.as_slice(), key) {
                            ([named], None) => named == account,
                            ([named, setting], Some(key)) => {
                                named == account && same_setting(setting, key)
                            }
                            _ => false,
                        }
                })
            }
            SecretUser::Record(record, key) => self
                .named_by
                .iter()
                .any(|place| place.record == record && place.key == key),
        }
    }
}

/// Whether the setting `written` of a record is the credential `key` of the account it is read as: the same, or the
/// token of the old bearer-token kind, which is read as its provider's key.
fn same_setting(written: &str, key: &str) -> bool {
    written == key || super::pools::renamed_setting(written) == Some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(record: ConfigRecord, key: &str, steps: &[&str]) -> SecretPlace {
        SecretPlace {
            record,
            scope: "global".to_owned(),
            key: key.to_owned(),
            steps: steps.iter().map(|step| (*step).to_owned()).collect(),
        }
    }

    #[test]
    fn a_place_reads_back_as_it_was_written_whatever_its_names_hold() {
        for held in [
            place(ConfigRecord::Agent, "007", &["route", "0", "secrets"]),
            place(ConfigRecord::Pool, "a/b%2F", &["x:y", "extra.token"]),
            SecretPlace {
                scope: "station:borr/1".to_owned(),
                ..place(ConfigRecord::Loadout, "007", &["secrets"])
            },
        ] {
            assert_eq!(SecretPlace::parse(&held.to_string()), Some(held));
        }
        assert_eq!(
            place(ConfigRecord::Pool, "p", &["a", "api_key"]).to_string(),
            crate::directorates::q::inline_seal::moved_from("global", "p", "a", "api_key"),
            "the place a credential was moved from is written as its mark"
        );
        for bad in ["", "agent", "agent:global", "nothing:global/007"] {
            assert_eq!(SecretPlace::parse(bad), None, "{bad:?}");
        }
    }
}
