# Policies: the `policies` record

A setting is compared against the policy the person chose, never against AI6's opinion of it. A
policy is named data: rules per section, each a key, what it may hold (`equal`, `within`,
`one_of`, `at_least`, `at_most`, `subset_of`, `items_equal`, `required`, `absent`, `arms`, or `any`
to drop an inherited rule), what a value outside it asks for (`on_unmet`, `report` or `refuse`;
`report` when left out) and an optional `note` in the person's words. `at_least` and `at_most`
compare along the setting's declared rank: for a count, a size or a time limit a smaller value ranks
higher and a lifted bound (`none`) ranks lowest, so `at_least = "8"` holds for 8 or fewer, bounded.

A credential written as a value in the settings of a provider a record chose (a `secret_provider` record's, an
Operation's Source, a Theater's transport, an Agent's `handler_settings`, also a route's) is a fact of the default
policy, `records.inline_credentials`: the finding names the record and the setting (`agent.coder.handler_settings.api_key`),
never the text. What to do: save the record in Outer Office, which moves the text into a sealed secret, also out of the
older versions the history keeps ([Naming a stored secret](access.md#a-credential-typed-into-a-providers-settings)); the
record's page says which settings hold one. In a configuration file, store the text as a secret and write
`{ secret = "<name>" }` in its place. A setting
counts when its name says it holds a credential (`password`, `passphrase`, `secret`, `token`, `api_key`, `private_key`) and
is a text; a name that says it names a file, a variable or another secret (`_file`, `_path`, `_env`, `_name`, `_ref`,
`_var`) does not. One counts whatever its name is when the provider's schema marks it a secret, or when it is written with
the `inline` provider, which a record no longer takes. In a `secret_provider`
record one marked `x-sensitive` has the Station refuse the provider until the text is moved; any other works meanwhile.
A setting whose schema declares it by a reference (`$ref`) that leads nowhere is hidden as a credential is, since nothing
says it is none, and the finding says so after its name. It still reaches the provider. The provider's author mends it by
declaring what the reference names.

Three layers hold policies. The **install** ships the policies `default` (the lists and refusals AI6
makes, as rules, with their explanations as their notes), `attended` (the default plus
the choices for a person who wants to be asked: [what it changes](profiles.md)) and `open` (no rules), and the install's limits, empty as this repository ships it. The **system file**
is `policies.cfg` beside
`ai6.cfg` or `unex.cfg`, or the file the bootstrap key `policies_file` names; it holds only
`[limits.<section>]` tables, in any format a bootstrap file may be written in, and is read at start
and again when its modification time changes. The **record** is the `policies` record of the
Registry, a global singleton edited like the other families (`config.manage` on `config:policies`):
`use` names the policy in use (`default` when left out) and `policy.<name>` holds the person's own.

```toml
# policies (the Registry holds it as the one `policies` record)
use = "lab"

[policy.lab]
from = "default"                          # these rules over `default`'s, the later winning per key
description = "Our lab Stations"

[policy.lab.rules.station]
"peers.pin" = { expect = "equal", value = "false", note = "a PIN is a short secret" }
"peers.pin_attempts" = { expect = "any" }     # drops the inherited rule
```

Only `limits` bind: a rule a layer's limits hold with `on_unmet = "refuse"` fixes its key, and a
record that writes a rule there is refused naming the layer
(`policies.policy.lab.rules.station."peers.pin" is held by the system file's limits`). A `report`
limit, and every rule of a shipped policy, is a default the record replaces. A recorded policy named
like a shipped one replaces it; one that derives from its own name derives from the shipped one. A
`use` or `from` that names no policy, a loop of `from`, a section that names nothing, and a rule its
section's keys cannot hold are refused when the record is written.

A rule is written at a section: a record family (`station`, `unex`, `registry`, `roster`, `cables`,
`assistant`, `compartment`, `review`, `tls`, `operation`, `pool` and `theater`), one record of it
(`operation:G`) or one Station's copy (`operation:G@alpha`), a provider's own settings
(`provider:agent/acp`, `provider:agent/claude`, `provider:agent/codex`,
`provider:agent/antigravity`), the bootstrap files (`bootstrap`, `unex_bootstrap`), the plugin scan
(`plugin_scan`), Outer Office's settings (`oo`) or `facts`: what AI6 computes from several
settings, or from a setting and the machine (the secrets a Station reads from outside its secrets
directory, the Operations whose Missions reach the web, whether Moneypenny's allowance runs her on an
elevated Station). A fact that is a list is judged with `items_equal`; `default` expects none.
`default` holds the rules the lists of settings outside their defaults were made from.
A fact only a moment knows is judged when it comes: `facts.address.has_login`,
`facts.peer.*`, `facts.handler.clearance_unknown` (a handler whose provider was built before it
could be asked whether it holds a Run to the clearance) and `facts.charge.keeper_clearance`
(refused by `default`), `facts.charge.keeper_holds_elsewhere` (an Agent that keeps an Operation's charge at `00` without being posted to that Operation alone, reported by `default`), and `facts.runner.other_build`
([a runner of another build](theaters.md#the-field-runner), reported by `default`) and
`facts.route.ambient_login` ([a route with no account](credentials.md#routes) that runs on the login its
harness keeps for the Station's user, reported by `default`). A policy refuses either by `on_unmet =
"refuse"` at its key.

<!-- schema:record.policies:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `use` | `default` | **Policy in use.** The policy in use, shipped or one of `policy`. Default: `default`. |
| `policy` | none | **Policies.** The person's own policies, by name. One named like a shipped policy replaces it. |
<!-- schema:record.policies:end -->
