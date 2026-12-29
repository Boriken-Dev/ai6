//! Where a record names a secret, and who may be given one that was moved out of a record.
//!
//! A credential the gateway moved out of a pool or a provider's settings ([`super::inline_seal`]) belongs to the
//! place it came from. Its `[secret.<name>]` record says so (`moved_from`), and lists in `named_by` every other place a
//! person with the right to the secret named it. A Station gives the value to those places alone.

use std::fmt;

use crate::directorates::m::config::ConfigRecord;

/// The length a secret's name may have.
const NAME_BYTES: usize = 64;

/// The hex digits that end a moved value's name.
const SUFFIX_DIGITS: usize = 8;

fn escaped(part: &str) -> String {
    part.replace('%', "%25").replace('/', "%2F")
}

fn unescaped(part: &str) -> String {
    part.replace("%2F", "/").replace("%25", "%")
}

/// One place of a stored record that names a secret, written `<family>:<scope>/<key>/<step>/...` with `%` and `/` in a
/// part as `%25` and `%2F`: a secret's `moved_from`, and an entry of its `named_by`.
///
/// The steps are the keys and list positions that lead to the name. In a pool they are the account and the setting
/// (its keys joined with `.`), or the account alone for the secret its `secret` names.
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

    /// The place of the setting `key` (the keys that lead to it joined with `.`) of `account` of `pool`.
    pub fn of_account(scope: &str, pool: &str, account: &str, key: &str) -> Self {
        Self {
            record: ConfigRecord::Pool,
            scope: scope.to_owned(),
            key: pool.to_owned(),
            steps: vec![account.to_owned(), key.to_owned()],
        }
    }

    /// `<family>.<key>.<steps>`, a character a secret's name does not take as `_`, cut to leave room for the dot and the
    /// hex of [`sealed_name`](Self::sealed_name). The configuration scope is not in it.
    fn stem(&self) -> String {
        let mut stem: String = format!(
            "{}.{}.{}",
            self.record.name(),
            self.key,
            self.steps.join(".")
        )
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
        stem.truncate(NAME_BYTES - SUFFIX_DIGITS - 1);
        stem
    }

    /// A fresh name for the Registry secret that holds the credential written here (`pool.gw.a.api_key.0badc0de`), 8
    /// lowercase hex from a new UUID at its end: two writes never share a name, so neither overwrites the other's value.
    pub fn sealed_name(&self) -> String {
        let hex = uuid::Uuid::new_v4().simple().to_string();
        format!("{}.{}", self.stem(), &hex[..SUFFIX_DIGITS])
    }

    /// Whether `name` has the exact shape [`sealed_name`](Self::sealed_name) gives here. A cut name may have the shape
    /// of two places: the record's `moved_from` tells them apart.
    pub fn is_sealed_name(&self, name: &str) -> bool {
        name.strip_prefix(&self.stem())
            .and_then(|rest| rest.strip_prefix('.'))
            .is_some_and(is_suffix)
    }

    /// Whether `name` has the shape [`sealed_name`](Self::sealed_name) gives to some place of this one's record.
    pub fn is_sealed_name_of_record(&self, name: &str) -> bool {
        let record = Self {
            steps: Vec::new(),
            ..self.clone()
        };
        name.strip_prefix(&record.stem())
            .and_then(|rest| rest.rsplit_once('.'))
            .is_some_and(|(_, hex)| is_suffix(hex))
    }

    /// Whether `other` is a place of the same record.
    pub fn same_record(&self, other: &Self) -> bool {
        (self.record, &self.scope, &self.key) == (other.record, &other.scope, &other.key)
    }
}

fn is_suffix(hex: &str) -> bool {
    hex.len() == SUFFIX_DIGITS && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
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

/// What a `[secret.<name>]` record says of who may be given a value moved out of a record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct MovedValue {
    /// The place it was moved from; `None` for a mark that cannot be read, which is nobody's.
    pub(super) from: Option<SecretPlace>,
    /// The other places a person with the right to it named it.
    pub(super) named_by: Vec<SecretPlace>,
}

impl MovedValue {
    /// Whether `user` is the place the value came from or one it was named at since. The configuration scope is not
    /// asked: a Station reads the global records and its own.
    pub(super) fn serves(&self, user: SecretUser<'_>) -> bool {
        self.from
            .iter()
            .chain(&self.named_by)
            .any(|place| match user {
                SecretUser::Account { pool, account, key } => {
                    place.record == ConfigRecord::Pool
                        && place.key == pool
                        && match (place.steps.as_slice(), key) {
                            ([named], None) => named == account,
                            ([named, setting], Some(key)) => {
                                named == account && same_setting(setting, key)
                            }
                            _ => false,
                        }
                }
                SecretUser::Record(record, key) => place.record == record && place.key == key,
            })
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
            SecretPlace::of_account("global", "p", "gw", "api_key").to_string(),
            "pool:global/p/gw/api_key"
        );
        // A name that holds `/` or `%` reads back as it was written, and no other way.
        let odd = SecretPlace::of_account("station:s1", "p/q", "a%2Fb", "x/y");
        assert_eq!(odd.to_string(), "pool:station:s1/p%2Fq/a%252Fb/x%2Fy");
        assert_eq!(SecretPlace::parse(&odd.to_string()), Some(odd));
        for bad in ["", "agent", "agent:global", "nothing:global/007"] {
            assert_eq!(SecretPlace::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_moved_name_is_fresh_valid_and_only_of_the_place_it_was_made_for() {
        let here = SecretPlace::of_account("global", "p", "gw", "api_key");
        let (one, two) = (here.sealed_name(), here.sealed_name());
        assert_ne!(one, two, "two writes never share a name");
        assert!(one.starts_with("pool.p.gw.api_key."), "{one}");
        assert!(here.is_sealed_name(&one));
        assert!(!SecretPlace::of_account("global", "p", "other", "api_key").is_sealed_name(&one));
        let vault = place(ConfigRecord::SecretProvider, "v", &["login", "token"]);
        let name = vault.sealed_name();
        assert!(name.starts_with("secret_provider.v.login.token."), "{name}");
        assert!(vault.is_sealed_name(&name) && !here.is_sealed_name(&name));
        // Another setting of the same record has it too, another record has not.
        let of_record =
            |key| place(ConfigRecord::SecretProvider, key, &[]).is_sealed_name_of_record(&name);
        assert!(of_record("v") && !of_record("w"));
        assert!(!vault.is_sealed_name_of_record("secret_provider.v.login.token"));
        // One of more than the room is cut and still matches itself.
        let long =
            SecretPlace::of_account("global", &"p".repeat(40), "an account with spaces", "k");
        let name = long.sealed_name();
        assert!(name.len() <= NAME_BYTES, "{name}");
        assert!(
            name.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')),
            "{name}"
        );
        assert!(long.is_sealed_name(&name) && long.is_sealed_name_of_record(&name));
        // Anything but 8 lowercase hex after the stem is no moved name.
        for bad in ["", ".", ".0BADC0DE", ".0badc0d", ".0badc0de0", ".0badc0dg"] {
            let name = format!("{}{bad}", here.stem());
            assert!(!here.is_sealed_name(&name), "{name}");
        }
    }

    #[test]
    fn a_value_moved_out_of_a_secret_provider_serves_that_provider() {
        let moved = MovedValue {
            from: Some(place(ConfigRecord::SecretProvider, "v", &["unlock"])),
            named_by: Vec::new(),
        };
        let given = |record, key| moved.serves(SecretUser::Record(record, key));
        assert!(given(ConfigRecord::SecretProvider, "v"));
        assert!(!given(ConfigRecord::SecretProvider, "other"));
        assert!(!given(ConfigRecord::Loadout, "v"));
        assert!(!moved.serves(SecretUser::Account {
            pool: "v",
            account: "unlock",
            key: None
        }));
    }
}
