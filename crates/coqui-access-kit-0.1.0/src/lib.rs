//! Building blocks shared by access providers, independent of any plugin host.
//!
//! | Module | Purpose |
//! | --- | --- |
//! | [`mod@table`] | [`Table`], the typed source a provider reads its records from and writes them to; [`MemoryTable`] built in code; [`Reloading`], a cache that follows a table's changes. |
//! | [`mod@hash`] | Use these with your own data: [`KeyHash`], [`verify_key`], [`PasswordHasher`], [`verify_password`], [`generate_key`]; self-describing `sha256:` and `$argon2id$` strings. |
//! | [`mod@matcher`] | [`matcher::Matcher`]: a lookup's claims to a directory account, by templates and LDAP filters with every value escaped. |
//! | [`mod@pins`] | [`pins::PinSource`], a per-user [`pins::AuthorizedFile`] and a [`pins::TablePins`]: where an account's pinned certificates live. |
//! | [`mod@pick`] | [`pick::pick`]: which account a credential's named fields (a certificate's SANs, subject, fingerprint) name. |
//! | [`mod@seal`] | [`Sealer`]: a record's secrets sealed with AES-256-GCM for their place, under keys that can be changed. |
//! | [`mod@secret`] | Generate a prefixed 256-bit secret, hash it with optional domain separation, compare in constant time. |
//! | `db` | Feature `db` (SQLite and PostgreSQL) or `db-sqlite` (SQLite alone): `AccessTables` and `DbTable`, every kind's records in one database through coqui-db's records, with `remove_account`. |
//! | [`mod@throttle`] | [`Throttle`]: how often a sign-in may be tried, by address, network, account, known device and person, in this process or on a shared table; [`Devices`] marks a device that signed in. |
//! | [`mod@flow`] | [`flow::Flow`]: a sign-in waiting between its steps, with try limits, concurrent step merging, and handover. |
//! | [`mod@pairing`] | [`pairing::Pairings`]: a device signed in from another one, by a code a signed-in person approves or an offer the device takes. |
//! | [`mod@session`] | [`session::Sessions`]: sessions a sign-in leaves behind, checked by reading one record, ended by time, sign-out or cause. |
//! | [`mod@cookie`] | [`cookie::SessionCookie`] and [`cookie::own_page`]: `Set-Cookie` formatting, duplicate-refusing cookie reads, and `Origin`/`Sec-Fetch-Site` checks. |
//! | `file` | Feature `file`: atomic private (`0600`) writes, bounded reads, change stamps, and `FileTable`, a table kept in one file in any serde format the caller supplies. |
//!
//! The kit names no format. A table kept in a file takes the caller's serde codec; a SQL
//! database or an HTTP API is a [`Table`] the caller implements. Nothing here reads a file or
//! an environment variable unless it is asked to.
//!
//! Secret helpers report errors as plain `String`s that never contain secrets; tables fail
//! with [`SourceError`].

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![warn(missing_debug_implementations)]
#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(feature = "cache")]
#[cfg_attr(docsrs, doc(cfg(feature = "cache")))]
pub mod cache;
pub mod cookie;
#[cfg(feature = "db-sqlite")]
#[cfg_attr(docsrs, doc(cfg(feature = "db-sqlite")))]
pub mod db;
#[cfg(feature = "file")]
#[cfg_attr(docsrs, doc(cfg(feature = "file")))]
pub mod file;
pub mod flow;
pub mod hash;
pub mod matcher;
pub mod pairing;
pub mod pick;
pub mod pins;
pub mod record;
pub mod seal;
pub mod secret;
pub mod session;
mod standing;
pub mod table;
pub mod throttle;
pub mod ticket;

#[cfg(feature = "cache")]
pub use cache::{CacheOptions, CacheSetting, Cached};
pub use hash::{
    Argon2Params, DEFAULT_MAX_PASSWORD_BYTES, KeyHash, PasswordHasher, generate_key, is_key_hash,
    is_password_hash, verify_key, verify_password,
};
pub use record::RecordLimits;
pub use seal::{SealError, Sealable, Sealer};
pub use table::{
    EnrolTarget, Keyed, MemoryTable, Mutate, PutKind, RecordChecks, Records, Reloading, Revision,
    SetAside, Snapshot, SourceError, Table, TableChange, Update, UpdateOne, change_record,
    check_field, check_intent, check_keys, check_put, claim_record, plan_enrol, refuse_owner,
    unix_now,
};
pub use throttle::{Devices, Throttle, ThrottleLimits};
