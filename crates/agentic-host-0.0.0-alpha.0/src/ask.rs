// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Asking whoever opened a terminal: a password, a passphrase, whether to trust a machine.
//!
//! A source that needs an answer to open something takes an [`Asker`], which the host gives it
//! ([`TerminalSource::open_asking`](crate::TerminalSource::open_asking)). The host decides who is behind it (a person, a
//! program, nobody) and says so; a source never does. A question is put with [`Asker::ask`], which answers at once with
//! an [`Asked`]; the source waits on that for as long as it wants the answer and lets go of it to withdraw the question.
//!
//! What a question says is kept apart by whose words they are: `title` and `detail` are the source's, `said` is the far
//! machine's, which a host shows as such and never as its own. The bridge to Bohío's sources cleans every question it
//! passes (control characters, marks that turn the reading direction, length); a host shows the texts of any other
//! source as it shows a stranger's.

use alloc::borrow::ToOwned;
use alloc::string::String;

use guatiao::library::{Object, ProviderError};
use guatiao::{FromValue, Map, Schema, ToValue, Value};

use crate::vocab::ask as word;

/// Whoever opened a session, as a source sees them.
#[guatiao::kind(object, name = "host_asker")]
pub trait Asker: Send + Sync {
    /// Whose answers these are, in the host's own naming: the person or the task (a run) that opens, never the machine,
    /// station or link that carries them. A host that cannot tell them apart gives each opening a name of its own. A
    /// source keeps what it got with one's answers (a connection, a key it was told to trust) from every other name; an
    /// empty name is nobody's, and equal to no other, not even to an empty one.
    ///
    /// # Errors
    ///
    /// Never, by contract.
    fn who(&self) -> Result<String, ProviderError>;

    /// Who would answer: `person`, `program` or `nobody` ([`crate::vocab::ask`]).
    ///
    /// # Errors
    ///
    /// Never, by contract.
    fn answered_by(&self) -> Result<String, ProviderError>;

    /// Puts a question and answers at once, before anybody has. The question stands until its [`Asked`] is let go.
    ///
    /// # Errors
    ///
    /// `BAD_VALUE` for a question the host cannot put. That nobody is there is an outcome, not an error.
    fn ask(&self, question: Question) -> Result<Object<dyn Asked>, ProviderError>;
}

/// One question that was put. Letting go of it withdraws the question.
#[guatiao::kind(object, name = "host_asked")]
pub trait Asked: Send + Sync {
    /// How it ended, waiting up to `wait_ms` for that; `None` while it stands. An outcome is one of
    /// [`crate::vocab::ask`]: `answered`, `declined`, `cancelled`, `timed_out`, `nobody`. It stays the same once given. A
    /// source takes a word it does not know as `declined`.
    ///
    /// # Errors
    ///
    /// Anything that keeps the host from telling.
    fn outcome(&self, wait_ms: u64) -> Result<Option<String>, ProviderError>;

    /// What was filled in, by the names the question's schema gives its fields; empty unless the outcome is `answered`.
    /// A source takes it once: a host may forget the answer then.
    ///
    /// # Errors
    ///
    /// Anything that keeps the host from telling.
    #[sensitive]
    fn values(&self) -> Result<Map, ProviderError>;
}

/// What a source asks.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct Question {
    /// What kind of question it is: `identity`, `password`, `passphrase` or `prompts` ([`crate::vocab::ask`]).
    pub kind: String,
    /// The question in one line, in the source's words.
    pub title: String,
    /// What else there is to know, in the source's words.
    pub detail: Option<String>,
    /// What the far machine said (a banner, the reason it gives). A host shows it as that machine's words.
    pub said: Option<String>,
    /// What is to be filled in: the schema of an object, a secret field marked `x-sensitive`. In a `prompts` question the
    /// titles of the fields are the far machine's words too.
    pub schema: Option<Value>,
    /// Who the far machine says it is, in an `identity` question. Accepting it is answering [`Question::TRUSTED`] with its
    /// fingerprint.
    pub identity: Option<Identity>,
    /// The machine the answer is for, as [`Identity::machine`] names it. What answers from a store goes by this and
    /// `account`, never by the title.
    pub machine: Option<String>,
    /// The account on that machine.
    pub account: Option<String>,
    /// The key a passphrase opens: the path of its file, on the machine the source runs on.
    pub key: Option<String>,
    /// The last answer to this question was wrong. What answers from a store does not give the same entry again: an
    /// account locks after a few.
    #[map(default)]
    pub again: bool,
    /// How long an answer is of use, in milliseconds. A host may give up sooner.
    pub time_ms: Option<u64>,
}

impl Question {
    /// The name of the field that carries the fingerprint accepted, in the answer to an `identity` question.
    pub const TRUSTED: &'static str = "fingerprint";

    /// A question of `kind` with nothing to fill in.
    #[must_use]
    pub fn new(kind: &str, title: &str) -> Self {
        Self {
            kind: kind.to_owned(),
            title: title.to_owned(),
            detail: None,
            said: None,
            schema: None,
            identity: None,
            machine: None,
            account: None,
            key: None,
            again: false,
            time_ms: None,
        }
    }
}

/// Who a far machine says it is.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct Identity {
    /// The machine, as `HOST:PORT` or what else its source reaches it by.
    pub machine: String,
    /// What the key is (`ssh-ed25519`, `x509`).
    pub algorithm: String,
    /// The key's fingerprint, `sha256:HEX`.
    pub fingerprint: String,
    /// The same as the machine's own tools print it (`SHA256:BASE64` by OpenSSH), for a person who compares.
    pub shown: Option<String>,
}

impl Identity {
    /// The `algorithm` key with `fingerprint` that `machine` presented.
    #[must_use]
    pub fn new(machine: &str, algorithm: &str, fingerprint: &str) -> Self {
        Self {
            machine: machine.to_owned(),
            algorithm: algorithm.to_owned(),
            fingerprint: fingerprint.to_owned(),
            shown: None,
        }
    }
}

/// The asker of a host that has nobody to ask: every question ends at once with `nobody`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Nobody;

impl Asker for Nobody {
    fn who(&self) -> Result<String, ProviderError> {
        Ok(String::new())
    }

    fn answered_by(&self) -> Result<String, ProviderError> {
        Ok(word::NOBODY.to_owned())
    }

    fn ask(&self, _question: Question) -> Result<Object<dyn Asked>, ProviderError> {
        Ok(Asked::into_object(Self))
    }
}

impl Asked for Nobody {
    fn outcome(&self, _wait_ms: u64) -> Result<Option<String>, ProviderError> {
        Ok(Some(word::NOBODY.to_owned()))
    }

    fn values(&self) -> Result<Map, ProviderError> {
        Ok(Map::new())
    }
}
