# `coqui-access-kit` — API header

Header-file-style reference for the `coqui-access-kit` crate: every public item with its
signature, contract and gotchas, so the crate can be used without reading its source. It
ships inside the package and is self-contained. Development documentation lives with the
source at <https://github.com/Boriken-Dev/coqui-access>.

| Feature | Adds | Default |
| --- | --- | --- |
| `file` | module `file`: `FileTable`, `Codec`, `Source`, private writes; `serde` and `guatiao-serde` with no format feature | no |
| `db` | module `db`: `AccessTables`, `DbTable`, `TableNames`, `Removed`; `coqui-db` with `records`, `sqlite` (bundled) and `postgres` | no |
| `db-sqlite` | the same module over SQLite alone: `coqui-db` with `records` and `sqlite`, no PostgreSQL client and none of its TLS crates; `db` includes it | no |
| `cache` | module `cache`: `Cached`, `CacheOptions`, `CacheSetting`; `moka` (`sync` only) | no |

MSRV Rust 1.89. A default build depends on `coqui-access` (for guatiao), `coqui-builder`, `aes-gcm`, `argon2`,
`data-encoding`, `getrandom`, `hkdf`, `hmac`, `sha2`, `subtle` and `zeroize`. No feature adds a format crate: a caller
supplies its own codec. No `unsafe` code. Public modules: `table`, `hash`, `secret`, `seal`, `throttle`, `flow`,
`session`, `cookie`, `pairing`, `file` (feature `file`); the main items of the first three, `seal` and `throttle` are
re-exported at the root. Table errors are `SourceError`; codecs answer `CodecError`; helpers elsewhere return plain
`String`s. None contains file contents or secrets.

## Secrets (`coqui_access_kit::secret`)

```rust
pub const SECRET_CHARS: usize = 43;
pub fn generate(prefix: &str) -> Result<String, String>;
pub fn identifier() -> Result<String, String>;
pub fn hash(secret: &str, domain: Option<&str>) -> String;
pub fn same(a: &str, b: &str) -> bool;
pub fn is_hash(value: &str) -> bool;
pub const MAC_BYTES: usize = 32;
pub fn mac(key: &[u8], domain: &str, parts: &[&[u8]]) -> [u8; MAC_BYTES];
pub fn verify_mac(key: &[u8], domain: &str, parts: &[&[u8]], given: &[u8]) -> bool;
```

- `generate` returns `prefix` plus 32 random bytes as 43 base64url characters. Errors only
  when the OS random source is unavailable.
- `identifier` returns 128 random bits as 32 lowercase hex characters.
- `hash` is SHA-256 as 64 lowercase hex characters. With a `domain` the digest covers the
  domain, a zero byte, then the secret, so a digest kept for one purpose cannot be presented
  for another.
- `same` compares in time independent of where the strings differ. `is_hash` checks the
  64-lowercase-hex shape.
- `mac` is HMAC-SHA256 (RustCrypto `hmac`) under `key` of `domain`, a zero byte, then each part as
  its `u64` big-endian length and its bytes, so `["ab","c"]` and `["a","bc"]` differ and a tag
  made for one domain is not another's. Any key length. `verify_mac` recomputes and compares in
  constant time (`verify_slice`); a tag of another length is `false`.

## Signed tickets (`coqui_access_kit::ticket`)

A text a URL carries for a short while, for a player or a device that can send no header.

```rust
pub const LEAST_KEY_BYTES: usize = 32;
pub const MOST_HOLDER_BYTES: usize = 512;
pub struct Tickets;                       // Debug: the domain and how many keys, never one
pub fn Tickets::new(domain: impl Into<String>, keys: &[&[u8]]) -> Result<Tickets, TicketError>;
pub fn Tickets::issue(&self, holder: &str, scope: &str, until_ms: i64) -> Result<(String, Ticket), TicketError>;
pub fn Tickets::open(&self, text: &str, scope: &str, now_ms: i64) -> Option<Ticket>;
pub struct Ticket { pub holder: String, pub name: String, pub until_ms: i64 }          // non_exhaustive
pub enum TicketError { NoKey, WeakKey { least }, LongHolder { most }, NoRandom }       // non_exhaustive
```

- Checked by its signature alone (`secret::mac` over the whole text and the scope), so any process with the key reads it and
  nothing is kept to check one. **Signed, not sealed**: whoever sees the address reads the holder, so give an id (a
  session's, a key's), never a person's name, with its kind first (`s:`, `k:`) where there is more than one.
- The scope is what it opens, and is not in the text: `open` is given it, and a ticket for one thing never opens another.
  `None` does not say why (ended, another scope, not signed here), on purpose.
- The first key signs and every key opens: put a new key first and keep the old one until its last ticket has ended. A
  domain a purpose, whatever the key.
- **The host's:** the clock, the keys, how long one lasts, whether the holder still stands, and revoking: keep the `name` of a
  revoked ticket until its `until_ms`.

## Sealed secrets (`coqui_access_kit::seal`; `Sealer`, `Sealable`, `SealError` at the root)

```rust
pub const PREFIX: &str = "aes256gcm1:";  pub const LEAST_KEY_BYTES: usize = 32;
pub struct Sealer;                       // Debug: how many keys, never one
impl Sealer {
    pub fn new(keys: &[&[u8]]) -> Result<Self, SealError>;   // the first seals, every one opens; none: seals and opens nothing
    pub fn derived_as(self, domain: &str) -> Self;            // the keys derived again under the domain too
    pub fn is_ready(&self) -> bool;                           // holds a key
    pub fn seal(&self, context: &str, plain: &str) -> Result<String, SealError>;
    pub fn open(&self, context: &str, sealed: &str) -> Result<String, SealError>;
    pub fn seal_record<T: Sealable>(&self, kind: &str, record: &mut T) -> Result<(), SealError>;   // each part in place
    pub fn open_record<T: Sealable>(&self, kind: &str, record: &mut T) -> Result<(), SealError>;
}
pub fn context(kind: &str, key: &str, part: &str) -> Result<String, SealError>;   // "kind\0key\0part"; a NUL in one is Failed
pub enum SealError { NoKey, WeakKey { least: usize }, Unreadable, Failed }        // non_exhaustive, Error
pub trait Sealable: Keyed { fn secrets_mut(&mut self) -> Vec<(Cow<'_, str>, &mut String)>; }   // part name, secret
```

- AES-256-GCM (RustCrypto `aes-gcm`) under a key HKDF-SHA256 derives from each key given, with the kit's own salt
  (`derived_as` appends a NUL and the domain to it, so two hosts given one key do not open each other's secrets), a fresh
  12-byte random nonce per seal and the context as associated data. The text is `aes256gcm1:` then base64url (no padding)
  of nonce, cipher text and tag. A secret moved to another kind, key or part does not open (`Unreadable`).
- A key under 32 bytes is `WeakKey { least: 32 }`. Changing a key: put the new one first and keep the old ones until every
  record was written again; `open` tries each. `Sealer::new(&[])` holds no key: `seal` and `open` are `NoKey`, so a table
  sealed with it refuses its reads and writes instead of keeping a secret in the clear.
- Keys as given and as derived are zeroed on drop (`zeroize`, and `aes-gcm`'s `zeroize` feature); a plain text a failed
  open decoded is zeroed; a secret `seal_record` replaced is zeroed. No key reaches a `Debug`, a message or a panic.

## Picking an account (`coqui_access_kit::pick`)

```rust
pub const IP_FIELD: &str = "san.ip"; pub const DNS_IP_FIELD: &str = "san.dns.ip";
pub struct Pick { pub field: String, pub by: String, pub domain: Option<String>, pub ip_in_dns: bool }
    // non_exhaustive; coqui_builder::Describe, ip_in_dns defaulting to true
impl Pick { pub fn new(field, by) -> Self; pub fn domain(self, impl Into<String>) -> Self; pub fn ip_in_dns(self, bool) -> Self;
            pub fn check(&self) -> Result<(), &'static str>; }   // Err for a `by` of "filter" or "claims"; pick() ignores such a pick
pub enum Picked { Absent, Ambiguous, Found { by: String, value: String } }   // non_exhaustive
pub fn pick(fields: &BTreeMap<String, Vec<String>>, order: &[Pick]) -> Picked;
```

- `fields` is a credential's named fields, as coqui-peer-tls's `CertificateFields::to_map`
  writes them. Picks are tried in order: the first finding one distinct value decides
  (`Found { by, value }`, answered as `Lookup { by, value }`); one finding two different values
  is `Ambiguous`; none finding a value is `Absent`.
- `domain` keeps values ending `@<domain>` (ASCII case-insensitive) and yields the part before.
- `san.ip` also reads `san.dns.ip` (a DNS name that is an IP literal) unless `ip_in_dns` is
  false; addresses compare in one spelling (IPv6 compressed, IPv4-mapped as IPv4), so the
  same address in both kinds of name is one value.

## Matching claims to an account (`coqui_access_kit::matcher`)

```rust
pub const MAX_CANDIDATES: usize = 16;
pub const MAX_NOTED_ISSUER_CHARS: usize = 256;
pub struct MatchRule { pub by: String, pub template: String, pub pins: Option<String>, pub domain: Option<String>,
                       pub issuer: Option<Vec<String>> }
    // non_exhaustive; Describe, deny_unknown_fields; MatchRule::new(by, template), .pins(source_name), .domain(realm),
    // .issuer(issuer_dns)   (any IntoIterator of text; sets the list)
pub fn default_rules() -> Vec<MatchRule>;    // name {san.upn}; email {san.email}; not the common name
pub struct MatcherConfig { pub rule: Vec<MatchRule> }   // non_exhaustive; Describe; Default = default_rules(); an empty list matches nobody
pub struct MatcherError;                                 // Display, Error, From -> ProviderError (bad value); never quotes a template
pub enum Match { Found(Person), NotFound, Ambiguous }    // non_exhaustive
pub struct Matched { pub result: Match, pub notes: Vec<String> }
pub struct MatcherBuilder;   // Matcher::builder(config).pin_source(name, Arc<dyn PinSource>).build()
pub struct Matcher;          // Default = the default rules
impl Matcher {
    pub fn new(config: MatcherConfig) -> Result<Self, MatcherError>;
    pub fn builder(config: MatcherConfig) -> MatcherBuilder;
    pub fn resolve(&self, lookup: &Lookup, directory: &dyn Directory) -> Result<Matched, ProviderError>;
}
pub fn escape_filter_value(value: &str) -> String;
```

- A `Lookup` with `by: "claims"` and claims is matched; with no claims, `NotFound`; `by: "filter"`
  (raw text handed in) is `NotFound` and never reaches the directory; any other `by` is looked up as
  it is. Rules are tried in order. A rule renders its template once per
  combination of the values of the claims it names (at most `MAX_CANDIDATES`, else an `Err`) and
  asks the directory for each: a claim that is missing, or whose value is empty, or whose `domain`
  has no `@`, makes no candidate. `by` is `name`, `email` or `id` (the lookup `{by, value}`) or
  `filter` (`{by: "filter", value: <filter>}`, a directory that supports it, such as ldap).
- A rule using `local` must name `domain` (a realm: only claim values ending `@<domain>`, any case,
  count for it) or `pins`; `Matcher::new` refuses it otherwise, as it does a `domain` without `local`,
  or one that is empty or holds `@` or whitespace. Stripping the realm loses what ties a name to it.
- Templates: `{claim}` and `{claim|filter|...}`, filters applied in order (`lower`, `upper`, `local` = before the last `@` (a value with two or more has none),
  `domain` = after, `last:<c>` = after the last `<c>`), `{{` and `}}` for braces, claim names lowercase words with `.`, `_`, `-`. A
  template names at least one claim. A `filter` template is one balanced parenthesised group.
- **`last:<c>`** takes one separator character named by the rule (not `|`, `{` or `}`): `{subject.cn|last:.}` is
  `1234567890` for `DOE.JOHN.1234567890`. A value without it, or ending in it, makes no candidate. It drops what ties a
  name to who gave it, and `domain` cannot hold that, so a rule using it must have `issuer` or `pins`.
- **`issuer`** (any rule): `issuer.dn` texts compared exactly, as `coqui-access-claims` writes them
  (`CN=Example Issuing CA, O=Example, C=US`). The rule applies only when the claims hold an `issuer.dn` and every one is
  listed; claims naming no issuer (not a certificate's) never. It proves nothing by itself: the certificate must have
  been verified (`secure`, or a proxy that verifies). It is a name alone: two trusted authorities under one name are one
  to it, and the text does not escape a `,` inside a value.
- A rule passed over for its list, that would otherwise have asked the directory, adds a note to `Matched::notes`:
  `rule N: the issuer is not one it lists: <issuer.dn>` or `rule N: the claims name no issuer` (N from 0). The name is
  cut to `MAX_NOTED_ISSUER_CHARS` characters (`...` marks it) and its control, line separator and bidirectional
  formatting characters are written `\u{..}`. Nothing else of a claim or a pin is ever in a note.
- **In a `filter` rule every substituted value is escaped** with `escape_filter_value`: `*`, `(`,
  `)`, `\`, NUL, controls and every byte of a non-ASCII character become `\xx` (lowercase hex).
  The template's own text is the filter's structure and is never escaped. Names, emails and ids are
  substituted as they are.
- A rule that finds the same account (`Person::id`) through several candidates found one. Exactly one
  account ends the walk with `Found`; more than one, or a directory answering `error::ambiguous`,
  ends it with `Ambiguous`; none goes on to the next rule. A directory `Err` is returned, never
  skipped. A rule with `pins` asks the named source about the one account it found and counts
  `PinCheck::Holds` as a find; `Absent` and `Refused` (whose reason is added to `notes`) go on.
- `build`/`new` refuse: a `by` other than the four, an unmatched brace, a claim name or filter that
  is not valid (a `last` separator missing or longer than one character among them), a template naming
  no claim (it would be one account for everybody), a `filter` that is not one group, `last` with
  neither `issuer` nor `pins`, an empty `issuer` list, a rule naming a pin source that was not given.

## Pin sources (`coqui_access_kit::pins`)

```rust
pub struct PinSet { pub fingerprint: Option<String>, pub key: Option<String> }  // non_exhaustive; `sha256:<hex>` lowercase
impl PinSet { pub fn from_claims(&Claims) -> Self; pub fn is_empty(&self) -> bool; }   // claims `fingerprint`, `spki`
pub enum PinCheck { Holds, Absent, Refused(String) }     // non_exhaustive
pub trait PinSource: Send + Sync { fn check(&self, person: &Person, pins: &PinSet) -> Result<PinCheck, ProviderError>; }
pub fn pin_matches(text: &str, wanted: &PinSet) -> Option<bool>;   // None: not a pin line
pub struct AccountPin { pub name: String, pub pin: String }        // non_exhaustive; Keyed; Debug redacted
pub struct TablePins;   // PinSource over a Table<AccountPin>
impl TablePins {
    pub fn new(table: Arc<dyn Table<AccountPin>>) -> Result<Self, SourceError>;   // Err: the table cannot be read
    pub fn set_aside(&self) -> Result<Vec<SetAside<AccountPin>>, SourceError>;    // the lines read that are not pins, with why
}
// pins::authorized
pub const MAX_FILE_BYTES: u64 = 64 * 1024;  pub const MAX_PIN_LINES: usize = 1024;
pub enum FileRead { Text(String), Missing }               // non_exhaustive
pub struct ReadFailure;                                    // new(reason), reason(); Error
pub trait PinFileReader: Send + Sync { fn read(&self, account: &Person, path: &Path) -> Result<FileRead, ReadFailure>; }
pub struct DirectReader;                                   // the default reader; Clone, Default; DirectReader::new(), .timeout(Duration) (default READ_TIMEOUT 2 s), .max_waiting(usize) (default MOST_WAITING 8)
pub const READ_TIMEOUT: Duration = 2 s;  pub const MOST_WAITING: usize = 8;
pub struct AuthorizedFile;   // AuthorizedFile::new(path_template) -> Result<Self, TemplateError>; .reader(Arc<dyn PinFileReader>); PinSource
```

- A source is asked about **one account a rule already named**, never to scan. It answers
  `Holds`, `Absent`, or `Refused(reason)` (counted as no pins and reported); `Err` is "could not
  find out" and ends the match with that error.
- **`AuthorizedFile`**: the file is one pin per line, `sha256:<hex>` (fingerprint) or
  `spki-sha256:<hex>` (public key), then optional whitespace and a comment; blank lines and lines
  starting `#` are ignored; a line that is not a pin is skipped and, when no pin is held, counted in
  the refusal reason; more than `MAX_PIN_LINES` lines is a refusal. The path template takes `{home}`
  (the person's `home` attribute, absolute), `{name}` and `{id}` (each one safe path component: not
  empty, `.`, `..`, with no `/`, `\` or control character, else a refusal before any read); the
  rendered path must be absolute with no `..`. A missing `home` is a refusal; a file that is not
  there is `Absent`.
- **The reader contract.** The reader is the only thing that touches the file system. It receives the
  account (with `home` and `uid` attributes as the directory gave them) and the rendered path, and
  returns the text, `Missing`, or a `ReadFailure` with the reason it would not. The library parses what
  a reader returns and reports a refusal as no pins; it does not repeat any check it cannot see. A
  consumer whose process cannot read homes (it reads through a helper running as root) supplies its
  own reader and makes the checks below wherever it has access.
- **`DirectReader`** (Unix; elsewhere it refuses everything): needs the account's `uid` and `home`
  attributes and a path under the home. It walks from the real home down one component at a time with
  `symlink_metadata`: no component (the file included) may be a symlink or on another device than the
  home, directories must be directories, and the home, each directory and the file must be owned by the
  uid or root and not writable by group or others. It then opens the file with `O_NOFOLLOW |
  O_NONBLOCK` (the `libc` constants, Unix only), and checks the opened file again: a regular file, the
  same device and inode the walk saw, at most `MAX_FILE_BYTES`. The whole walk and read runs on a thread
  the reader waits for at most its `timeout` (a file system that never answers is a refusal "timed out");
  the thread stays stuck until the file system answers; one read waits per account (a hung home stops that account only), at most `max_waiting` (8) in all per
  reader, before further reads are refused unseen; the place is given back by a drop guard, even on a panic. A directory above the file swapped by its owner
  between the walk and the open is the gap no portable call closes.
- `TablePins` judges each line alone. A line whose text is not a pin (`pin_matches` is `None`), or that the table cannot
  read (its key, the name, a newline and the pin, names the person), matches nothing and is a lost pin of that person:
  `check` answers `Holds` when another of their lines has a pin presented and `Err` (could not find out), never `Absent`,
  otherwise. Another person's lines are nothing to it. `set_aside` lists the lines that are not pins; one the table could
  not read is not among them. The same pin on two lines is held.
- `MtlsAccounts` implements `PinSource` over its own records (`coqui-access-mtls`).

## Record limits (`coqui_access_kit::record`; `RecordLimits` re-exported at the root)

```rust
pub struct RecordLimits { pub groups: Limit, pub field_bytes: Limit, pub email_bytes: Limit,
                          pub display_name_bytes: Limit }
    // non_exhaustive, Copy; coqui_builder::Describe (each key defaulting; a bound is a count or `none`); Default = DEFAULT
impl RecordLimits {
    pub const DEFAULT: Self;     // 256 groups, 256-byte id/name/group, 320-byte email, 1 024-byte display name
    pub const UNBOUNDED: Self;
    pub const fn groups(self, Limit) -> Self; pub const fn field_bytes(self, Limit) -> Self;
    pub const fn email_bytes(self, Limit) -> Self; pub const fn display_name_bytes(self, Limit) -> Self;
    pub fn allows_field(&self, &str) -> bool; pub fn allows_groups(&self, &[String]) -> bool;
    pub fn allows_email(&self, &str) -> bool; pub fn allows_display_name(&self, &str) -> bool;
}
```

- Every check is also `check_field`'s: not empty, no control character. The bounds are
  resources, not trust: lifting one is not reported.

## Caches (`coqui_access_kit::cache`, feature `cache`; re-exported at the root)

```rust
pub const DEFAULT_TTL: Duration = 5 s; pub const DEFAULT_NEGATIVE_TTL: Duration = 1 s;
pub const DEFAULT_MAX_ENTRIES: u64 = 10_000;
pub struct CacheOptions { pub ttl: Duration, pub negative_ttl: Duration, pub max_entries: u64 }
    // non_exhaustive, Copy; coqui_builder::Describe (a duration reads `5`, `1.5`, `5s`, `250ms`; each key defaulting)
impl CacheOptions {
    pub const fn off() -> Self;                         // keeps nothing
    pub const fn ttl(self, Duration) -> Self; pub const fn negative_ttl(self, Duration) -> Self;
    pub const fn max_entries(self, u64) -> Self;
    pub fn exceeds_default(&self) -> bool;              // a ttl above the defaults: report it
}
impl Default for CacheOptions;                          // 5 s, 1 s, 10 000
pub enum CacheSetting { Enabled(bool), Tuned(CacheOptions) }   // coqui_builder::Describe, untagged: `cache = true`, `false` or a table; in the environment `APP_CACHE=false` or `APP_CACHE__TTL=30s` (not both); Default Enabled(true)
impl CacheSetting { pub fn options(&self) -> CacheOptions; }
pub struct Cached<T: ?Sized>;                           // Debug: options and counts only
impl<T: ?Sized> Cached<T> {
    pub fn new(inner: Arc<T>, options: CacheOptions) -> Self;
    pub fn inner(&self) -> &Arc<T>; pub fn options(&self) -> CacheOptions;
    pub fn invalidate(&self, lookup: &Lookup); pub fn invalidate_all(&self);
}
impl<T: Directory + ?Sized> Directory for Cached<T>;    // keyed by (by, value)
impl<T: Authorizer + ?Sized> Authorizer for Cached<T>;  // keyed by person id, name, sorted groups, action, resource, ancestors
impl<T: Accounts + ?Sized> Accounts for Cached<T>;      // delegates; put/remove clear everything kept
```

- A found person and a grant are kept `ttl`; "not found" (`None`) and a denial
  `negative_ttl`; errors never. A record the provider cannot read is an error there, so it is never kept as
  "not found"; `accounts` is not cached and lists it as the provider does. At most `max_entries` of each kind. Not an `Authenticator`:
  a credential is always checked at the source.
- Revocation window: after a change at the source, a removed account or a withdrawn
  permission can still pass a cached lookup or decision for up to `ttl`, and a new one can be
  refused for up to `negative_ttl`, unless `invalidate`/`invalidate_all` is called.
- No background thread: moka expires entries as the cache is used.

## Files (`coqui_access_kit::file`, feature `file`)

```rust
pub const DEFAULT_MAX_BYTES: usize = 1024 * 1024;
pub struct CodecError;                  // non_exhaustive, Copy, Error; CodecError::new()
pub trait Codec: Send + Sync {
    fn name(&self) -> &'static str;                                  // "TOML", for errors
    fn presentation(&self) -> guatiao_serde::Presentation;           // default Presentation::new()
    fn write<D: Serialize + ?Sized>(&self, document: &D) -> Result<String, CodecError>;
    fn read<'de, S: DeserializeSeed<'de>>(&self, text: &'de str, seed: S) -> Result<S::Value, CodecError>;
}
pub struct FileTable<T, C>;             // Debug (path, section, format name)
impl<T, C> FileTable<T, C> {
    pub fn new(path: impl Into<PathBuf>, section: impl Into<String>, codec: C) -> Self;
    pub fn max_bytes(self, max: usize) -> Self;                      // default DEFAULT_MAX_BYTES
    pub fn path(&self) -> &Path;
}
impl<T: Keyed + Clone + Send + Walk + FromWalk, C: Codec> Table<T> for FileTable<T, C>;
pub struct Source<F> { pub file: Option<FileSource<F>> }             // coqui_builder::Describe, F: Describe
pub struct FileSource<F> { pub path: String, pub format: F, pub max_bytes: Option<u32> }
    // coqui_builder::Describe; format required; max_bytes absent is the provider's default (DEFAULT_MAX_BYTES unless it sizes one)
impl<F> Source<F> {
    pub fn file(path: impl Into<String>, format: F) -> Self;
    pub fn max_bytes(self, max: u32) -> Self;                        // the file's bound, in bytes
    pub fn max_bytes_unless_set(self, max: u32) -> Self;             // a provider's sized default; the configuration wins
    pub fn sibling(&self, suffix: &str) -> Self where F: Clone;      // "<path>.<suffix>", same format
    pub fn open<T>(&self, section: &str) -> Result<Arc<dyn Table<T>>, SourceError>
        where F: Codec + Clone + 'static, T: Keyed + Clone + Send + Walk + FromWalk + 'static;
}
pub struct Stamp;                       // Debug, Clone, Copy, PartialEq, Eq
pub fn stamp(path: &Path) -> Result<Option<Stamp>, String>;
pub fn read_bounded(path: &Path, max_bytes: usize) -> Result<Option<String>, String>;
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String>;
```

- `stamp` identifies a writing of a file by modification time, length and (Unix) inode;
  `None` when the file is absent.
- `read_bounded` returns `None` for a missing file; errors for unreadable, longer than
  `max_bytes`, or non-UTF-8 content.
- `write_private` writes `bytes` to a fresh file beside `path` (created new, `0600` on Unix),
  syncs, and renames over `path`. The directory must exist.
- `FileTable` writes `{ <section>: [record, ..] }` through `C::write` and reads it back
  through `C::read` with a seed of its own; each record crosses with guatiao-serde's
  `Walked` and `from_deserializer`, so `T` needs `#[derive(ToValue, FromValue)]` (which also
  stream). Every read compares the file's stamp, so another process's write is a new
  revision. A missing file is empty. Over `max_bytes` (read, or about to be written), an
  unknown top-level key, a refused record or a document the codec refuses is a `SourceError`
  in the kit's own words (`file has an unknown top-level key`, `a record in the file is
  invalid`, `file is not a valid <name> table`): a codec's error, which may quote the
  document, is never shown. A read-modify-write (`put`, `remove`, `update`) holds an exclusive
  operating-system lock (`File::lock`, Rust 1.89) on a file beside the table, `<path>.lock`, from the
  read to the write, in this and every other process: no update is lost, and `update` computes its
  change from the records it replaces. The lock file is created with the table's owner-only mode and
  left in place. Reads take no lock (the file is replaced whole). On a filesystem whose locks are
  advisory or unsupported (some network mounts) the guarantee is the filesystem's.
- A codec reads with `seed.deserialize(..)` and should refuse trailing text (serde_json's
  `Deserializer::end`). Through a self-describing format's `deserialize_any` a byte string is
  only what the codec's `Presentation` spells; the providers' records hold no bytes.
- `Source::open` is `Invalid` for no kind or a blank path, and reads nothing yet.

## Tables (`coqui_access_kit::table`)

```rust
pub enum SourceError { ReadOnly, Invalid(String), Unavailable(String), Taken, Others, Full, Disabled, Unowned, Missing, Unreadable }   // non_exhaustive, Error
impl SourceError {
    pub fn invalid(reason: impl Into<String>) -> Self; pub fn unavailable(reason: impl Into<String>) -> Self;
    pub fn reading(&self, table: &str) -> ProviderError;   // always GUATIAO_ERR_INTERNAL; Unreadable maps to error::unreadable(), else "<table>: <reason>"
    pub fn writing(&self, table: &str) -> ProviderError;   // ReadOnly UNSUPPORTED, Invalid BAD_VALUE, Taken/Others/Full/Disabled/Unowned/Unreadable map to coqui_access::error::*,
                                                           // Missing NOT_FOUND, Unavailable INTERNAL
}
pub struct TableChange<T> { pub remove: Vec<String>, pub put: Vec<T> }   // none(), is_empty(), remove_one(), put_one(), replace_with()
pub type Mutate<'a, T> = dyn FnMut(&[T]) -> Result<TableChange<T>, SourceError> + 'a;
pub struct Revision;                    // Copy, Eq, Ord, Default; Revision::new(u64), .get()
pub trait Keyed { fn key(&self) -> Cow<'_, str>;    // borrowed when held as text, owned when written from a value
                 fn account(&self) -> Option<Cow<'_, str>>; }   // whose it is; default Some(key), None for nobody's
pub struct Snapshot<T> { pub revision: Revision, pub records: Vec<T>, pub unreadable: Vec<String> }   // non_exhaustive; Snapshot::new (none unreadable)
pub struct Records<'a, T>;              // Copy, Debug: what one read sees
impl<'a, T: Keyed> Records<'a, T> {
    pub fn new(readable: &'a [T], unreadable: &'a [String]) -> Self;
    pub fn readable(&self) -> &'a [T];                    // the records read: finding nothing here is not nobody
    pub fn unreadable(&self) -> &'a [String];             // the keys of those held and not read, or set aside; each once
    pub fn set_aside(&self) -> &'a [SetAside<T>];         // those read and failing a check of Reloading::checked
    pub fn unreadable_accounts(&self, owner_of: impl Fn(&T) -> Option<&str>) -> Vec<AccountInfo>;   // for `accounts()`: each key, with its reason and owner when set aside
    pub fn key(&self, key: &str) -> Result<Option<&'a T>, SourceError>;   // Unreadable when that key is
    pub fn find(&self, which: impl FnMut(&T) -> bool) -> Result<Option<&'a T>, SourceError>;   // it holds for one set aside, or none read is it and some unread: Unreadable
}
pub struct SetAside<T> { pub record: T, pub reason: &'static str }   // non_exhaustive
pub struct RecordChecks<T>;             // Debug
impl<T: Keyed> RecordChecks<T> {
    pub fn new(max: usize, own: impl Fn(&T) -> Option<&'static str> + Send + Sync + 'static) -> Self;   // what is wrong with one record by itself, or None
    pub fn unshared(self, reason: &'static str, values: impl for<'a> Fn(&'a T) -> Vec<Cow<'a, str>> + Send + Sync + 'static) -> Self;   // no two may have one of these in common
}
pub trait Table<T>: Send + Sync {
    fn load(&self) -> Result<Snapshot<T>, SourceError>;
    fn changes_since(&self, since: Revision) -> Result<Option<Snapshot<T>>, SourceError>;  // default: load + compare
    fn put(&self, record: T) -> Result<(), SourceError>;        // default Err(ReadOnly); same key replaces
    fn put_new(&self, record: T) -> Result<(), SourceError> where T: Keyed;   // Taken when the key is held; default: update_one
    fn remove(&self, key: &str) -> Result<bool, SourceError>;   // default Err(ReadOnly); true when it was there
    fn update(&self, make: &mut Update<'_, T>) -> Result<(), SourceError>;   // default: load, make, put
    fn mutate(&self, make: &mut Mutate<'_, T>) -> Result<(), SourceError>;   // default: load, make, remove each, put each; atomic in MemoryTable, FileTable and DbTable
    fn get(&self, key: &str) -> Result<Option<T>, SourceError> where T: Keyed;   // default: load, find, Unreadable when several have the key; override to read one record
    fn update_one(&self, key: &str, make: &mut UpdateOne<'_, T>) -> Result<(), SourceError> where T: Keyed;   // default: update, find
    fn replace(&self, record: T) -> Result<(), SourceError> where T: Keyed;   // over an unreadable record too, or several of that key; default: remove, then put; MemoryTable, FileTable and DbTable in one write
    fn remove_where(&self, condition: &mut dyn FnMut(&T) -> bool) -> Result<usize, SourceError> where T: Keyed;   // how many went; default: load, remove each match (a write apiece); MemoryTable, FileTable and DbTable do it in one write, none when nothing matches
    fn of_account(&self, account: &str) -> Result<Vec<T>, SourceError> where T: Keyed;   // default: load and filter; DbTable uses its account index
    fn remove_account(&self, account: &str) -> Result<usize, SourceError> where T: Keyed;   // default: remove_where; DbTable removes unreadable rows of that account too
}
pub type Update<'a, T> = dyn FnMut(&[T]) -> Result<Option<T>, SourceError> + 'a;   // records read -> the record to put, or None
pub type UpdateOne<'a, T> = dyn FnMut(Option<&T>) -> Result<Option<T>, SourceError> + 'a;   // the one record read -> the record to put, or None
pub struct MemoryTable<T>;              // Table<T> for T: Keyed + Clone + Send
impl<T> MemoryTable<T> { pub fn new() -> Self; pub fn from_records(impl IntoIterator<Item = T>) -> Self; }
pub struct Reloading<T>;                // Debug
impl<T: Keyed + Clone> Reloading<T> {
    pub fn new(table: Arc<dyn Table<T>>, validate: impl Fn(&[T]) -> Result<(), SourceError> + Send + Sync + 'static) -> Result<Self, SourceError>;   // all the records at once: one that is wrong refuses the table
    pub fn checked(table: Arc<dyn Table<T>>, checks: RecordChecks<T>) -> Result<Self, SourceError>;   // each record apart: one that is wrong is set aside
    pub fn read<R>(&self, read: impl FnOnce(Records<'_, T>) -> Result<R, SourceError>) -> Result<R, SourceError>;
    pub fn put_with<R>(&self, make: impl FnOnce(Records<'_, T>) -> Result<(T, R), SourceError>) -> Result<R, SourceError>;
        // `make` runs against the records the table read for this update (through `Table::update`),
        // with the keys the snapshot, refreshed first, could not read
    pub fn change_with<R>(&self, make: impl FnOnce(Records<'_, T>) -> Result<(TableChange<T>, R), SourceError>) -> Result<R, SourceError>;
        // multi-record `remove` and `put` in one write via `Table::mutate`, validated before committing
    pub fn get(&self, key: &str) -> Result<Option<T>, SourceError>;
        // straight from the table, only that record validated: a bad record is an error for its key alone; Unreadable, never None, for one held unread.
        // With `unshared` values, from the snapshot, refreshed first
    pub fn update_one<R>(&self, key: &str, make: impl FnOnce(Option<&T>) -> Result<(Option<T>, R), SourceError>) -> Result<R, SourceError>;
        // as put_with for one record; the result must keep `key`
    pub fn replace(&self, record: T) -> Result<(), SourceError>;   // Table::replace, validated
    pub fn remove(&self, key: &str) -> Result<bool, SourceError>;
}
pub enum PutKind { Enrol, Change, Claim }
pub enum EnrolTarget<'a, T> { Fresh, Existing { record: &'a T, remove: Vec<String> } }
pub fn check_keys<T: Keyed>(records: &[T], max: usize) -> Result<(), SourceError>;
pub fn check_intent(intent: Option<PutIntent>, held: bool) -> Result<(), SourceError>;   // Create+held Taken, Change+none Missing
pub fn refuse_owner(account: &AccountPut) -> Result<(), ProviderError>;                 // for providers without owners: owner/only/claim -> UNSUPPORTED
pub fn check_put(account: &AccountPut, kind: PutKind, max_field_bytes: usize) -> Result<(), ProviderError>;
pub fn claim_record<T: Keyed + Clone>(records: Records<'_, T>, account: &AccountPut, owner_of: impl Fn(&T) -> Option<&str>, set_owner: impl FnOnce(&mut T, String)) -> Result<TableChange<T>, SourceError>;
pub fn change_record<'a, T: Keyed>(records: Records<'a, T>, account: &AccountPut, owner_of: impl Fn(&T) -> Option<&str>) -> Result<&'a T, SourceError>;
pub fn plan_enrol<'a, T: Keyed>(records: Records<'a, T>, account: &AccountPut, owner_of: impl Fn(&T) -> Option<&str>, is_disabled: impl Fn(&T) -> bool) -> Result<EnrolTarget<'a, T>, SourceError>;
pub fn check_field(value: &str, max_bytes: usize) -> bool;   // non-empty, <= max_bytes, no control characters
pub fn unix_now() -> i64;                                    // whole seconds since the epoch; 0 before 1970
```

- A `Table` is any source: memory, a file with a codec, SQL, an HTTP API. The caller
  implements it for the storage it picks; the kit supplies no codec. A table that implements
  only `load` is a read-only source.
- `MemoryTable` revision counts its changes; `from_records` keeps the last of a repeated key.
- `Reloading` calls `changes_since` on every use, so it must be cheap. Every snapshot is
  judged: a table that has become unreadable, or that `new`'s `validate` refuses, is an error, never a
  stale answer. `put_with` validates the records as they would be with the new one before
  putting it, so a refused change leaves the table alone. `make` is run through `Table::update`,
  against the records the table read for that update: a `FileTable` reads them under its lock, so
  `put_with` is atomic across processes sharing the file; `MemoryTable::update` holds its own lock from the
  read to the write; a table that does not override `update` is atomic within the one `Reloading` only.
- **`checked` sets a bad record aside instead of refusing the table.** A provider of accounts uses it: a record that fails its
  own check closes its own account, and records that share a key or an `unshared` value are all closed, since nobody can say
  which is meant. More than `max` records is still an error for all. A record set aside is unreadable in every way below: `key`,
  `get`, `update_one` and a write over it answer `Unreadable`, and `find` does when the test holds for it, even if it holds for
  another too. What is written must pass its own check and share nothing with any record held, those set aside included; a bad
  record that a write does not touch refuses nothing. `remove` takes every record of the key, `replace` puts one in their place.
  Reasons are fixed texts, so they hold nothing of a record. Nothing is logged: the reason is there at every read.
- `check_keys` refuses more than `max` records or a repeated key; providers call it first.
- `put_new` adds a record whose key nobody holds: `Taken` when one does, a record the table cannot read
  included, and nothing is written. The default runs through `update_one`, so it is as atomic as that.
- **Unreadable records.** A table that reads record by record (a database) lists in `Snapshot::unreadable` the keys
  of records it holds and cannot read or open, and leaves them out of `records`: `get` of such a key is `Unreadable`,
  `get` of any other is not, `put_new` on it is `Taken`, and `put` and `update_one` on it are `Unreadable`, so it is never
  written over. A table that reads all or nothing (`MemoryTable`, `FileTable`) leaves it empty; the default `get` reads
  `unreadable` too.
- **Such a record is never an absence.** Its account is enrolled: a provider that answered "no such account" for it
  would let a host skip the factor it holds, or offer a new one to whoever has the password. So `Reloading::read` and
  `put_with` hand the records over as `Records`, and a provider has to choose: `key` for an account by its key and `find`
  for one by anything else answer `Unreadable` where an unreadable record may be the one asked for, and
  `readable` is the records alone, for a provider that has decided what the others mean (listing them under their keys
  as `AccountInfo::unreadable_at`). `Unreadable` is `GUATIAO_ERR_INTERNAL` through `reading` and `writing`, "could not
  find out", never `Unknown`, which passes a sign-in on. The snapshot keeps the list for as long as it is current.
- `check_intent` is what the providers' `put` calls under the table's lock for `AccountPut::intent`: `Taken` maps
  through `writing` to `coqui_access::error::taken()` and `Missing` to `GUATIAO_ERR_NOT_FOUND`.
- `TableChange`, `Mutate` and `Reloading::change_with` (through `Table::mutate`) remove and put multiple records in one atomic write (`MemoryTable`, `<path>.lock` in `FileTable`, one write transaction in `DbTable`). `put` rule helpers (`check_put`, `plan_enrol`, `change_record`, `claim_record`, `refuse_owner`) share the ownership, `only`, `claim`, `disabled`, `unowned`, and intent checks across providers.
- A provider maps a table error with `reading` where it only reads (a table it cannot read
  means "could not find out", never "no") and with `writing` where it puts, removes or opens
  a table from configuration.

## Records in a database (`coqui_access_kit::db`, feature `db` or `db-sqlite`)

```rust
pub struct TableNames { pub records: String, pub revisions: String }   // non_exhaustive; Default "access_records", "access_revisions"; new(records, revisions)
pub struct AccessTables;                                                // Clone; Debug names the tables
impl AccessTables {
    pub fn declare(schema: RecordSchemaBuilder, names: &TableNames) -> RecordSchemaBuilder;   // the two tables, in the host's schema
    pub fn step_account(schema: RecordSchemaBuilder, names: &TableNames, version: i64) -> RecordSchemaBuilder;
        // tables made before `account`: the column (empty) and its index, at the host's `version`
    pub fn new(store: Arc<coqui_db::records::Store>, names: TableNames) -> Self;
    pub fn table<T>(&self, kind: &'static str) -> DbTable<T>;
    pub fn remove_account(&self, known_as: &[&str]) -> Result<Removed, SourceError>;
    pub fn change<R>(&self, work: impl FnMut(&mut AccessChange<'_, '_>) -> Result<R, SourceError>) -> Result<R, SourceError>;
}
pub struct AccessChange<'a, 'tx>;                                       // one write transaction; Debug: the kinds changed
impl AccessChange<'_, '_> {                                             // T as for Table<T> of DbTable<T>
    pub fn get<T>(&mut self, table: &DbTable<T>, key: &str) -> Result<Option<T>, SourceError>;
    pub fn put<T>(&mut self, table: &DbTable<T>, record: &T) -> Result<(), SourceError>;
    pub fn put_new<T>(&mut self, table: &DbTable<T>, record: &T) -> Result<(), SourceError>;
    pub fn remove<T>(&mut self, table: &DbTable<T>, key: &str) -> Result<bool, SourceError>;
}
pub struct Removed { pub kinds: BTreeMap<String, u64> }               // non_exhaustive; total()
pub struct DbTable<T>;                                                  // Clone; Debug: kind, kinds apart, sealed
impl<T> DbTable<T> {
    pub fn apart_from(self, kinds: &[&'static str]) -> Self;            // a key another of `kinds` holds is Taken for a new record
    pub fn sealed(self, sealer: Arc<Sealer>) -> Self where T: Sealable;
    pub fn kind(&self) -> &'static str;
}
impl<T: Keyed + ToValue + FromValue + Clone + Send> Table<T> for DbTable<T>;
```

- Columns: `access_records` is `(kind, key) -> record` (the record as a guatiao value, one nested column) and `account`
  (nullable text, indexed, from `Keyed::account`), and neither it nor the key holds a NUL: writing one is `Invalid`, and
  asking for one finds nothing; `access_revisions` is `kind -> revision`. No SQL: coqui-db's records make
  and step them. A catalog that holds the two tables without `account` needs `step_account` at its next version.
- Kinds are the host's names, `<product>:<what>`; the kit's own pieces take theirs as an argument.
- Every change is one write transaction that first holds both tables' counters (`RecordTx::hold`, in name order), so
  writers in any number of processes queue and never deadlock, `apart_from` in both directions included, on SQLite and
  PostgreSQL. A change moves the kind's revision by one; a put of the record already there (compared opened, for a
  sealed table) or a removal of nothing leaves it. `changes_since` reads the revision alone; `load` reads the revision and
  the records in one read transaction.
- A row that does not read as `T`, whose key is not its record's, or that does not open is unreadable: listed in
  `Snapshot::unreadable` and left out of `records`; `get` of its key is `Unreadable`; `put_new` on it `Taken`; `put`,
  `update_one` and an `update` answering it are `Unreadable`; `remove` takes it.
- `apart_from(kinds)`: a record whose key one of `kinds` holds is `Taken` when it would be new here (`put`, `put_new`,
  `update`, `update_one`), so one name is one account across keys and passwords.
- `sealed(sealer)`: each secret `Sealable` names is sealed for `kind`, the key and its part before it is written and
  opened as it is read. A sealer with no key makes every read and write `Unavailable`; a secret is never kept in the clear.
- `remove_account(known_as)`: every row of every kind whose `account` is one of `known_as` (pass the account's owner, its name and its
  id), and every row with no `account` whose key is (a row written before the column, where the key stood for it), in one
  write transaction; answers the rows taken by kind and moves each such kind's revision. The host lists no kinds.
- `change(work)`: records of several kinds in one write transaction, all or nothing (an import of accounts, keys and
  sessions, say). Each method takes the `DbTable` of the record's kind and keeps what that table's own write does: its
  `apart_from`, its sealing, unreadable rows and `Taken`. A table of another `AccessTables` is `Invalid`. `work` returning
  `Ok` commits and `Err` writes nothing; a refused operation writes nothing by itself, so `work` that goes on keeps the
  rest, and `get` sees what `work` wrote. Each kind that changed moves its revision once. `work` may run again from the
  start when the database gives a transaction up for another writer, and must use the `AccessChange` alone: a table's own
  methods are outside the transaction.
- Errors: a database failure is `Unavailable("the database: <coqui-db's message>")`, which never quotes a value.

## Sign-in throttle (`coqui_access_kit::throttle`; `Throttle`, `ThrottleLimits`, `Devices` at the root)

```rust
pub const DEFAULT_PER_ACCOUNT: u32 = 5;
pub struct ThrottleLimits {             // Describe; Copy; non_exhaustive; DEFAULT and Default; every key optional
    pub window_s: u64,                  // 900: how long a failure counts
    pub per_account: u32,               // 5: one address at one account, by one method
    pub per_address: u32,               // 10: one address at any account, by one method
    pub per_network: u32,               // 50: one IPv6 /48, by one method
    pub per_account_all: u32,           // 100: one account from everywhere, known devices apart
    pub per_device: u32,                // 5: one known device at its account
    pub per_unknown: u32,               // 100: every visitor of unknown address together
    pub slow_after: u32, pub slow_s: u64, pub slow_most_s: u64,   // 4, 2, 30: the account's failures slow each try
    pub refusal_s: u64,                 // 2: the least time a refusal takes to be answered
    pub per_person: u32, pub per_person_day: u32, pub day_s: u64, // 5, 20, 86400: later steps of one person
    pub held_most: u32,                 // 64: tries waiting at once in this process
    pub records_most: u32,              // 10000: records of addresses, networks and accounts
}
pub enum Subject<'a> { Account(&'a str), Certificate, Passkey }       // non_exhaustive; the method counted
pub struct Origin<'a> { pub address: Option<IpAddr>, pub device: Option<&'a Device> }   // non_exhaustive; new(address), .device(&d)
pub enum Limit { Account, Address, Network, AccountAll, Device, Unknown, Person, PersonDay, Held }   // non_exhaustive; for the log
pub struct Refused { pub limit: Limit, pub answer_in: Duration, pub clears_in: Duration, pub own_tries: bool }   // non_exhaustive
impl Refused { pub fn tell_in(&self) -> Option<Duration>; }          // clears_in when own_tries, else None: the Retry-After
#[must_use] pub struct Attempt { pub wait: Duration, .. }             // a failure until given back
pub struct Tries;                       // Keyed (account() None) + guatiao: what a shared table keeps
pub struct Device;                      // opaque; Debug shows nothing
impl Devices {
    pub fn new(key: &[u8], lasts: Duration) -> Result<Self, SealError>;   // WeakKey under seal::LEAST_KEY_BYTES (32)
    pub fn mark(&self, account: &str, generation: u64, now: i64) -> String;
    pub fn known(&self, token: &str, account: &str, generation: u64, now: i64) -> Option<Device>;
}
impl Throttle {
    pub fn new(limits: ThrottleLimits) -> Self;                       // counts in this process, system clock
    pub fn shared(self, tries: Arc<dyn Table<Tries>>) -> Self;        // counts on one table for every process
    pub fn keyed(self, key: &[u8]) -> Result<Self, SealError>;        // names as HMAC-SHA256 digests under key; WeakKey under 32 bytes
    pub fn clock(self, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self;
    pub fn limits(&self) -> &ThrottleLimits;
    pub fn begin(&self, from: Origin<'_>, who: Subject<'_>) -> Result<Attempt, Refused>;
    pub fn begin_step(&self, person: &str) -> Result<Attempt, Refused>;
    pub fn succeeded(&self, attempt: Attempt);
    pub fn not_judged(&self, attempt: Attempt);
    pub fn clear_person(&self, person: &str) -> Result<(), SourceError>;
    pub fn clear_account(&self, name: &str) -> Result<(), SourceError>;   // reads the whole table
    pub fn records(&self) -> usize;                                   // this process's records, every kind
}
```

- Ask `begin` before any account or directory is asked: a refused try costs the directory nothing, so a guesser
  never locks the account there (keep `per_account` below the directory's own threshold). A try counts as a
  failure from `begin` on, in the same step that checks the limits, so tries made at once never pass together;
  `succeeded` takes it back, and so does `not_judged` (a directory down, a table refusing), so an outage costs
  nobody budget. A dropped `Attempt` stays a failure. `begin` and `begin_step` take no lock of the host's and
  may be called from a request thread.
- Counted per method (`password`, `certificate`, `passkey`): the address (IPv4, an IPv4-mapped address as IPv4,
  IPv6 by its /64) holds `per_account` and `per_address` in one record; an IPv6 /48 holds `per_network`; the
  account from everywhere holds `per_account_all` and slows each try past `slow_after` by `slow_s` more, at most
  `slow_most_s` (`Attempt::wait`). No address known: every such visitor shares `per_unknown`, `per_account` too.
  A refused later record gives back what earlier ones counted.
- A known device (`Origin::device` with what `Devices::known` answered for the account tried) is counted against
  `per_device` alone and never slowed: guessing from elsewhere locks nobody out. A mark is base64url of a random
  id, the time made and an HMAC-SHA256 tag (`secret::mac`) over the id, that time, the account (trimmed,
  lower-cased) and its `generation`; raise the generation on a password change, a sign-out everywhere and a removal
  and every mark made before is nobody's. A mark older than `lasts` is nobody's. `Devices` keeps no table.
- `begin_step(person)` counts a step after the first (a code, a second factor) against `per_person` a window and
  `per_person_day` a day, by the account's id; `clear_person` is an administrator's unlock.
- `clear_account(name)` is the same for the account of that name: the failures from everywhere, at any one address and on any
  known device no longer hold or slow it. What an address, a network or the visitors of unknown address failed in all stays
  counted. An error of either means the shared table was not cleared and the refusal may stand.
- `Refused::clears_in` is how long until the limit lets a try through again if nobody makes one before (never zero; for
  `Limit::Held` it is `slow_most_s`); another limit may still refuse then.
- `Refused::own_tries` says nothing but tries from the visitor's own address or device was counted, so `clears_in` tells
  them nothing about others. `true`: `Account` and `Address` on the address's own record (whoever shares the address
  counts as the visitor), `Device`, and `Held`, which counts nobody's. `false`: whatever a record visitors share answers,
  `Account` too (no address known, or no room for one), `Network`, `AccountAll`, `Unknown`, and `Person` / `PersonDay`,
  which count tries from anywhere.
- For a `Retry-After` call `Refused::tell_in`: `clears_in` when `own_tries`, else `None` (send none, or a fixed time such
  as the whole window).
- A wait holds a connection: past `held_most` waiting at once a try is refused (`Limit::Held`, `answer_in` zero) and
  not counted. Any other refusal's `answer_in` is `refusal_s`. Tell the visitor the same whatever the limit.
- Records keep the address (its /64 or /48 for IPv6), digests of account names and person ids, and the
  times of tries; never a name. A digest is plain SHA-256 unless the throttle is `keyed`, and then HMAC-SHA256 (`secret::mac`)
  under the key: without a key, whoever steals a shared table can guess a password typed as a name from its digest. Every
  process sharing a table needs the same key. `Devices` compares the account a mark is for by a digest of its own, kept only in
  memory, so a known device matches a keyed throttle or not. A key under 32 bytes is `WeakKey` for `Devices::new` (anybody
  would forge marks, each a fresh budget outside the other limits) and for `keyed`.
- A try leaves its record when its window is over. At most `records_most` records of addresses, networks and
  accounts are kept: the oldest goes first, never one refusing somebody; when only such are left a new address
  counts on one shared `overflow` record under `per_unknown`. Records of devices, people, the unknown and the
  overflow come on top. On a shared table the count is kept as made; a full one gives up its oldest tenth, at most every ten seconds.
- A shared table that fails counts that try in this process: nothing is let by uncounted. Any `Table<Tries>`
  serves, a `DbTable<Tries>` among them (`Tries` belongs to no account).

## Hashing (`coqui_access_kit::hash`) - use these with your own data

```rust
pub const DEFAULT_MAX_PASSWORD_BYTES: Limit = Limit::at(4096);   // coqui_access::Limit
pub struct Argon2Params;                // Copy, coqui_builder::Describe; Default = 19456 KiB, 2 passes, 1 lane
impl Argon2Params { pub fn new(memory_kib: u32, iterations: u32, parallelism: u32) -> Result<Self, String>;
                    pub fn memory_kib(&self) -> u32; pub fn iterations(&self) -> u32; pub fn parallelism(&self) -> u32; }
pub enum KeyHash { Sha256 /* default */, Argon2id(Argon2Params) }          // non_exhaustive
// coqui_builder::Describe, tagged: { "algorithm": "sha256" } | { "algorithm": "argon2id", <Argon2Params keys> }
impl KeyHash { pub fn argon2id() -> Self; pub fn hash(&self, secret: &str) -> Result<String, String>; }
pub fn verify_key(stored: &str, presented: &[u8]) -> bool;
pub fn is_key_hash(stored: &str) -> bool;
pub fn generate_key(prefix: &str) -> Result<String, String>;
pub struct PasswordHasher;              // Clone; Default = default costs
impl PasswordHasher {
    pub fn new(params: Argon2Params) -> Result<Self, String>;
    pub fn params(&self) -> Argon2Params;
    pub fn max_password_bytes(self, most: Limit) -> Self;            // default DEFAULT_MAX_PASSWORD_BYTES
    pub fn hash(&self, password: &str) -> Result<String, String>;
    pub fn verify(&self, stored: Option<&str>, presented: &str) -> bool;
}
pub fn verify_password(stored: &str, presented: &str) -> bool;
pub fn is_password_hash(stored: &str) -> bool;
```

- Stored strings name their algorithm: `sha256:<64 lowercase hex>` or `$argon2id$v=19$...`
  (PHC). A table may mix both. A bare digest or any other prefix never verifies.
- `KeyHash::hash` is `Err` only for Argon2id (RNG or parameters). `verify_key` branches only on
  the stored prefix; SHA-256 digests are compared in constant time and Argon2id runs in full.
  Argon2id keys cost one verification per Argon2id record they are tried against.
- `Argon2Params::new` rejects what Argon2 refuses (memory under 8 KiB per lane, zero counts).
  Stored hashes verify with the costs they carry.
- As configuration `Argon2Params` is `{ memory_kib, iterations, parallelism }`, every key
  optional with the default above. Reading does not check the combination: one Argon2 refuses
  is found by `new`, `PasswordHasher::new` and `KeyHash::hash`, with `argon2 parameters are out of
  range`.
- `PasswordHasher::new` makes a dummy hash with the same costs; `verify(None, ..)` does the
  same work and answers `false`, so an unknown name costs what a wrong password does.
  `hash` rejects empty and over-long passwords; `verify_password` ignores them.

## Waiting sign-ins (`coqui_access_kit::flow`)

```rust
pub const DEFAULT_LASTS_S: u64 = 300;
pub const DEFAULT_TRIES: u32 = 5;
pub const DEFAULT_PER_PERSON: u32 = 8;
pub struct FlowLimits { pub lasts_s: u64, pub tries: u32, pub per_person: Option<u32> }
    // Describe, Copy, PartialEq, Eq, non_exhaustive; DEFAULT and Default (300, 5, Some(8)); each key optional, `none` for per_person
impl FlowLimits { pub const fn lasts_s(self, u64) -> Self; pub const fn tries(self, u32) -> Self;
                  pub const fn per_person(self, Option<u32>) -> Self; }
pub struct WaitingRecord;               // Keyed (digest key; account() Some(&signed_in.person)), ToValue, FromValue, Schema; Debug hides digest and note
pub enum FlowError { Unavailable(String), Refused(String) }   // Error; From<OtherPerson>
pub struct OtherPerson;                 // Error; refused by Trying::pass
#[must_use] pub enum Found { Waits(Waiting), Gone }
#[must_use] pub enum Tried { Held(Trying), Ended }
pub struct Waiting;                     // Clone; Debug hides token, digest and note
impl Waiting {
    pub fn who(&self) -> &SignedIn; pub fn tries_left(&self) -> u32; pub fn ends(&self) -> i64;
    pub fn note(&self) -> &Value; pub fn context(&self, person: Person, base: SignInContext) -> SignInContext;
}
pub struct Trying;                      // Debug hides token, digest and note
impl Trying {
    pub fn who(&self) -> &SignedIn; pub fn tries_left(&self) -> u32; pub fn ends(&self) -> i64;
    pub fn note(&self) -> &Value;
    pub fn pass(self, step: Factor, marks: Marks) -> Result<Stepped, OtherPerson>;
}
pub struct Stepped;                     // Debug hides token, digest and note
impl Stepped {
    pub fn who(&self) -> &SignedIn; pub fn note(self, note: Value) -> Self;
    pub fn lasts_s(self, secs: u64) -> Self;
    pub fn context(&self, person: Person, base: SignInContext) -> SignInContext;
}
#[must_use] pub enum Next {
    Complete { who: SignedIn, note: Value },
    More { token: String, offers: Vec<Offer>, ends: i64 },
    Again(Stepped),
    Refused,
    Ended,
}                                       // Debug hides token and note
pub struct Flow;
impl Flow {
    pub fn new(table: Arc<dyn Table<WaitingRecord>>, limits: FlowLimits) -> Result<Self, FlowError>;
    pub fn clock(self, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self;
    pub fn first(&self, what: &str, who: SignedIn) -> Result<Stepped, FlowError>;
    pub fn find(&self, what: &str, token: &str) -> Result<Found, FlowError>;
    pub fn begin_try(&self, waiting: Waiting) -> Result<Tried, FlowError>;
    pub fn not_judged(&self, trying: Trying) -> Result<(), FlowError>;
    pub fn settle(&self, step: Stepped, decision: &SignInDecision) -> Result<Next, FlowError>;
    pub fn keep(&self, step: Stepped) -> Result<String, FlowError>;
    pub fn hand_over(&self, waiting: Waiting, what: &str, lasts_s: Option<u64>) -> Result<Option<String>, FlowError>;
    pub fn copy(&self, waiting: &Waiting, what: &str, lasts_s: Option<u64>) -> Result<Option<String>, FlowError>;
    pub fn end(&self, token: &str) -> Result<bool, FlowError>;
    pub fn end_all(&self, person: &str) -> Result<usize, FlowError>;
    pub fn sweep(&self) -> Result<usize, FlowError>;
}
pub use crate::session::{Marks, SignedIn};
```

- `Flow::new` returns `Refused` when `lasts_s`, `tries` or `per_person` is `0`. `what` must be
  1 to 256 bytes with no NUL (`Refused` from `first`, `hand_over` and `copy`; `Gone` from
  `find`). `first` refuses a `SignedIn::person` holding NUL, empty `steps`, or steps naming
  nobody or different people; nothing is stored until `settle` (`More`) or `keep`.
- Tokens are 256 random bits given to the caller once; the table holds only `secret::hash`
  under domain `"flow"` as the key. `Debug` of every type hides the token, digest and note.
- `find` never writes; table read errors (`Unavailable`, `Invalid`, `Unreadable`) return
  `FlowError::Unavailable` (never `Gone`). Records begun more than 60 s ahead of the clock
  are `Gone`.
- `begin_try` counts one try in one `update_one` before any authenticator is asked; a dropped
  `Trying` stays counted, `not_judged` gives one back, and the `tries`th try completes while
  the next is `Ended`. Limits may change on a new `Flow` over the same table: `ends` stays in
  the record and `tries` is judged by the `Flow` counting them.
- `Trying::pass` refuses a step naming nobody or another person (`OtherPerson`). `settle` and
  `keep` merge onto the current record: same `(method, provider)` replaces in place, another
  stands beside; `Marks` fields override when `Some`, except `Marks::certificate` stays once a
  certificate step passed unless another certificate step sets it, and `certificate_pinned` goes
  with the certificate it was said of (taken, `Some` or `None`, whenever that certificate is);
  `note` stays until replaced.
- When `settle` finds unseen steps from a concurrent request, it answers `Next::Again(step)`
  with all steps (even when the stale decision was a refusal); a complete decision stays
  `Complete` with every step and the record's note at removal.
- `copy` leaves the first waiting sign-in intact and never evicts it at `per_person`;
  `hand_over` ends the first for one caller only. Both preserve steps, marks, note and
  `tries_used`, and take `lasts_s` (or the default) from now.
- `settle` and `keep` store before trimming `per_person` (the first begun goes first, also of
  several begun in one second), ignore trim failures, and run
  `sweep` at most once an hour. `end_all` removes all records of `person` (unreadable rows
  included on row-tracked tables).

## Sessions (`coqui_access_kit::session`)

```rust
pub const DEFAULT_LASTS_S: u64 = 43_200;
pub const DEFAULT_PER_PERSON: u32 = 20;
pub struct SessionLimits { pub lasts_s: Option<u64>, pub idle_s: Option<u64>, pub per_person: Option<u32> }
    // Describe, Copy, PartialEq, Eq, non_exhaustive; DEFAULT and Default (43 200, None, 20); each key optional, `none` for no bound
impl SessionLimits { pub const fn lasts_s(self, Option<u64>) -> Self; pub const fn idle_s(self, Option<u64>) -> Self;
                     pub const fn per_person(self, Option<u32>) -> Self; }
pub struct Marks { pub password_at: Option<i64>, pub certificate: Option<String>, pub certificate_pinned: Option<bool>,
                   pub passkey: Option<String>, pub code_made: Option<i64>, pub origin: Option<String> }   // Default, ToValue, FromValue, Schema, non_exhaustive; builders
pub struct SignedIn { pub person: String, pub name: String, pub steps: Vec<Factor>, pub marks: Marks, pub program: bool }
    // ToValue, FromValue, Schema, non_exhaustive; SignedIn::new(person, steps), .name(..), .marks(..), .program(bool)
pub struct Session { pub id: String, pub signed_in: SignedIn, pub issued: i64, pub seen: i64, pub until: Option<i64>,
                     pub order: Option<i64> }   // Debug, Clone, PartialEq, Eq
pub struct Issued { pub token: String, pub session: Session, pub ended: Vec<Session>, pub trim_error: Option<SessionError> }
    // non_exhaustive, Clone; Debug hides the token
pub struct SessionRecord;               // Keyed (account() Some(&signed_in.person)), ToValue, FromValue, Schema; Debug hides secret_hash
pub enum SessionError { Unavailable(String), Refused(String) }   // Error
pub enum Which<'a> { Every, EveryBut(&'a str), Password, Certificate { keep: Option<&'a str> }, Passkey(Option<&'a str>), Code }
#[must_use] pub enum Checked { Stands(StandingSession), Gone }
pub struct StandingSession;             // Clone; Debug hides person and marks
impl StandingSession {
    pub fn person(&self) -> &str; pub fn id(&self) -> &str; pub fn steps(&self) -> &[Factor];
    pub fn name(&self) -> &str; pub fn issued(&self) -> i64;
    pub fn marks(&self) -> &Marks; pub fn ends(&self) -> Option<i64>;
    pub fn resume(&self, person: Person) -> SignInContext;
    pub fn password_within(&self, secs: u64) -> bool;
    pub fn is_due(&self) -> bool;
}
pub struct Sessions;
impl Sessions {
    pub fn new(table: Arc<dyn Table<SessionRecord>>, limits: SessionLimits) -> Result<Self, SessionError>;
    pub fn clock(self, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self;
    pub fn issue(&self, who: SignedIn) -> Result<Issued, SessionError>;
    pub fn import(&self, token_sha256: [u8; 32], who: SignedIn, issued: i64, seen: i64, until: Option<i64>) -> Result<Session, SessionError>;
    pub fn import_record(&self, token_sha256: [u8; 32], who: SignedIn, issued: i64, seen: i64, until: Option<i64>) -> Result<SessionRecord, SessionError>;
    pub fn check(&self, token: &str) -> Result<Checked, SessionError>;
    pub fn standing(&self, id: &str) -> Result<Checked, SessionError>;
    pub fn touch(&self, id: &str, person: &str) -> Result<(), SessionError>;
    pub fn sweep(&self) -> Result<usize, SessionError>;
    pub fn list(&self, person: &str) -> Result<Vec<Session>, SessionError>;
    pub fn gone<'a, I: AsRef<str>>(&self, ids: &'a [I]) -> Result<Vec<&'a str>, SessionError>;
    pub fn end(&self, token: &str) -> Result<bool, SessionError>;
    pub fn end_id(&self, person: &str, id: &str) -> Result<bool, SessionError>;
    pub fn end_all(&self, person: &str, which: Which<'_>) -> Result<usize, SessionError>;
}
```

- `Sessions::new` returns `Refused` when both `lasts_s` and `idle_s` are `None` (a session
  must end some day) or when any limit is `Some(0)`. `issue` refuses a `person` holding a NUL.
- **A session that stands is not yet a sign-in that stands.** `check` and `standing` confirm
  only that the session was issued, has not ended and has not run out. Always look the person
  up again and ask `SignInPolicy::decide` via `StandingSession::resume(person)`.
- Tokens are `<id>.<secret>`, given once by `issue`; the table keeps only `secret::hash`
  under domain `"session"`, compared in constant time. `standing(id)` skips the secret check
  for a host that already verified who asks (its own verified bearer, or an open stream);
  never pass an id a request merely claims.
- **A token made elsewhere** is carried over with `import`, from `token_sha256`, the SHA-256 of the whole token: `check` and
  `end` then take the token itself. **Only for tokens of at least 128 random bits**: the digest is neither salted nor slow,
  and the session's id, written in logs and lists, is derived from it (by a hash under a domain of its own, so the id is
  not the digest). The record keeps a hash of the digest under another domain. `check` and `end` look for an imported
  session when the token has not the form `<id>.<secret>` or no record has that id; an imported record is never opened by
  `<its id>.<anything>`, nor an issued one by the digest.
- `import` ends the session at the earlier of `until` and `issued + lasts_s` (`until` only shortens). `seen` is when the
  token was last used (Unix seconds), held between `issued` and now: `idle_s` runs from it and `per_person` orders by it.
  It is `Refused` for a `person` holding a NUL, an `issued` more than 60 s ahead of the clock, and, when the digest is not
  held, a session that has already run out, by its end or by `idle_s` since `seen`. It evicts nothing; the next `issue`
  counts it towards `per_person`, and everything else (`list`, `touch`, `standing`, `end_id`, `end_all`, `sweep`) treats
  it as any session.
- **Importing a digest again** answers the session held, unchanged, whatever the other arguments say of it (also when what
  they give has run out by now), so a carry-over that stopped half way can be run again. A session signed out or swept is
  not remembered, so importing it again brings it back: a host imports once and then drops its old store.
- `import_record` answers the record `import` would add and reads and writes nothing, for a host that adds it in an
  `AccessTables::change` with records of other kinds: add it with `put_new`, whose `Taken` is a session already held. A
  session that has run out is `Refused`, held or not.
- `check`, `standing` and `list` only read; any table read error (`Unavailable`, `Invalid`,
  `Unreadable`) answers `SessionError::Unavailable` (never `Gone` or `Refused`). An
  unreadable record fails its own key with `Unavailable`, is omitted from `list`, and is
  removed by `end_all(Every)` and `AccessTables::remove_account`.
- `is_due` returns `true` for at most one caller in the process every `max(idle_s / 10, 60)`
  seconds (or every 3,600 s when `idle_s` is `None`), and retries 60 s later if `touch`
  fails. Call `touch` off the request thread; it moves `seen` only on a standing record of
  that person and never revives an ended session. A host that never calls `touch` keeps the
  session alive in this process, while another process on the table—or this process after a
  restart—ends it at `idle_s`.
- `issue` stores the new session first, then removes expired sessions of `person` and evicts
  the oldest unused live sessions of the same `program` kind past `per_person` (programs and
  pages counted apart; of those last used in one second the first issued goes first, a record
  written before the order stamp was before any that has one). `Issued::ended` holds those evicted, in that order, and not
  those that had run out by themselves. **A trim that fails does not fail the sign-in** (the session is stored by then:
  an error would leave one that stands and nobody holds); it is told in `Issued::trim_error`, `ended` holds what did go,
  and the next `issue` tries again. `issue` also calls `sweep` at most once an hour in the process and
  ignores a sweep failure. `sweep` removes expired records (judged with the process's latest
  use) in one `Table::remove_where` write, forgets them in memory, and forgets in-memory
  entries no longer in the table.
- `Session::order` and `issued` are the order of issue: of two sessions of one second the later issued has the greater
  `order`; `None` (a record written without it) comes before any that has one.
- **The lifetime set now bounds every session**: each ends at the earlier of its recorded end and `issued + lasts_s`, in
  `check`, `standing`, `list`, `gone`, `touch`, `sweep`, the trim and the `until` answered. A longer `lasts_s` lengthens
  none past its recorded end. The record is not rewritten, so setting the lifetime back gives a session not yet removed
  its recorded end again.
- **`gone(ids)` is for a host that holds streams open**: the ids, of those given and in their order, that no longer stand,
  from one `Table::load` (none for no ids); it writes nothing and counts as no use. An id whose record is unreadable, or
  that two records have, is among them: nothing says it stands, though `check` of its token stays `Unavailable`. A table
  that cannot be read is `Unavailable`.
- Records whose `issued` or `seen` is more than 60 s ahead of the clock are `Gone`;
  `password_within` is `false` for a future `password_at`. `Which` matches the recorded
  `steps` (`Certificate { keep }` and `Passkey(Some)` narrow by `marks`). A session with an
  `approved` step (a device signed in from another one, `pairing`) also matches `Password`,
  `Certificate` (whatever `keep`), `Passkey` (whatever the id) and `Code`: which credential
  its approver had used is not recorded, so a change of any ends it.
- `Marks::certificate_pinned` is what the host found at sign-in: `Some(true)` when the certificate
  step was accepted by a pin of that very fingerprint, `Some(false)` when by a pin of its key or a
  certificate authority, `None` when not said (every record written before the mark). Only a
  `Some(true)` session can be checked again by its fingerprint alone. A record written before
  `certificate_pinned` or the order stamp reads back as it was, with them absent; no table changes.

## Session cookies and origin checks (`coqui_access_kit::cookie`)

```rust
pub struct SessionCookie;               // Debug, Clone, PartialEq, Eq
impl SessionCookie {
    pub fn new(name: &str) -> Result<Self, String>;   // "__Host-" (Path=/) or "__Secure-" only; valid cookie name
    pub fn over_plain_http(name: &str) -> Result<Self, String>;   // no `Secure`; neither prefix, in any case
    pub fn is_plain_http(&self) -> bool;              // made with `over_plain_http`: for a host to report
    pub fn path(self, path: &str) -> Result<Self, String>;   // not on "__Host-"; starts with `/`, no `;` or controls
    pub fn partitioned(self) -> Result<Self, String>;   // SameSite=None; Partitioned; `Err` over plain HTTP
    pub fn set(&self, token: &str, lasts: Duration) -> String;
    pub fn clear(&self) -> String;
    pub fn read<'h>(&self, headers: &[(&str, &'h [u8])]) -> Option<&'h str>;   // None if sent twice
}
pub fn own_page(headers: &[(&str, &[u8])], own: &[&str]) -> bool;
```

- `SessionCookie::set` and `clear` always emit `HttpOnly` and `SameSite=Strict` (or `SameSite=None; Partitioned`
  after `partitioned()`), and `Secure` unless the cookie was made with `over_plain_http`.
- **`over_plain_http` is for a server with no TLS**, such as one on a home network, where a browser drops a `Secure`
  cookie. **It gives up the transport: anybody on the network can read the token and replay it**, and can set or replace
  the cookie. A name with `__Host-` or `__Secure-`, in any letter case, is refused, since a browser refuses it without
  `Secure`. It takes `path`, for a host served under a prefix. `own_page` takes an `http://host:port` page like any
  other (over plain HTTP a browser sends `Origin` but no `Sec-Fetch-Site`, which `own_page` does not require).
- **A host reached both ways** holds two cookies and picks one for each request by whether the browser sent it over
  TLS: a believed proxy's word where it gave one (`coqui-access-claims`' `Caller::scheme`), else the host's own
  connection. So a proxy saying `http` wins over a TLS connection from it, and one that ends TLS must report the scheme
  (`scheme_header`, or `forwarded`), or the cookie is written without `Secure`.

  ```rust
  let secure = SessionCookie::new("__Secure-app")?.path("/app")?;
  let plain = SessionCookie::over_plain_http("app")?.path("/app")?;
  // caller: coqui_access_claims::forwarded::Caller; own_tls: whether the request's connection is TLS
  let over_tls = caller.scheme.map_or(own_tls, |scheme| scheme == Scheme::Https);
  let cookie = if over_tls { &secure } else { &plain };
  ```

  It sets, reads and clears the cookie picked and never falls back to the other, and gives `own_page` the origin of
  that transport (`https://…` or `http://…`). The names differ, so **what was set over plain HTTP, by the host or by
  somebody on the network, is not read as the `Secure` cookie**. That keeps the cookies apart, not the tokens: a token
  read off the plain network opens its session over TLS too. A sign-out ends the session (`Sessions::end`), which is
  what counts; over TLS a host may clear both cookies.
- `read` matches `Cookie` header names without ASCII case and returns `None` if the named
  cookie is absent, empty, non-UTF-8, or appears more than once (in one header or across
  headers).
- `own_page` requires `Origin` to appear exactly once, not be `null`, and match one of `own`
  (scheme and host compared ASCII case-insensitively; default ports `:80`/`:443` normalized);
  `Sec-Fetch-Site`, when present, must appear once with value `same-origin`. Pass only
  origins the host vouches for, never an unchecked `Host` header.

## Signing a device in from another one (`coqui_access_kit::pairing`)

```rust
pub const DEFAULT_LASTS_S: u64 = 300;        pub const DEFAULT_CODE_LENGTH: u32 = 6;
pub const DEFAULT_WRONG_CODES: u32 = 5;      pub const DEFAULT_WRONG_CODES_ADDRESS: u32 = 50;
pub const DEFAULT_WINDOW_S: u64 = 900;
pub const DEFAULT_PER_ADDRESS: u32 = 16;     pub const DEFAULT_WAITING_MOST: u32 = 10_000;
pub const DEFAULT_AGAIN_S: u32 = 3;          pub const MAX_NAME_CHARS: usize = 64;
pub const ASKED: &str = "asked";             pub const OFFERED: &str = "offered";   // the `approved` step's provider
pub struct PairingLimits { pub lasts_s: u64, pub code_length: u32, pub wrong_codes: u32, pub wrong_codes_address: u32,
                           pub window_s: u64, pub per_address: u32, pub waiting_most: u32, pub again_s: u32,
                           pub approvers: Approvers }
    // Describe, Copy, PartialEq, Eq, non_exhaustive; DEFAULT and Default; each key optional; a const fn setter per field
pub enum Approvers { Never /* default */, Offered, Any }      // Leaf: "never" | "offered" | "any"
pub struct PairingRecord;               // Keyed (account(): who offered or approved), ToValue, FromValue, Schema
pub enum PairingError { Unavailable(String), Refused(String) }   // Error
pub struct About<'a> { pub name: &'a str, pub address: Option<IpAddr> }
pub enum Approver<'a> { Session(&'a StandingSession), Person(&'a str) }
pub trait Stands { fn stands(&self, person: &str, session: Option<&str>) -> Result<bool, PairingError>; }
impl Stands for Sessions;               // the approving session still stands; false for a person without one
// guatiao values (ToValue, FromValue, Schema); Debug shows no token, offer or code
pub struct Code;                        // as_str(), Display; Debug "Code(..)"
pub enum Asking { Asked(Asked), Full { again_in: Duration } }             // tagged by `kind`
pub struct Asked { pub token: String, pub code: Option<Code>, pub compare: Option<Code>, pub ends: i64,
                   pub left_s: u64, pub again_s: u32 }
pub struct Offered { pub id: String, pub offer: String, pub ends: i64, pub left_s: u64 }
pub enum State { Waiting, Approved, Fetched, SignedIn, Denied, Ended }
pub struct Request { pub id: String, pub device: String, pub address: Option<IpAddr>, pub code: Option<Code>,
                     pub compare: Option<Code>, pub made: i64, pub ends: i64, pub left_s: u64, pub state: State }
pub enum Lookup { Found(Request), NotFound, Refused { clears_in: Duration } }   // tagged by `kind`
pub enum Polled { Waiting { ends: i64, left_s: u64, again_s: u32 }, Approved(Approved), Denied, Gone }   // tagged by `kind`
pub struct Approved { pub person: String, pub by_session: Option<String>, pub device: String, pub signed_in: SignedIn }
pub struct Pairings;
impl Pairings {
    pub fn new(table: Arc<dyn Table<PairingRecord>>, limits: PairingLimits) -> Result<Self, PairingError>;  // Refused for a 0 limit or code_length past 256
    pub fn clock(self, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self;
    // the device: no account
    pub fn ask(&self, device: About<'_>) -> Result<Asking, PairingError>;
    pub fn take(&self, offer: &str, device: About<'_>) -> Result<Option<Asked>, PairingError>;
    pub fn poll(&self, token: &str, stands: &dyn Stands) -> Result<Polled, PairingError>;
    pub fn signed_in(&self, token: &str, session: &str) -> Result<bool, PairingError>;
    pub fn cancel(&self, token: &str) -> Result<bool, PairingError>;
    // the signed-in person
    pub fn offer(&self, by: &Approver<'_>) -> Result<Offered, PairingError>;
    pub fn find(&self, by: &Approver<'_>, from: Option<IpAddr>, code: &str) -> Result<Lookup, PairingError>;
    pub fn request(&self, by: &Approver<'_>, id: &str) -> Result<Option<Request>, PairingError>;
    pub fn approve(&self, by: &Approver<'_>, request: &Request) -> Result<bool, PairingError>;
    pub fn deny(&self, by: &Approver<'_>, request: &Request) -> Result<bool, PairingError>;
    pub fn sweep(&self) -> Result<usize, PairingError>;
}
pub fn link(page: &str, code: &str) -> String;
pub fn offer_link(page: &str, offer: &str) -> String;
```

Two directions, one record. **The device asks**: `ask` gives a token (the device's alone) and a code; the person types
it or scans `link(page, code)`, `find` shows who asks, `approve` signs the device in. **The person offers**: `offer`
gives a text for a QR code (`offer_link(page, offer)`); the device `take`s it, the page reads `request(by, id)` to show which device did, and the
person approves there. A photographed offer alone signs nobody in, but whoever photographs it can take it first, under
any name: `take` gives its device a comparison code (`Asked::compare`, 4 characters of the code alphabet) which
`request` shows as `Request::compare`. `find` never finds by it. Either way the device `poll`s, and the host then
looks the person up, asks `SignInPolicy`, issues with `Sessions::issue(approved.signed_in)` and calls `signed_in`.

- The table holds only digests of tokens, offers and codes, and each comparison code as text (it opens nothing); tokens
  and offers are 256 random bits. A token and an offer
  are `<id>.<secret>`, the id naming the record. Read and write failures are `Unavailable`, never `Gone`, `NotFound`,
  `None` or an approval. One exception, in `find`: a code no readable request has is `NotFound` and counted, also while
  some record is unreadable, since that request can never be approved and a new code is the way on. A table that fails
  whole is `Unavailable` and the try is not counted. A record from more than 60 s ahead of the clock is not there,
  holds no place and is removed only when more than a day ahead, so a clock that jumped back loses nothing.
- One atomic table write decides each of: a code not held (drawn again when taken), one `take` per offer, one `Approved`
  per request, no approval after `deny`, `cancel` or the end, and the limits under requests made at once. This holds
  between processes on a table whose `mutate` and `update_one` are atomic (`MemoryTable`, `FileTable`, `DbTable`).
- A request lasts `lasts_s` from when it is made, used or not; its code is good once and is handed out to nobody else
  while the record is held. Codes are Crockford's base 32; `find` ignores case, spaces and dashes, and reads I and L
  as 1 and O as 0.
- `poll` answers `Approved` once. When that answer is lost the next is `Gone` and the person starts again. It asks
  `Stands` first: an approver who no longer stands (signed out since) makes it `Denied`. `Request::state` says
  `Fetched` until the host calls `signed_in`, also past `ends` for as long as the record is there; a page says "done"
  at `SignedIn` alone.
- The session made is an ordinary one, named after the device (`SignedIn::name`, `Marks::origin`), with one step
  `{ method: methods::APPROVED, provider: "asked" | "offered", person }` and no `password_at`.
- A program's session may neither approve, deny nor offer (`Refused`), nor by default one made by pairing;
  `Approvers::Offered` lets a telephone that scanned a page's offer approve the next television, while a television
  never does. A person approves only for themselves: `request`, `approve`, `deny` and `find` on what somebody else
  offered, approved or denied answer as if there were none. **An id alone opens nothing**: for a request the device
  asked, `request`, `approve` and `deny` answer `None` or `false` to everybody but who typed its code last (`find`); a
  second person who types it takes it over, and the first types it again. `approve` and `deny` take the `Request` that
  `find` or `request` showed and refuse (`false`) another device or address.
- `deny` also takes back one's own approval before it is fetched. `cancel` works until the approval is fetched.
- A device's name is what the device says of itself: 1 to 64 characters, at least one that shows something (not only
  white space, fillers, joiners and selectors), none a control, bidirectional, line-separator (U+2028, U+2029) or tag
  (U+E0000 to U+E007F) one; `Refused` otherwise, leaving an offer untaken. Emoji with joiners are allowed.

**Limits.** None is a lock on everybody.

- Wrong codes are counted on the same table, by the throttle's windowed records: `wrong_codes` (5) per `window_s` for
  one person, wherever they are, and `wrong_codes_address` (50) from one address (IPv4, an IPv4-mapped address as IPv4,
  IPv6 by its /64), whoever types them. Past either `find` answers `Refused` without looking. A right code counts for
  nothing, a refused lookup costs neither budget, and a lookup the table failed is not counted. No count is server-wide.
- Every request the table holds counts, whatever its state: waiting, approved, and until it ends denied, cancelled,
  fetched or signed in. One address past `per_address`, or everybody past `waiting_most`, does not refuse the
  newcomer: a finished request goes first (its device then hears `Gone`), else the address holding the most loses its
  oldest request. In choosing that address an IPv6 /48 is one (`per_address` stays by /64), so filling the list from
  many /64s of one /48 pushes out its own. The newest 4 requests one person looked at (`find`) or approved never go,
  the rest of what they looked at or approved goes like any other; a cancelled one is never kept and goes first. A
  request with no known address is safe for its first minute; when nothing may go, `ask` answers `Full { again_in }`.
  Offers are not counted under `waiting_most` and no `ask` pushes one out. To push out a request with no address takes
  more than `waiting_most` requests a minute: give the real address (`coqui_access_claims::forwarded`).
- One person holds at most `per_address` offers, whatever their state: one more `offer` ends a finished one (denied,
  cancelled, fetched, signed in), else their oldest nobody approved, else their oldest approved, also under offers made
  at once.
- `find`, `ask` and `offer` read the whole table (`ask` and `offer` in one `mutate`); `poll` of a request that waits, or
  with a wrong token, reads one record.

**What a host has to do.**

- **Keep the code before sending anybody to sign in.** A telephone often opens the link signed out, and a fragment does
  not survive a redirect through a form: the page puts the code in page storage (`sessionStorage`) first. The page also
  takes a typed code.
- **`find`, `approve`, `deny` and `offer` are changes made for the person**: check the request's origin
  (`coqui_access_kit::cookie::own_page`), above all where a proxy in front names the person. `find` is one of them: it
  makes `by` the one who may answer the request, and a wrong code spends their budget.
- **The device's `poll` route needs the same check when it sets a cookie.** Without it a stranger posts their own
  approved token from a victim's browser, and the victim is signed in to the stranger's account.
- **Tokens and offers travel in a body or a header, never in a URL a log keeps.** The one exception is an offer in the
  address a QR code holds (`offer_link`), and there it goes in the fragment. That link is a secret until the offer ends.
- **A short code's digest does not hide it from whoever can read the table**: the codes are few enough to try them all.
  Keep the table as private as the sessions'.
- **Request limits**: `ask` belongs under the host's per-address limit. `poll` does not: several televisions behind one
  address each ask every `again_s`. Limit it by token or leave it out; a wrong token costs one read.
- **The page a person approves on** shows the device's name, address and code, and asks whether the same code is on
  their screen: somebody can start on their own device and send the link (RFC 8628, section 5.4).
- **In the offer direction, compare.** The device that took the offer shows `Asked::compare`. The approving page shows
  `Request::compare` and asks whether the device in the person's hand shows the same: when somebody else took the offer,
  the person's own device shows no such code. A device whose `take` answers `None` tells the person that somebody else
  may have taken the offer, and to refuse it.
- A host that makes no sessions gives `Approver::Person` and brings its own `Stands`.
- **The clock of a machine that shows the time may be wrong**, so both pages, the device's and the approving person's,
  count from `left_s` and never compare `ends` with their own. `left_s` is `ends` less the server's clock when the
  answer is made, 0 once past: in `Asked` and `Polled::Waiting` for the device, `Offered` and `Request` for the person.
  `approve` and `deny` do not read `Request::left_s`: a request read earlier is answered while its time runs.
- **A device's side in Dart** is the package `coqui_access`, in this library's repository. Its host answers an approval
  with `{"kind": "approved", ..}` and its own session, never `Approved`.

`link(page, code)` puts the code in the fragment of the application's own address:
`https://host/pair` to `https://host/pair#code=ABC123`, and an address with a fragment of its own keeps it,
`https://host/#/pair` to `https://host/#/pair?code=ABC123`. `offer_link(page, offer)` is the same with `offer=`.
