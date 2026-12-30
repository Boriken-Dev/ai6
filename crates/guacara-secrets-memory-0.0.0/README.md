# guacara-secrets-memory

[![Version](https://img.shields.io/badge/version-planned-lightgrey.svg)](https://github.com/Boriken-Dev/guacara/blob/main/CHANGELOG.md#unreleased)
[![Rust version](https://img.shields.io/badge/rust-1.89%2B-blue.svg)](https://github.com/Boriken-Dev/guacara/blob/main/Cargo.toml)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/Boriken-Dev/guacara/blob/main/LICENSE)
[![CI](https://img.shields.io/github/actions/workflow/status/Boriken-Dev/guacara/test.yml)](https://github.com/Boriken-Dev/guacara/actions/workflows/test.yml)

A Guácara provider that **keeps its items in the instance that was built and nowhere else**. It is for tests and for
a host's own tests: nothing reaches a person's store, and it passes the whole contract suite of `guacara-api`.

## Features

- Lists items a page at a time (by query or by exact host), looks at one, reads several fields in one call (or the
  main one), writes with revisions, `expect`, `create_only` and `drop`, names the items it makes, and removes.
- Starts locked when it has a password: `unlock` takes it (a wrong one is `refused` and leaves it locked) and
  `lock` closes it again. While open, its own action `set_password` changes the password.
- Offers `check_out` and `check_in` on items marked lendable. A check out answers a lease and when it ends
  (`lease_ends_in`); the lease ends by itself, and checking in a lease already gone is done. By default a check out is
  exclusive: the item has the status `checked_out` and a `status_ends_in`, and a second check out by another
  `Caller.who` answers `waiting`. With `exclusive_leases` off, every check out is a lease of its own, many at once,
  and the item has no status.
- Items it starts with, from its settings. A listing holds names, kinds and states, never a value.

## Installation

```bash
cargo add guacara-secrets-memory --git https://github.com/Boriken-Dev/guacara
```

The library has no Cargo features and depends on `guacara-api`. A host that loads providers from files loads the
plugin crate `guacara-secrets-memory-plugin`, which offers `Memory` with the id `guacara_secrets_memory`.

## Quick start

```rust
use guacara_api::testing::NoHost;
use guacara_api::{Answer, Field, Outcome, Read, Reading, SecretProvider, Writing, Written};
use guacara_secrets_memory::Memory;

# fn main() -> Result<(), guacara_api::guatiao::library::ProviderError> {
let memory = Memory::new();
let mut write = Writing::default();
write.item = Some("github".into());
write.fields = vec![Field::new("token", "ghp_example")];
let written = Written::from_answer(&memory.write(write, &NoHost)?)?;
assert_eq!(written.item.as_deref(), Some("github"));

let mut ask = Reading::default();
ask.item = "github".into();
ask.fields = vec!["token".into()];
let read = Read::from_answer(&memory.read(ask, &NoHost)?)?;
assert_eq!(read.outcome, Outcome::Done);
assert_eq!(read.fields[0].value.expose(), "ghp_example");
# Ok(())
# }
```

## Configuration

| field | default | what |
| --- | --- | --- |
| `password` | none | what unlocks it; when set the instance starts locked (sensitive) |
| `items` | none | items it starts with: `id`, `title`, `kind`, `hosts`, `fields` (`name`, `value`, `kind`, `public`), `lendable` |
| `lend_seconds` | 3600 | the longest a check out lasts |
| `exclusive_leases` | true | whether one check out at a time may hold an item; false allows many leases at once |

An unknown key is refused.

## API overview

| Item | Purpose |
| --- | --- |
| `Memory` | the provider, `SecretProvider` and a Guatiao provider with the id `guacara_secrets_memory` |
| `MemorySettings`, `SeedItem`, `SeedField` | its settings |
| `CHECK_OUT`, `CHECK_IN`, `CHECKED_OUT`, `SET_PASSWORD` | the action and status names |

## Development

```bash
cargo test -p guacara-secrets-memory
```

The tests run the contract suite against the library and against its plugin library loaded as a host loads it.

### Releasing

Nothing is published yet.

## License

[MPL-2.0](https://github.com/Boriken-Dev/guacara/blob/main/LICENSE).
