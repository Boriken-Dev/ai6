# Configuration providers

A provider holds records of each **family**, each record either **global** or one
**Station's** own. A Station reads its own records over the global ones, key by key; a
family with one record (a singleton, keyed `settings`) takes the Station's whole when it has
one. The provider hands out only configuration that passed every check: an invalid one is
refused, and a running Station keeps the last good one.

## Families

Every family is a record of the configuration provider (the shared database in a deployment);
the "File" column is the name its records take in a family file, and so what a document named for it holds. "Edited in"
says where a person changes it: [`ai6ctl`](configuration.md#ai6-config-and-ai6ctl) and the gateway's `/v1/user/roster/{kind}`
routes (with `/schema` for the form), with Outer Office's Roster page for the ones it shows. The
`plugin`, `tls`, `cables` and `unex` families decide whom a Station or the gateway trusts: each has
its own action (`config.manage` on `config:plugin`, `config:tls`, ...), and a record that gives up
more than the stored ones do (a SHA-1 pin, a publisher that alone admits a library, a wider
TLS profile, `cross_operation = "station_grants"`, an inline credential) is held back with its
findings until it is sent again with `confirm`: `ai6ctl` asks, or takes `-y`. A tightening or a
no-op is stored at once.

| Family | Directory provider file | Station's own | Singleton | Applies | Edited in | Holds |
| --- | --- | --- | --- | --- | --- | --- |
| `operation` | `operations` | no | no | live | Roster page, route | `[operation.<id>]`, sleepers included |
| `agent`, `role`, `fragment` | `agents` | no | no | live | Roster page, route | `[agent.<codename>]`, `[role.<id>]`, `[fragment.<name>]` |
| `assistant` | `agents` | no | yes | live | Roster page, route | `[assistant]`, Moneypenny's settings |
| `cover` | `covers` | no | no | live | Roster page, route | `[cover.<name>]` |
| `theater` | `theaters` | yes | no | live | Roster page (Theaters), `ai6ctl`, route `theaters` | `[theater.<id>]` |
| `loadout`, `sandbox`, `mcp`, `overlay`, `secret`, `secret_provider`, `pool` | `loadouts` | yes | no | live | Roster page, `ai6ctl`, routes `loadouts`, `sandboxes`, `mcps`, `overlays`, `secrets`, `secret_providers`, `pools`, each under `config.read` and `config.manage` on `config:<family>` | `[loadout.<agent>]` (its `env` holds non-secret values, shown to anyone who reads it), `[sandbox.<name>]`, `[mcp.<name>]`, `[overlay.<name>]` ([overlays](loadouts.md#overlays)), `[secret.<name>]` (references, never values; a credential written in a [pool account](credentials.md#account-pools) that allows it is moved into one named `pool.<pool>.<account>.<key>.<hex>` when the gateway takes the write), `[pool.<id>]` (`credential_scope` names the scope key that seals such a credential, `global` unless set) |
| `cables` | `cables` | yes | yes | live, in Stations | Roster page, `ai6ctl`, own action and confirmation | the whole record: grants, inbound, channels, limits |
| `plugin` | `plugins` | yes | no | restart | Roster page, `ai6ctl`, own action and confirmation | `[[library]]` entries, keyed by their `file` |
| `station` | `station` | yes | yes | live, but the keys named [below](#what-stays-restart-only) | Outer Office (Roster page, Stations > Settings), `ai6ctl`, route `station` | the whole record: the Station's runtime settings |
| `tls` | `tls` | yes | yes | live, for what a Station connects or accepts after it | Roster page, `ai6ctl`, own action and confirmation | the whole record: the Station TLS policy |
| `access` | `access` | no | yes | live, in Universal Exports | Outer Office Access page | the whole record: `[role.<name>]`, `[[rule]]`, `chief` and `delegable` |
| `operation_access` | `operation_access` | no | no | live, in Universal Exports | Outer Office Access page | `[operation_access.<id>]`: an Operation's own `[role.<name>]` and `[[rule]]` |
| `unex` | `unex` | no | yes | live, in Universal Exports, for the keys [named below](#what-stays-restart-only) | Roster page, `ai6ctl`, own action and confirmation | the whole record: Universal Exports' sign-in, limits and assistant |
| `compartment` | `compartments` | no | no | at each call | Outer Office Compartments page | `[compartment.<id>]`: [need-to-know access across Operations](compartments.md) |
| `review` | `reviews` | no | no | live | Roster page, route | `[review.<name>]`: [review policies](review.md) |
| `charge` | `charges` | no | no | live | Roster page (Charges), route `/v1/user/roster/charges` | `[charge.<scope>]`: [charges](charges.md), keyed `m`, `operation:<codename>` or `station:<id>` |
| `registry` | `registry` | no | yes | live, in Stations and Universal Exports | Roster page (Registry limits), `ai6ctl`, route `registry`, under `config.read` and `config.manage` on `config:registry` | the whole record: [the Registry's limits and the provider's](records.md#limits-the-registry-record) |

A Station polls its provider every `[provider] poll` seconds. A family that applies live
reaches requests, the scheduler and new Runs at once; running Runs keep what they
started with. A changed family that applies at restart is logged and listed at check-in in
`config.needs_restart` by name. A revision that fails its checks is refused once: logged,
audited as `config.refused`, and reported at check-in.

## What stays restart-only

A change to one of these is stored and audited like any other, then logged and listed at check-in
in `config.needs_restart` until the program restarts. Every other key of every family applies at
the next poll. These cannot, because what they configure is a listener, an identity, a loaded
library or a pool already allocated:

| Where | Keys | Why |
| --- | --- | --- |
| `ai6.cfg` | listener address, Station ID and identity, the provider and Registry location | They locate or name the process before it reads a record, and a bound listener has one address. |
| `plugin` | the whole family | A loaded library is held open and, on Windows, locked, so it cannot be swapped under the Station. |
| `station` | `[providers.<id>]` | Configures a provider library as it is loaded. |
| `station` | `[publisher]` `queue` and `control_queue` | The queue of events waiting for Universal Exports and the channel of Mission controls are allocated when the Station starts. |
| `unex` | the sign-in providers, directory, authorizer and accounts, `proxy_*`, the access cache, `key_ttl`, `provider_config_depth` | Provider libraries are loaded and configured when the gateway starts. |
| `unex` | the `[gateway]` keys `runs`, `clients_per_run`, `scrollback_events`, `frame_bytes`, `input_frames_per_second`, `input_queue`, `fanout`, `buffer_budget_bytes` and `client_slots` | Pools already allocated: the gateway's per-Run buffers, queues and connection slots. |

Applied at the next poll, with a request, turn or poll already running finishing on what it
started with:

- The `station` record's other keys and tables: capacity, watchdog, roles, labels, the scheduler,
  Sources, Theater probes and their pace, the API's refused-body drain, the attach hub's new rooms,
  the HTTP timeouts and pauses of the links to Universal Exports (`[publisher]` apart from the
  two queues, and `[attach]` `call_margin` and `command_wait`), and `[peers]` (`handshake_timeout`
  on the next connection; the pairing switches, lifetimes, `pin_attempts` and `max_connections`
  by restarting the Station's own peer listener loop in place). A long poll in flight ends by the
  timeout it began with; the next one uses the new one.
- `cables`, `theater` and `tls`.
- In Universal Exports: the sign-in policy; Moneypenny (on or off, her Agent, her limits and views,
  `route_text_bytes`); `[controls]`, `[timeline]`, `[search]`, `[attach]` and `[text]`; the
  `[gateway]` keys read per request (`board_runs`, the access-token and session keys,
  `compartment_audit`); `attach_token_ttl` and `write_lease_ttl`, which last that long for the
  tokens and leases issued after the change; and `station_token_min_bytes` and `origin_bytes`.
- The `unex` record's `[login]` table, `login_tries_per_address`, `client_address_header` and
  `trusted_proxies`: the login and resume throttles are rebuilt when any of them changes. The counts
  the Registry holds stand, so nobody held off is let through; what one gateway holds in its own
  memory starts over. `login_tries_per_name`, `[login] address_window`, `name_window` and `forget_every` are
  read and ignored (a notice names them at start).

The gateway's Station token and public origin come from `ai6.cfg` and cannot change while it runs,
so a `station_token_min_bytes` or `origin_bytes` they do not satisfy is refused and logged by Universal Exports,
and the earlier values stay.

Moneypenny is built when the gateway starts even while `assistant` is off, so that a later change
can switch her on: the pages directory (`[unex.pages] dir`) is created at start whether or not she
answers.

The `tls` family applies to a connection made after the change: the policy a Station reports and
warns of at check-in changes at the next poll, and a TLS client or the `ai6 peer` command reads
the record each time it connects or runs. A connection already open keeps the policy it was
made under.

The `cables` record applies to the Station's relay at the next poll: grants, inbound choices,
channels, fan-out, rates, body size, lifetimes and `cross_operation` take effect for the sends and
deliveries that follow, and a Cable already stored keeps what it was sent with. Universal Exports
builds the relay it uses for a Liaison call from the record as it is when the call arrives.

A changed `theater` record builds the transport of each new or changed Theater and forgets a
removed one at the next poll; a Run already on a Theater keeps the transport it started with, and
a Theater a Mission's ephemeral template made is left alone.

## The directory provider

A directory holds one file per family, named for it: `operations.toml`, `agents.yaml`,
`station.cfg`, and so on, with any of the five extensions. Two files for one family
(`agents.toml` beside `agents.json`) are refused, naming both. `ai6.cfg` in the same directory
is the bootstrap file, which no family is named for. A Station's own records go in
`stations/<id>/`:

```text
config/
  ai6.cfg
  agents.toml
  operations.toml
  theaters.yaml
  station.cfg
  stations/
    hq-1/
      station.toml        # hq-1's own runtime settings over station.cfg
```

The directory is read-only: edit its files by hand or through version control. Its revision
is a digest of the files a Station reads, so a Station notices a change at its next poll.

## The SQL provider

`sqlite:PATH` or a `postgres://` URL keeps each family in a table, `ai6_config_<family>`, with
the columns `scope` (`''` for global, `station:<id>`), `key`, `definition` (a JSON object
with the keys the record has in its file) and `revision`. `[operation.G]` with
`roster = ["007"]` is the row `('', 'G', '{"roster": ["007"]}')`. Every change advances the
`config` row of `ai6_clock` and is checked, in the same transaction, against every view it
touches: the global one and each Station's with records of its own. A tool that writes the
tables directly advances that row in the same transaction, or Stations do not see the change.

## The Registry

The Registry holds what Stations write as they run: check-ins, leases, the Headquarters
term, Runs, Cables, approvals and audit. It stays a store of its own: by default the
provider's database when that is SQL, so one PostgreSQL location configures a whole HA
deployment, else `registry/` in the state directory. Configuration can live in a git
checkout while the Registry lives in PostgreSQL.
