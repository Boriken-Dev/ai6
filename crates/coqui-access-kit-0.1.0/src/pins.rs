//! Where the pins of an account are kept: the contract a matcher asks, and the two sources
//! that ship (a per-user file in `authorized`, and any [`Table`] of pins).
//!
//! A pin is what one account has said it is known by: the SHA-256 of a whole certificate (a
//! *fingerprint*) or of its public key (a *key*). The library never decides where pins live;
//! a consumer gives the [`Matcher`](crate::matcher::Matcher) a [`PinSource`] by name.

use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

use coqui_access::guatiao::library::ProviderError;
use coqui_access::guatiao::{FromValue, Schema, ToValue};
use coqui_access::{Claims, Person};

use crate::table::{Keyed, Reloading, SetAside, SourceError, Table};

pub mod authorized;
pub use authorized::{
    AuthorizedFile, DirectReader, FileRead, PinFileReader, ReadFailure, TemplateError,
};

/// The pins of the certificate a person presented: what a [`PinSource`] looks for. Each is
/// `sha256:<hex>`, lowercase.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PinSet {
    /// The SHA-256 of the whole certificate.
    pub fingerprint: Option<String>,
    /// The SHA-256 of its `SubjectPublicKeyInfo`.
    pub key: Option<String>,
}

impl PinSet {
    /// The pins the claims `fingerprint` and `spki` carry.
    pub fn from_claims(claims: &Claims) -> Self {
        let pick = |name: &str| {
            claims
                .get(name)
                .first()
                .map(|value| value.to_ascii_lowercase())
        };
        Self {
            fingerprint: pick("fingerprint"),
            key: pick("spki"),
        }
    }

    /// Whether there is nothing to look for.
    pub fn is_empty(&self) -> bool {
        self.fingerprint.is_none() && self.key.is_none()
    }
}

/// What a source found for one account.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PinCheck {
    /// The account holds one of the pins.
    Holds,
    /// The source was read and the account holds none of them.
    Absent,
    /// The source cannot be trusted for this account (a file with the wrong permissions, a
    /// home that is not known): counted as no pins, and the reason is reported. The reason
    /// never holds a pin.
    Refused(String),
}

/// A place pins are kept, asked about one account at a time.
///
/// `check` is called only for an account a rule already named, never to scan: a source
/// answers for `person` alone. `Err` is "could not find out" and ends the match with an
/// error; a source that can read what it needs but must not use it answers
/// [`PinCheck::Refused`].
pub trait PinSource: Send + Sync {
    /// Whether `person` holds one of `pins`.
    fn check(&self, person: &Person, pins: &PinSet) -> Result<PinCheck, ProviderError>;
}

/// Whether `text` is a pin, and if so whether it is one of `wanted`.
///
/// A pin is `sha256:<64 hex>` (a fingerprint) or `spki-sha256:<64 hex>` (a public key), in
/// any case. `None` is text that is not a pin.
pub fn pin_matches(text: &str, wanted: &PinSet) -> Option<bool> {
    let valid = |hex: &str| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit());
    if let Some(hex) = text.strip_prefix("sha256:") {
        return valid(hex).then(|| {
            wanted.fingerprint.as_deref() == Some(&format!("sha256:{}", hex.to_ascii_lowercase()))
        });
    }
    let hex = text.strip_prefix("spki-sha256:")?;
    valid(hex)
        .then(|| wanted.key.as_deref() == Some(&format!("sha256:{}", hex.to_ascii_lowercase())))
}

/// One pin an account holds, as a [`Table`] keeps it: the global source of pins.
#[derive(Clone, PartialEq, Eq, FromValue, Schema, ToValue)]
#[map(crate = ::coqui_access::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct AccountPin {
    /// The account's name, as its directory gives it ([`Person::name`]).
    pub name: String,
    /// The pin, as a line of a pin file has it: `sha256:<hex>` or `spki-sha256:<hex>`.
    pub pin: String,
}

impl AccountPin {
    /// `name` holds `pin`.
    pub fn new(name: impl Into<String>, pin: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            pin: pin.into(),
        }
    }
}

impl Keyed for AccountPin {
    fn key(&self) -> Cow<'_, str> {
        Cow::Owned(format!(
            "{}
{}",
            self.name,
            self.pin.to_ascii_lowercase()
        ))
    }
}

impl fmt::Debug for AccountPin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AccountPin")
            .field("name", &"[REDACTED]")
            .field("pin", &"[REDACTED]")
            .finish()
    }
}

/// Why [`TablePins::set_aside`] names a line.
const NOT_A_PIN: &str = "the text is not a pin";

/// Whether the line's text is no pin at all.
fn unreadable_pin(record: &AccountPin) -> bool {
    pin_matches(&record.pin, &PinSet::default()).is_none()
}

/// Pins kept in any [`Table`] of [`AccountPin`]s: the global source, for a consumer whose
/// pins live in one place.
///
/// Each line is judged alone. One that does not read, or whose text is not a pin, matches
/// nothing and is a pin of its account that cannot be read: [`check`](PinSource::check) of
/// that account answers `Holds` for a pin another of its lines has and an error otherwise,
/// never `Absent`. No other account is affected.
pub struct TablePins {
    pins: Reloading<AccountPin>,
}

impl fmt::Debug for TablePins {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("TablePins").finish_non_exhaustive()
    }
}

impl TablePins {
    /// A source over `table`.
    ///
    /// # Errors
    ///
    /// When the table cannot be read. A line that is not a pin is no error here: see
    /// [`set_aside`](Self::set_aside).
    pub fn new(table: Arc<dyn Table<AccountPin>>) -> Result<Self, SourceError> {
        Ok(Self {
            pins: Reloading::new(table, |_| Ok(()))?,
        })
    }

    /// The lines that were read and are not pins, with the reason of each, for a host to
    /// report. A line the table itself could not read is not among them.
    ///
    /// # Errors
    ///
    /// When the table cannot be read.
    pub fn set_aside(&self) -> Result<Vec<SetAside<AccountPin>>, SourceError> {
        self.pins.read(|records| {
            Ok(records
                .readable()
                .iter()
                .filter(|record| unreadable_pin(record))
                .map(|record| SetAside {
                    record: record.clone(),
                    reason: NOT_A_PIN,
                })
                .collect())
        })
    }
}

impl PinSource for TablePins {
    fn check(&self, person: &Person, pins: &PinSet) -> Result<PinCheck, ProviderError> {
        let held = self
            .pins
            .read(|records| {
                let theirs = || {
                    records
                        .readable()
                        .iter()
                        .filter(|record| record.name == person.name)
                };
                let held = theirs().any(|record| pin_matches(&record.pin, pins) == Some(true));
                // A pin of this person's that cannot be read may be the one presented: could
                // not find out, never "absent". The key is the name, a newline and the pin.
                let lost = || {
                    theirs().any(unreadable_pin)
                        || records.unreadable().iter().any(|key| {
                            key.split_once('\n')
                                .is_some_and(|(name, _)| name == person.name)
                        })
                };
                if !held && lost() {
                    return Err(SourceError::Unreadable);
                }
                Ok(held)
            })
            .map_err(|reason| reason.reading("pin table"))?;
        Ok(if held {
            PinCheck::Holds
        } else {
            PinCheck::Absent
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::{MemoryTable, Snapshot};

    const ONE: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
    const TWO: &str = "sha256:2222222222222222222222222222222222222222222222222222222222222222";

    /// The pins of `ana`, and one of `ben`'s that cannot be read.
    struct Lost(MemoryTable<AccountPin>);

    impl Table<AccountPin> for Lost {
        fn load(&self) -> Result<Snapshot<AccountPin>, SourceError> {
            let mut snapshot = self.0.load()?;
            snapshot
                .unreadable
                .push(AccountPin::new("ben", ONE).key().into_owned());
            Ok(snapshot)
        }
    }

    fn person(name: &str) -> Person {
        Person {
            name: name.to_owned(),
            ..Person::default()
        }
    }

    fn presented(pin: &str) -> PinSet {
        PinSet {
            fingerprint: Some(pin.to_owned()),
            key: None,
        }
    }

    #[test]
    fn a_pin_that_cannot_be_read_is_never_absent_for_its_person() {
        let pins = TablePins::new(Arc::new(Lost(MemoryTable::from_records([
            AccountPin::new("ana", ONE),
        ]))))
        .unwrap();
        assert_eq!(
            pins.check(&person("ana"), &presented(ONE)).unwrap(),
            PinCheck::Holds
        );
        assert_eq!(
            pins.check(&person("ana"), &presented(TWO)).unwrap(),
            PinCheck::Absent,
            "another person's lost pin is nothing to ana"
        );
        let lost = pins.check(&person("ben"), &presented(TWO)).unwrap_err();
        assert_eq!(
            lost.status,
            coqui_access::guatiao::Status::GUATIAO_ERR_INTERNAL
        );
    }

    #[test]
    fn a_line_that_is_not_a_pin_closes_its_account_alone() {
        let table = Arc::new(MemoryTable::from_records([
            AccountPin::new("ana", ONE),
            AccountPin::new("ben", "sha256:1111"),
            AccountPin::new("cat", ONE),
            AccountPin::new("cat", "not a pin"),
        ]));
        let pins = TablePins::new(table.clone()).expect("one bad line does not refuse the table");
        let check = |name: &str, pin: &str| pins.check(&person(name), &presented(pin));
        let internal = |name: &str, pin: &str| {
            let status = check(name, pin).unwrap_err().status;
            assert_eq!(
                status,
                coqui_access::guatiao::Status::GUATIAO_ERR_INTERNAL,
                "{name}"
            );
        };
        assert_eq!(check("ana", ONE).unwrap(), PinCheck::Holds);
        assert_eq!(check("ana", TWO).unwrap(), PinCheck::Absent);
        internal("ben", ONE);
        internal("ben", "sha256:1111");
        assert_eq!(check("cat", ONE).unwrap(), PinCheck::Holds, "a good line");
        internal("cat", TWO);

        let mut aside = pins.set_aside().unwrap();
        aside.sort_by(|a, b| a.record.name.cmp(&b.record.name));
        let named: Vec<_> = aside
            .iter()
            .map(|line| (line.record.name.as_str(), line.reason))
            .collect();
        assert_eq!(named, [("ben", NOT_A_PIN), ("cat", NOT_A_PIN)]);
        assert!(!format!("{aside:?}").contains("sha256"));

        // A line that goes bad or is mended is judged again at the next call.
        table.put(AccountPin::new("ana", "sha256:zz")).unwrap();
        internal("ana", TWO);
        table
            .remove(&AccountPin::new("ana", "sha256:zz").key())
            .unwrap();
        assert_eq!(check("ana", TWO).unwrap(), PinCheck::Absent);
    }

    #[test]
    fn one_pin_written_twice_is_still_held() {
        struct Twice;
        impl Table<AccountPin> for Twice {
            fn load(&self) -> Result<Snapshot<AccountPin>, SourceError> {
                let line = AccountPin::new("ana", ONE);
                Ok(Snapshot::new(
                    crate::table::Revision::default(),
                    vec![line.clone(), line],
                ))
            }
        }
        let pins = TablePins::new(Arc::new(Twice)).unwrap();
        assert_eq!(
            pins.check(&person("ana"), &presented(ONE)).unwrap(),
            PinCheck::Holds
        );
        assert!(pins.set_aside().unwrap().is_empty());
    }
}
