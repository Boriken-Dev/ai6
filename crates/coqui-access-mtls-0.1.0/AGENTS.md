# `coqui-access-mtls` — API header

Header-file-style reference for the `coqui-access-mtls` crate: every public item with its
signature, contract and gotchas, so the crate can be used without reading its source. It
ships inside the package and is self-contained. Development documentation lives with the
source at <https://github.com/Boriken-Dev/coqui-access>.

Client certificates as accounts: pinned in a table by fingerprint or by public key (the peers a
service pairs with), signed by a CA, or either. MSRV Rust 1.89. No Cargo features. Depends on
`coqui-access`, `coqui-access-kit`, `coqui-builder` (`TrustMode`), `coqui-peer` (the waiting queue), `coqui-peer-tls`
(feature `ca`: fingerprints, chain checks, certificate fields), `x509-parser` (a certificate's public key), `sha2`
and `data-encoding`. The record types derive
guatiao's `ToValue`, `FromValue` and `Schema`, so any table keeps them. No `unsafe` code. It
reads no environment variable, and no file but a configured `ca_file`. The loadable library
is the separate crate `coqui-access-mtls-plugin` (id `coqui_access_mtls`).

```rust
pub const DEFAULT_MAX_RECORDS: usize = 10_000;
pub const DEFAULT_MAX_PINS: usize = 4;      // fingerprints and keys together, per account
pub const DEFAULT_MAX_CHAIN: Limit = Limit::at(8);
pub enum TrustMode { Pinned /* default */, Ca, PinnedOrCa }    // coqui_builder::Leaf: "pinned" | "ca" | "pinned-or-ca"
pub fn default_account() -> Vec<Pick>;                        // empty: a CA-trusted certificate is answered by its claims
pub fn default_waiting_limits() -> coqui_peer::WaitingLimits;   // per_source 1, total 16, rerecord 60 s
pub const DEFAULT_WAITING_PER_SOURCE: usize = 1;  pub const DEFAULT_WAITING_TOTAL: usize = 16;  pub const DEFAULT_WAITING_RERECORD: Duration = 60 s;
pub struct PeerRecord { pub id, pub name, pub certificate: Option<String>, pub pins: Vec<Pin>,
    pub email: Option<String>, pub groups: Vec<String>, pub disabled: bool, pub made_unix: Option<i64>,
    pub owner: Option<String> }
                                          // non_exhaustive; Keyed by name (`account()` returns `owner` else `name`); Debug redacts
impl PeerRecord { pub fn new(id: impl Into<String>, name: impl Into<String>, certificate: &PeerId) -> Self;
                  pub fn keyed(id: impl Into<String>, name: impl Into<String>, pin: Pin) -> Self;
                  pub fn groups(self, ..) -> Self; pub fn email(self, ..) -> Self; pub fn disabled(self, bool) -> Self;
                  pub fn owner(self, impl Into<String>) -> Self; }
pub struct Pin { pub kind: String, pub value: String }     // non_exhaustive; Clone, Eq, Hash; Debug hides the value
impl Pin {
    pub const FINGERPRINT: &'static str = "fingerprint"; pub const KEY: &'static str = "key";
    pub fn fingerprint(&PeerId) -> Self;                   // the whole certificate
    pub fn key_of_certificate(der: &[u8]) -> Option<Self>; // its SubjectPublicKeyInfo; None when it does not parse
    pub fn key_of_public_key_info(spki_der: &[u8]) -> Self;
    pub fn parse(text: &str) -> Result<Self, PinError>;    // "sha256:<hex>" or "key:sha256:<hex>"
    pub fn text(&self) -> String;                          // what parse reads
}
pub struct PinError;                                     // non_exhaustive, Error; never quotes the text
pub struct Unaccepted { pub fingerprint: PeerId, pub peer: Option<String>, pub seen_unix: i64 }
                                          // non_exhaustive; Keyed by fingerprint
impl Unaccepted { pub fn new(fingerprint: &PeerId, peer: Option<String>, seen_unix: i64) -> Self; }
pub struct MtlsAccountsBuilder;                  // Debug
impl MtlsAccountsBuilder {
    pub fn table(self, table: Arc<dyn Table<PeerRecord>>) -> Self;     // default: MemoryTable
    pub fn waiting(self, table: Arc<dyn Table<Unaccepted>>) -> Self;   // default: MemoryTable
    pub fn max_records(self, max: usize) -> Self;                        // default 10 000
    pub fn max_pins(self, max: usize) -> Self;                           // default DEFAULT_MAX_PINS; 0 allows nobody to enrol
    pub fn record_limits(self, limits: RecordLimits) -> Self;         // default RecordLimits::DEFAULT
    pub fn waiting_limits(self, limits: WaitingLimits) -> Self;        // default default_waiting_limits()
    pub fn waiting_when_full(self, when_full: coqui_peer::WhenFull) -> Self;       // default Refuse
    pub fn waiting_when_total_full(self, when: coqui_peer::WhenTotalFull) -> Self; // default Refuse
    pub fn waits(self, duration: Duration) -> Self;                    // how long unaccepted entries wait (default indefinite; ZERO keeps none)
    pub fn owned_only(self, owned_only: bool) -> Self;                 // default false; true refuses unowned records
    pub fn owner_of(self, f: impl Fn(&Person) -> String + Send + Sync + 'static) -> Self;   // PinSource::check key (default Person::owner, else Person::id)
    pub fn clock(self, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self;
    pub fn trust(self, trust: TrustMode) -> Self;                      // default Pinned
    pub fn ca(self, ca: coqui_peer_tls::CaPolicy) -> Self;             // needed by Ca and PinnedOrCa
    pub fn account(self, picks: Vec<Pick>) -> Self;                    // default default_account()
    pub fn max_chain(self, most: Limit) -> Self;                       // default DEFAULT_MAX_CHAIN
    pub fn policy(self, policy: coqui_peer_tls::Policy) -> Self;       // default Policy::default()
    pub fn build(self) -> Result<MtlsAccounts, SourceError>;
}
pub struct MtlsAccounts;
impl MtlsAccounts { pub fn builder() -> MtlsAccountsBuilder; }
impl Authenticator for MtlsAccounts { /* takes::REQUEST */ }
impl Directory for MtlsAccounts { /* by "id", "name", "certificate", "email" */ }
impl Accounts for MtlsAccounts { /* accounts, put, remove, waiting */ }
```

## Behaviour

- `build` checks the peer table: at most `max_records` records, unique names and ids, each record
  holding between one and `max_pins` pins, every pin valid and held by one record once.
- `build` refuses `Ca` or `PinnedOrCa` without `ca`.
- `authenticate`: more than `max_chain` certificates is `Unknown`. The fingerprint is
  `Attempt::certificate` in any accepted spelling, else the SHA-256 of the first of
  `Attempt::certificates`; anything but SHA-256 is no fingerprint. The key pin is the SHA-256 of
  the SubjectPublicKeyInfo of the first of `Attempt::certificates`, and exists only when
  `secure == Some(true)` and `Attempt::certificate`, if given, is that certificate's fingerprint.
  - Pinned (`Pinned`, and first under `PinnedOrCa`): a record holding the fingerprint, else one
    holding the key pin, gives `Lookup { by: "id", value: id, owner }` when enabled and `Invalid`
    when disabled (or when `owned_only` is on and `owner` is `None`). If one certificate's
    fingerprint matches one owner and its key pin matches a different owner, the attempt is
    `Invalid` rather than picking one.
  - CA (`Ca`, and then under `PinnedOrCa`): only for `secure == Some(true)` with
    `certificates`. The chain is checked with coqui-peer-tls's `Trust::verify_client_chain`
    under `policy` (CA, subject and SAN globs, dates; no key proof, which the transport
    made); a refused chain is not trusted. The leaf's `CertificateFields::to_map()` goes
    through `coqui_access_kit::pick::pick(.., account)`: `Found { by, value }` is
    `Valid(Lookup { by, value })`, `Ambiguous` is `Invalid`, `Absent` is `Unknown`. A CA
    file that cannot be read is `GUATIAO_ERR_INTERNAL`, never a denial.
  - Otherwise `Unknown`; under a pinning trust the fingerprint is recorded as waiting with
    `Attempt::peer`.
- An IP address a certificate carries as a DNS name counts as an IP name, both for an `ip:`
  SAN glob (`CaPolicy::ip_in_dns`) and for a `san.ip` pick (`Pick::ip_in_dns`), each on by
  default and compared in one spelling (IPv6 compressed, IPv4-mapped as IPv4).
- Records hold pins two ways. `certificate` (optional) is one fingerprint as text, in any spelling
  coqui-peer-tls reads; what the provider writes is canonical (`sha256:<hex>`), and a record
  rewritten keeps the spelling it had. `pins` (skipped when empty) lists
  more, each naming its kind: `{ kind = "fingerprint", value = "sha256:<hex>" }` or
  `{ kind = "key", value = "sha256:<hex of the SubjectPublicKeyInfo>" }`. Both together are what
  the account is known by. A `certificate` or a pin that is not valid sets that record aside (below).
  `Unaccepted` is keyed by the canonical text.
- Waiting list: coqui-peer's `WaitingQueue` decides, under `waiting_limits`, `waiting_when_full` and
  `waiting_when_total_full`. A source is an IPv4 address (IPv4-mapped included) or an IPv6 /64, and
  an unknown address is one shared source; a source holds `per_source` entries (past it the newcomer
  is not written down, or with `ReplaceOldest` takes the place of its source's oldest), and the list
  holds `total` (past it the newcomer is not written down, nobody pushed out, or with
  `ReplaceLargestSource` takes the place of the oldest entry of the source with the most, its own
  counting the newcomer; among sources with as many, the entry waiting longest). A source records one
  new certificate a second. A fingerprint already waiting stays as it is.
- Refusing at `total` lets strangers from enough networks shut everybody out until entries are
  accepted or expire (`waits`). Replacing keeps the list open but lets them push out those who wait:
  with one place a source, the default, every source holds as many, so the longest waiting goes
  first. When replacing, each unknown certificate that finds the list full costs a table write, and
  one pushed out is written down again the next time it is shown.
- The decision is made inside the waiting table's `update` (a file table is locked for it), from a
  queue built from the entries it holds at that moment, and what the queue pushes out is removed in
  the same write. So entries another provider or process wrote count against their source and the
  total, two racing providers cannot both take the last place, and `rerecord` holds nothing back for
  an entry that left the list. `Accounts::waiting` lists them newest first with
  `shown` in canonical `sha256:<hex>` form and a grouped base32 `label` for a person to compare.
  A waiting table that cannot be read or written means nobody waits; the peer is never told.
- `AccountPut::intent`: `create` of a name the provider holds is `error::taken()` and changes nothing; `change` of one
  it does not hold is `GUATIAO_ERR_NOT_FOUND` and makes nothing. Checked where the record is read under the table's
  lock (`check_intent`), so two creates of one name make one account.
- `put`: `secret` is a pin and is required for a new peer: a SHA-256 certificate fingerprint (any
  spelling) or `key:sha256:<hex>` for a public key. For an existing name it is one more pin (up
  to `max_pins`; saying one the peer holds changes nothing). `only` replaces every pin the owner
  holds (across all records of theirs, removing old names) with this pin in one write. For an
  unowned peer it replaces all pins of the named record in one write and keeps the id. It
  keeps the record's groups when `groups` is omitted. `claim` writes `owner` onto an existing
  unowned record (same owner is ok, another's is `others`).
  Enrolling with an `owner` creates a new record, moves an owner's record from an old name, replaces
  a gone owner's record whole, or answers `unowned` over an unowned record (and `disabled` without
  lifting it over a disabled record of the same owner). `remove:` before a pin takes that pin away
  alone; removing the last pin deletes an enabled record, or leaves a disabled record pinless so
  re-enrolling cannot lift `disabled` (enabling that record takes it away). A pin held by another account is refused (`error::others()`).
  Changes (`remove:`, `disabled`, `groups`) with an `owner` return `GUATIAO_ERR_NOT_FOUND` unless
  the record at `name` belongs to that owner. `expires_unix` is refused. Putting a fingerprint removes
  it from the waiting list. A read-only peer table answers `GUATIAO_ERR_UNSUPPORTED`; a refused pin
  change is `GUATIAO_ERR_BAD_VALUE`.
- `accounts()` populates `AccountInfo::owner`; `Directory::lookup` populates `Person::owner` (and omits
  unowned records when `owned_only` is on).

## A record that cannot be read or used

A table that reads record by record (a `DbTable`, sealed or not) may hold a record it cannot read or open (sealed under a key
no longer given, say), and any table one that reads and is wrong: a `certificate` that is no SHA-256 fingerprint, a pin
cut short, no pin or too many, a name, an id or a pin another peer has.
It closes its own account and no other, at start-up and while running; those that share are all closed. More than the most
records, or a file that does not parse, is an error for all. The provider never answers "no such account" for such a record:

- `accounts()` lists it under its key (the peer's name) as `AccountInfo::unreadable_at`: `unreadable: Some(true)`, `id` the same
  key, and its `owner`.
  A host treats it as enrolled and refused. One that was read has `unreadable_reason` too, a fixed text for the log, at every call.
- `authenticate` of a certificate (or key) that no readable peer pins, while the table holds one it cannot read, is
  `GUATIAO_ERR_INTERNAL`: that peer may pin it, disabled, so neither the CA nor the waiting list answers. With no certificate it
  is `Unknown` as before.
- `lookup` by `name` of it, and by `id`, `email` or `certificate` finding nobody while the table holds one, are
  `GUATIAO_ERR_INTERNAL`, never `None`; so are `put` of that name (a pin added or `remove:`d, `disabled`, `groups`) and the
  `PinSource` check of that person.
- A certificate whose fingerprint or key such a peer pins is `GUATIAO_ERR_INTERNAL` too, whoever else pins it.
- `remove` of that name takes it (all of them, when several have the name): an administrator's way out. There is no mending it
  through the provider; in the table it is mended by hand, and read again at the next call.

## Gotchas

- The CA check reads `ca_file` on every CA-trusted attempt.
- A key pin follows the key through renewals, so it also accepts a certificate someone else
  issued on that key; pin a key only where the key, not the certificate, is what is trusted (a
  smartcard's).
- The directory's `certificate` lookup resolves fingerprint pins only.
- A pick whose `by` is `filter` or `claims` is refused by `build` (`SourceError::Invalid`): a pick names a
  directory attribute; only a matcher rule makes a filter. The claims are built by
  `coqui-access-claims`, which `coqui-access-proxy` uses too.
- `account` defaults to no picks (`default_account()` is empty). A CA-trusted certificate is then
  answered `Valid(Lookup { by: "claims", value: "sha256:<fingerprint>", claims })`, for the consumer's
  matcher (`coqui_access_kit::matcher`) to tie to a directory account; this provider's own directory
  does not resolve it. With picks the answer is as picked. Every `Valid` for a certificate carries
  `claims` when the chain was presented (a fingerprint alone has none): `subject.dn`, `subject.cn` and
  the other subject attributes, `issuer.dn` and its attributes, `serial.hex`, `serial.reversed`,
  `san.upn`, `san.email`, `san.dns`, `san.uri`, `san.ip`, `fingerprint`, `spki`, `not_before`,
  `not_after`, and the leaf as DER in `Claims::certificate`. The directory, not the certificate, decides
  the account and its groups.
- `MtlsAccounts` is a `coqui_access_kit::pins::PinSource`: `check(person, pins)` checks records of
  `owner_of(person)` first, else an unowned record (when `owned_only` is false) named `person.name`.
  Note that a certificate's fingerprint (`sha256:<hex>`) and key pin (`key:sha256:<hex>`) cannot
  be linked at enrolment time; two owners holding them are caught at sign-in as `Invalid`.

## Errors

A table that cannot be read at call time is `GUATIAO_ERR_INTERNAL`; a refused change is
`GUATIAO_ERR_BAD_VALUE`.
