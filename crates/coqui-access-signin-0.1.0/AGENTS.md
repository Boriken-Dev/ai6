# `coqui-access-signin` — API header

Header-file-style reference for the `coqui-access-signin` crate: every public item with its
signature, contract and gotchas, so the crate can be used without reading its source. It
ships inside the package and is self-contained. Development documentation lives with the
source at <https://github.com/Boriken-Dev/coqui-access>.

MSRV Rust 1.89. Feature `test-support` adds the module `vectors` (see below). Depends on
`coqui-access`, `coqui-builder`, `coqui-net-acl` and `guatiao-builder`: no format crate, no
`unsafe` code. Everything is at the crate root. `SignInRules` is the Guatiao provider
`coqui_signin_rules` (`#[derive(Provider)]`, kind `SignInPolicy`, configured with
`guatiao_builder::Described<SignInConfig>`); `coqui-access-signin-plugin` (a `cdylib`) is its one
`providers!` line. The contract a consumer follows is the narrative site's sign-in page.

```rust
pub struct SignInLimits { pub rules: Limit, pub chains: Limit, pub chain_methods: Limit,
                          pub networks: Limit }
    // non_exhaustive, Copy; coqui_builder::Describe (each key defaulting, a bound is a count or `none`);
    // Default = 1 024, 64, 8, 1 024 (chains and networks are per rule, methods per chain)
impl SignInLimits {
    pub const UNBOUNDED: Self;
    pub const fn rules(self, Limit) -> Self; pub const fn chains(self, Limit) -> Self;
    pub const fn chain_methods(self, Limit) -> Self; pub const fn networks(self, Limit) -> Self;
}
pub struct RuleDef { pub name: Option<String>, pub purposes: Option<Vec<String>>,
    pub networks: Vec<String>, pub clients: Vec<String>, pub services: Vec<String>,
    pub subjects: Vec<String>, pub providers: Vec<String>, pub allow: Vec<Vec<String>> }
    // non_exhaustive; coqui_builder::Describe, deny_unknown_fields; only `allow` is required
impl RuleDef {
    pub fn new<I, C>(chains: I) -> Self where I: IntoIterator<Item = C>, C: IntoIterator, C::Item: Into<String>;
    pub fn name(self, impl Into<String>) -> Self; pub fn purposes(self, ..) -> Self;
    pub fn networks(self, ..) -> Self; pub fn clients(self, ..) -> Self; pub fn services(self, ..) -> Self;
    pub fn subjects(self, ..) -> Self; pub fn providers(self, ..) -> Self;
}
pub struct SignInConfig { pub rule: Vec<RuleDef>, pub limits: SignInLimits }
    // non_exhaustive, Default (no rule); Describe, deny_unknown_fields; SignInConfig::new()
pub struct SignInRulesBuilder;                     // Clone, Default
impl SignInRulesBuilder {
    pub fn rule(self, rule: RuleDef) -> Self;      // rules are tried in the order added
    pub fn limits(self, limits: SignInLimits) -> Self;
    pub fn build(self) -> Result<SignInRules, SignInRulesError>;
}
pub struct SignInRules;                            // Clone, Default (no rule), Debug (a count only)
impl SignInRules {
    pub fn builder() -> SignInRulesBuilder;
    pub fn new(config: SignInConfig) -> Result<Self, SignInRulesError>;
    pub fn single_factor(methods: impl IntoIterator<Item = impl Into<String>>) -> Result<Self, SignInRulesError>;
}
impl SignInPolicy for SignInRules { /* decide: never Err */ }
impl TryFrom<SignInConfig> for SignInRules { type Error = SignInRulesError; }   // = new
pub struct SignInRulesError;                       // non_exhaustive, Display, Error; names the rule by position, never quotes input
impl From<SignInRulesError> for ProviderError;     // GUATIAO_ERR_BAD_VALUE
```

## Evaluation

- **Steps that name different people are refused first.** If the `person` of two `done` factors
  differ, or one differs from the context's `person.id`, the answer is an empty offer and
  `complete` false whatever the rules say. A factor with no `person` is not held against it.

- A rule is **false** when its `purposes` (default `sign_in` and `resume`) lack the context's
  purpose, or `networks` do not contain its `address`, or `clients` or `services` are set and the
  context's is absent or not listed. Otherwise it is **unknown** while `subjects` is set and
  `person` is `None`, and **true** otherwise. A false condition wins over an unknown one.
- **A client kind is a claim unless the consumer verified it.** When some rule has `clients`, the
  context's `client` is `Some` and `attributes["client_verified"]` is not `true`
  (`SignInContext::client_is_verified`), the request is decided twice, as given and with
  `client = None`, and both must hold: `person` `None` offers the methods both offer (a method's
  providers are those both list; one that is any takes the other's list, no shared provider drops
  it); `person` set is `complete` when both are, otherwise offers what either lacks (methods both
  want keep the shared providers), and either one refusing (nothing offered, not complete) is a
  refusal. `rule` is the claimed decision's. So a `clients` rule can add steps and can never take
  any away or open a method the rest does not; a verified client (`with_verified_client()`, for a
  consumer that fixes the kind by the endpoint it serves) is decided alone.
- An `address` that is `None`, is not an IP address (a port, a zone, text) or is not in any listed
  network matches no `networks` condition. An IPv4-mapped IPv6 address is the IPv4 address.
- **`person` is `None`:** walk the rules in order; a false rule is skipped, an unknown one has its
  chains collected, the first true one has its chains collected and the walk stops. The offer is the
  methods of every collected chain, once each in the order met, minus
  `coqui_access::methods::NEEDS_ACCOUNT`; `complete` is false; `rule` is the true rule's name (none if
  only unknown rules or none applied).
- **`person` is set:** the first true rule alone decides. A `done` step counts when the rule names no
  `providers`, or the step's `provider` is listed (a step with no provider then does not count).
  `complete` is true when every method of one chain is among the counted steps (more steps do not
  undo it). Otherwise the offer is the methods missing from the chains that hold every counted step;
  no such chain, or no true rule, is an empty offer and `complete` false, a refusal.
- An `Offer`'s `providers` is the rule's `providers`; a method offered by several rules asks the union
  of their lists, or any provider when one of them lists none.
- `rule` is the rule's `name`, else its position from 0 as text. `limits` is always empty. `time_unix`
  and `attributes` are not read.
- No rule offers nothing: an empty set denies. A policy that has none configured is the consumer's
  `SignInRules::single_factor(methods)`.

## Building

`new` and `build` refuse: a set past its `limits`; a rule with no chain, an empty chain, or too many
chains or methods; a method that is not 1 to 64 of `a-z`, `0-9`, `_`; a method repeated in a chain; a
chain made only of `NEEDS_ACCOUNT` methods; a purpose other than `sign_in`, `resume`, `enrol`, `enrol_first`, or an
empty `purposes`; a client other than `browser`, `app`, `api`; a network that is not an address or
CIDR network, or is `any`; a subject that is not `account:`, `person:` or `group:`; a service,
provider or rule name that is empty, over 256 bytes, or holds whitespace (a name may hold spaces) or a
control character. Method words beyond those of `coqui_access::methods` are allowed; a misspelt one
makes its chain unsatisfiable.

## Whether a person has a factor

```rust
pub enum Enrolment { Enrolled, Reset, NotEnrolled, CannotTell }   // exhaustive, must_use, Copy; no Default
pub fn enrolment(accounts: &dyn Accounts, key: &str, also: &[&str], theirs: impl Fn(&AccountInfo) -> bool) -> Enrolment;
pub fn unreadable(accounts: &dyn Accounts) -> Result<Vec<String>, ProviderError>;   // keys of accounts held and not readable
```

- Ask this of a second factor's provider and never read `accounts()` for it: an account the provider cannot read
  (`AccountInfo::unreadable`) is easily taken for none, and then a password alone is enough.
- `key` is the name the person's account is stored under there, the `AccountPut::name` the host enrolled them with.
  Nothing else is known of an unreadable account, so with another name here it looks like nobody's. An empty key is
  `CannotTell`. `also`: other names or ids a readable account of theirs may be listed under.
- `theirs` is a further test of a readable account (`|_| true` for none): one it refuses counts for nothing, as when a
  name was given to a new person. It is never asked of an unreadable one.
- `CannotTell`: ask for the factor and refuse the sign-in; let nobody set a new one up. Also when the listing fails.
  `Reset`: an administrator took it away; a new one may be set up only after the first step has passed.
  `Enrolled` includes a disabled account, which its provider refuses; an account with a list of `credentials` and none in
  it (passkeys) is `NotEnrolled`.
- Of several accounts the strictest counts: `CannotTell`, `Enrolled`, `Reset`, `NotEnrolled`.
- An unreadable account under none of the names changes nothing, or one broken record would stop everybody: log those of
  `unreadable` and show them to an administrator, with `AccountInfo::unreadable_reason` where `accounts()` gives one.
- It reads the whole listing: ask it off an async runtime's threads.

## What a sign-in may use now, and why a step was refused

```rust
pub struct Offered { pub methods: Vec<String>, pub next: bool, pub ends_in_s: Option<u64>,
                     pub setup: Option<Setup>, pub certificate: Option<bool> }
    // non_exhaustive; guatiao ToValue/FromValue/Schema; an absent `ends_in_s`, `setup`, `certificate` is None
pub enum Setup { Allowed, Administrator }          // "allowed", "administrator"
impl Offered {
    pub fn first(decision: &SignInDecision, usable: impl Fn(&Offer) -> bool) -> Self;
    pub fn next(offers: &[Offer], ends: i64, now: i64, usable: impl Fn(&Offer) -> bool) -> Self;   // from `flow::Next::More`
    pub fn certificate(self, carried: Option<bool>) -> Self;
    pub fn setup(self, enrolment: Enrolment, may_enrol_first: bool) -> Self;
}
pub enum Refusal { Failed, Ended, NotOffered, TooManyAttempts, Unavailable,
                   NoCertificate, CertificateExpired, CertificateNotEnrolled, Disabled }
    // exhaustive, Copy; Refusal::ALL; as_str; parse(&str) -> Option<Self> (None for another word);
    // a guatiao value is the same snake_case text
```

- `methods` keeps the decision's order, each once; `usable` leaves out what the host cannot do now. `next` is false for
  `first`, true for `next`; `ends_in_s` is `ends - now` in seconds, 0 when past, only for a waiting sign-in.
- `setup` asks nothing: it takes the `Enrolment` and whether `enrol_first` is allowed. `NotEnrolled` is `Allowed` with
  leave and `Administrator` without; `Reset` is `Administrator`; `Enrolled` and `CannotTell` say nothing. It says nothing
  unless `totp` is among the methods.
- `certificate` is for a host that can tell whether the request carried one; `None` otherwise.
- JSON: `{"methods":["totp"],"next":true,"ends_in_s":30,"setup":"allowed","certificate":true}`; the optional keys are
  absent when `None`.
- `Refusal::Failed` is one answer for a wrong password, a wrong code, an unknown name and somebody else's credential;
  the others say nothing an account's owner does not know already. `Disabled` is given only after a right credential.
  `Ended`: the waiting sign-in is gone, begin again. `Unavailable`: try again, keep the step.

## What a sign-in answers

One shape for the first question and for every step, tagged by `kind` inside the map. It is what a client such as
the Dart `package:coqui_access/sign_in.dart` reads.

```rust
pub enum SignInReply {                             // exhaustive, Clone, PartialEq; guatiao ToValue/FromValue/Schema
    Done { data: Option<Value> },                  // "done"
    More { offered: Offered, token: Option<String> },  // "more"; Offered's keys stand beside `kind`
    Refused { reason: String, ended: bool, again_in_s: Option<u64> },   // "refused"
}
impl SignInReply {
    pub const fn done() -> Self;
    pub const fn done_with(data: Value) -> Self;   // the host's own, any value
    pub const fn more(offered: Offered) -> Self;   // no token: the first question, or a step a cookie holds
    pub fn waiting(token: impl Into<String>, offers: &[Offer], ends: i64, now: i64,
                   usable: impl Fn(&Offer) -> bool) -> Self;            // from `flow::Next::More`
    pub fn refused(refusal: Refusal) -> Self;      // `ended` is true for `Refusal::Ended` alone
    pub fn refused_with(reason: impl Into<String>, ended: bool, again_in_s: Option<u64>) -> Self;
}
#[non_exhaustive]
pub struct PasskeyChallenge { pub options: String, pub handle: Option<String> }  // Clone, PartialEq, Eq; same derives
impl PasskeyChallenge {
    pub fn new(options: impl Into<String>) -> Self;                     // `Challenge::options`, unread
    pub fn handle(self, handle: impl Into<String>) -> Self;
}
```

- `done`: signed in, and also the first question's answer when somebody is already. `data` is left out when there is
  none, and is whatever value the host gave, not read and not renamed. A pairing's `approved` is another shape: it
  carries the host's session beside `kind`.
- `more`: the first step has `next` false; a page loaded again gets its waiting step, `next` true with `ends_in_s`.
  `token` names the waiting sign-in, for a host that does not keep it in a cookie.
- `start_again` ends the waiting sign-in and the session carried by the request's cookie or `Authorization` header,
  and clears the cookie. Use the sign-in's purpose to preserve the existing session and its cookie when the person
  was only asked to authenticate again. Apply the host's usual protection against cross-site requests.
- `refused`: `reason` is a `Refusal` word or one of the host's own, kept as it is. `ended`: the waiting sign-in is
  gone with it. `again_in_s`: seconds to wait, for too many attempts or a busy server; both can be said at once.
  Absent `ended` reads as false. The host picks the status code.
- `PasskeyChallenge` has no `kind`: a passkey's first call answers it, or a `SignInReply` instead. `options` is the
  provider's WebAuthn JSON as text; `handle` is what the host wants back with the answer.
- `Debug` shows no token, handle, options or host data.
- JSON: `{"kind":"done","data":{"session":"…"}}`, `{"kind":"more","methods":["totp"],"next":true,"ends_in_s":300,"token":"…"}`,
  `{"kind":"refused","reason":"too_many_attempts","ended":true,"again_in_s":30}`, `{"options":"{…}","handle":"…"}`.
- `Offered` here is not `coqui_access_kit::pairing::Offered`.
- The crate's example `sign_in_server` (`examples/`) is a whole host on 127.0.0.1: a password, then a one-time code.

## Provider (`coqui_signin_rules`)

Id `coqui_signin_rules`, name `Sign-in rules`, kind `SignInPolicy`, config `Described<SignInConfig>`.
Config: `rule = [ { name?, purposes?, networks?, clients?, services?, subjects?, providers?, allow } ]`
and `limits = { rules, chains, chain_methods, networks }`. An invalid set is `GUATIAO_ERR_BAD_VALUE`
at build time.

## `vectors` (feature `test-support`)

`vectors::POLICY` and `vectors::FLOWS` are the shared JSON vectors as `&'static str`: `POLICY` cases
`{ name, config, context, expect: { methods, complete } }` run through any implementation of the
policy; `FLOWS` scripts a consumer's sign-in steps. Their shape is in the narrative site's sign-in
page.
