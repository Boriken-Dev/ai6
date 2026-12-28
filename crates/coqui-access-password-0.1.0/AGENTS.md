# `coqui-access-password` — API header

Header-file-style reference for the `coqui-access-password` crate: every public item with its
signature, contract and gotchas, so the crate can be used without reading its source. It
ships inside the package and is self-contained. Development documentation lives with the
source at <https://github.com/Boriken-Dev/coqui-access>.

MSRV Rust 1.89. No Cargo features. Depends on `coqui-access` and `coqui-access-kit`.
`AccountRecord` derives guatiao's `ToValue`, `FromValue` and `Schema`, so any table (a kit `FileTable` in the format the caller
picks, say) keeps it. No `unsafe` code.
It reads no file and no environment variable. The loadable library is the separate crate
`coqui-access-password-plugin`.

```rust
pub const DEFAULT_MAX_ACCOUNTS: usize = 10_000;
pub struct AccountRecord { pub id, pub name, pub password_hash, pub display_name: Option<String>,
    pub email: Option<String>, pub groups: Vec<String>, pub disabled: bool, pub made_unix: Option<i64> }
                                          // non_exhaustive; Keyed by name; Debug redacts
impl AccountRecord {
    pub fn new(id: impl Into<String>, name: impl Into<String>, password_hash: impl Into<String>) -> Self;
    pub fn groups(self, ..) -> Self; pub fn display_name(self, ..) -> Self;
    pub fn email(self, ..) -> Self;  pub fn disabled(self, bool) -> Self;
}
pub struct PasswordAccountsBuilder;          // Debug
impl PasswordAccountsBuilder {
    pub fn table(self, table: Arc<dyn Table<AccountRecord>>) -> Self;   // default: MemoryTable
    pub fn max_accounts(self, max: usize) -> Self;                      // default 10 000
    pub fn record_limits(self, limits: RecordLimits) -> Self;         // default RecordLimits::DEFAULT
    pub fn max_password_bytes(self, most: Limit) -> Self;            // default 4 096 bytes
    pub fn argon2(self, params: Argon2Params) -> Self;                  // default Argon2Params::default()
    pub fn build(self) -> Result<PasswordAccounts, SourceError>;
}
pub struct PasswordAccounts;
impl PasswordAccounts { pub fn builder() -> PasswordAccountsBuilder; }
impl Authenticator for PasswordAccounts { /* takes::PASSWORD */ }
impl Directory for PasswordAccounts { /* by "id", "name", "email" */ }
impl Accounts for PasswordAccounts { /* accounts, put, remove */ }
```

Hashing lives in `coqui_access_kit` (`PasswordHasher`, `Argon2Params`); make an account hash
with `PasswordHasher::hash`.

## Behaviour

- `build` loads the table and checks it: at most `max_accounts` records, unique names and ids,
  valid Argon2id hashes, at most 256 groups of 256 bytes each. An account that fails is closed alone (below); too many, or a
  table that cannot be read, then or later, makes `build` or the call fail rather than serve stale accounts.
- `authenticate` needs `name` and `secret`; otherwise `Unknown`. A name the table holds with a
  wrong password, or a disabled account, is `Invalid`; a name it does not hold is `Unknown`, so an
  authenticator listed after it is still asked. The valid result is
  `Lookup { by: "id", value: id }`. An unknown name is verified against a dummy hash made with
  the same costs, so timing does not tell the cases apart.
- `lookup` finds enabled accounts only.
- `put`: `name` required; `owner`, `only` and `claim` are refused (`GUATIAO_ERR_UNSUPPORTED`);
  `secret` is a password of 1 to 4096 bytes; a new account needs a password, an existing one keeps its
  hash unless a password is given; `groups` and `disabled` change those fields; `expires_unix` is refused. A new account gets a random id.
  Writing needs a writable table; a read-only one answers `GUATIAO_ERR_UNSUPPORTED`.
- `AccountPut::intent`: `create` of a name the provider holds is `error::taken()` and changes nothing; `change` of one
  it does not hold is `GUATIAO_ERR_NOT_FOUND` and makes nothing. Checked where the record is read under the table's
  lock (`check_intent`), so two creates of one name make one account.

## A record that cannot be read or used

A table that reads record by record (a `DbTable`, sealed or not) may hold a record it cannot read or open (sealed under a key
no longer given, say), and any table one that reads and is wrong: a damaged hash, a name too long, a name or
an id another account has.
It closes its own account and no other, at start-up and while running; those that share are all closed. More than the most
records, or a file that does not parse, is an error for all. The provider never answers "no such account" for such a record:

- `accounts()` lists it under its key (the name) as `AccountInfo::unreadable_at`: `unreadable: Some(true)`, `id` the same key,
  nothing else. A host treats it as enrolled and refused. One that was read has `unreadable_reason` too, a fixed text for the log, at every call.
- `authenticate` with that name is `GUATIAO_ERR_INTERNAL` (could not find out), never `Unknown`, which would pass the sign-in on
  to the next provider. `lookup` by `name` of it, and by `id` or `email` finding nobody while the table holds one, are
  `GUATIAO_ERR_INTERNAL`, never `None`; so is `put` of that name.
- `lookup` by an `email` such an account has is `GUATIAO_ERR_INTERNAL` whoever else has it.
- `remove` of that name takes it (all of them, when several have the name): an administrator's way out. There is no mending it
  through the provider; in the table it is mended by hand, and read again at the next call.

## Errors

A table that cannot be read at call time is `GUATIAO_ERR_INTERNAL` ("could not find out",
not a denial); a refused change is `GUATIAO_ERR_BAD_VALUE`. Messages never contain passwords
or hashes.

## Gotchas

- Read-modify-write is atomic within one process; two processes writing one source at once
  are the source's to arbitrate.
