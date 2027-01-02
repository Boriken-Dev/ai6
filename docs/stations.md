# Stations and failover

A **Station** is a node running the `ai6` daemon. It checks in to the shared Registry
with its roles, labels, capacity, active work, the Operation checkouts it has and its
host's CPU and memory (`resources`). One
control Station holds the Headquarters lease at a time and is the **Headquarters Station
(HQS)**; M's authority follows that lease.

A Station's roles and labels are its `station` record ([Configuration](records.md#the-station-record)):
`stations/<id>/station` (the file, in any format) in a configuration directory, or the `station:<id>` row of a
SQL provider, over the global `station` record. Start a Station with both roles, the
default:

```console
ai6 serve --station hq-1
```

A standby control Station takes over the Headquarters lease if it expires
(*relocation* to a *fallback Station*). The lease carries an election **term** that grows
each time a different Station takes it; Run leases draw their fencing tokens from it
([Recovery](missions.md#recovery)):

```toml
# stations/hq-2/station.toml
roles = ["control"]
```

An execution-only Station (an *outstation*) runs work but cannot hold the lease:

```toml
# stations/lab-gpu/station.toml
roles = ["execution"]
labels = { gpu = "yes" }
```

The default roles are `control` and `execution`. Every Station is also labeled with its
Station ID, host and operating system; the record's `labels` adds more.

The record's tables bound and pace the Station's own work: how often it checks in
(`[scheduler] check_in`), how long its leases on Missions last without a renewal
(`[scheduler] lease`, 180 seconds by default: keep it well above the longest a check-in takes on a
distant Registry), how much it holds for Universal Exports (`[publisher]`), how it
probes Theaters and re-attaches to Runs, how long its secret leases last, and so on, each
key with a default ([Station runtime limits](records.md#station-runtime-limits)). Its
`[providers.<id>]` tables configure the handlers, terminals and safe houses it builds:

```toml
# stations/hq-1/station.toml
[scheduler]
check_in = 5

[providers.pty]
scrollback = 2000
```

Configured choices that differ from a default are reported at information level when applied. Outer
Office's Station settings and Theaters views show the settings with their defaults. A choice
that widens what an Agent can reach appears as a risk status badge. A feature or policy the
Station could not apply gives a warning with the reason. An ambient credential found by a
Theater probe also gives a warning.

A Mission's Timeline tells the operator when `agents = "auto"` chooses remote hands and names
what field mode needs. When a detached Run starts without a Cable endpoint under
`cables = "optional"`, the Timeline explains which Theater capability was missing.

[Chief of Station](chief-of-station.md), [Identity, pairing and the gateway link](identity.md),
[the Station's Bohío node](bohio-node.md) and
[provider libraries](provider-libraries.md) have pages of their own. For the root key, the
certificates that let Stations and Universal Exports trust each other and their renewal, in order,
see [Certificate trust across a fleet](certificate-trust.md).

## Serving Operations

Operations are global: they live in the `operations` file, and no Station owns one. A Station
runs an Operation's Missions when its labels satisfy the Operation's `station_labels` and, for
a local Operation, when it has the checkout. One Station can serve many Operations, and
one Operation can be served by many Stations.

When an execution Station's own host runs an Operation that has a `repository` and a `path` that
does not exist on the host yet, the Station clones the repository into a folder beside the target
in the background (one clone at a time, as its own user) and renames it into place when whole.
Only then does the Station report the checkout at check-in. An existing path is never touched, a
failed clone retries with a growing wait and raises a `checkout-clone` health event (with any
password masked), and stopping the Station stops any running clone and removes its unfinished
folder. Two Stations sharing a folder (such as a network mount) do not clone over each other: the
rename that finds the target already there drops its own copy. Set `[ops] clone_missing = false`
on the `station` record (or `clone_missing = false` on the Operation) to keep checkouts by hand;
both apply live. A clone may take `[ops] clone_timeout` seconds, 600 unless set.

## Placement

The Headquarters Station places each queued brief with M's placement. For one Mission it
considers every Station that has checked in, each Theater that Station reaches (see
[Theaters](theaters.md)) and each Agent posted to the Operation, and keeps the
combinations that pass these checks:

| Check | A Station, Theater or Agent is ruled out when |
| --- | --- |
| Operation `stations` | the Operation lists Stations and this one is not among them |
| Mission `stations` | the brief narrows to Stations and this one is not among them. A Mission can only narrow the Operation's list, never widen it |
| Role | the Station has no `execution` role |
| On | somebody [turned it off](chief-of-station.md#turning-a-station-off-and-on), whether it checks in or not |
| Health | its last check-in is older than `[registry.limits.stations] gone_dark_after`, 180 seconds by default (gone dark) |
| Capacity | its capacity is 0, or it already holds that many Missions: its leases or the Runs it reported running, whichever is more |
| Resources | it reported less free memory than `min_free_memory_mb` (default 512) or a CPU busier than `max_cpu_percent` (default 95). The same limits rule out a Theater by its own sample. A figure that was not reported never rules anything out |
| Theater binding | the Operation's `theater` names a different Theater |
| Theater reachable | the Station cannot reach the Theater now (no transport provider, or the last contact failed), or has not reported what its transport can do |
| Theater capabilities | neither mode below is possible: field mode needs a route to the provider's API and either a runner on the Theater (reached with `run` on another host), `terminal` and `files` on the Station's own host, or, for the detached wrapper on another host, `run`, `files`, a POSIX host and a declared harness; remote-hands mode needs the transport's `run`. `agents = "local"` or `"remote-hands"` allows only that mode, and the reason names the missing capability |
| Theater requirements | the Theater declares `requires` and the Station's probe has not checked them yet, or its `os`, `tools` or `disk_mb` are unmet (see [Fitting a Theater out](theaters.md#fitting-a-theater-out)) |
| Harness | in field mode, the Theater lists `requires.harnesses` and the Agent's handler is not among them or is not installed there; that Agent is ruled out on that Theater only |
| Labels | `station_labels` is not satisfied. Patterns are globs matched against the Station's labels overlaid by the Theater's |
| Checkout | in field mode on the Station's own host, the Operation has a local `path` and the Station does not hold it (while the Station is cloning a missing checkout, placement says it is fetching the project). On another host, and in remote-hands mode, the checkout is on the Theater, so the Operation must be bound to the Theater or the Theater must set a `workdir` |
| Handler | the Agent's handler is not available on the Station, so the next qualified Agent is the backup. A Station that did not report its handlers is not excluded |

Each (Station, Theater) that remains gets a load **score** from 0 (idle) to 4, the sum of
four shares from 0 to 1: the Missions the Station holds against its capacity, how busy the
CPU is (the CPU percent, or for a Theater the load average per CPU), the memory in use, and
the Station's Runs on that Theater against its capacity. A Theater on the Station's own
host is judged by the Station's sample. A figure that was not reported adds nothing, so a
Station that reports no resources scores on its Missions alone. The Operation's `placement`
decides the order: `spread` (the default) puts the lowest score first, `pack` the highest
(see [Operations](operations.md#spreading-or-packing-work)). Equal scores keep the order
without scores: the least-loaded Station first (the deciding Station wins a tie, then Station
ID), the `local` Theater before other Theaters, then the Agent with the highest priority.

The Headquarters Station judges each Station on what that Station published, never on its
own: a brief that names no Agent is offered, on each Station, the posted Agents whose handler
that Station has (so a handler the Headquarters Station lacks is no obstacle), and a Station
at its published capacity is passed over. The first choice whose Agent and Operation are
within their `max_concurrent` is taken; when there is none, the brief waits. Each choice also
says its mode:
`field` runs the harness on the Theater, `remote-hands` runs it on the Station and acts on the
Theater through its transport (see [Theaters](theaters.md#two-ways-to-work-on-a-theater)).

Ask before launching: `GET /v1/user/operations/{id}/placement-preview` on Universal
Exports (needs `mission.read` on the Operation) returns the eligible choices, best first,
each with its `score`, and a reason for every rejection. Outer Office's Stations view has a
**Placement preview** panel for it, and each Station card shows the host's CPUs, CPU busy,
load, free memory and when they were sampled (`unknown` for a figure not reported); a
Theater's tooltip shows its own and how many Runs run there. `ai6ctl stations` prints
the same figures as columns. Linux and macOS report their own one-minute load average. Windows
keeps none, so a Windows Station estimates one the way Python's psutil does: every
`load_sample_every` seconds (default 5, `0` leaves the load `unknown`) it reads the processor
queue, the threads waiting for a CPU, adds the CPUs that are busy (CPU percent times the
CPUs) so the number compares with a Linux host's, and folds the sum into an average with a
one-minute window. It is an estimate, and `unknown` until a full sample exists. The query parameters `agent`, `role`, `stations` and `tags` narrow it the
way a Mission would. The preview uses the Operation's policy as the Headquarters Station
published it at its last check-in, and it lists every Station in the Registry, not only
those hosting the Operation.

## Terminal

The Station, not the Agent, decides which terminal provider harnesses run in. It uses
an available provider that suits what the handler declares: one without a terminal,
preferring `pipe`, for a harness that speaks JSON (Claude Code, Codex), else preferring
`pty`. The `station` record's `terminal` pins one, and a Mission whose harness the pin does not suit
is refused at start. See [Terminals](terminals.md).

## Shared Registry

Stations sharing a Registry coordinate check-ins, leases and Headquarters election. The
Registry is a directory every Station mounts, a SQLite file for a single Station, or a
PostgreSQL database for Stations that share no filesystem. The bootstrap file `ai6.cfg`
names it in `[registry] location` (or `ai6 serve --registry LOCATION`): a directory,
`sqlite:PATH` or a `postgres://` URL. Without one the Station uses its configuration
provider's database when that is SQL, else `registry` in its state directory; the `ai6`
command reads the same file, and so does Universal Exports. One SQL
location therefore configures a whole HA deployment:

```toml
# /etc/ai6/ai6.cfg
[provider]
location = "postgres://ai6@db.internal/ai6?sslrootcert=/etc/ai6/db-ca.pem"
password = { provider = "file", key = "db-password" }   # relative to this file
```

In a directory Registry lease expiry uses each Station's clock, so Stations need
synchronized clocks; a SQL Registry uses the database's clock. Check-ins expire after 45
seconds; a Station whose check-ins lapse has *gone dark* and its leased briefs are
recovered by the Headquarters Station: a Run a runner still supervises is adopted by
another Station, any other is lost and tried again ([Recovery](missions.md#recovery)). The
Headquarters lease lasts 60 seconds between renewals; `ai6.cfg`'s `[registry]
headquarters_lease` sets how long a standby control Station waits before taking over from one
that went dark.

The Headquarters Station also sweeps its book each round. A brief whose claim ran out while the
Registry already holds that its latest Run ended the Mission is filed as that Run ended it, not
queued for another. A Mission *verifying* on a Station that has been dark for longer than
`[registry.limits.stations] verifying_gone_after` (6 hours by default; no floor; `none` never
reports) gets a Report of kind `verifying_gone` naming the Station and since when. Nothing is
failed: the Mission keeps its Operation's place until the Station returns or a person settles it.

A Mission *verifying* longer than `[registry.limits.stations] verifying_report_after` (24 hours by
default; no floor; `none` never reports), on any Station, gets one Report of kind `verifying_stuck`
for its Operation, naming the Mission, since when, the Agent that keeps the Operation's charge and
that charge's last turn. It is filed whether or not the Station is up, and nothing is failed.

In a SQL Registry each kind of record has its own table. Each open compares the tables and
indexes this build needs with what the database's catalog holds, under the same lock two Stations
opening together wait on, and makes only what is missing, so a new table needs no script. Nothing
runs when nothing is missing, so a role with no `CREATE` right starts on a database someone else
keeps up to date. A role that cannot make what is missing stops at start, naming itself, the schema
and what is missing: start that build once as a role that may, or create them from
`crates/ai6/src/directorates/registry/sql/schema/postgres.sql`, and grant them to it. A database whose schema version is newer than the Station knows is refused,
when it is opened and on every write.

**Moving to schema 7.** These records are kept in tables with a column for each field; an earlier build kept each as
text. Schema 3 moved the first three rows of the table, schema 4 the next four, schema 7 the last, schema 6 the five before it and
schema 5 the others; a
database of an earlier schema moves all it has left at once.

| Records | Table | Before | Its key |
| --- | --- | --- | --- |
| The audit log | `ai6_rec_audit` | `ai6_audit` | `id` |
| Station logbooks | `ai6_rec_logbook` | `ai6_logbooks` | `station` |
| Runs | `ai6_rec_runs` | `ai6_runs` | `run_id` |
| Green ink requests and decisions | `ai6_rec_approvals` | `ai6_approvals` | `operation`, `id` |
| Class authorisations | `ai6_rec_class_authorizations` | `ai6_class_authorizations` | `operation`, `id` |
| Final reports of Runs | `ai6_rec_final_reports` | `ai6_final_reports` | `run_id` |
| Charges | `ai6_rec_charges` | `ai6_charges` | `scope` |
| Usage ledgers: a Mission's, each Run's, each day's | `ai6_rec_usage` | `ai6_usage` (`ledger`) | `operation`, `mission` |
| The timeline | `ai6_rec_timeline` | `ai6_timeline` (`event`) | `id` |
| Moneypenny's conversations | `ai6_rec_assistant_log` | `ai6_assistant_log` (`entry`) | `id` |
| Runs' contexts | `ai6_rec_run_contexts` | `ai6_run_contexts` | `run` |
| Run ledgers | `ai6_rec_run_ledgers` | `ai6_run_ledgers` (`header`) | `mission` |
| Their lines | `ai6_rec_run_ledger_lines` | `ai6_run_ledger_lines` (`line`) | `mission`, `seq` |
| Access tokens | `ai6_rec_access_tokens` | `ai6_access_tokens` | `token_id` |
| Cables, and their recipients | `ai6_rec_cables`, `ai6_rec_cable_recipients` | `ai6_cables` (`cable`) | `id` |
| Cable quotas | `ai6_rec_cable_quotas` | `ai6_cable_quotas` | `key` |
| Reports | `ai6_rec_reports` | `ai6_reports` | `id` |
| Their earlier revisions | `ai6_rec_report_versions` | `ai6_report_versions` | `id`, `report_revision` |
| Their links | `ai6_rec_report_links` | `ai6_report_links` | `report_id`, `kind`, `target` |
| Rated sources | `ai6_rec_report_sources` | `ai6_report_sources` | `source_key` |
| Report clearances | `ai6_rec_report_clearances` | `ai6_report_clearances` | `subject` |
| Quarantines | `ai6_rec_quarantines` | `ai6_quarantines` | `agent`, `scope` |
| Incidents | `ai6_rec_incidents` | `ai6_incidents` (`history`) | `agent` |
| Clearance grants | `ai6_rec_clearance_grants` | `ai6_clearance_grants` | `operation`, `agent` |
| Holds | `ai6_rec_roster_holds` | `ai6_roster_holds` | `operation`, `agent`, `route` |
| API keys | `ai6_rec_api_keys` | `ai6_api_keys` | `id` |
| Sleeper authorizations | `ai6_rec_sleeper_authorizations` | `ai6_sleeper_authorizations` | `operation`, `name` |
| The Missions' briefs, with their leases and holds, and the transcripts filed with them | `ai6_rec_briefs`, `ai6_rec_brief_transcripts` | `ai6_briefs` (`brief`, `outcome`, `held`, `clearance`, `provenance`), `ai6_brief_leases` (`meta`) | `key` |
| Mission handles | `ai6_rec_mission_ids` | `ai6_mission_ids` | `folded` |
| The counters they are numbered from | `ai6_rec_mission_counters` | `ai6_mission_counters` | `name` |
| Deleted Missions | `ai6_rec_mission_tombstones` | `ai6_mission_tombstones` | `mission_id` |
| Mission proposals | `ai6_rec_mission_proposals` | `ai6_mission_proposals` (`proposal`) | `operation`, `id` |
| How far each Source was read | `ai6_rec_source_cursors` | `ai6_source_cursors` | `operation`, `provider` |
| Pool accounts, and the Runs on each | `ai6_rec_accounts`, `seats`, `seat_accounts` | `ai6_accounts` | `pool`, `account` |

The first process of this build to open the database for writing (a Station, the gateway, `ai6 registry move`, or an `ai6`
command that changes what the Registry keeps) moves the rows, in one transaction, and any other that starts meanwhile waits
for it. A command that only shows something (`ai6 quarantine list`, `ai6 sleeper list`, `ai6 pools list`,
`ai6 registry brief`) moves and makes nothing: it reads what the older schema holds in the same place, and otherwise stops
and names `ai6 registry move`. Stop the Stations and gateways of the earlier build first: while the rows
move their writes wait, and afterwards they are refused. Each row is sent on its own, so a million audit entries take
about four minutes beside the database (PostgreSQL; under one on SQLite). Allow the service that long to start; it logs
how far it is.

- A process far from its PostgreSQL server (a statement takes over 5 ms) does not begin a move that would hold the
  database over a minute. It says so in its log, waits up to an hour for a process beside the database to move the rows,
  and then stops with the same words. Start a Station or the gateway beside the database, or, where none runs there, say
  `ai6 registry move`, which moves the rows from wherever it runs.
- `ai6 config check`, which changes nothing, says how many rows will move and which tables the start will drop, and names
  the rows that would stop the start and fails when there is one. The build before this one may go on running meanwhile.
- A row that cannot move stops the start, naming its table, its key and the reason. Nothing has changed then, as after a
  start that was killed, lost its connection or ran out of disk: the earlier build opens the database as before. The move
  needs about as much room as the tables it moves take, and as much again for PostgreSQL's log.
- An approval, an access token, an API key and a clearance grant last after the move exactly as long as before, and every
  sum of what was spent is the same: their times are kept to the nanosecond and costs in whole millionths of a dollar. An
  expiry past the year 9999 is kept as the last second of that year.
- Who runs what is the same after the move: each lease ends when it did, to the last digit, and counts for its Operation's
  caps, a held Mission stays held, a cancel that was asked for stays asked, and the next Mission gets the next number.
- Which account the next Run gets is the same after the move: limits, quota windows, priorities, the day's tokens and when each
  account was last used are kept as they were, and each claim that is live ends when it did. The board shows it as begun at the
  move. Of a Run that two Stations claimed an account for, one claim is kept, the one that lasts longer. A login sealed
  in the Registry isn't touched: it is in a table that doesn't move.
- A row that did not read was passed over before (an entry of a conversation, an event, a Cable, a token, a queued brief); it
  stops the move now, by name. So does a held brief whose two copies differ. No refusal quotes what a row says.
- A program that put briefs into `ai6_briefs` itself no longer finds that table: use the API or a directory Registry's `new/`.
- The earlier build cannot open the database once the rows have moved. The tables that moved are kept as `ai6_kept_*`
  (`ai6_kept_reports`) until the next schema, so the database and its dumps grow by about their size. What is deleted
  goes there too, in the same transaction: a Mission or a Run, a Report a person forgets, and what the bounds of the
  audit log, the conversations, the contexts, the ledgers and the timeline remove.
- What the last move kept is dropped by the next, in the same transaction: from schema 6 and from schema 5, the `ai6_kept_*` table of each
  record that schema moved; from schema 4, `ai6_kept_approvals`,
  `ai6_kept_class_authorizations`, `ai6_kept_final_reports` and `ai6_kept_charges`; from schema 3, `ai6_kept_audit`,
  `ai6_kept_logbooks` and `ai6_kept_runs`. The records themselves are in the tables those moves made and stay.
- A process that starts while the rows move waits up to an hour, says so in its log, and does not listen until it has
  opened the Registry: `/ready` refuses the connection rather than answering early.
- The first start of this build looks at every table with columns, under a lock another start waits for (up to ten minutes,
  and says so in its log), and keeps a digest of what it found beside the version (`coqui_db_schema.digest`). Every later
  start asks four questions instead and takes no lock. A start far from its database asks the configuration in one statement, declares the accounts of its pools in one transaction that writes only what changed, reads the nodes' documents in one statement, writes the audit records of its findings in one transaction, republishes its sealing key only when that changed, and reads its certificate's record once. What is left asks one question after another: measured with release builds against PostgreSQL behind 140 ms each way (3 pools of 5 accounts), a start with nothing changed took 13.7 s before it was ready and `ai6 config check` 5.8 s; a first start on an empty database, which makes every table, took about two minutes. A Station farther from its database than that waits for it before it listens.
- A start therefore does not notice a table, column or index changed by hand since. `ai6 config check` looks at each of them,
  names what one lacks or keeps otherwise, and fails then; it changes nothing. A digest that cannot be kept (a role that may
  not write `coqui_db_schema`, a reader that holds it, as a dump does, at the first start) is a warning in the log: the build
  works as well, and looks at every table at each start until one can keep it.
- A `pg_dump` holds the database as it was before the move or after it, never half of it. The move waits for a dump that
  is running. Restore one from before with either build; one from after with this build, or after `ai6 registry move-back`
  with the earlier one.
- To go back, stop every Station and gateway and run `ai6 registry move-back` with this build. It writes what was added,
  changed and removed since into the kept tables and gives them their names back; then start the earlier build. A later
  start of this build moves the rows again. The database is then of the schema it came from: one moved from schema 6 goes
  back to 6 and no further, since what schema 6 kept is gone; one moved from schema 5, 4, 3 or 2 straight to 7 goes back to
  that. A database this build made has nothing to go back to.
- The way back leaves the emptied tables (`ai6_rec_*`) where they are, for the next start of this build. It looks at them whole
  again, and stops naming one that was changed or removed meanwhile: leave them alone while the earlier build runs.

To mend a row that cannot move, start the earlier build again if the work cannot wait, and look at the row in SQL. The
refusal gives its key, whose columns are in the table above, and its text is `record`, or the column the table above names
beside it (`reports` in `ai6_logbooks`). Keep a copy of the text, correct what the reason names, or remove the row:

```sql
SELECT record FROM ai6_audit WHERE id = 'KEY';               -- keep this
UPDATE ai6_audit SET record = 'CORRECTED' WHERE id = 'KEY';  -- mend it, or
DELETE FROM ai6_audit WHERE id = 'KEY';                      -- go without it
```

Without its row an audit entry is missing from the log, a Run from its Mission's history (the Mission stays), a
logbook starts empty, and a charge starts as a new one. A green ink request without its row was never asked: what it
approved is approved no more, and an Agent that asks again waits for a person again. Then ask `ai6 config check` again, until it names none, and start this build.

Times in the audit log, the logbooks, the Runs and the final reports are kept to the microsecond: in SQL, `timestamptz` on
PostgreSQL and whole microseconds since 1970 on SQLite. Those of green ink and the charges are kept to the nanosecond, in
two columns on both: `expires_at` holds whole Unix seconds and `expires_at_nsec` the nanoseconds after them.

The schema files alone make a column or table: a table a database lacks is made when it opens,
and every table is then compared with the columns this build makes it with. One that lacks a
column, such as a database from before the Session-to-Run rename or one with a column dropped by
hand, stops the Station naming the table and column, and nothing is moved or altered. A column the build does not know, as a later build leaves after a
rollback, is allowed. A database made before this build may hold an `ai6_schema_steps` table; it
is left as it is and nothing reads it.

Every write but an audit entry's and a logbook's first takes the Registry's row in `ai6_clock`, so writers queue as they do on the directory's lock, and leases, the Headquarters term and Run
fencing behave the same on every backend. Audit entries and Station reports wait only for others of their own kind. A Station that stalls inside a write (a paused
VM, a half-open connection) loses its run after a quarter of the Headquarters lease,
so it cannot hold the others back from taking over: the statement, lock and idle
timeouts, and the connection's own, are derived from the Headquarters lease, and a
location that sets one itself keeps it. No secret is stored there: access tokens are kept
by digest, and credentials stay with Q.

PostgreSQL connections use TLS and verify the server: against the platform's trusted
roots, or only against `sslrootcert=PATH` when the location names a CA file. A location
may ask for less with `sslmode=require` (encrypted, server not verified) or
`sslmode=disable` (no TLS); `ai6 serve` and Universal Exports then print a warning at
start. Keep the password out of the location, where a process listing shows it: `ai6.cfg`'s
`[provider]` and `[registry] password` take a [secret reference](configuration.md#secrets):
`{ provider = "file", key = "PATH" }`, `{ provider = "env", key = "NAME" }` or `{ provider =
"inline", value = "…" }`; the last two are printed as a warning and reported at check-in. Messages print locations with the password hidden.

Stations and Universal Exports reach the Registry only through the `RegistryBackend`
traits (one per kind of record: briefs, Stations, Runs, Cables, approvals and so on),
which the directory (`FileRegistry`) and the database (`SqlRegistry`) implement; a program
embedding the Station can pass another store with `ServeConfig::registry`.

## A Mission record that does not read

A brief is a Mission's record. In the tables of schema 6 and 7 its columns are plain values, so a brief whose payload does not
decode (a column an earlier or later build wrote in another shape) still has its key, state, title, Operation, Agent, handle and
claim count. Every reader passes such a row over, and a cancel cannot reach it; `ai6 config check` names it (`unreadable brief
KEY`) and fails. Three commands work on one:

- `ai6 registry brief` lists the briefs that do not read, at most 200.
- `ai6 registry brief KEY` shows what the columns that read say of it, and why the whole does not. It writes nothing.
- `ai6 registry brief KEY --settle --keep FILE [--reason TEXT] [--by NAME]` writes every stored value of the row to `FILE`
  (which must not exist and is made for its owner alone; a failure to write it changes nothing), then files the Mission as
  ended by hand: `failed`, or as it
  was when it had ended, with the reason and who settled it as its outcome, no lease, hold or clearance, nobody owed a report to
  the Source, and the columns that read as they were. Its Runs, ledgers, reviews, handles and the audit log stay, and the audit
  log gets one entry, `registry.brief_settled`, naming the Mission and who. The row and the entry are written in one
  transaction, so two Stations asking at once settle it once and the other is told it reads. Stop the Mission's Runs by their
  own commands: a Station that held its claim finds it gone.

What the settle gives up is the row's payload (its tags, Stations, web allowance, data, provenance and the held or cleared
state), which is in `FILE` and nowhere else. A Registry of files does the same with the brief's file, which it moves to `failed`
with an outcome file; the original's bytes are in `FILE` as hexadecimal. Nothing settles by itself, and one key is asked at a
time. The build before this one reads the settled row, which is a row like any it writes.

## Records a newer version wrote

Two versions may share a Registry while an install is upgraded, and one version may be put back after a newer one ran. A
record the newer one stored can hold a field the older one does not know.

- **Most records are read without that field, and it is kept** when the older version writes the record again: people,
  accounts, Agents' records, a Sleeper's approval, spending, logbooks, linked issues, reviews, preferences. The log names the record and the
  field once. A record that is only ever written whole (a timeline event, a final report, a Mission's wait, a Source's
  cursor) holds what its last writer knew.
- **What says who may do something is not used past such a field**, since the field may be the limit. An API key, an app
  link, a sign-in and a session token of an assistant are listed and can be ended, and let nobody in at the older version.
  A hold holds the whole Agent or route it names, and a stopped Station stays stopped.
- **The rest is refused whole:** clearances, approvals, Agent roles, second factors, quarantines,
  briefs, Runs, charges, Reports, Cables, sealed values and leases, and the certificates and grants of a node.

One record that cannot be read takes no list with it: the others are shown, and the log names the one left out by its key,
never by what it holds. Quarantines, Runs and the sum of a day's spending are the exception. They answer with an error that
names the record, since passing over it would let work start that it stops.

On SQLite and PostgreSQL a newer version may also change the tables. An older one then does not open the database, and says
so.

## A Station's page in Outer Office

Outer Office's Stations page lists the Stations (a card each; once one is open, a row each) and opens the
one you pick as its page, at `#/stations?station_id=ID`. Its tabs have addresses of their own
(`tab=overview`, `theaters`, `charge`, `settings`, `overrides`, `placement`, `audit`), so a link or
Moneypenny can land on one and Back returns to the tab before. The header shows whether the Station is
online, degraded or dark, whether it is the Headquarters, and its configuration status (the revision it
runs, a refusal, or files that wait for a restart).

- **Overview** is the Station Watch: health, load, resources, roles, the Chief of Station's report, the
  Runs running there, and its configuration. A Station keeps only its newest refusal and clears it when
  it accepts a later revision, so a refusal it no longer reports is listed from the audit log, labelled
  historical.
- **Theaters** lists each Theater with what it can do, why it cannot be used, and any setting outside
  its default.
- **Charge** is the Station's charge, as the Charges page draws it: live, decisions and logbook. A Station
  with no charge shows the gap in the error colour, "No Chief of Station keeps Station X", with **Add charge**,
  which opens the Charges record form with the scope filled in.
- **Runtime settings** is the Station's capacity and resource limits, and its full `station` record.
- **Overrides** lists, for each kind of record a Station may have of its own, which records every Station
  reads and which this Station overrides. It shows what an override changes, edits it for this Station and
  reverts it to the global record (a person with `config.manage` on the family).
- **Runs and placement** lists the Runs running here and previews where an Operation's Mission would go.
- **Audit** is the audit log of this Station.

A tab shows only to a person who may read what it holds.

## Capacity and visibility

Operators granted `station.configure` can change a Station's maximum concurrent Missions
(1 to `[registry.limits.stations] mission_capacity`, 1,024 by default) in Outer Office under
Stations → Settings; the change applies to new Missions and is
audited. The same settings hold the Station's resource limits, `min_free_memory_mb` (default
512; 0 never rules it out) and `max_cpu_percent` (default 95; 100 never does), set in the
same view or through `PUT /v1/user/stations/{id}/settings`; the Station publishes them at check-in and placement
applies them to the Station and each Theater it reaches. `GET /v1/stations` on Universal Exports returns the signed-in user's authorized
view of Station health, roles, capacity, the Operations each Station serves, the Theaters
each Station reaches, how the polls of each [Source](chief-of-station.md#sources-that-do-not-poll) go and the
current Headquarters Station; host and process details are omitted.

## The `/internal` token

Every request to a Station's `/internal` API carries `Authorization: Bearer TOKEN`, the token in
the `api-token` file of its state directory (made on first start, readable only by its user on
Unix). To replace a leaked or aged one:

```bash
ai6 api-token rotate --config /etc/ai6/ai6.cfg
```

The command writes a new 256-bit token beside the file and renames it over `api-token`, so the old
token is refused from that moment, and a running Station follows the file on its next request:
nothing restarts. It prints the file's path and never the token. Every client of `/internal` (the
harness gate, the Cable tunnel, a script of yours) must read the file again; the file is the only
copy. The gateway's own credential for a Station is a separate matter and is not rotated here.

## Auditing reads of Mission data

A read of a Mission through the Station's own `/internal` API (`GET /internal/missions/{id}` and the
Mission's Cable `inbox` and `held` lists) writes an `internal.read` record to the audit log before it
is answered, and is refused with 503 when the record cannot be written. The record names the
Mission's Operation, this Station (`station:ID`) and the route's template, never a query, a body or
the Mission's ID. Its actor is `station-api`: the API's bearer token is shared by everything that
reads it, so this is an access review of the API, not of a person; the person-level trail is the
gateway's (`ai6ctl audit list --action run.context`). Polling (`events/next`), the provider listings
and `/healthz` and `/ready` (open; `/ready` answers 503 and a short reason when the Registry was changed by a newer build, and keeps its answer for `[api] ready_answer_life`, 5 seconds by default) are not read from a Mission and write nothing. `[api] audit_reads = false` turns it off
and the Station logs that.

## On other pages

- <a id="chief-of-station"></a>[Chief of Station](chief-of-station.md#chief-of-station)
- <a id="station-tools-and-reports"></a>[Station tools and reports](chief-of-station.md#station-tools-and-reports)
- <a id="keeping-the-stations-missions-working"></a>[Keeping the Station's Missions working](chief-of-station.md#keeping-the-stations-missions-working)
- <a id="runs-that-make-no-progress"></a>[Runs that make no progress](chief-of-station.md#runs-that-make-no-progress)
- <a id="sources-that-do-not-poll"></a>[Sources that do not poll](chief-of-station.md#sources-that-do-not-poll)
- <a id="trackers-that-do-not-take-writes"></a>[Trackers that do not take writes](chief-of-station.md#trackers-that-do-not-take-writes)
- <a id="what-an-operation-asks-of-a-station"></a>[What an Operation asks of a Station](chief-of-station.md#what-an-operation-asks-of-a-station)
- <a id="the-station-charge-acts-on-its-host-and-its-theaters"></a>[The Station charge acts on its host and its Theaters](chief-of-station.md#the-station-charge-acts-on-its-host-and-its-theaters)
- <a id="healing"></a>[Healing](chief-of-station.md#healing)
- <a id="turning-a-station-off-and-on"></a>[Turning a Station off and on](chief-of-station.md#turning-a-station-off-and-on)
- <a id="safe-house-hygiene-fixed-limits"></a>[Safe-house hygiene: fixed limits](chief-of-station.md#safe-house-hygiene-fixed-limits)
- <a id="station-identity"></a>[Station identity](identity.md#station-identity)
- <a id="pairing-stations"></a>[Pairing Stations](identity.md#pairing-stations)
- <a id="rotating-a-stations-certificate"></a>[Rotating a Station's certificate](identity.md#rotating-a-stations-certificate)
- <a id="how-a-station-proves-itself-to-universal-exports"></a>[How a Station proves itself to Universal Exports](identity.md#how-a-station-proves-itself-to-universal-exports)
- <a id="renew-a-station-certificate-without-interrupting-it"></a>[Renew a Station certificate without interrupting it](identity.md#renew-a-station-certificate-without-interrupting-it)
- <a id="when-universal-exports-goes-away"></a>[When Universal Exports goes away](identity.md#when-universal-exports-goes-away)
- <a id="the-link-to-universal-exports"></a>[The link to Universal Exports](identity.md#the-link-to-universal-exports)
- <a id="the-stations-bohio-node"></a>[The Station's Bohío node](bohio-node.md#the-stations-bohio-node)
- <a id="serving"></a>[Serving](bohio-node.md#serving)
- <a id="a-node-reached-through-universal-exports"></a>[A node reached through Universal Exports](bohio-node.md#a-node-reached-through-universal-exports)
- <a id="who-may-connect"></a>[Who may connect](bohio-node.md#who-may-connect)
- <a id="people-and-what-the-gateway-adds"></a>[People, and what the gateway adds](bohio-node.md#people-and-what-the-gateway-adds)
- <a id="what-is-audited"></a>[What is audited](bohio-node.md#what-is-audited)
- <a id="theaters-on-another-stations-host"></a>[Theaters on another Station's host](bohio-node.md#theaters-on-another-stations-host)
- <a id="repair-from-the-host"></a>[Repair from the host](bohio-node.md#repair-from-the-host)
- <a id="repairing-a-stations-host-from-headquarters"></a>[Repairing a Station's host from Headquarters](bohio-node.md#repairing-a-stations-host-from-headquarters)
- <a id="provider-libraries-pins-and-publishers"></a>[Provider libraries: pins and publishers](provider-libraries.md#provider-libraries-pins-and-publishers)
- <a id="m-on-every-station-and-theater"></a>[M on every Station and Theater](provider-libraries.md#m-on-every-station-and-theater)
- <a id="signing-libraries"></a>[Signing libraries](provider-libraries.md#signing-libraries)
- <a id="storing-pins"></a>[Storing pins](provider-libraries.md#storing-pins)
- <a id="approving-a-library-from-outer-office"></a>[Approving a library from Outer Office](provider-libraries.md#approving-a-library-from-outer-office)
- <a id="what-a-publisher-entry-gives-up"></a>[What a publisher entry gives up](provider-libraries.md#what-a-publisher-entry-gives-up)
- <a id="the-signatures-format"></a>[The signature's format](provider-libraries.md#the-signatures-format)
- <a id="providers-written-in-other-languages"></a>[Providers written in other languages](provider-libraries.md#providers-written-in-other-languages)
- <a id="profiles"></a>[Profiles](provider-libraries.md#profiles)
