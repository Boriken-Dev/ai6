# coqui-access-kit

[![Version](https://img.shields.io/badge/version-0.1.0--dev-blue.svg)](https://github.com/Boriken-Dev/coqui-access/blob/main/CHANGELOG.md#unreleased)
[![Rust version](https://img.shields.io/badge/rust-1.89%2B-blue.svg)](https://github.com/Boriken-Dev/coqui-access/blob/main/Cargo.toml)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/Boriken-Dev/coqui-access/blob/main/LICENSE)
[![Docs](https://img.shields.io/badge/docs-latest-blue.svg)](https://boriken-dev.github.io/coqui-access/rust/coqui_access_kit/)
[![CI](https://img.shields.io/github/actions/workflow/status/Boriken-Dev/coqui-access/test.yml)](https://github.com/Boriken-Dev/coqui-access/actions/workflows/test.yml)

The **small, boring parts every access provider needs**, written once: typed tables a
provider reads its records through, key and password hashing, generated secrets, and a table
kept in one private file. It names no format: a file table is written in the serde format
the caller hands it.

## Features

- **Tables** - `Table<T>` is the source of a provider's records. `MemoryTable` is built in
  code; a file with a codec, a SQL database or an HTTP API are tables the caller implements.
  `Reloading` caches the latest snapshot and follows `changes_since`.
  `put_new` adds only a key nobody holds; a table that reads record by record lists the records it
  cannot read in `Snapshot::unreadable` and never writes over them. Such a record is never "no such
  account": `Reloading::read` hands it over with the records (`Records`), and asking by key or by
  anything else where it may be the one answers `SourceError::Unreadable`, "could not find out".
  `Reloading::checked` treats a record that fails a check, or shares an id with another, the same way: its
  own account is closed, with a reason for the log, and the others go on.
- **Sealed secrets** - `Sealer` seals a record's secret fields with AES-256-GCM for their place
  (kind, key, part), under keys of at least 32 bytes that can be changed: the first seals, every one opens.
- **Sign-in throttle** - `Throttle` says whether a sign-in may be tried before any directory is asked: by
  address, IPv6 network, account and person, in this process or on a table every process shares; a device
  `Devices` marked after a sign-in has its own budget, so guessing from elsewhere locks nobody out.
- **Waiting sign-ins** - `flow::Flow` keeps a sign-in between its steps by token digest (`domain = "flow"`),
  counts tries atomically before checking a provider (`begin_try` / `not_judged`), merges concurrent right steps
  (`Next::Again`), protects certificate marks, and hands the completed `SignedIn` to `session::Sessions::issue`.
- **Sessions and cookies** - `session::Sessions` issues `<id>.<secret>` tokens once (keeping only domain-separated
  digests), checks by reading without writing, sweeps expired sessions, and ends sessions by id, token,
  or sign-in step (`Which`). `Sessions::import` carries over a token made elsewhere (at least 128 random bits) from its
  SHA-256, so a host that moves to these sessions signs nobody out. `cookie::SessionCookie` formats
  `__Host-`/`__Secure-` `Set-Cookie` headers (or, for a server with no TLS, `over_plain_http`'s without `Secure`,
  whose token anybody on the network can read and replay) and refuses duplicate cookies; `cookie::own_page` checks
  `Origin` and `Sec-Fetch-Site` on state-changing browser requests.
- **Signing a device in from another one** - `pairing::Pairings`: a television shows a code that a signed-in person
  approves, or a signed-in page shows an offer that a telephone takes and the person then approves, after comparing the
  code the telephone shows with the one on the page (whoever sees an offer can take it). The host fetches the
  approval once and issues an ordinary session. The table holds only digests; wrong codes and floods are bounded
  without locking everybody out.
- **Hashing** - `sha256:<hex>` or Argon2id, self-describing, constant-time verification.
- **Secrets** - a prefix plus 256 random bits, SHA-256 with optional domain separation,
  constant-time comparison, HMAC-SHA256 tags with domain and length framing (`mac`, `verify_mac`).
- **Records in a database** (feature `db`, or `db-sqlite` for SQLite alone) - `AccessTables` keeps every kind's records in two tables a
  host adds to its own coqui-db schema, and `AccessTables::change` writes records of several kinds in one transaction;
  `DbTable` is the `Table` of one kind, `apart_from` other kinds so one name
  is one account, `sealed` for secrets, and `remove_account` takes everything of one account in one transaction.
- **Caches** (feature `cache`) - `Cached` in front of a directory or an authorizer keeps a
  found person or a grant 5 s and "not found" or a denial 1 s by default, to absorb bursts;
  credentials and errors are never kept.
- **File tables** (feature `file`) - `FileTable` keeps a table in one private file, written
  whole beside the target and renamed into place (`0600` on Unix), in any serde format the
  caller supplies as a `Codec`. Records cross through their guatiao derives; settings types
  (`RecordLimits`, `Pick`, `KeyHash`, `CacheSetting`, `Source`) derive `coqui_builder::Describe`.

## Installation

```bash
cargo add coqui-access-kit --git https://github.com/Boriken-Dev/coqui-access
```

| Feature | Adds | Needed for | Default |
| --- | --- | --- | --- |
| `file` | `serde`, `guatiao-serde` (no format) | `FileTable`, `Codec`, `Source`, private writes, bounded reads, stamps | no |
| `db` | `coqui-db` (`records`, `databases`: SQLite bundled, needs a C compiler, and PostgreSQL) | `AccessTables`, `AccessChange`, `DbTable`, `remove_account` | no |
| `cache` | `moka` (`sync`) | `Cached`, `CacheOptions`, `CacheSetting`: lookups and decisions kept a few seconds | no |

## Quick start

```rust,ignore
use std::sync::Arc;
use coqui_access_kit::{MemoryTable, RecordChecks, Reloading, SourceError};

// Records are keyed by name; a table built in code works out of the box.
let table = Arc::new(MemoryTable::from_records(my_records));
// At most 10 000; a record with no number is set aside, and the others are used.
let checks = RecordChecks::new(10_000, |record: &MyRecord| {
    record.number.is_empty().then_some("the number is missing")
});
let records = Reloading::checked(table, checks)?;
let n = records.read(|all| Ok(all.readable().len()))?;
```

## Use these with your own data

The hashing and verification are plain functions and types, so a provider of your own over
your own storage does not need ours.

```rust
use coqui_access_kit::{Argon2Params, KeyHash, PasswordHasher, generate_key, verify_key};

// Bearer keys: made, said once, kept as a self-describing string.
let key = generate_key("ck_").unwrap();                 // ck_ + 43 URL-safe characters
let fast = KeyHash::Sha256.hash(&key).unwrap();         // "sha256:<64 hex>"  (the default)
let slow = KeyHash::Argon2id(Argon2Params::new(64, 1, 1).unwrap()).hash(&key).unwrap();
assert!(verify_key(&fast, key.as_bytes()) && verify_key(&slow, key.as_bytes()));
assert!(!verify_key(&fast, b"ck_other"));                // a table may mix both

// Passwords: Argon2id, with a dummy hash so an unknown name costs the same time.
let hasher = PasswordHasher::new(Argon2Params::new(64, 1, 1).unwrap()).unwrap();
let stored = hasher.hash("correct horse").unwrap();      // "$argon2id$v=19$m=64,t=1,p=1$..."
assert!(hasher.verify(Some(&stored), "correct horse"));
assert!(!hasher.verify(None, "correct horse"));          // no such account
```

`KeyHash::Sha256` is the default: it is fast and enough for a key of 256 random bits.
`Argon2id` costs one verification per Argon2id record a presented key is checked against, and
is for keys a person might have chosen. `verify_key` branches only on the algorithm prefix of
the stored string; a string naming no known algorithm never matches. `Argon2Params::default()`
is 19 MiB, 2 passes, 1 lane. As configuration, `Argon2Params` is a map of `memory_kib`,
`iterations` and `parallelism`, each defaulting to that value; reading does not check the
combination, `Argon2Params::new` and making a hash do.

## API overview

| Module | Purpose |
| --- | --- |
| `table` | `Table<T>`, `Keyed`, `Snapshot`, `Revision`, `SourceError`, `MemoryTable`, `Reloading`, `RecordChecks`, `check_keys`. |
| `hash` | `KeyHash`, `Argon2Params`, `verify_key`, `is_key_hash`, `PasswordHasher`, `verify_password`, `is_password_hash`, `generate_key`. |
| `pick` | `Pick`, `Picked`, `pick`: which account a credential's fields name. |
| `matcher` | `Matcher`, `MatchRule`: claims to a directory account by templates and LDAP filters (values escaped), the first rule that finds exactly one account winning. |
| `pins` | `PinSource`, `AuthorizedFile` (a per-user file read as sshd reads `authorized_keys`, through a reader the consumer may supply), `TablePins`: where an account's pinned certificates live. |
| `secret` | `generate`, `identifier`, `hash`, `hash_bytes`, `same`, `is_hash`, `mac`, `verify_mac`. |
| `flow` | `Flow`, `FlowLimits`, `WaitingRecord`, `Waiting`, `Trying`, `Stepped`, `Found`, `Tried`, `Next`, `FlowError`, `OtherPerson`. |
| `session` | `Sessions`, `SessionLimits`, `SignedIn`, `Marks`, `Session`, `SessionRecord`, `StandingSession`, `Issued`, `Checked`, `Which`, `SessionError`. |
| `cookie` | `SessionCookie`, `own_page`. |
| `pairing` | `Pairings`, `PairingLimits`, `Approvers`, `PairingRecord`, `About`, `Approver`, `Stands`, `Asking`, `Asked`, `Offered`, `Request`, `State`, `Lookup`, `Polled`, `Approved`, `Code`, `PairingError`, `link`, `offer_link`. |
| `cache` | Feature `cache`. `Cached`, `CacheOptions`, `CacheSetting`, `DEFAULT_TTL`, `DEFAULT_NEGATIVE_TTL`, `DEFAULT_MAX_ENTRIES`. |
| `file` | Feature `file`. `FileTable`, `Codec`, `CodecError`, `Source`, `FileSource`, `DEFAULT_MAX_BYTES`, `write_private`, `read_bounded`, `stamp`, `Stamp`. |

## A table in a file

`FileTable<T, C>` keeps records of a type deriving guatiao's `ToValue` and `FromValue` under
one key of a document, written with the codec `C`. The kit depends on no format crate: the
caller implements `Codec` over the one it picks (`toml`, `serde_json`, …), and records cross
through guatiao-serde's bridge with no tree in between.

```rust,ignore
let table = FileTable::<AccountRecord, _>::new("accounts.toml", "accounts", MyToml);
```

A missing file is an empty table; a file that is unreadable, larger than `max_bytes` (1 MiB by
default) or invalid is an error that quotes none of its contents.

## Development

```bash
cargo test -p coqui-access-kit --all-features
cargo clippy -p coqui-access-kit --all-targets --all-features -- -D warnings
```

### Releasing

This project follows [Semantic Versioning](https://semver.org/) and keeps a
[`CHANGELOG.md`](https://github.com/Boriken-Dev/coqui-access/blob/main/CHANGELOG.md).
Pushing a tag matching `v*` triggers the release workflow of the repository.

## License

MPL-2.0 — see [LICENSE](https://github.com/Boriken-Dev/coqui-access/blob/main/LICENSE).
