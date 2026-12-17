# `coqui-roles` — API header

Header-file-style reference for the `coqui-roles` crate: every public item with its
signature, contract and gotchas, so the crate can be used without reading its source. It
ships inside the package and is self-contained. Development documentation lives with the
source at <https://github.com/Boriken-Dev/coqui-access>.

MSRV Rust 1.89. No Cargo features. Depends on `coqui-access`, `coqui-access-acl` (it evaluates the rules), `coqui-builder` and `guatiao-builder`: no format crate, no `unsafe`
code. Everything is at the crate root, with `Mode` re-exported from `coqui-access-acl`. `RoleAuthorizer` is the Guatiao provider `coqui_roles`
(`#[derive(Provider)]`, configured with `guatiao_builder::Described<RolePolicy>`); `coqui-roles-plugin` (a `cdylib`) is its
one `providers!` line.

## RoleAuthorizer

```rust
pub struct RoleLimits { pub roles: Limit, pub actions_per_role: Limit, pub rules: Limit,
                        pub scope_kinds: Limit, pub name_bytes: Limit, pub ancestors: Limit }
    // non_exhaustive, Copy; coqui_builder::Describe (each key defaulting, a bound is a count or `none`);
    // Default = 256, 256, 10 000, 64, 256, 64
impl RoleLimits {
    pub const UNBOUNDED: Self;
    pub const fn roles(self, Limit) -> Self; pub const fn actions_per_role(self, Limit) -> Self;
    pub const fn rules(self, Limit) -> Self; pub const fn scope_kinds(self, Limit) -> Self;
    pub const fn name_bytes(self, Limit) -> Self; pub const fn ancestors(self, Limit) -> Self;
}
pub struct Role { pub name: String, pub actions: Vec<String> }          // non_exhaustive
impl Role { pub fn new(name: impl Into<String>, actions: impl IntoIterator<Item = impl Into<String>>) -> Self; }
pub struct Rule { pub subject: String, pub scope: String, pub role: String,
                  pub propagate: bool }     // non_exhaustive; propagate defaults to true
impl Rule {
    pub fn new(subject: impl Into<String>, scope: impl Into<String>, role: impl Into<String>) -> Self;
    #[must_use] pub fn propagate(self, propagate: bool) -> Self;
}
pub struct RolePolicy { pub scope_kinds: Vec<String>, pub roles: Vec<Role>, pub rules: Vec<Rule>,
                        pub mode: Mode, pub limits: RoleLimits }
                                                // non_exhaustive, Default (mode FirstMatch); RolePolicy::new()
// Role, Rule and RolePolicy derive coqui_builder::Describe (deny_unknown_fields; the
// policy's three lists default to empty).
pub struct RoleAuthorizerBuilder;               // Clone, Default
impl RoleAuthorizerBuilder {
    pub fn scope_kinds(self, kinds: impl IntoIterator<Item = impl Into<String>>) -> Self;
    pub fn role(self, name: impl Into<String>, actions: impl IntoIterator<Item = impl Into<String>>) -> Self;
    pub fn rule(self, rule: Rule) -> Self;       // rules are tried in the order added
    pub fn mode(self, mode: Mode) -> Self;       // default Mode::FirstMatch
    pub fn limits(self, limits: RoleLimits) -> Self;   // default RoleLimits::default()
    pub fn build(self) -> Result<RoleAuthorizer, RolePolicyError>;
}
pub struct RoleAuthorizer;                      // Clone, Default, Debug (counts only)
impl RoleAuthorizer {
    pub fn builder() -> RoleAuthorizerBuilder;
    pub fn new(policy: RolePolicy) -> Result<Self, RolePolicyError>;
}
impl Authorizer for RoleAuthorizer { /* authorize */ }
impl TryFrom<RolePolicy> for RoleAuthorizer { type Error = RolePolicyError; }   // = new
pub struct RolePolicyError;                     // Display, Error
impl From<RolePolicyError> for ProviderError;   // GUATIAO_ERR_BAD_VALUE
```

- `subject` is `account:<name>` | `person:<id>` | `group:<name>` | `any:signed-in`, read as
  `coqui_access::Subject` (a subject value may hold inner spaces, `group:Domain Users`, but not start or end with whitespace or hold a
  control character, and is at most `name_bytes` bytes; the policy is data, so nothing needs quoting). A
  `group:` subject matches a person's groups without regard to case (`group:Staff` matches `staff`).
  `any:signed-in` matches every subject a sign-in or key resolved (a directory person or a key or other
  provider's account) and never one with an empty `Person::id`, which is how an anonymous
  caller reaches an authorizer. It grants nothing by itself: the rule's role does, and rules
  stay first-match. Any other `any:` name (`any:person`, `any:other`) is refused when the
  policy builds; a person or group may still be named `any` (`account:any`), since the
  kind comes first. There is no `any:person`: a `Person` does not say whether it came from
  a directory or a service account; `scope` is `*` or
  `<kind>:<id>`; `role` must name a defined role.
- `scope_kinds` lists the kinds a rule scope may use; an empty list allows any kind. `*` is
  always allowed.
- A rule scope matches a request when it is `*`, equals the request's `resource` as an exact
  string, or is among the request's `ancestors` (the resources it sits under, nearest first)
  and the rule propagates (`propagate`, true by default). A request with no `ancestors`
  reaches direct and `*` rules only. A child narrows a parent's grant with a rule placed
  before the parent's; there is no "deepest level decides". Subjects match `Person::name` (`account`), `Person::id` (`person`) or membership
  in `Person::groups` (`group`).
- In the default `Mode::FirstMatch` the first rule whose subject and scope match is decisive: if its
  role lacks the action the answer is deny. No matching rule is deny. `limits` is always empty.
- `mode` (policy key `mode`, default `first_match`) selects how the matching rules combine, any `coqui_access_acl::Mode`:
  `first_match`, or `ordered`, `deny_overrides`, `additive`, `posix`, `most_specific` (the rules are allow entries of
  their role, in rule order, so `deny_overrides`, `additive` and `ordered` union the roles of every matching rule).
  A policy the chosen mode refuses is `RolePolicyError` when it builds. Existing policies without the key are unchanged.
- `authorize` returns `GUATIAO_ERR_BAD_VALUE` for a request naming more `ancestors` than
  `limits.ancestors` (64 by default): an error, never a denial.
- `build`/`new` refuse: a policy past its `limits`, a role with no actions, a repeated role or
  action, a malformed subject or scope, a scope kind not allowed, an unknown role in a rule.
  Role, action and scope names are 1 to `name_bytes` bytes without whitespace or control characters.
- The limits bound work and memory (the rule scan per request, the tables built once), not
  trust: a caller lifts any of them with `Limit::UNBOUNDED`, and nothing reports that.
- Reading a `Role`, `Rule` or `RolePolicy` refuses a key it does not declare.

## Provider (`coqui_roles`)

`RoleAuthorizer` derives `Provider`: id `coqui_roles`, name `Role authorizer`, kind
`Authorizer`, config `Described<RolePolicy>`, built with `TryFrom` (from the policy too). `coqui-roles-plugin` exports it.
Config: `mode` (`first_match` by default), `limits` (`{ roles, actions_per_role, rules, scope_kinds, name_bytes, ancestors }`,
each a count or `none`, each defaulting), `scope_kinds: [string]`,
`roles: [{ name, actions: [string] }]`, `rules: [{ subject, scope, role, propagate? }]`
(`propagate` defaults to `true`), all optional
(default: deny everything). An invalid policy is `GUATIAO_ERR_BAD_VALUE` at build time.

## Semantics

The role table is first-match, and stays so (decided 2026-12-16): the first rule whose
subject and scope match decides the whole request, and when its role lacks the action the
answer is deny. A later rule never rescues it, and a child narrows its parent's grant with a
rule placed before the parent's. No `most_specific` walk: "the deeper level replaces" would
change who may act under a policy written for first-match.

It is evaluated by `coqui-access-acl` in `Mode::FirstMatch` (the first applicable entry
decides every right; an allow grants the rights it names and refuses the rest), the policy's
default `mode`; another mode is the policy's `mode` key. A policy
compiles once, at `build`/`new`:

- one `RightsSchema`: every distinct action of every role is a right, every role an alias over
  its actions (names are prefixed so a role and an action of one name never collide);
- one allow `Entry` per rule, in rule order, its principal the rule's subject, its rights the
  role's alias.

A request compiles to the entries whose scope applies, kept in rule order: `*`, the
request's `resource` as an exact string, or (when the rule propagates) one of its
`ancestors`. The wanted right is the request's action; an action no role names is a right the
schema lacks, so it is denied. `ancestors` beyond `limits.ancestors` stay an error, never a denial.

Why `Mode::Ordered` does not do it alone: it decides each right by the first entry naming
it, so a rule whose role lacks the action does not stop a later rule from granting it.
