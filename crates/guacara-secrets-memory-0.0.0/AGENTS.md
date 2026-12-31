# `guacara-secrets-memory` — API header

Header-file-style reference for the `guacara-secrets-memory` crate: every public item with its signature, contract
and gotchas, so the crate can be used without reading its source. It ships inside the package and is self-contained.
Development documentation lives with the source at <https://github.com/Boriken-Dev/guacara>.

No Cargo features. MSRV 1.89, edition 2024. A default build depends on `guacara-api` only. The crate forbids
`unsafe`. The crate root exports everything below; there are no public modules.

```rust
#[derive(Provider)]   // id "guacara_secrets_memory", name "Memory", config = MemorySettings
pub struct Memory { /* private */ }            // SecretProvider; Debug, Default
Memory::new() -> Memory                        // empty, never locked, offers no actions
impl TryFrom<MemorySettings> for Memory { type Error = ProviderError; }

pub struct MemorySettings { pub password: Option<Secret<String>>, pub items: Vec<SeedItem>, pub lend_seconds: u64,
                            pub exclusive_leases: bool }
pub struct SeedItem { pub id: String, pub title: Option<String>, pub kind: String, pub hosts: Vec<String>,
                      pub fields: Vec<SeedField>, pub lendable: bool, pub places: Vec<String> }
pub struct SeedField { pub name: String, pub value: Secret<String>, pub kind: String, pub public: bool }

pub const CHECK_OUT: &str = "check_out";
pub const CHECK_IN: &str = "check_in";
pub const CHECKED_OUT: &str = "checked_out";
pub const SET_PASSWORD: &str = "set_password";
```

The settings derive `ToValue`, `FromValue`, `Schema`, `Debug`, `Clone`, `PartialEq`, `Eq` and `Default`
(`lend_seconds` 3600, `exclusive_leases` true, everything else empty); an unknown key is refused. The password and every seed value are
sensitive in the schema and print as nothing. A seed field's empty `kind` is chosen from its name, and `public`
defaults to false: a field is secret unless it says so. A seed item's `places` are written as people write a path
(`Place::parse`: `Work/Servers`, `\/` for a slash inside a name).

`TryFrom` errors with a bad value for an item with no id, two items with one id, a field with no name, or
`lend_seconds` of 0. An empty `kind` means `login`.

## Behaviour

- **State.** Without a password the instance is never locked: `describe.can_lock` is false and `lock` and `unlock`
  answer unsupported. With one it starts locked; `unlock` with the password opens it; any other secret, or none, is
  `Refused` as data (the message quotes nothing) and leaves it locked; `lock` closes it. A locked instance answers
  `Locked` from read, list, look, write, remove and act (without `needs_person`: it takes a secret, which the host
  can give), and `describe` and `state` still answer.
  `describe` says `can_look`, `can_place` and `can_write_places`, and `can_act` when the instance has a lendable item
  or a password.
- **The instance's own action.** While open, an instance with a password lists `set_password` in `state().actions`,
  with the schema of its input (`{ password }`); `act` with no item runs it. An empty password or other input is a
  bad value; an instance with no password answers `Refused`.
- **Items.** Ordered by id. `list` takes `query` (case-insensitive text in the id, title, public user name or a host), `host` (equal
  to one of an item's hosts without regard to case), `after` and `limit` (default 100, at most 1000, at least 1);
  `next` is the last id of a full page that has more after it. `look` answers one item or `Missing`.
- **Holds.** `hold` works on any item, in memory with it; `watch` is unsupported.
- **Vaults.** `vaults` answers one, as `state` stands, where every act is allowed; it has no `id`.
- **Places.** Kept with the item (`Place::tidy`d): `places` on a write absent leaves them, a list replaces them, an
  empty list moves the item to the top. `list` takes `under` and `deep`. `places` answers the folders the items
  make (`Placed::gathered`), each `folder`, writable, with the count of items directly in it; a folder with no item
  in or beneath it is not kept. Locked, it answers `Locked`.
- **Read.** Fields named come in the order asked and are the ones there are; an unknown item is `Missing`; an
  unknown field is just absent. No field named reads the main field: `password`, else the first secret field; never a field of kind
  `totp_seed` or `key`; an item with none reads done with no fields. `look` marks it `main`. A field's `encoding` is
  kept and comes back with its text. `revision` is answered; `unless_revision` equal to it answers
  `unchanged` with no fields. A read under a current lease, or by the caller who holds the check out, answers
  `expires_in`; a read under a lease that is not current is `Refused`.
- **Write.** No `item` makes one named `item-<n>`. Makes the item (kind `login`) when absent; fields not named stay,
  `drop` takes fields away, `title` and `kind` replace when given and `hosts` when present (an empty list clears them). A new field is of kind
  `password` for `password`, `url`, `totp`, `totp_seed`, else `text`, unless the request says; `public` is the
  request's. Every write takes a new revision from one counter for the instance (so it is no digest of the value
  and a removed and rewritten item never repeats one). `create_only` on an item that is there, `expect` that is not
  the item's revision, or any `expect` for an item that is not there, is `Conflict` with the revision held, and
  nothing changes. `Written::item` is always the id. An empty item id or field name, or `options`, is a bad value.
- **Remove.** `Missing` for an item not there; `Conflict` for a stale `expect`.
- **Actions on items.** Only items with `lendable` offer them. A lendable item offers `check_out` while free and
  `check_in` while lent, with status `checked_out` and `status_ends_in` while lent. `check_out` answers a `lease`
  (random) and `lease_ends_in`. With `exclusive_leases` (the default) there is one lease per item: by the caller
  `who` that holds it renews it and answers the same lease; by another it is `Waiting` with the item and no lease.
  Without it every check out is a lease of its own, many at once, and the item has no status and offers `check_in`
  while any lease is held. `caller.seconds` shortens a lease below `lend_seconds`; a lease ends by itself. `check_in` naming a lease frees the item when it is that lease and is done either way; without one it
  frees it for the holder, is `Refused` for another and done for a free item. An item not there is `Missing`, a
  non-lendable item `Refused`, and a name other than the two actions a bad value.
- **Reads are not gated by a check out**: any caller reads any item without a lease.

## Gotchas

- State lives in the instance: dropping it forgets everything, and two instances share nothing.
- The plugin library offers one provider; build instances from a configuration (`offer.instantiate`), there is no
  default instance.
