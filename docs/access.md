---
kind: tradecraft
topics: [access, sign-in, authenticator, authorizer]
summary: Who may sign in and what they may do, with authenticators, directories and authorizers.
---

# Access and sign-in

Who may do what is three questions, each a Guatiao provider kind from the shared
[coqui-access](https://boriken-dev.github.io/coqui-access/) crates:

| Question | Kind | Providers |
| --- | --- | --- |
| Are these credentials good? | Authenticator | `coqui_access_password` (passwords), `coqui_access_key` (bearer keys), `coqui_access_ldap`, `coqui_access_proxy` (a trusted reverse proxy), `coqui_access_mtls` (client certificates: Station certificates, or a CA's) |
| Who is this? | Directory | `coqui_access_password`, `coqui_access_key`, `coqui_access_ldap`, `coqui_access_mtls` |
| May they do this here? | Authorizer | `coqui_roles`, or the `access` record Universal Exports reads itself |

`password`, `key` and `mtls` can also manage their own accounts (the `Accounts` kind). The
providers are libraries: point `--plugin-path` at the directory that holds them.

## Providers

Each provider takes a JSON object; every key is optional.

| Provider | Config |
| --- | --- |
| `coqui_access_password` | `source`, `max_accounts`, `argon2` (`memory_kib`, `iterations`, `parallelism`), `max_password_bytes`, `record_limits` |
| `coqui_access_key` | `source`, `prefix` (default `ck_`), `key_hash` (`{ "algorithm": "sha256" }`, or `"argon2id"` with its costs beside it), `max_keys`, `record_limits` |
| `coqui_access_mtls` | `source`, `waiting`, `max_records`, `waiting_per_source`, `waiting_total`, `waiting_rerecord_secs`, `trust` (`pinned`, `ca`, `pinned-or-ca`), `ca_file`, `subject`, `san`, `ip_in_dns`, `account`, `max_chain`, `record_limits` |
| `coqui_access_ldap` | `url`, `start_tls`, `ca_file`, `base`, `bind`, `bind_password`, `user_filter`, `name_attribute`, `group_attribute`, `group_filter`, `group_base`, `nested_groups`, `timeout_seconds`, `cache` |
| `coqui_access_proxy` | `trusted`, `user_header`, `certificate_header`, `certificate_encoding` (`pem-url`, `der-base64`, `xfcc`, `auto`), `subject_header`, `account`, `max_certificate_bytes` |
| `coqui_access_totp` | built into the gateway, over the Registry; `issuer`, `algorithm`, `digits`, `period`, `skew`, `recovery_codes`, `enrol_seconds`, `max_records`, `lockout_after`, `lockout_seconds`, `lockout_longest_seconds` ([a second step](#a-second-step)) |
| `coqui_roles` | `scope_kinds`, `roles`, `rules`, `limits` |

In a provider's configuration a bound such as `max_chain` or one of `record_limits` is a count or
`none` (no bound); `null` is a key that was not given and reads the default. A duration is `30`,
`30s` or `250ms`.

`source` says where records live: `{ "file": { "path": "accounts.toml", "format": "toml" } }`,
`format` being `toml` or `json`. With no `source` they live in memory and are gone at exit.

Universal Exports keeps what its Directory and Authorizer answer for a few seconds, to absorb
bursts: a person found or an action granted 5 s, "no such person" or a denial 1 s, at most
10 000 of each (the `unex` record's `access_cache_ttl`, `access_cache_negative_ttl` and
`access_cache_entries`, [Configuration](records.md#the-unex-record); `0` turns one off). A removed account or a withdrawn
grant can pass for up to the first; passwords and keys are always checked at the provider (a personal key's scopes and its person's grants, at every use).
A longer lifetime is reported at start.

### Credentials in a provider's configuration

A field that holds a credential, such as the LDAP provider's `bind_password`, takes a secret
reference instead of the value, so the shared configuration holds none:

```toml
directory = "coqui_access_ldap"
secret_fields = ["bind_password"]        # fields besides those a provider's schema marks sensitive
directory_config = { url = "ldaps://dc.example", bind = "cn=svc", bind_password = { provider = "file", key = "/run/secrets/ldap-bind" } }
```

The reference is `{ provider = "file", key = "..." }` (also `env`, and any loaded secret provider) or
`{ secret = "name" }` for a `[secret.<name>]`. The gateway reads it when it builds the provider and
holds the value in memory only, wiped as it is handed over; it never writes it back. A secret kept
in the Registry is sealed to Stations and the gateway is none, so name another provider. Which fields
are credentials is the provider's own schema (a field it marks `x-sensitive` or `writeOnly`) and the `unex` record's
`secret_fields`; no name is assumed, so a field neither names is read as written. A literal in such a
field still works and is reported, with the reference named as the fix.

Wherever the `unex` record is shown (`GET /v1/user/roster/unex`, so `ai6ctl` and Outer Office) a credential
literal in `secret_fields` reads `<redacted>` and a reference is shown as it is. A record read and written
back keeps the stored literal where it sends `<redacted>`. The same holds for every record that holds a
provider's settings (a secret provider, a Source, a Theater's transport, an Agent's handler, a pool's
account): what the provider's schema marks a secret (`x-sensitive` or `writeOnly`, on the setting or on what an
optional one wraps) is never read back, in the entries of a list
too, and of a provider no host reports no text is. The stored literal is kept at its own place: in a list by
its position, while the list is as long as it was and at most one entry was changed. A list changed further
is refused where it sends `<redacted>`: write its credentials again.

A stored credential is kept only while the rest of the same provider's settings stays where it was. A write
that sends `<redacted>` there may change numbers and durations. When it also changes, adds or removes a
text, a switch, a list or a table, or names another provider or account kind, the whole write is refused and
nothing is stored. A port is part of an address, so it
counts too: a number whose name, or the name of a table it sits in, ends in the word `port` or `ports`
(`port`, `ldap_port`, `smtpPort`, `ports`). The answer names the credential's field and the changed ones; type
the credential again, or put the field back. The same applies to a pool account whose credential the gateway
moved to a secret and shows as that secret's reference. A list is one setting, so a change inside it
counts.

A credential's own setting is not among the compared ones (what the provider's schema marks, or, of a provider
no host reports, a setting whose name says it holds one), so a write that keeps one credential and types another is
answered alike whatever is typed. A setting held back though its name says nothing of a credential counts as changed
when typed. An apply and its dry run report a record that types a credential beside one it keeps as `changed`
whatever it types, and a dry run gives it no revision.

Some settings beside a provider's own say where it is reached, and count as well: an Operation's `workspace.source`
beside `workspace.settings`, and an Agent's `env` beside `handler_settings`. An Agent with routes gives its own
`handler_settings` to each route that brings none, so a new route, another handler on one, or another `env` there counts
too, and so does the Agent it `extends`. Every read of such an Agent shows `<redacted>` for what the schema of any of
those handlers marks. An Operation under another takes its
safe house settings, so a write of it that takes an inherited credential to a `workspace.source`, safe house or setting
of its own is refused too: type the credential in its own `workspace.settings`.

### Naming a stored secret

A record that names a stored secret has its value sent somewhere: to an account's address, to a Run, to a secret
provider. So writing the name needs `config.manage` on `config:secret`, besides the right to the record it is written in.
That holds for every form (`{ secret = "<name>" }`, `{ provider = "...", key = "..." }`, a `secrets` list, an account's
`secret`, and an account that names none and so reads the secret of its own name), every family, and every way in: the
Roster page, `ai6ctl` (`apply`, `edit`, `set`, `restore`), Moneypenny's proposals and the sign-in policy.

- A name that stood at the same place of the stored record needs nothing more, so a person who may edit a pool but not
  the secrets still changes its title, a priority or a duration.
- Beside a name that stays, a change of where the value goes needs the right too: the account's provider, kind, address
  or any other setting but a number or a duration, the pool's `handler`, a route's handler or `env`, a loadout's `env`,
  `mcp`, `overlays`, `sandbox` and `operation`, an overlay's `source`, `path` and `hooks`, and its `pin` where a loadout names it. An Agent that `extends` another is judged with
  what it takes from it, an Operation with what it takes from the ones above it.
- Where a secret provider asks needs the right as well, whether or not its record names a secret: its `provider`, its
  address, whom it expects there, its paths and accounts, and `ask_this_machine`
  ([which settings](credentials.md#secret-providers)). A new one needs it, and so does taking away a Station's own record
  where the global one asks elsewhere. Its numbers and switches do not.
- Where a secret goes may be said by another record than the one that names it. So a write or a removal of that one needs
  the right too when it changes the answer: an Agent (or its aliases) for every Agent that extends it, at any depth; the
  `handler`, `login_command` and accounts' addresses of a pool for the Agents that draw from it; an Operation's
  `workspace` for those under it; an MCP server, an overlay or a sandbox for the loadouts that name it, a Station's own
  record in place of the global one too. The credentials those Agents and Operations hold as values count as well. The
  answer names the other record and its secret to a person who may read that family, and else says only that, for
  example, an Agent which extends this one is sent a secret.
- The environment variable a Source reads its token from (a setting its provider's schema marks `x-secret-name`) is a
  secret's name too, with the settings that schema marks as a destination. The provider's own variable at its own address
  needs nothing. Of a provider no Station describes, every change needs the right.
- Some settings say where credentials go that the record does not name: a login a pool gives, or all that a Run holds.
  These need the right as well: a variable of an Agent's or a loadout's `env` that says where requests go (an endpoint, a
  proxy, a trusted certificate), an Operation's `overlays`, and a Theater's `access`, `egress` and `runner`. Titles,
  labels, waits and every other variable need nothing.
- The gateway notes in an Agent's or a loadout's `reviewed_env` which of those variables a person with the right has
  saved; what a write says there itself counts for nothing. A Station holds back a harness's own login or token beside one
  that is not noted, whether a pool gives it or the harness keeps it itself, and the secrets of a loadout that a Mission
  joins with a loadout that sets one: the Run says which variable of which record, and Overview lists the record
  (`environment_unreviewed`). A person with the right saves it once, as it is. The key of a gateway goes to the address its
  account names, so its Runs are not held back; the reviews such an Agent does are, since a review signs in as its harness
  does by itself. A Station whose records are files on its own host holds nothing back. A Station's own loadout has the
  note for each variable that says what the global one, saved with the right, says.
- Overview also lists what was stored before a person with the right was asked, and holds nothing back
  (`destination_unreviewed`): an Operation with a Source that reads another variable than its provider's own or goes to
  another address, or with `overlays`; an overlay an Operation uses; a Theater with an `access`, `egress` or `runner` of
  its own; and a loadout with secrets and such a variable. A person with the right saves each once, as it is.
- A Source whose provider no Station describes is listed too (`source_undescribed`): whether it names a secret, and where
  that goes, is not known. It holds nothing back, saving it does not end it, and Overview does not say that all is clear
  meanwhile. It ends when a Station that has the provider is connected, or the Source is taken out.
- A save by a person with the right approves all of these places in the record, also those it does not change. The save
  waits and names the ones nobody with the right had saved, with the value of each that is no secret (an address, a
  Source), and says when a place differs from what was approved last. A login in an address, a header and a value of a
  record the person may not read are left out. Outer Office shows them with **Save and approve**, `ai6ctl` asks, and
  Moneypenny's card lists them.
- A yes counts for what was shown. The answer that waits gives a digest of the places and their values (`approves`), and
  the request that confirms gives it back; when something else stands there by then, or the digest is missing, the save
  waits again with the new text. The digest is keyed with a key that only the gateways hold, so it does not tell whether a
  guess at a value it left out is right. `ai6ctl --yes` answers the digest of the lines it printed.
- The answer to a confirmed save names each place it approved, and so does one audit record (`roster.approve`, on
  `config:secret`), which has the names and no values. A number or a switch beside a place, such as a port, is part of what
  was approved.
- Without the right the answer is `403`, starts with the place, and names the secret and the right. It is the same
  whether or not there is such a secret, and is audited (`roster.refused`). Taking a name away needs no right.
- Outer Office offers the names of the stored secrets only to a person who may write them there.

A credential the gateway moved out of an account pool ([Account pools](credentials.md#account-pools)) or a provider's
settings ([below](#a-credential-typed-into-a-providers-settings)) belongs to the record and setting it came from, and a Station gives it to nothing else on the name alone. When a person with the right
names it somewhere else, the gateway adds that place to `named_by` in the secret's record, and the Station gives it there
too. A record that already named one elsewhere gets no value until a person with the right saves that record once; until
then its Runs say that the secret was moved out of another record.

### A credential typed into a provider's settings

A credential typed into the settings of a `[secret_provider.<name>]`, of an Operation's Source, of a Theater's transport or
of an Agent's handler (`handler_settings`, also a route's) is never stored in the record, as one typed into an account of a
pool is not. The gateway asks a Station that holds the `global` scope's key to put the value in the sealed Registry, stores
`{ secret = "<family>.<key>.<setting>.<8 hex>" }` in its place (`operation.G.sources.board.token.0badc0de`), and makes the
`[secret.<name>]` record that says where it came from. The answer lists what moved under `sealed`, and `dry_run` says what would.

- The write needs `config.manage` on `config:secrets` and on `config:secret`, besides the right to the record: `403` names
  the one missing. With no Station to ask it is `422`. Nothing is stored either way; a reference typed in the credential's
  place needs no Station.
- What the provider's schema marks a secret is one, and a key the schema declares and does not mark is none. A key it does
  not declare, as in an open table (`handler_settings.env.OPENAI_API_KEY` of an `acp` Agent), is one when its name says so
  (`password`, `token`, `api_key`), and so is any setting of a provider no host reports. The rest is stored as typed: name
  a stored secret for any other.
- No setting of a record takes a secret of the `inline` provider (`{ provider = "inline", value = "…" }`), which would keep
  its text in the record: the save is refused, and so are an apply and an assistant's proposal, and `ai6 config check` calls
  it an error. Type the text itself, or name a stored secret. A record that holds one from before works as it did; its text
  is shown as `<redacted>`, and the policy's finding names the setting. `ai6.cfg` and the other files of a host still take it.
- No `[secret_provider.<name>]` record is an instance of `inline` either. One stored before works as it did, and the text a
  reference holds as its `value` is shown as `<redacted>` whichever provider the reference names.
- `<redacted>` sent back keeps the text that is stored. A setting that is hidden because its schema's reference leads nowhere
  has to be typed again when the same write changes a setting the schema marks as a destination, or the provider: that text
  may be a credential.
- A credential stored in the record by an earlier build moves with the next write of the record. The versions the
  history keeps then show `<redacted>` in its place too, and the store holds no copy of it.
- When a write replaces the credential or the record is removed, the secret is retired, and its value is removed once no
  record names it.
- An older version put back names the secret it named then, which is live again with it. Where that value was removed since,
  the save is refused and says to type the credential again. A version from before the credential was sealed shows
  `<redacted>`, and putting it back keeps the credential the record has now; in an Agent's route, which has no name to find
  its credential by, that is refused.
- A save that waits for a yes seals nothing until the yes. An assistant's proposal is kept while it waits, so one that types
  a credential is not made, and her conversation log keeps the call without it: it names a stored secret, or the person
  types the credential in the record's own form. A credential written in a message to her stays in that log.
- An Operation's safe house and the settings of a provider that makes Theaters take no reference, so a credential typed there
  stays in the record and is shown as `<redacted>`.

The Station reads such a secret as it builds the provider, and gives it to the record it came from (an Agent's also to the
Agents that extend it with the same handler), and to another place as [Naming a stored secret](#naming-a-stored-secret)
says. A stored secret of another name works in the same places: `token = { secret = "board" }`. A Theater's transport that
is already open keeps the value it was opened with until the Theater's record changes or the Station starts again. In a
project's own `.ai6/` files a reference is not read.

## Several sign-in providers

The `unex` record's `authenticators` is an ordered list; each entry is a provider and its
configuration, which is checked against that provider's own schema when the gateway starts:

```toml
authenticators = [
  { provider = "coqui_access_system" },
  { provider = "coqui_access_key", config = { source = { file = { path = "keys.toml", format = "toml" } } } },
]
```

Each credential goes to the provider that claims it, not to all of them:

- A **bearer key**, sent as `Authorization: Bearer ck_...`, goes to the key provider (the one that
  takes keys). A key is never accepted on the sign-in page, and the page does not offer it.
- A **name and a password** go to the other providers in list order. A provider answers
  `Unknown` for a credential that is not its to judge, and the next is asked; `Invalid` means it
  is its own and refused, and no later provider is asked.
- A **proxy assertion** (`proxy_user_header`) is read by the gateway and resolved in the
  directory, as before.

A principal keeps its provider's namespace: `person:` and `group:` rules bind what the people's
directory says, `account:` what the key provider's accounts say, so a rule names each explicitly.
The `directory` and the authorizer stay one each. Several providers are ordinary configuration,
no wider a grant: each answers only for its own credentials and grants nothing, since the access
policy decides what a principal may do. Adding one is stored without a confirmation. Take the
key provider away and keys stop working at the next start, while people go on signing in.

`accounts`, when unset, is the first listed provider that offers accounts, so the account
routes work on the key provider when the people's provider (`coqui_access_system`) keeps none.

## The host's own accounts

`coqui_access_system` signs people in with the accounts of the machine the gateway runs on. It is
what a loopback gateway with no way in named uses. On Linux and macOS it asks PAM, under the service
`pam_service` names (`coqui-access`), which needs a file in `/etc/pam.d` with two kinds of line:

```text
# /etc/pam.d/coqui-access on Fedora
auth     include  system-auth
account  include  system-auth
```

On Debian and Ubuntu the lines are `@include common-auth` and `@include common-account`. The `auth`
line checks a password. The `account` line says whether the account may sign in at all, and every
lookup of a person asks it, whatever way they signed in: an expired account, or one the service's
rules do not admit, is not found.

- **Without the file, or without an `account` line in it,** the provider is left out: the gateway
  serves, its start and its `degraded` list say which file lacks what, and nobody is looked up in the
  host's accounts. Put the file right and start the gateway again.
- **A first start on a host with no `coqui-access` file** checks under the host's `login` or
  `system-auth` service where it has one, and says so.
- **A gateway that is not root** is told by `pam_unix` about its own account only, so to sign in
  other accounts it runs as root. `pam_sss` answers it about any account.
- **With SSSD,** a disabled account of the directory is refused when the domain's `access_provider`
  is `ad`, with the service listed in `ad_gpo_map_permit`, and not by `simple` or `permit`.
- **`account_check = "off"`**, in the provider's settings for both the authenticator and the
  directory (`directory_config`), looks accounts up without asking PAM: it finds expired and
  disabled ones too.

The [provider's own page](https://github.com/Boriken-Dev/coqui-access/tree/main/providers/access/system)
has its other settings, and what Linux-PAM before 1.7.2 does with `pam_faillock` on an `account`
line.

## API keys

A key lets automation act without a password and without the hour a sign-in lasts. Two kinds
share the key provider:

- A **service account** is an account of the key provider (`ai6ctl accounts create NAME`, which
  needs `account.manage` at `config:accounts`) with a key of its own. It is the `account:NAME`
  principal and has the grants rules give that name or its groups. Use it for work that should
  not be tied to a person.
- A **personal key** acts as the person who made it, narrowed to the scopes named at creation.
  A person makes, lists and revokes their own, signed in with a token, not with another key.

```bash
ai6ctl keys create --scope config.manage@config:plugin --expires 30d --name deploy > ~/.ai6-key
ai6ctl keys create --scope mission.read@operation:G --output key.txt   # a new file only you can open
ai6ctl keys list            # name, scopes, created, expires, last used; never a value
ai6ctl keys revoke KEY_ID
```

The routes are `POST`, `GET` and `DELETE /v1/user/keys`. A key's value is shown once, in the
answer that creates it (printed alone on standard output, or written to a file only its owner can
read), and is in no log, audit record or error.

What a personal key may do is the person's own grants **and** its scopes, each `ACTION@SCOPE`
(`config.manage@config:plugin`; an Operation scope covers the Operations under it). A scope the
person does not hold now is refused when the key is made, a key needs at least one scope, and
the check is made again at every use: a grant the person loses the key loses too, and a person
removed from the directory takes their keys with them. A key never changes the access policy or
acts as a chief, and it cannot make keys or drive Moneypenny: a key that tries answers 403, "an API key cannot do this; sign in with a password or a sign-in token". A compartment adds nothing to it.
A personal key with `assistant.external@config:assistant` can call AI6's tools at `POST /v1/mcp`.
The gateway checks both the person's current grant and the key's scope. Every key and session
token for that person shares the Registry's per-person request ceiling. See
[An assistant outside AI6](assistant.md#an-assistant-outside-ai6).

A key lasts `key_ttl` seconds unless its maker says otherwise (`--expires`): the default is 90
days, `never` (or `key_ttl = 0`, which is reported) lasts until revoked. The listing shows
when each key was last used, to the precision of the access cache's lifetime. Revoking removes the
key at once: the next request with it is refused. An administrator holding `account.manage` at
`config:accounts` lists everyone's keys (`ai6ctl keys list --all`) and revokes any; another person
cannot see or revoke yours. Every use that changes something is audited under the person and the
key (`ID via key KEYID`).

Outer Office shows the person's keys in the **API keys** tab of their account page (`#/profile`), with the
same make, list and revoke.

## People by name

An audit record, an access rule and a page name a person by the ID their directory gave them (a
user ID, a directory SID), which is no way to tell who it is. The gateway keeps what the directory
said of each person who signs in (the account name, the name to show and the groups) in the Registry,
under `principals`, and names them where it shows an ID:

- `GET /v1/user/audit` carries `actor_name` beside `actor` for a person it has seen sign in.
  `?action=PREFIX` keeps only the records whose action starts with it (`run.context` for what was
  read of a Run's transcript, `internal.read` for what was read through a Station's API), before
  the page is cut; it searches the newest records the log keeps for one page. `ai6ctl audit list
  [--operation ID | --station ID] [--action PREFIX] [--limit N]` prints it. The reads it shows are
  the gateway's, by person (`run.context.read`, `assistant.log.read`, `assistant.context.read`, and
  a Run's attach and detach), and a Station API's, by the API (`internal.read`): the API's bearer
  token is shared, so the actor of an `internal.read` is `station-api`, not a person, and the
  person-level trail is the gateway's.
- `POST /v1/user/principals` with `{"ids": [...]}` answers the people among the IDs it has seen. A
  person is always named to themself; to name others it needs `access.read`, or `audit.read` on an
  Operation.
- `GET /v1/user/principals?q=` finds people and groups whose name, account name or ID holds every
  word of `q`, for the rule picker; it needs `access.read`.
- `GET /v1/user/principals/{subject}` says who one person is: `person:ID` for someone it has seen,
  `account:NAME` for an account it keeps. It asks the directory at that moment and answers `name`, `label`,
  `groups` and, where there is one, `display_name`, `first_name`, `last_name`, `email` and `last_seen`; a
  field nobody gave is left out. The first and last name are the directory's `givenName` and `sn`, when its
  access provider hands them over. A person the directory no longer has is answered as they were last seen.
  Outer Office's person page shows it.
- An **email address** is in that answer alone and is not kept. The person themself, `access.read` and
  `account.manage` read it. With `audit.read` on an Operation the same person is answered without `email`,
  and nothing says that there is one. Anyone else gets `403`; an account needs `account.manage`, or to be
  the reader's own.
- A page's classification bar says "for you" to its owner and names the owner to anyone it is shared
  with.

The name is for display only and decides nothing. A person never seen has no record: their ID is shown
as it is. A record is written when the person is first seen, when their name or groups change, and
otherwise at most once in `[registry.limits.principals] refresh` (300 s by default); the other limits of
that table bound the people kept, a record and a name.

## The access policy

The `access` record of the configuration provider binds people to roles at a scope (Outer Office's Access page edits it; an `access` document, in any format, is its import and export form). A scope is `*` or `station:<id>`,
`operation:<id>`, `theater:<id>`, `config:roster` (the roster every Station reads),
`config:assistant` (Moneypenny's repositories), `config:memory` (the global
[memory](reports.md#knowledge)), `config:access` (the global policy) or
`config:accounts` (the accounts) or `config:<family>` (a [configuration family](configuration-providers.md#families) such as `config:charge`); the
first rule that matches decides, and no match denies. The actions Universal Exports checks
are `access.manage`, `access.read`, `account.manage`, `agent.configure`, `agent.read`, `approval.class`, `approval.decide`,
`assistant.external`, `assistant.memory.admin`, `assistant.own_agent`, `audit.read`,
`cable.read`, `cable.send`, `charge.converse`, `issue.comment`, `issue.create`, `issue.link`, `issue.update`,
`memory.write`, `mission.control`, `mission.create`, `mission.delete`, `mission.read`,
`mission.control`, `mission.create`, `mission.read`, `mission.review`, `mission.verify`,
`config.manage`, `config.read`, `plugin.manage`, `pool.manage`, `pool.read`,
`roster.manage`, `roster.read`, `run.context`, `run.delete`, `run.input`, `run.read`,
`secret.provide`, `secret.reveal`, `station.configure`, `station.enroll`, `station.host`, `station.host.grant` and `station.read`. `station.host` and `station.host.grant` (at `station:<id>`, held by the chief and seeded in no other role) let a person reach a Station host through its Bohío node and make the grants that say how; `approval.decide` there decides a request to repair one ([The Station's Bohío node](bohio-node.md#the-stations-bohio-node)). `run.context` reads what an agent was given and did
in a Run ([Run context](missions.md#run-context)): on an Operation its Missions'
Runs, and with `audit.read` on `config:assistant` another person's conversations with
Moneypenny ([her conversation log](assistant.md#her-conversation-log)); an API key reads even its own
person's conversations only with a scope that covers it on `config:assistant`; seeing a Run
(`run.read`, `mission.read`) does not grant it. `roster.read` and `roster.manage` at `config:roster` list and edit the
roster's Operations, Agents, roles and covers ([Changing the configuration of running
Stations](operations.md#changing-the-configuration-of-running-stations)); `audit.read` there
shows those edits and the refused ones. `pool.read` shows the [account pools](credentials.md#account-pools) an Operation
may draw from, never a credential; `pool.manage` lifts an account's limit and changes which Stations hold a
login or forgets it ([Logins kept in the Registry](credentials.md#logins-kept-in-the-registry)). `mission.control`
(cancel, retry, resume and interrupt a Mission; a retake of a failed Mission takes `mission.create` instead) is separate from `run.input`: typing into
a Run does not grant stopping it. `approval.decide` signs or refuses an Agent's request
for [green ink](missions.md#green-ink) and `approval.class` manages class authorisations;
neither comes with `mission.create` or `mission.control`. `mission.review` decides over a
Mission's [review](review.md) panel, with a reason, and lets a brief name a review policy, which
may ask for less of one. `charge.converse` attaches a person to a [charge's live Run](charges.md#attaching-to-a-charges-run), at `operation:<id>`, `station:<id>` or `config:charge` (M's), to read it, type into it and answer it; it is in no seeded role. `mission.verify` gives a [verdict](missions.md#checking-an-outcome) on a Mission's
outcome, which counts on its Agent's scorecard and settles a held Mission; it does not come with
`mission.control`. `mission.delete` and `run.delete` delete a settled Mission or Run with everything kept by it ([Deleting Missions and Runs](missions.md#deleting-missions-and-runs)); each is audited, comes with `mission.control` in no role, and is seeded only on `controller` (and held by the chief). `secret.provide` and `secret.reveal` at `operation:<id>` let a person answer an Agent's request for a secret there, and take a value an Agent shows (see [Prompt keys and device keys](credentials.md#secret-providers)); the gateway certifies a person's device only for one who holds either on some Operation. They are seeded only on `controller` (and held by the chief), and the default cap withholds them from an Operation's own roles. The purpose `secret-frontends` that lets the gateway certify those devices is new: a Station or gateway built before it reads a requester certificate that carries it as unknown and refuses it, and with it every secret request the gateway signs, so upgrade them all before adding the purpose to the certificate of an existing requester key.  `cable.send` and `cable.read` on
`operation:<id>` are what [Moneypenny](assistant.md#cables) may do with Cables there for
the person: send and reply, and read what is sent to her. The Station's `cables` record still
has to let her Agent do it. A person reads and changes [Moneypenny's memory of
them](assistant.md#your-memory-in-the-app) with no action at all, and nobody else's;
`plugin.manage` on `config:plugin` approves a provider library a Station found and did not load
(it decides what code that Station runs, so [it is held by the chief](provider-libraries.md#approving-a-library-from-outer-office)
until a role is given it); `assistant.memory.admin` on `config:assistant` lets an administrator read anyone's, each read
audited `memory.read`, and change none. `assistant.own_agent` on `config:assistant` lets a person
[link their own agent](assistant.md#your-own-agent), and every seeded role holds it; each connect of a relay asks again, so a person
who loses it is refused on the next one, and a deployment that removes it from every role turns the feature off.
The same action asks for a code, confirms a pending link, and mints the token a browser page hands an agent a
browser provider offers; a page token stops working at its next call once its person loses it.
`assistant.external` on `config:assistant` lets an [assistant outside AI6](assistant.md#an-assistant-outside-ai6) act for a person at
`/v1/mcp` with a personal key that carries it or a session token the person makes. Every seeded role holds it.
The gateway rechecks the grant on each request and refuses a credential when the grant is lost.
Listing and revoking one's own agent links needs no action, so a person can still cut a link off. A tool of an own
agent takes only what the person already holds on the route it calls: the action gives no right over anything else,
and every change the agent proposes still waits for the person's Confirm. `memory.write` on `operation:<id>` changes that
Operation's [memory](reports.md#knowledge) and decides its Agents' proposals, and on `config:memory` the
global one; reading an Operation's memory takes `mission.read` there.

A rule on an Operation reaches the Operations under it: Universal Exports names a request's
ancestors (the Operation's parent, then its parent's, nearest first, from the Stations'
check-ins), and a rule whose scope is one of them matches as well, unless it sets
`propagate = false`. The first match still decides, so a child is narrowed by a rule placed
before its parent's. An Operation no Station has reported has no ancestors, so only rules on
it and on `*` apply. A person sees an ancestor Operation only with `mission.read` on it; one
they cannot read is never named, and its subordinates stand at the top of their board.
`[limits] ancestors` (a number or `"none"`, default 64) bounds the ancestry a request may
carry; more is an error, not a denial.

```toml
[role.viewer]
actions = ["mission.read", "run.read"]

[role.memory-admin]
actions = ["assistant.memory.admin"]

[[rule]]
subject = "group:field"
scope = "operation:G"
role = "viewer"

[[rule]]
subject = "group:security"
scope = "config:assistant"
role = "memory-admin"
```

### Subject names

A group name matches without regard to case, and may hold inner spaces: `group:Domain Users` matches
the group a directory lists as `Domain Users` and the one an operating-system account service
such as SSSD reports as `domain users`. A group that differs in anything but case does not match.
`account:` and `person:` names match exactly. A subject with leading or trailing whitespace
(`group: staff`) is refused, not trimmed: a rule in an Operation's record is skipped and listed
as an orphan naming the `subject` and its rule, and a rule in the global policy or a chief entry
(`chief`, `[unex.access] chief`) fails to load naming the field and the entry.

### Everyone who is signed in

The subject `any:signed-in` matches every person a sign-in, a key or a certificate resolved, whatever
groups they are in, and nobody else: a caller with no sign-in reaches the policy with an empty
person ID, which it never matches (a route that needs a sign-in answers such a caller `401` before it asks the
policy anything). Nothing binds it by default; a deployment that wants every signed-in person to
read a scope names it:

```toml
[[rule]]
subject = "any:signed-in"
scope = "operation:G"
role = "viewer"
```

An Active Directory sign-in token carries Everyone and Authenticated Users as SIDs, not as groups,
so no `group:` rule can name them; `any:signed-in` covers them for every way in. The directory
provider (`coqui_access_ldap`) does list a person's primary group, read from `primaryGroupID`
and found by SID under `group_base`, so `group:Domain Users` matches an AD person without a
`memberOf` entry for it. The system provider (`coqui_access_system`) lists the groups the host
reports, which SSSD gives in lowercase; the same rule matches those too. A primary group that cannot be found adds nothing, and the person keeps
the groups they have. The first match still decides, so place a rule for `any:signed-in` after
narrower ones it should not override.

## The sign-in policy

Which methods a sign-in may use, from where it is made, and what it still needs, is decided by a
`coqui_sign_in_policy` provider, the [sign-in policy](https://boriken-dev.github.io/coqui-access/sign-in/)
of coqui-access. The `unex` record's `sign_in_policy` names it: a `provider` (default
`coqui_signin_rules`, ordered rules) and its `config`, checked against the provider's own schema when
the gateway starts, and again whenever the record changes.

```toml
# unex.toml. From the office network a password or a proxy-asserted identity; from anywhere else, and when the
# address is not known, the proxy-asserted identity alone.

[[sign_in_policy.config.rule]]
networks = ["10.0.0.0/8"]
allow = [["password"], ["proxy"]]

[[sign_in_policy.config.rule]]
allow = [["proxy"]]
```

The methods this gateway meets are `password` (a name and a secret in the login body), `proxy`
(the identity the reverse proxy asserts), `negotiate` ([a Kerberos ticket](#single-sign-on-kerberos)),
`passkey` ([a passkey](#passkeys)), and the codes of [a second step](#a-second-step). A rule may name `networks`, `clients`, `services` and
`subjects`, and list the `providers` that may be asked for a method, by the ID each is listed under in
`authenticators`. Order is the operator's tool: the strictest rule goes last, where an address that is
not known falls.

With no `sign_in_policy` nothing changes: each configured method alone is enough, from anywhere
(`password` while a sign-in provider that takes a name and a password is listed, `proxy` with
`proxy_user_header`, `negotiate` while a provider that takes tickets is listed, `passkey` with
`[passkey] enabled`).

What is decided, and where:

- `GET /v1/auth/methods` answers the policy's offer for its own request: its address (see
  [Behind a reverse proxy](#behind-a-reverse-proxy)), and its client, a `browser` when the request
  names an origin or carries the `Sec-Fetch-Mode` or `Sec-Fetch-Site` a browser adds (a browser
  sends no origin on a same-origin GET) and an `api` client otherwise. Outer Office's desktop
  builds reach the gateway the same way an API client does, so a rule for the `app` client never
  matches here. **A `clients` condition is advice about what to offer, never a barrier:** the
  caller says which kind it is, and a caller holding a credential can present either, so a rule
  must not rely on `clients` alone to refuse a method.
- `POST /v1/auth/login` decides the method it was given before anything else: a method the policy does
  not offer from here is answered `403`, no sign-in provider is asked and no try is counted against the
  address or the name. Only the providers the offer lists are asked, in its order. A valid factor is
  decided again with the person it named. A complete sign-in is issued; one the policy offers more
  steps to waits for them (`202`, [a second step](#a-second-step)); anything else is answered as a
  wrong password is.
  A login refused by a check of the request itself is journaled, one line naming the check (the origin
  is missing or is not the public origin, the forwarded protocol is not `https`, the proxy secret does not
  match, the proxy identity header is unusable, the directory has no such person), and never the secret
  or any header's value; the caller is told only `request is not authorized` or `authentication is required`.
- A sign-in keeps the steps it passed. `POST /v1/auth/resume` and `POST /v1/auth/renew` decide again,
  with the person as the directory has them now, the policy now in force and the address of this
  request, and a sign-in the policy no longer completes ends: `401`. A token a Station issued for a
  person is marked as that, is not decided here and gets no page cookie from a renewal. A sign-in
  record that holds no steps and is not a Station's is not complete: after an upgrade each existing
  sign-in signs in once more.
- A page's viewer, named from the request by the page authenticator, is decided as the method
  `certificate` (a certificate the gateway's own TLS proved) or `proxy`, for the service `pages`. A
  viewer the policy refuses may still hold a page cookie, which is decided for `pages` the same way
  by the steps its sign-in passed, so a rule for `services = ["pages"]` holds for cookies minted by a
  login, a renewal or a page hand-off too.
- The built-in proxy identity has no provider ID, so a `providers` condition never matches its
  step; list `providers` only on rules for the methods a named provider answers. A policy listing a
  provider no sign-in provider is configured under is refused.

**Bearer API keys are outside the policy.** A key is scoped and revocable, is never a page sign-in, and
is checked at the provider at every use. A policy never offers `key`, and none refuses one.

A policy is edited in the `unex` record, or through a route:

| Route | Needs |
| --- | --- |
| `GET /v1/user/access/sign-in` | `access.read` at `config:access` |
| `PUT`, `DELETE /v1/user/access/sign-in` | `access.manage` at `config:access`, the revision read, in `If-Match` |

`PUT` takes `{ "provider"?, "config"? }`. A policy that does not build is refused (`400`) before it is
stored, and one that builds is stored in the `unex` record and put in force on this gateway at once;
other gateways on the same database take it at their next poll. Every change, and every refusal, is
audited (`access.sign_in.update`, `.remove`, `.refused`).

**A policy that offers no sign-in is accepted.** An empty rule list offers nothing to anyone: the
gateway starts, says so plainly (`no sign-in is offered; API keys still work`), and everyone who is
not already signed in is refused. That refuses more, not less, so it is not reported.
The way back is a key: `ai6ctl access sign-in` with a key whose person holds `access.manage` at
`config:access` reads and changes the policy, since keys are outside it (`--revision` sends the one
`show` printed, so a change since is refused). With no key provider configured nothing is left but
an edit to the database's `unex` record, and the start notice and the route say so.

A policy the gateway cannot build (its provider library missing, a bad configuration, a listed
provider that is not configured), whether at start or when the stored record changes, fails
closed: at start the gateway refuses to run, and when the record changes under a running gateway
it offers nothing, keys still work, the reason is logged and `GET /v1/user/access/sign-in` shows it
as `invalid`; the older policy is never kept. Every gateway reads the stored record again under
the lock a route's change holds, so a poll cannot put an older policy over a newer one. A route
change is audited before it is stored.

## Which ways in, from where

A deployment says in one policy which ways in it allows, from which networks, and where a second
step is asked. This one lets people in from the office with a password or the identity the reverse
proxy asserts, asks administrators for a one-time code after the password, and from anywhere else
accepts the proxy's identity alone:

```toml
# unex.toml. `proxy` is what the gateway calls a certificate its reverse proxy has checked.
authenticators = [
  { provider = "coqui_access_system" },
  { provider = "coqui_access_totp", config = { issuer = "Example" } },
]

[[sign_in_policy.config.rule]]
networks = ["10.0.0.0/8"]
subjects = ["group:admins"]
allow = [["password", "totp"], ["password", "recovery_code"], ["proxy"]]

[[sign_in_policy.config.rule]]
networks = ["10.0.0.0/8"]
allow = [["password"], ["proxy"]]

[[sign_in_policy.config.rule]]
allow = [["proxy"]]

# A signed-in person may set up or replace their own code app.
[[sign_in_policy.config.rule]]
purposes = ["enrol"]
allow = [["password"], ["proxy"]]

# A sign-in waiting for a code the person has none of yet may set one up, from the office only.
[[sign_in_policy.config.rule]]
purposes = ["enrol_first"]
networks = ["10.0.0.0/8"]
allow = [["password"]]
```

To grow it, add a rule above the others: a `subjects` condition narrows it to a group, `networks`
and `clients` to where it is made, `providers` to who may be asked, and each chain in `allow`
lists the methods that must all succeed for one person. Rules are walked in order and the
strictest goes last, where an address that is not known falls. A rule for `enrol` or `enrol_first`
is written out, since `purposes` defaults to `sign_in` and `resume`; with none, nobody
sets up a factor for themselves.

### A second step

`coqui_access_totp` is listed under `authenticators` like any provider, and is never asked for a
first factor: it checks a one-time code (`totp`) or a recovery code (`recovery_code`) for a person
an earlier step named. It is built into the gateway, not loaded as a library, and keeps its
accounts and enrolments in the Registry, so every gateway and Station sharing the database sees
the same factors, spent codes and used recovery codes. Its configuration is every key the provider
takes except where it keeps its records: `issuer`, `algorithm`, `digits`, `period`, `skew`,
`recovery_codes`, `enrol_seconds`, `max_records`, `lockout_after`, `lockout_seconds` and
`lockout_longest_seconds`. A code needs the secret, so it is kept, but **sealed**: AES-256-GCM
under a key derived from `[unex] factor_key` in `ai6.cfg` (a secret reference, as `proxy_secret`
is), with a fresh nonce per write and the account and kind of factor as associated data. Every
gateway sharing the Registry names the same key. A key shorter than `[unex] factor_key_min_bytes`
(default 32, a lower floor is reported at start) is not used, so with that or no
`factor_key` nobody can set up a factor (`409`, naming the key) and nothing can be checked. A
record that the key does not open (sealed under another key, or damaged) is logged and stands as a
disabled account: it fails its own person's sign-in, never skips the step and is never written
back, and everybody else signs in as before. The provider reads the whole table at each check, so
that is a cost of the table's size, not of one person's record. **Changing the key invalidates
every enrolled factor**: there is no rotation, so reset them and enrol again. Recovery codes are
kept as digests.

When the policy offers a second step after the first, `POST /v1/auth/login` answers `202`:

```json
{ "pending": "…", "methods": ["totp", "recovery_code"], "expires_in": 300 }
```

The sign-in waits in the Registry as a document of the `flow` family, kept by a digest of `pending`
and held by the shared flow (`coqui_access_kit::flow`), for a browser (`sign_in/browser`) or for a
program (`sign_in/program`). `pending` is a bearer secret:
whoever holds it holds the sign-in's place, so it is long and random, lasts `pending_seconds`
(whole seconds, at least 1), and only the kind of client that began the sign-in (a browser, or
not) continues it; it is no binding to one machine. What the first request asked for
(`ttl_seconds`, `session_cookie`) waits with it. A person holds at most 8 waiting sign-ins; the
oldest goes when a ninth begins. The
next step is `POST /v1/auth/login` with `{ "pending", "method", "secret" }` (`totp`,
`recovery_code`, or `proxy` with the proxy's headers); it answers `201` with the token, `202` when
a further step is offered, `403` when the method is not offered after the steps already passed,
and `401` for a wrong code, the wrong person, or a sign-in that has ended. `GET /v1/auth/methods`
with the header `X-AI6-Pending` says what is offered next (`{"step": "next", "methods": [...]}`),
and answers `401` for a sign-in that is gone or whose tries are used up. A sign-in completed this
way records every step it passed, and is decided again by all of them
when it renews or resumes. Only a browser continues what a browser began.

**A refusal of a sign-in carries a `reason`** beside its status and text, as a JSON body
`{"error": "…", "reason": "…"}`: `failed` (a wrong password, a wrong code, an unknown name and
somebody else's credential alike, so the answer never says which name exists), `ended` (the
waiting sign-in is gone: begin again; said only to a request that names a token), `not_offered`
(the method is not offered from here), `too_many_attempts` (`429`) and `unavailable` (`503`: try
again, the step is kept). They are the words of `coqui_access_signin::Refusal`; a gateway of an
earlier build answers without one, and the page then reads the status.

Two right steps arriving at two gateways at the same moment complete the sign-in once: the first
to settle receives it, the other is told it ended, or, when its step arrived while the other was
deciding, decides again from both steps. A directory or policy that cannot answer is "try again",
and keeps the sign-in waiting; a Registry that fails while a sign-in completes is "begin again".

Every try at a next step is counted three ways: against the address and the account in the login
limits (`429` past them), against the waiting sign-in's own tries, and by the provider's delay after
wrong codes. **The login limits are counted in each gateway's memory and, for the gateways of one
Registry, in the Registry too ([Login limits](#login-limits)),** so a person's wrong codes are bounded
site-wide by the same count, by the waiting sign-in's tries (`pending_tries`, in the Registry, so
every gateway shares it) and by the provider's lockout (also in the Registry). A request that
names a waiting sign-in is counted against its address before the Registry is read, whether or
not the sign-in exists, and a read of a waiting sign-in writes nothing. A try the login guard held
off is checked by nobody and is not counted against the sign-in; one no provider could judge is
given back. The `[login]` table of the
`unex` record holds `pending_seconds` (how long a sign-in waits, default 300, never 0), `pending_tries`
(default 5, never 0) and `enrol_fresh_seconds` (below); past the tries the sign-in is gone and the
person starts again. A sign-in is taken by one request, so a code is never spent twice.

### Setting up a factor

| Route | Needs |
| --- | --- |
| `GET /v1/user/factors` | a sign-in; says whether a factor is set up and whether the policy lets this sign-in set one up |
| `POST /v1/user/factors/totp` | a sign-in the policy decides for `enrol`; answers `{ "uri", "recovery_codes" }` once. A person who already has a factor replaces it only with `{ "code" }` from it, or from a sign-in made within `[login] enrol_fresh_seconds` (default 300) |
| `POST /v1/user/factors/totp/confirm` | the same, and `{ "code" }` from the app; until then the old factor, if any, stands. Replacing a factor ends the person's other sign-ins |
| `POST /v1/auth/enrol`, `POST /v1/auth/enrol/confirm` | a waiting sign-in (`pending`) the policy decides for `enrol_first`, by a rule that names it |
| `DELETE /v1/user/access/factors/{person}` | `account.manage` at `config:accounts`, and a chief for a person who is chief (by name, ID or group, as the directory and the roster of people seen have them); the person enrols again, and every sign-in they have ends |

The provisioning link (shown as a QR code) and the recovery codes are shown once and kept nowhere
as themselves. Beginning, confirming and resetting are audited (`account.factor.enrol`,
`account.factor.confirm`, `account.factor.reset`, the person's ID as the target) before they are
made, and no code, secret or link is in any audit record or log. The code that confirms a factor
is spent, so a sign-in that waits continues with the next one the app shows. Letting a sign-in set
up its own second step (`enrol_first`) means whoever holds its first factor can set up a factor
for a person who has none; it is refused (`403`) for a person who has a factor or an enrolment
waiting, so it never replaces one. Write that rule only for the networks that deserve it. Ending
the sign-ins is audited first as `account.factor.revoke`. Beginning, confirming and the first-step
enrolment are counted per person and per address in the login limits (`429`), and a code that
cannot be one is refused before it is counted or recorded.

`ai6ctl login --name NAME` signs in and prints the token, asking for the password
(`UNEX_PASSWORD`, `--password-file` or the first line of standard input) and, when the gateway
answers `202`, for a code (`UNEX_CODE` or the next line; `--recovery` presents a recovery code).
`ai6ctl factors status|enrol|confirm|reset PERSON` sets up and resets factors; `confirm` asks for
the code on standard input, which keeps it out of the shell history and the process list (it also
takes it as an argument). Outer Office
asks for the code after the password and has a **Second factor** section beside Keys that shows the
QR code and the recovery codes once; it copies the recovery codes only when the button is pressed.

### Passkeys

With `[unex.passkey] enabled = true` people sign in with a passkey (WebAuthn), alone or after another
step, and keep their own. The provider is coqui-access's passkey provider, built over the Registry's
tables, so every gateway sharing the Registry finishes a ceremony another began; what it keeps of a
passkey (the credential's key, a registration's or a challenge's state) is sealed with
`[unex] factor_key` as a one-time code secret is, so without a usable key the gateway does not start
with passkeys enabled.
A synced passkey (one the platform copies between
devices) is accepted unless `reject_synced` says otherwise. A passkey names its own person, so it is
a first step; a policy lists it as `passkey`, by the ID `coqui_access_passkey` in a `providers`
condition:

The `[unex.passkey]` table of the `unex` record takes these keys:

<!-- schema:record.unex.passkey:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | **Sign in with passkeys.** Whether people sign in with a passkey and register one. Default: false. |
| `rp_id` | see meaning | **Relying party ID.** The relying party ID: the registrable domain a passkey is bound to. Default: the host of `[unex] public_origin`. |
| `rp_name` | the relying party ID | **Relying party name.** What the browser shows of the relying party. |
| `origins` | none | **Origins.** The origins a passkey may be used from, each a scheme, a host and optionally a port, the host being the relying party ID or under it. Empty takes `[unex] public_origin`. |
| `user_verification` | `required` | **User verification.** Whether the person must be verified (a PIN, a fingerprint, a face): `required`, `preferred` or `discouraged`. |
| `resident_key` | `required` | **Discoverable credentials.** Whether a registration asks for a discoverable credential, so a person signs in with no name typed: `required` or `discouraged`. |
| `attestation` | `none` | **Attestation.** What a registration asks the authenticator to say about itself: `none`, `indirect` or `direct`. |
| `algorithms` | none | **Algorithms.** The signature algorithms a registration offers, in order: `es256`, `es384`, `rs256`. Empty offers all three. |
| `reject_synced` | `false` | **Refuse synced passkeys.** Whether a passkey the platform syncs between devices is refused, at registration and at sign-in. Default: false; synced passkeys are accepted. |
| `enrol_seconds` | 600 | **A registration waits.** Seconds a registration waits for the browser's answer. |
| `ceremony_seconds` | 300 | **A sign-in challenge lives.** Seconds a sign-in challenge lives, and the timeout the browser is told. |
| `max_credentials` | 16 | **Passkeys per person.** The most passkeys one person may hold. |
| `ceremonies_per_source` | 8 | **Waiting challenges per source.** Challenges one source (an IPv4 address, or an IPv6 /64) may have waiting for an answer. |
| `ceremonies_total` | 1,024 | **Waiting challenges in all.** Challenges waiting for an answer in all. |
| `counter_regression` | `disable` | **A counter that does not rise.** What an answer whose signature counter did not rise does: `disable` the passkey, or only `refuse` the answer. |
<!-- schema:record.unex.passkey:end -->

```toml
# unex.toml. A password or a passkey from the office network; from anywhere else a passkey alone,
# or a password and then a passkey.
[[sign_in_policy.config.rule]]
networks = ["10.0.0.0/8"]
allow = [["password"], ["passkey"]]

[[sign_in_policy.config.rule]]
allow = [["passkey"], ["password", "passkey"]]

# Adding a passkey is judged as setting up a second factor is, so a policy says who may.
[[sign_in_policy.config.rule]]
purposes = ["enrol"]
allow = [["password"], ["passkey"]]
```

With no `sign_in_policy` a passkey alone is enough from anywhere, as a password alone is.

| Route | Needs |
| --- | --- |
| `POST /v1/auth/passkey/challenge` | the policy offers `passkey` for the request (`403` otherwise, counting nothing); body `{}` for a first step, or `{ "pending" }` for the next step of a waiting sign-in, the challenge then being that person's. Answers `{ "challenge", "options", "expires_in" }`; `options` is the provider's JSON text for `navigator.credentials.get`, passed on unread. Each challenge costs the address one sign-in try (`429`) |
| `POST /v1/auth/login` | `{ "method": "passkey", "challenge", "secret" }` with the browser's answer (`PublicKeyCredential.toJSON()` as text) in `secret`; with `pending` it is the next step. A challenge is taken once: a second answer to it, or to one nobody made, is `401`. Each answer costs the address one try |
| `GET /v1/user/passkeys` | a sign-in; `{ configured, may_register, passkeys: [{ id, label, made_unix, used_unix, disabled, synced, opened_this_sign_in }] }`; `opened_this_sign_in` is true on the passkey this sign-in was opened with, and on each of them when nothing says which it was, so the page can say before a removal that it ends this sign-in too |
| `POST /v1/user/passkeys/begin` | a sign-in the policy decides for `enrol` from here when a `sign_in_policy` is configured (a rule for `enrol` must be written out: a passkey signs in alone, so it is judged as a second factor is), and for `resume` (as a renewal asks) when none is; answers `{ "options" }` for `navigator.credentials.create` |
| `POST /v1/user/passkeys/finish` | the same, and `{ "answer", "label" }`; audited `passkey.registered` before it is kept, and answers the list |
| `PATCH /v1/user/passkeys/{id}` | a sign-in the policy decides for `resume` from here (no rule for `enrol` is needed to keep or lose one), `{ "label" }`; one of the person's own, else `404` |
| `DELETE /v1/user/passkeys/{id}` | as `PATCH`; audited `passkey.removed` before it goes, and answers the list with `ended: { opened, unknown, this_sign_in }`: the sign-ins it ended (see below), audited as `passkey.sign_ins_ended` with the counts |

A person registers several, each named, and a passkey a person removes signs nobody in from then on;
a person who removes their last one signs in by another method the policy offers.

**Removing a passkey ends the sign-ins it opened**, on every gateway (sign-ins are shared through the Registry), as a lost device expects. A sign-in keeps which passkey opened it (the step's `credential`), so the removal ends exactly those: the session cookie and every token of each sign-in. It ends the sign-in the person removes it from too, when that one was opened with it: the page says so before the person confirms, and the answer says `this_sign_in`. A sign-in made another way (a password, a one-time code, another passkey), and an API key a person made, stay. A sign-in from before the credential was kept, or one that passed a passkey as one step of several (the step does not carry which), says only that a passkey was used: **every one of those that used a passkey ends**, because nothing says it was not this one, and the answer counts them as `unknown`. A sign-in that finishes while its passkey is being removed is ended too: it is checked once it is kept, and the removal sweeps what was kept before. A request is refused from then on; a page or a terminal that is connected at that moment is let go at its next check, within `[attach] recheck_every` (30 seconds). Every challenge
and every answer is counted in the login limits, so a client that guesses is held off with `429` as
one that guesses passwords is.

Outer Office offers a **Passkey** tab (button **Use a passkey**) on its sign-in page when `GET /v1/auth/methods`
(or a waiting sign-in's `methods`) lists `passkey` and the device can ask for one: a browser with WebAuthn, or the
desktop app on Windows (webauthn.dll) and macOS (AuthenticationServices) when the gateway is at an `https` address.
It keeps a person's passkeys under **Passkeys** in the **API keys** tab of their account page, in a browser: each with
its name, when it was made and last used, and add, rename and remove. The gateway's options are read as WebAuthn's JSON
and the answer goes back as `AuthenticationResponseJSON`. A desktop app lists no passkey tab beside other methods when it
cannot use one, and says so when a passkey is the only way in.

A browser states the page's own origin in what it signs. The Windows app writes the origin itself, the one it reached the gateway
at (`https://` and the host, and the port when it is not the default), and macOS states `https://` and the relying party ID.
The gateway accepts an answer only from an origin in `[unex.passkey] origins`, which defaults to `[unex] public_origin`. So a
desktop passkey signs in when `public_origin` is the address the app is given; where `rp_id` is a parent domain of that host,
macOS is refused by the app before it asks (the origin it would state is `https://` and the parent domain, which the gateway does
not list unless `origins` names it), and Windows signs in because the app states the gateway's own.
A desktop app asks only for a passkey of the gateway's own host or a domain above it, as a browser does.

### Single sign-on (Kerberos)

A person whose computer is signed in to a Windows domain, or holds a Kerberos ticket another way
(`kinit`), signs in with that ticket and types nothing. The client sends it by the HTTP `Negotiate`
scheme (RFC 4559) to one route, `POST /v1/auth/negotiate`; no other route reads a ticket, and
`POST /v1/auth/login` never does. Outer Office in a browser and on Windows, and `ai6ctl --negotiate`,
send one ([below](#signing-in-with-the-computers-account)).

It is off until `authenticators` lists the provider, `coqui_access_negotiate` of
[coqui-access](https://boriken-dev.github.io/coqui-access/). Its library is not in AI6's packages:
build `coqui-access-negotiate-plugin` (on Linux it needs the Kerberos development files and libclang)
and put it where the gateway loads its libraries.

```toml
# unex.toml. People sign in by ticket, or by password where they have none.
[[authenticators]]
provider = "coqui_access_system"

[[authenticators]]
provider = "coqui_access_negotiate"
config = { service_names = ["HTTP/ai6.example.test"], realms = ["EXAMPLE.TEST"], keytab = "/run/credentials/ai6-unex.service/unex.keytab" }

[negotiate]
binding_certificate = "/etc/ai6/tls/front.pem"
```

**The service's name and key.** A browser asks the domain for a ticket for `HTTP/` and the host's
*canonical* name: where the name people type is a DNS alias (`CNAME`), some clients ask for the name it
points to. Give the name people type an address record of its own, or register each name it may lead
to, on one service account, and list them all in `service_names`. Use an account made for the gateway,
with AES keys, and its own keytab, which only the gateway's user may read. Never the machine's keytab
(`/etc/krb5.keytab`): who reads that can act as the whole host. Under systemd, `LoadCredential=` hands
the file to that one unit.

**The certificate.** A client binds its ticket to the TLS certificate it sees (RFC 5929,
`tls-server-end-point`), so a ticket sent to another server cannot be passed on to this one. The
gateway behind a proxy does not see that connection, so `binding_certificate` names the PEM file the
proxy presents: the same file as nginx's `ssl_certificate`, the server's own certificate first. The
gateway reads the file again when it changes, so a renewed certificate needs no restart of the gateway;
naming another file does. **Reload the proxy as soon as the new file is written**: only the certificate the
file holds now counts, so between the two a ticket bound to the other certificate is refused, and people
sign in another way or try again. A file that cannot be read for a moment, or is half written, leaves the last
good certificate in force, which the log says once. Without a certificate when the gateway starts, or with one
that cannot be read then, the gateway leaves this way in out, and says so among its degradations; only
`channel_binding = "off"` in the provider's `config` does without. A client that sends no binding is refused unless the
provider's `channel_binding` is `when-sent` or `off`. Either value, and `ntlm = true`, is outside the
`default` policy, and the findings say so.

**The person** is the one the directory finds for the ticket's principal, by the provider's `lookup`; one the
directory does not have is refused as a wrong password is. So the domain's names decide who a ticket signs in:
in Active Directory an account's `sAMAccountName` and `userPrincipalName`. Leave the right to write those
attributes, and to create or rename accounts, with the administrators you trust with every account AI6 gives
access to, and look at what has been delegated before you turn this way in on. A ticket is judged by itself:
[an account disabled in the domain](#staying-signed-in) is not asked about.

What a client sends and is answered:

| It sends | It is answered |
| --- | --- |
| `POST /v1/auth/negotiate` with a JSON body, `{}` at least, and no `Authorization` | `401` with `WWW-Authenticate: Negotiate`: send a ticket |
| the same with `Authorization: Negotiate BASE64` | `201` with the token, as a login answers, and the gateway's own proof in `WWW-Authenticate`; `202` where the policy asks for [a second step](#a-second-step) |
| a ticket whose mechanism takes another round | `401` with `WWW-Authenticate: Negotiate BASE64` and the cookie `__Secure-ai6_negotiate`: answer with the next token and that cookie within `context_seconds` |
| a ticket that is refused, or is nobody's | `401` **without** `WWW-Authenticate`: do not try again by itself, offer another way in |
| a ticket with a `pending` that names no sign-in under way | `401` with reason `ended`, the same for one that ended and one that never was; the ticket is not looked at |
| anything where the policy does not offer `negotiate` | `403` with reason `not_offered` |
| anything over plain HTTP, or from another origin | `403` |
| a header longer than `header_bytes`; one that is not base64 | `431`; `400` |
| anything, while the provider cannot judge (no keytab, too much at once) | `503`, and nobody's try is counted; the log says why |
| anything, to a gateway with no such provider | `404` |

The body takes `ttl_seconds` and `session_cookie` as a login does, and `pending` when the ticket is the next step of a
sign-in under way. Where a password is asked after the ticket, that step names the person as a login does. A browser's request names its origin and gets the session cookie. The first token lasts no longer than the ticket, nor than
`[negotiate] max_ttl`; renewing it afterwards follows [the ordinary rules](#staying-signed-in), and asks for no new
ticket. `GET /v1/auth/methods` lists `negotiate` where it may be used. A refused ticket is
counted against its address, and a right one is not. The count is the tickets' own, `login_tries_per_address` of them:
when it is full, tickets from that address wait, and a password, a code or a passkey from there goes on as before.

An exchange of several rounds is kept in memory by the gateway that began it, so several gateways behind
one origin need the proxy to send a client's requests to the same one. Kerberos itself takes one round.

The proxy must pass `Authorization` and `WWW-Authenticate` as they are, and must read a long header: a
ticket that lists many groups passes 8 KB, nginx's default ([below](#nginx)). The browser sends tickets only to
origins it is told to trust (`AuthServerAllowlist` in Chrome and Edge, `network.negotiate-auth.trusted-uris`
in Firefox). There is one `public_origin`, so a page served under a second name is refused by its origin.

A proxy that checks tickets itself (`mod_auth_gssapi`, for one) can assert the person instead, with
[`proxy_user_header`](#behind-a-reverse-proxy) and nothing of this section.

The settings of `[negotiate]` are in [Configuration](records.md#single-sign-on).

#### Signing in with the computer's account

**Outer Office.** Where `GET /v1/auth/methods` lists `negotiate`, the sign-in page has **This
computer** beside the other ways in, and tries it once by itself when it opens. A session that
resumes comes first. A try nobody asked for that fails says nothing, and the page is the one it would
have been; one made with the button says why it failed. After a sign-out, by the person or by the
gateway, nothing is tried until the button is pressed: in a browser for as long as the tab lives, on
the desktop until the app is started again. `[unex] negotiate` of `ai6.cfg` changes this:

| Value | What it does |
| --- | --- |
| `auto` (default) | tries once when the page opens |
| `after_success` | the same, but only in a browser or app where the button has worked before |
| `off` | never tries, and shows no button |

On the web the value comes from the public `ai6.cfg`, which `ai6 config public` writes it to.

**A browser that does not trust the site** gets the gateway's challenge like any other and sends no
ticket. Whether it then leaves the page alone or shows its own password prompt is the browser's
choice, and a page cannot find out beforehand. So under `auto` a refused try is remembered in that
browser, and nothing is tried there again until the button has worked: such a prompt can come from the
page by itself once, not on every load. Where people use browsers nobody configured, set
`after_success`, and it comes only when they press the button. Trust the site first (`AuthServerAllowlist`,
`network.negotiate-auth.trusted-uris`), then roll out.

**On Windows the desktop app** takes the ticket from the person's logon session and binds it to the
certificate it sees. It never sends NTLM, and drops the sign-in when the server does not prove itself.
It asks for `HTTP/` and the host of `[unex] url` exactly as written: no DNS alias is followed, so each
name people use needs its own service name in the domain, or `[unex] spn = "HTTP/NAME"` names the one
to ask for. `[unex] url` must be `https`. The app on Linux and macOS sends no ticket and has no button.

**`ai6ctl --negotiate`** (or `UNEX_AUTH=negotiate`) signs in for the one command and revokes the token
when it ends, fails or is interrupted. The token lasts a minute and is renewed for a minute at a time while the
command runs, so that of a command that was killed ends by itself within the minute. A token in `UNEX_ACCESS_TOKEN` is used instead when
there is one. Where the policy asks for a code after the ticket, `ai6ctl` asks for it as `login` does. On
Windows it uses the logon session, elsewhere the credentials `kinit` got, in a build with the Cargo
feature `negotiate`. It never sends NTLM. **It cannot bind the ticket to the certificate yet**, so a
gateway whose provider keeps the default `channel_binding` refuses it, and says so; it works where
`channel_binding` is `when-sent`, which the `default` policy reports. Nor can it check the server's own
proof: the server is known by its TLS certificate alone. On Linux and macOS the Kerberos library may
follow a DNS alias to the service's name (`dns_canonicalize_hostname` in `krb5.conf`).

## Signing in from a browser

Outer Office on the web signs in at its own origin. `GET /v1/auth/methods`, which needs no
token, says what `POST /v1/auth/login` accepts for this request, as [the sign-in policy](#the-sign-in-policy)
offers it: `password` (a name and a secret), `proxy` (an identity the reverse proxy asserts) or
`negotiate` ([the computer's ticket](#signing-in-with-the-computers-account)). The
sign-in page shows the form, the proxy's button (a tab beside it) or both; when the route does not answer `200` it shows the
form, and when the gateway cannot be reached it says so with **Try again**. A method it does not know is left out, and when
no method is left it says this app cannot use what the gateway asks for. A wrong password and an unknown
account read the same, a `429` counts its `Retry-After` down and holds **Continue** until then, a `503` with reason `unavailable` and a `Retry-After` (the gateway is busy checking passwords) says so and counts down the same way, never that the password was wrong,
and a `403` asks an administrator to check `public_origin` and the proxy. A refusal that carries a `reason` (a word of
`Refusal`: `failed`, `ended`, ...) is worded by it; a `401` at a later step with none still reads "that code did not work, or the
sign-in ran out", since the gateway does not say yet which it was. A sign-in that ended, or whose `expires_in` ran out while
somebody read their codes, goes back to the password with a notice; the app keeps the waiting sign-in's token in memory only and
drops it before it shows that. The token stays in the
tab's memory, and signing out revokes it; a reload or a new tab gets a new one from the run
cookie below.

### Staying signed in

A sign-in lasts while it is used. A token lasts `[gateway] access_token_ttl` (an hour) or
`[gateway] session_idle` (thirty minutes), whichever is shorter, and an open app renews it while
its person works: `POST /v1/auth/renew` with the token moves its expiry and the sign-in's idle
deadline on, its value stays the same, and so the chat, her tools and a proposal waiting for
**Confirm** carry on. A token asked for with `ttl_seconds` gets that lifetime again at each renewal, within
`access_token_max_ttl` and `session_idle` as they are then; one that a sign-in's cookie got, or that was issued
before the gateway kept what was asked for, is renewed for `access_token_ttl`. The answer's `idle_ends_at` says when the sign-in goes idle without another
renewal. The app renews `[refresh] renew_before` (ten minutes) ahead of that, on its own timer,
but only when the person has used the page since the last renewal (keys, pointer, scroll). With
no input it does not renew, and `renew_before` ahead of the idle deadline it asks **Stay signed
in?** with a countdown: **Stay signed in** renews, and when the countdown ends the app signs out
and keeps the route for after. A renewal after the idle deadline is a `401`, so a closed laptop
does not stay signed in. It schedules by `expires_in`, the seconds the gateway says are left, so a
wrong clock on the person's machine does not change when it asks.

`[gateway] session_max` is unset by default: there is no fixed cut while the person keeps working.
A deployment may set one, in seconds after signing in, and then renewing stops there, with `ends_at`
in the answer saying when, and `renew_before` ahead of that the app says so once. `session_idle`
and `session_max` are choices to weigh. A token copied out of memory stays usable until the idle
limit passes, renewing does not ask for the password again, and a directory that does not report a
disabled account leaves a sign-in working while it is used; a person removed from the directory
cannot renew. **A person disabled in the domain keeps what they have in AI6 until AI6's own access is taken from
them**: their sign-ins go on while they are used, and a Kerberos ticket they still hold signs them in until it
ends. When somebody leaves, take away the access rules that give them a role, by their name or through a group,
and their API keys, or remove them from the directory AI6 reads, as well as disabling the account. Lower `session_idle`, set `session_max`, or set it to `0` to turn renewal off; an
idle limit longer than the default, or `"none"`, is reported at start.

A sign-in from a browser also gets a cookie, so a reload does not ask for the password:
`__Secure-ai6_session`, `HttpOnly; Secure; SameSite=Strict; Path=/v1/auth`, ending `session_idle` after the
last renewal (and `session_max` after signing in, when set). Script on the page cannot read it, and the app keeps no token in browser storage. The
gateway stores only its digest. When the app starts on the web with no token it calls `POST
/v1/auth/resume`, which answers as a login does, with a new token; no cookie or a bad one answers
`401` and the sign-in page shows with no message. A resume goes on from now, within the idle limit and `session_max`: a cookie not renewed for the idle limit is refused, and
reloading never lengthens a sign-in past `session_max`. The person must still be
in the directory, and a front proxy naming someone else on that request ends it.

**What this gives up.** Someone with the browser open on that machine stays signed in, with the
person's own access, until the sign-in goes idle (or `session_max` runs out) or they sign out, and no password is asked for
again. Closing the browser does not end it. On a shared machine, sign out, or turn the cookie off.

`[gateway] session_cookie = false` turns it off: a sign-in lives in the tab's memory and a reload
signs in again, and a cookie handed out before the change is refused. `session_max = 0` means no
cookie either, as there is no renewal to come back to. A login with `"session_cookie": false` in its
body gets none. Only a request carrying `Origin` gets one, which is what tells a browser from the
desktop app, `ai6ctl` and other API clients; they are unchanged.

Signing out revokes the sign-in, not only the token presented: the cookie, and every token a reload
or another tab got from it, stop at once, on every gateway sharing the Registry, and the browser is
told to drop the cookie. Revoking any of those tokens through `DELETE
/v1/station/access-tokens/{token_id}` does the same. Other sign-ins of the same person carry on.
There is no way yet to end all of a person's sign-ins at once.

The cookie is sent only to `/v1/auth/`, and only `resume` and `logout` read it; it is not a bearer
token, and no route takes its value as one. `resume` always wants the public origin (`403`
otherwise), so another site's page cannot use it. Refused cookies are counted by address like login
tries, in a count of their own that costs nobody a password try, and past `login_tries_per_address` the
answer is `429`. Because `Secure` needs HTTPS, the browser must reach the app over the HTTPS origin
`public_origin` names, as it must to sign in at all.

Signing in again finds the conversation that was open: the app keeps its ID per person on the
device and asks for it in its hello. The gateway checks it is the person's, and opens a new one when
it is gone. A proposal from the earlier sign-in stays unconfirmable, as only the sign-in it was made
in may confirm it; the chat shows it as it stands.

The gateway serves no web files. A reverse proxy serves the build and passes the API on one
HTTPS origin, which `[unex] public_origin` in `ai6.cfg` must name exactly, with its port unless that
is 443:

| Path | Where it goes |
| --- | --- |
| `/v1/` | The gateway: every method, every path under it |
| `/health` | The gateway, liveness: 204 while the process serves (for checks; the app does not call it) |
| `/ready` | The gateway, readiness: 204 while the Registry takes this build's writes, 503 with a short reason when it does not. Point a load balancer's probe here |
| `/pages/` | The gateway, unless `[unex.pages] origin` gives [her pages](assistant.md#pages-she-publishes) their own origin |
| Anything else | The files of `build/web`, with no fallback to `index.html`: the app's routes are in the fragment of its URL, so `/` is the only page |

The build has no base path baked in (`oo_base.js` takes it from where the page was loaded), so the
same files serve at `/` or under any other path; a path with no trailing slash must be redirected to
one by the proxy.

The proxy must not add a `Content-Security-Policy` of its own to `/pages/`: a browser enforces every policy it receives, so the app's would block a page's scripts, and each page has its own sandbox policy from the gateway. In nginx, an `add_header` in the `location` stops the server's being inherited. It must pass `Cookie` and `Set-Cookie` under `/pages/` and `/v1/auth/` as they are: a page opened by itself names its viewer by the page cookie a sign-in sets (`ai6_pages`, for `/pages/`), unless the page authenticator below names them.

### Pages by themselves

A page's address, `{pages base}/p/{id}/`, opens by itself (a bookmark, a reload, a new tab), and
every request under it names its viewer, never under `/v1`. In a browser that signed in to Outer
Office the page cookie does that. To name viewers with what the connection already carries, give
the `unex` record a **page authenticator**: `page_authenticator`, a request-taking Authenticator,
and `page_authenticator_config`. It sees the request's headers (but not its cookies), its TCP
peer and the client certificates the browser proved on the gateway's own TLS; `Valid` names the
person through the directory, `Unknown` falls through to the page cookie, and anything else
refuses. It is consulted for pages alone: the API answers `401` to a request that carries only a
certificate or a proxy's header.

Behind a front door that verifies client certificates or signs people in, `coqui_access_proxy`
reads what it forwards, trusted only from its own addresses:

```toml
# unex.toml, the unex record of a configuration directory
page_authenticator = "coqui_access_proxy"
page_authenticator_config = { trusted = ["127.0.0.1"], user_header = "X-Remote-User", certificate_header = "X-Client-Cert", certificate_encoding = "pem-url", account = [{ field = "subject.cn", by = "name" }] }
```

The proxy sets the header itself on every request (nginx: `proxy_set_header X-Client-Cert
$ssl_client_escaped_cert;`), so a browser's own copy never reaches the gateway.

With no front door, the gateway serves TLS itself when `ai6.cfg` names its certificate
(`[unex.tls] certificate` and `key`, PEM files), may then listen on any address, and asks every
browser for a client certificate it does not require; `coqui_access_mtls` decides what one is
worth:

```toml
# unex.toml, the unex record of a configuration directory
page_authenticator = "coqui_access_mtls"
page_authenticator_config = { trust = "ca", ca_file = "people-ca.pem", account = [{ field = "san.email", by = "email" }] }
```

`trusted` names addresses and networks; `any` and a network of every address (`0.0.0.0/0`, `::/0`)
are refused. When the `unex` record holds a value a sign-in provider refuses, the gateway starts
without that provider, in `authenticators` and in `page_authenticator` alike: nobody signs in
through it, the journal and the gateway's `degraded` list (`access-provider`) say why, and the
record can be changed through every other way in.

When it was the only way in, nobody can sign in to change the record, and it is corrected on the
gateway's host. In a configuration directory, edit `unex.toml`. In a database, correct the
`definition` (JSON) of the one row of `ai6_config_unex` with an empty `scope` and the key `settings`,
with the database's own client. Then restart the gateway: its journal no longer names the provider.

Neither provider has a default `account` pick: with none, a certificate is answered by its claims (`by = "claims"`) for a matcher to tie to a directory account, so name the pick as above to keep a certificate naming its account directly.

### Operator CLI client certificates

`ai6ctl --client-cert <SELECTOR>` presents a client certificate whose private key stays in the
OS keystore (Windows CNG, macOS Keychain or a PKCS#11 token), on every HTTPS request and
WebSocket attachment to Universal Exports. The flag overrides `UNEX_CLIENT_CERT`, which
overrides `[unex] client_cert` in `ai6.cfg`; with none of them set, the selector is `auto`.

| Selector | What it does |
| --- | --- |
| `auto` | Answers the server's certificate request only when the request names certificate authorities and exactly one usable certificate in the keystore was issued under one of them. When several match, the command fails naming each one's subject, thumbprint and keystore label, and sends nothing. With no match, or a request that names no authority, no certificate is sent. |
| `none` | Sends no certificate. |
| a thumbprint | A SHA-1 or SHA-256 hex thumbprint (40 or 64 digits; colons and spaces are ignored) selects that certificate. |
| anything else | A case-insensitive substring of a certificate's subject. |

A thumbprint or subject query must identify exactly one certificate that may sign in as a
client: the command fails before any request when it names none or several, and in the
second case it names each. Use one when the server's request names no authority (the
gateway's own TLS listener, which leaves the decision to its authenticator, does so) or when
`auto` finds several. Only `https://` origins are offered a certificate; `ai6ctl agent` and
`ai6ctl liaison` prove themselves by key and do not use one.

The public roots and any `--ca-file` authorities still verify the gateway in every mode, and the
HTTP proxy of the environment (`HTTPS_PROXY`, `ALL_PROXY`, `NO_PROXY`) is kept: through an
`http://` proxy's tunnel the TLS session, certificate included, is end to end with Universal
Exports. A client certificate does not replace the user bearer token in `UNEX_ACCESS_TOKEN`, which
every command but `health` still needs.

### Certificate pins

The gateway ties a certificate that answers by its claims to an account through the pins the
database holds, so every gateway and Station sharing the database reads the same ones (and sees a
change at its next sign-in; nothing is cached). An account holds:

- **Pins**: `sha256:<64 hex>` (the SHA-256 of a whole certificate) or `spki-sha256:<64 hex>` (of its
  public key, which a renewed certificate on the same key keeps). The certificate's UPN, email
  address or common name only nominates an account; the account must also hold a pin of this
  certificate, so a name a certificate carries is never enough alone.
- **Explicit map entries**: a certificate field and a value (`san.email` and `alice@example.org`,
  compared without regard to case) that name the account without a pin. Two accounts naming one
  certificate refuse it.

An account holds at most `[login] max_pins` pins (default 4) and as many entries; there is no
floor, so `0` allows none. A change that would pass it is refused whole. A chief's account is
changed only by a chief.

| Route | Needs |
| --- | --- |
| `GET /v1/user/accounts/{name}/pins` | `account.manage` at `config:accounts`; `{ "pins", "matches", "max_pins" }` |
| `POST /v1/user/accounts/{name}/pins` | the same; `{ "add", "remove", "match_add", "match_remove" }`, removals first, each list optional |

Each pin and entry added or removed is audited first (`account.pin.add`, `account.pin.remove`,
`account.pin.map.add`, `account.pin.map.remove`; the account and the pin or entry as the target; a
refusal as `account.refused`). `ai6ctl accounts pins NAME` lists them, and `--add`, `--remove`,
`--map-add field=value` and `--map-remove field=value` change them. Outer Office shows them from
the Accounts tab (the certificate button on an account's row), on the web as on the desktop.

A browser holding certificates offers them when it connects, prompting where it cannot choose.
A page on an origin of its own (`[unex.pages] origin`) has no sign-in to set the cookie there,
so the page authenticator or an app's [hand-off](assistant.md#pages-she-publishes) names its
viewers. A front door's access log sees a hand-off's token in the query: it works once, for
seconds, and is spent by the time the log is read.

### Behind a reverse proxy

Eight paths under `/v1/` use WebSocket upgrades. They are `/v1/socket/{run_id}`
(a Run's terminal, subprotocol `ai6.guatiao`), `/v1/socket/attach` (a person attached to a charge's
or a Mission's Run), `/v1/socket/sign-in` (a person's
[sign-in to a pool account](credentials.md#adding-an-account-from-your-screen)), `/v1/user/moneypenny` (her chat),
`/v1/socket/browser/link` (the browser's Noise link), `/v1/assistant/agent-link` (the link a
person's [own agent](assistant.md#your-own-agent) dials), `/v1/links/station` (a Station's
[link to the gateway](identity.md#the-link-to-universal-exports)) and `/v1/links/node` (the link of
[a Station's node](bohio-node.md#a-node-reached-through-universal-exports)). A proxy that does not pass the upgrade on `/v1/links/station`
answers it `400`, and the Station keeps publishing over the HTTP routes instead; on `/v1/links/node`,
the node cannot be reached through the gateway. The first five send no ping, so the proxy's idle
timeout closes a quiet one; give them a long one, as one location for `/v1/socket/` and one for
`/v1/user/moneypenny`. The agent link carries its own heartbeat (`[assistant.own_agent] idle_ping`,
30 seconds), as do a Station's link and its node's (`station_link_heartbeat`, 15 seconds), so their proxy
timeout need only be longer than that. It is proved in-band by a key, not
by a bearer or a cookie, so it holds through a proxy that ends TLS. For
every request under `/v1/` the proxy must:

- set `X-Forwarded-Proto: https`, replacing what the client sent, and pass `Origin` unchanged:
  `POST /v1/auth/login`, `POST /v1/auth/negotiate`, `POST /v1/auth/renew`, `POST /v1/auth/resume`, `POST /v1/attach`,
  `POST /v1/auth/link-keys` (a cookie sign-in must send its `__Secure-ai6_session` cookie too) and
  `/v1/socket/` answer `403` otherwise, and an app whose renewals are refused that way is signed out
  when its token ends;
- pass `Cookie` and `Set-Cookie` as they are, which proxies do unless told otherwise;
- set the header `client_address_header` names to the client's address, as its own line added
  after any the client sent. The gateway believes the header only from a connection that is a trusted
  proxy (`trusted_proxies`: addresses and networks, loopback when unset; `any` and a network of every
  address are refused; the rule is `coqui_access_claims::forwarded`'s, and a hop that carries a port is not read); from any other connection the address is the connection's own, for the sign-in
  policy and the limits. From a trusted proxy it walks the header from the right and stops at the
  first hop that is not itself a trusted proxy: that hop is the client's address, or none when it does
  not read (a rule on `networks` does not match none), and what stands further left is never looked
  at. Without the header all clients share one login count. An IPv4-mapped IPv6 address
  (`::ffff:10.1.2.3`) is the IPv4 address everywhere, the list included. Loopback means every process of
  the gateway's host, a Run of a Station that runs there among them, so where one is on the host set
  `[unex] proxy_secret` and have the proxy send it as `X-AI6-Proxy-Secret` on every request it forwards:
  with a secret configured the header is believed only from a request that carries it, whatever the
  connection (it is compared in constant time, and a request without it counts by its connection's own
  address). `universal-exports config check` and the start say so while the header is believed from
  loopback with no secret. To turn it on, make the proxy send the secret first (it is ignored until then),
  then set `proxy_secret` in `ai6.cfg` and restart; setting it first makes every request count by the
  proxy's own address until the proxy sends it;
- speak HTTP/1.1 to the gateway, not buffer answers (`/v1/moneypenny/mcp` streams), and accept a
  body as large as the `unex` record's `frame_bytes` (256 KiB by default).

The app fetches only from its own origin, so its page can carry this policy: `default-src 'self';
script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:;
connect-src 'self'; frame-ancestors 'none'; base-uri 'self'`. The engine compiles WebAssembly and
sets inline styles, and a public `ai6.cfg`'s `[oo.assets] cdn` other than `none` needs those hosts added. Each `[oo.agents] origins` entry (an agent the web page may dial by hand) needs the same `wss:` origin in `connect-src`; with none listed the page dials none. Run
`dart run tool/build_guatiao_wasm.dart` before the build, or Run terminals say the protocol
could not be initialized. Serve `.wasm` as `application/wasm`.

#### nginx

One `server` for the app's origin, with the gateway on `127.0.0.1:7082` and the build in
`/opt/ai6/web`. The gateway's `client_address_header` is `X-Forwarded-For` here, which the proxy
replaces rather than appends to, so a client cannot choose its own login count.

```nginx
server {
    listen 443 ssl;
    server_name ai6.example.org;
    ssl_certificate     /etc/ssl/ai6.example.org.crt;
    ssl_certificate_key /etc/ssl/ai6.example.org.key;

    root /opt/ai6/web;
    index index.html;
    client_max_body_size 256k;           # the unex record's frame_bytes
    large_client_header_buffers 4 64k;   # a Kerberos ticket is one long header; only for single sign-on
    types { application/wasm wasm; }

    add_header Content-Security-Policy "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'" always;

    # The WebSockets for browser links, plain Run and chat sockets, a person's own agent, a Station's link and its node's.
    location ~ ^/v1/(socket/|user/moneypenny$|assistant/agent-link$|links/(station|node)$) {
        proxy_pass http://127.0.0.1:7082;
        proxy_http_version 1.1;
        proxy_buffering off;
        proxy_read_timeout 1d;
        proxy_send_timeout 1d;
        proxy_set_header Host $host;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_set_header X-Forwarded-Proto https;
        proxy_set_header X-Forwarded-For $remote_addr;
        proxy_set_header X-AI6-Proxy-Secret "the value of [unex] proxy_secret";   # once it is set; see above
    }

    # Everything else of the API; /v1/moneypenny/mcp streams and a Station's job poll is held open.
    location /v1/ {
        proxy_pass http://127.0.0.1:7082;
        proxy_http_version 1.1;
        proxy_buffering off;
        proxy_request_buffering off;
        proxy_read_timeout 1h;
        proxy_set_header Host $host;
        proxy_set_header Connection "";
        proxy_set_header X-Forwarded-Proto https;
        proxy_set_header X-Forwarded-For $remote_addr;
        proxy_set_header X-AI6-Proxy-Secret "the value of [unex] proxy_secret";   # once it is set; see above
    }

    # Its own add_header keeps the server's policy off pages, which carry their own.
    location /pages/ {
        proxy_pass http://127.0.0.1:7082;
        proxy_http_version 1.1;
        proxy_buffering off;
        proxy_read_timeout 5m;
        proxy_set_header Host $host;
        proxy_set_header Connection "";
        proxy_set_header X-Forwarded-Proto https;
        proxy_set_header X-Forwarded-For $remote_addr;
        proxy_set_header X-AI6-Proxy-Secret "the value of [unex] proxy_secret";   # once it is set; see above
        add_header X-Robots-Tag noindex always;
    }

    location = /health {
        proxy_pass http://127.0.0.1:7082;
    }

    # What a load balancer probes: 503 once a newer build has changed the Registry.
    location = /ready {
        proxy_pass http://127.0.0.1:7082;
    }

    location / {
        expires -1;
        try_files $uri $uri/ =404;
    }
}
```

A WebSocket path left to the plain `/v1/` location loses its `Upgrade` header there, and the
gateway answers the handshake `400`; the app shows the connection as lost.

#### Caddy

Caddy passes WebSocket upgrades and streams without being told, and sets `X-Forwarded-Proto` and
`X-Forwarded-For` itself; `client_address_header` is `X-Forwarded-For`.

```caddyfile
ai6.example.org {
    request_body {
        max_size 256KB
    }
    @api path /v1/* /health /ready
    handle @api {
        reverse_proxy 127.0.0.1:7082 {
            flush_interval -1
            stream_timeout 24h
            header_up X-AI6-Proxy-Secret "the value of [unex] proxy_secret"   # once it is set
        }
    }
    handle /pages/* {
        reverse_proxy 127.0.0.1:7082 {
            flush_interval -1
            header_up X-AI6-Proxy-Secret "the value of [unex] proxy_secret"   # once it is set
        }
        header X-Robots-Tag noindex
    }
    handle {
        root * /opt/ai6/web
        header Content-Security-Policy "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'"
        file_server
    }
}
```

#### Checking it

A WebSocket handshake through the proxy answers `101 Switching Protocols`; `400` means the
upgrade was dropped on the way:

```sh
curl -s -o /dev/null -w '%{http_code}\n' --max-time 5 \
  -H 'Connection: Upgrade' -H 'Upgrade: websocket' -H 'Sec-WebSocket-Version: 13' \
  -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==' https://ai6.example.org/v1/socket/attach
```

curl then waits on the open socket until `--max-time`; the code it prints is the answer.

## Roles, the chief and who may change them

The policy has four built-in role names and two places to write more.

| Role | What it holds | Written |
| --- | --- | --- |
| `chief` | every action, including any added later; not stored and not editable | only through the chief list (`chief = [...]` in the `access` record, `[unex.access] chief` in `ai6.cfg`) |
| `controller` | everything an `operator` does, plus `roster.manage`, `config.manage`, `agent.configure`, `station.configure`, `station.enroll`, `pool.manage`, `approval.class`, `mission.review`, `mission.verify`, `mission.delete`, `run.delete`, `secret.provide`, `secret.reveal`, `access.manage`, `account.manage`, `audit.read`, `access.read` and `run.context` | seeded; ordinary data you may edit or delete |
| `operator` | the read actions (`mission.read`, `run.read`, `agent.read`, `roster.read`, `config.read`, `station.read`, `pool.read`, `cable.read`) and `mission.create`, `mission.control`, `run.input`, `cable.send`, `approval.decide`, `issue.link`, `issue.comment`, `issue.update`, `issue.create`, `assistant.own_agent` and `assistant.external` | seeded |
| `auditor` | the read actions, `audit.read`, `access.read`, `run.context` and `mission.verify`, and `assistant.own_agent` and `assistant.external` | seeded |

The seeded controller role includes `station.enroll` on new installations. In an existing access
policy, grant `station.enroll` to the roles and Station scopes responsible for enrollment.

The seeded roles hold `assistant.own_agent` and `assistant.external` on new installations too, which let a person [link their own
agent](assistant.md#your-own-agent) and let an [assistant outside AI6](assistant.md#an-assistant-outside-ai6) act for them. An
existing access policy is never rewritten, so a deployment that wants either grants it to the roles that should have it, at
`config:assistant`. The built-in `chief` holds every action, so removing `assistant.external` from every other role leaves it with the chief
only (and a key that carries it only if the chief made it); it does not turn `/v1/mcp` off.

The first start of Universal Exports with user access and no `access` record writes the last
three (audited `access.seeded`); a record that exists, even without roles, is never seeded
again, and a read-only configuration directory keeps them in memory. `assistant.memory.admin`
is in none of them: only the chief holds it until a chief adds it to a role.

The chief is the head of SIS (C): the owner. `chief` is never a stored role and no stored rule
can bind or shadow it; its rules are evaluated before every other. `[unex.access] chief` in
`ai6.cfg` names subjects that are always chief, so a lost policy cannot lock everyone out; they cannot be
removed through the API. A change that would leave no chief is refused, and only a chief changes
the chief list or an account that is a chief.

### Tiers

A request is allowed when any tier allows it; within a tier the first matching rule decides.

| Tier | Who writes it | What it can grant | What it can never do |
| --- | --- | --- | --- |
| Chief | `ai6.cfg`, the chief list | every action, anywhere | be removed through the API, or shadowed |
| Global (`access`) | whoever holds `access.manage` at `config:access` | any action at any scope; a role bound at `operation:<id>` grants only its Operation actions there | grant what the writer does not hold |
| Compartment (`compartment`) | whoever holds `compartment.manage` on it, with `compartment.cover` on what it covers | `mission.status`, `mission.read`, `product.read`, `cable.send`, `cable.read` on what it covers; [Compartments](compartments.md) | grant anything else, or count towards what an editor may hand out |
| Operation (`operation_access`) | whoever holds `access.manage` at that Operation | Operation roles within the global `delegable` cap, bound at the Operation or one under it | narrow or shadow a global grant, bind at `*`, `station:` or `config:`, or reuse a built-in role name |

An Operation policy therefore only adds. Its administrator is the built-in `controller` bound
at `operation:X` in the global policy ("Controller for X", as SIS has Controllers by region),
not a separate role.

### Delegation never escalates

An editor may add an action to a role, or bind a role at a scope, only if they hold that action
there through the access tiers. A rule that reaches down
the tree needs the action held at every Operation it reaches. Removing an action or a rule needs
only `access.manage`. The global `delegable` cap lists the Operation actions an Operation's own
roles may hold; by default every one but `access.manage`, `approval.class`, `compartment.cover`,
`mission.delete`, `run.delete`, `secret.provide` and `secret.reveal`, so a delegate cannot appoint deputies, give standing green ink, open the
Operation to a compartment, delete its Missions or answer an Agent's requests for secrets. A cap that adds any of those is shown. A compartment
grant does not count towards what an editor may hand out. What a changed tree or cap leaves without effect
is skipped and listed as orphaned; the rest of the record stays in force.

### Changing them: routes

Every write names the revision it read (`If-Match`; `428` without, `409` when stale or the
provider is read-only), is checked by the guards (`400` with the reason) and audited
(`access.update`, `access.remove`, `access.refused`, `account.update`, `account.secret`,
`account.refused`; never a secret). With an authorizer plugin the chief tier still applies and
the writes answer `409`.

| Route | Needs |
| --- | --- |
| `GET /v1/user/access` | `access.read` at `config:access` |
| `PUT`, `DELETE /v1/user/access/roles/{role}`, `PUT /v1/user/access/{rules,delegable}` | `access.manage` at `config:access` |
| `PUT /v1/user/access/chief` | the same, and a chief |
| `GET`, `PUT`, `DELETE /v1/user/access/sign-in` | `access.read` / `access.manage` at `config:access` ([the sign-in policy](#the-sign-in-policy)) |
| `DELETE /v1/user/access/factors/{person}` | `account.manage` at `config:accounts` ([setting up a factor](#setting-up-a-factor)) |
| `GET /v1/user/access/check?subject=&action=&resource=` | `access.read` at the resource |
| `GET /v1/user/operations/{op}/access`, `PUT`/`DELETE .../access/roles/{role}`, `PUT .../access/rules` | `access.read` / `access.manage` at the Operation |
| `GET /v1/user/accounts`, `PUT /v1/user/accounts/{name}`, `POST /v1/user/accounts/{name}/secret`, `POST /v1/user/accounts/{name}/unlock` | `account.manage` at `config:accounts`; a `groups` change also `access.manage` at `config:access` |
| `DELETE /v1/user/accounts/{name}` | `account.manage` at `config:accounts`; removes the account and everything that can sign in or act as it ([removing an account](#removing-an-account)) |
| `GET`, `POST /v1/user/accounts/{name}/pins` | `account.manage` at `config:accounts` ([certificate pins](#certificate-pins)) |

### Removing an account

`DELETE /v1/user/accounts/{name}` removes the account from its provider and, in the same act, everything
that can sign in or act as it: its certificate pins and map entries (kept by account **name**), and, by person
ID, its second factor, passkeys, sign-ins, personal API keys and Bohío keys. It is audited `account.remove`
before anything is taken and `account.remove.cleared` with what was taken and what was left. A chief's account only
a chief removes, and nobody removes the account they are signed in as.

The person IDs cleared are the account's own and those the roster of people seen has under its name, and each is
asked of the directory first: a person it still has, under that name or another, keeps everything (a key account
that shares a person's name is removed alone), and so does one it did not answer for, since a directory that is
down is not a person who is gone. The answer says what was left in `kept` (`id`, `name`, `because`: `in_directory`
or `directory_did_not_answer`, and `now`, the name the directory has for them), and so does the audit record. Every
person that would be cleared is judged as a chief by the roster's ID, name and groups, not by the account's name
alone: only a chief clears one that is, and nobody clears themselves. What only records history stays: the audit log,
the roster of people seen, conversations and preferences, and grants that name the person (a person the
directory no longer knows is answered no).

An account that disappears from its directory or file without AI6 being asked leaves its pins under its name,
and nothing removes them by itself: a directory that does not answer is not an account that is gone. Making an
account whose name still has pins or map entries is refused (`409`), naming what is left; `DELETE` on that name
clears them (it answers `404` when nothing is held under it).

Access rules that name the account (`account:NAME`) are policy a person wrote, so removing the account leaves
them. Making an account a rule still names is refused (`409`), naming each rule, so that the new account does
not silently hold the earlier one's role: remove the rule, make the account, then grant it what it should have.

Accounts are made, disabled, reset and removed; a new password is
shown once and is in no audit record or log. `ai6ctl access` and `ai6ctl
accounts`, the Access page of Outer Office and Moneypenny (`access`, `propose_access_change`,
`propose_account_change`, always confirmed by the person) reach the same routes with the person's
own rights.

## Login limits

Universal Exports counts every password or key try before an Authenticator is asked, with the
`coqui-access-kit` throttle. A try is counted against its client address (and, for IPv6, its /48
network), against the account from everywhere, and against the address at that account. A try past
a count is refused with `429 Too Many Requests` and a `Retry-After`, even if its secret is right, and an account's failures from
anywhere make each try at it slower (`slow_after`, `slow`, `slow_most`). A try that signs somebody in
is taken back, and so is one nobody could judge (the directory, a provider or the Registry did not
answer, or the waiting sign-in it was counted at is gone): an outage uses up nobody's tries. A request
that names a waiting sign-in, or presents a passkey, is counted against its address the same way and taken
back when it was right, so people behind one address do not hold each other off by signing in. A
[Kerberos ticket](#single-sign-on-kerberos) is counted against its address in a count apart, so computers whose
tickets are refused hold nobody off from another way in. What is no
guess but makes the gateway store something (a passkey challenge, a factor or a passkey a signed-in person
begins to set up) is counted by the minute, `login_tries_per_address` for an address and `per_account` for a
person, and is never taken back; attaching to a Run is counted by the minute as well
(`[unex.gateway] attach_tries`). A person
held off is told how long to wait, the same whether the name exists or not: when the limit clears
where it is their own doing (their address, their own device, an account held off for how it was
tried), and the whole window (15 minutes by default) after a count that holds other people's tries
(the account from everywhere, a network, the unknown), so a time never shows when others tried. A method the sign-in policy
does not offer from here is refused before it is counted. The `[login]` table holds the counts
(`window`, `per_account`, `per_network`, `per_account_all`, `per_device`, `per_unknown`, `slow_after`,
`slow`, `slow_most`, `refusal`, `per_person`, `per_person_day`, `day`, `held_most`, `checks_most`, `checks_wait`, `checks_kept`, `records_most`,
`device_days`); `login_tries_per_address`, `client_address_header` and `trusted_proxies` stay as keys of
the record. `login_tries_per_name`, `[login] address_window`, `[login] name_window` and `[login] forget_every` no longer
do anything: they are read, and the gateway names each one a record still sets in a notice at
start, so a record written for an older build still starts. A name's tries from everywhere are now
`[login] per_account_all`, one address's at one account `[login] per_account`, and every try is
counted over `[login] window`. The settings are read live: a change rebuilds the throttles, the
shared counts stand in the Registry and what this process holds starts over. The gateway listens on
loopback behind a reverse proxy, so name the header the proxy fills with the client address
(`x-forwarded-for` or `x-real-ip`) or all clients share one count.

**The device mark.** A complete sign-in from a browser sets the cookie `__Secure-ai6_device` (`Path=/v1/auth`,
`HttpOnly`, `Secure`, `SameSite=Strict`, `[login] device_days` long, 30 by default; 0 sets none). It is
a mark of the kit, bound to the person and to a generation the gateway keeps for them, and it gives that
browser a budget of its own (`per_device`) at that person's account that guessing from elsewhere cannot
use up. It is never a factor and never a session: a wrong password with it is a wrong password. A
password change, a removed account and every sign-in ended at once (`account.factor.revoke`) raise the
person's generation and so drop every mark; a mark copied to a sign-in at another account buys that
account nothing.

**An administrator's unlock.** `POST /v1/user/accounts/{name}/unlock` (`account.manage` at
`config:accounts`, audited as `account.unlock`; `ai6ctl accounts unlock NAME`, which also takes the name of a
person who signs in through a directory and has no account here; the Unlock button on the account in Outer Office) forgets what was counted against the account from everywhere and against its
person's later steps, at every gateway that shares the Registry (`Throttle::clear_account` and
`clear_person`). If the counts could not be cleared the answer is `503` ("the counts were not cleared"), and the
audit record `account.unlock.failed` follows `account.unlock`. What one address or one device counted at the
account stays and ends with the window.

**What a flood costs the Registry.** A try that is let through writes up to three documents (its address, its
/48 network, the account from everywhere), and settling a try that was no failure writes them again. A try
refused for its address or its device is one read. One refused because its account or its network is held off is
counted at its address and taken back, two writes. What refused a try is then answered from the gateway's
memory for the seconds of `refusal` (2), so neither is paid for each try: guessing at one name, from one
address or from any number of them, costs each gateway about a write a second, and an unlock at another
gateway is seen as soon. Guessing at many names from many addresses is bounded by `records_most` documents,
past which new addresses share one record of `per_unknown` tries: while such a flood goes on, a person at an
address and a browser the gateway does not know may be held off, and a browser that carries their device mark
is not. **Memory:** each password check takes the memory its hash names (19 MiB by default for Argon2id), and the
tries a name's failures slow (`held_most`, 64 at once) are checked when their wait is over. All the password checks of a
gateway process share one bound, `[login] checks_most` (8 by default): a sign-in, a password at a second step, a
second-factor code and the making of a password for an account each take a place while they hash, so the checks hold at
most `checks_most` times the memory of a hash together, whatever the number of tries, names or addresses. The place is
taken after a try is counted and has waited out its slowing, so a slowed try holds none. A check that finds no place waits
`checks_wait` seconds (2) and is then refused as busy: 503 with `reason` `unavailable` and a `Retry-After` of that many
seconds. It is not counted as a failed try, and it reads the same whether the name exists or not, because it is refused
before the name is looked at. `checks_kept` (2) of the places are never taken by a stranger: a browser that holds a
device mark of the account (the mark is made for one account and one browser, so nobody holds one for another account),
a sign-in at its second step and an administrator making a password may take any place, so a flood of strangers' tries
leaves the owner's marked browser a way in. The gateway cannot read a hash's parameters before the check (the provider
holds the hash), so the bound is on the number and not on the memory: a hash that names more memory than the default
(an old or imported one) takes one place like any other, and `checks_most` times the largest such hash is what a host
must have. Each check runs on one of as many threads as there are places, and the C library may keep a hash's
memory for each of those threads afterwards: a gateway that ran them all goes on holding about what they took. Lower `checks_most` on a small host (a 512 MB gateway with 110 MB at rest holds eight 19 MiB checks with room to
spare), and change it in the record: a running gateway follows it, the places already taken staying taken. A check that a
directory outside the gateway answers (LDAP, the system's accounts) takes a place too, since the gateway cannot tell
which provider hashes here: while such a directory hangs, its checks hold places until it answers or gives up, and
strangers' sign-ins are refused as busy meanwhile. A bearer API key's hash is SHA-256 by default, which takes no
memory, and is not bounded; with a key provider's `key_hash` set to Argon2id each request that carries a key hashes
once for every key kept, outside this bound: leave it at SHA-256, which suits a key nobody can guess.

The limits are the site's, not each gateway's. Several gateways that share a Registry and the same
`[unex] relay_key` count in the Registry (families `throttle-login`, `throttle-resume`, `throttle-ticket`,
`throttle-asked` and `throttle-ticket-asked`, one sealed document for each record the kit keeps, named by an HMAC under a key made from
the relay key, so the Registry holds no address or account name in a form a reader can guess), so tries that alternate
between gateways are refused after exactly the count above, not after it at each gateway. Sign-in,
cookie resumes, tickets and what is only asked for are counted apart; attaches are counted by each gateway for itself. A try the Registry cannot count (it cannot be written, or the
gateway's relay key is not the one the others hold) is counted by this gateway alone and writes nothing; one
that does not answer within `[unex.relay] registry_wait` (5 seconds) is refused with `429` (and its count, should
the Registry write it later, is taken back), as a
counted refusal is: a try that may exceed the budget is never let through by a Registry that hangs. Every
gateway that shares a Registry holds the same relay key; a gateway that holds none cannot count for the site, so it
counts for itself alone and reports it while other gateways are up (`gateway-relay-key`, "no relay key is
loaded while other gateways are up"): that is a fault to correct, not a mode. The documents of the
retired family `login-tries` are removed once, the first time a gateway with a verified key sweeps; nobody is
locked out by the change, and sessions are untouched. While a process other than the gateways can write
the Registry's factor rows (a Station, until the gateways have their own database role), a writer
that deletes `throttle-*` documents puts the budget back to each gateway's own; it cannot forge one.
