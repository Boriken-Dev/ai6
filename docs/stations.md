# Stations and failover

A **Station** is a node running the `ai6` daemon. It checks in to the shared Registry
with its roles, labels, capacity, active work, the Operation checkouts it has and its
host's CPU and memory (`resources`). One
control Station holds the Headquarters lease at a time and is the **Headquarters Station
(HQS)**; M's authority follows that lease.

A Station's roles and labels are its `station` record ([Configuration](configuration.md)):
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
key with a default ([Station runtime limits](configuration.md#station-runtime-limits)). Its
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

## Serving Operations

Operations are global: they live in the `operations` file, and no Station owns one. A Station
runs an Operation's Missions when its labels satisfy the Operation's `station_labels` and, for
a local Operation, when it has the checkout. One Station can serve many Operations, and
one Operation can be served by many Stations.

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
| Health | its last check-in is older than `[registry.limits.stations] gone_dark_after`, 180 seconds by default (gone dark) |
| Capacity | its capacity is 0, or it already holds that many Missions: its leases or the Runs it reported running, whichever is more |
| Resources | it reported less free memory than `min_free_memory_mb` (default 512) or a CPU busier than `max_cpu_percent` (default 95). The same limits rule out a Theater by its own sample. A figure that was not reported never rules anything out |
| Theater binding | the Operation's `theater` names a different Theater |
| Theater reachable | the Station cannot reach the Theater now (no transport provider, or the last contact failed), or has not reported what its transport can do |
| Theater capabilities | neither mode below is possible: field mode needs a route to the provider's API and either a runner on the Theater (reached with `run` on another host), `terminal` and `files` on the Station's own host, or, for the detached wrapper on another host, `run`, `files`, a POSIX host and a declared harness; remote-hands mode needs the transport's `run`. `agents = "local"` or `"remote-hands"` allows only that mode, and the reason names the missing capability |
| Theater requirements | the Theater declares `requires` and the Station's probe has not checked them yet, or its `os`, `tools` or `disk_mb` are unmet (see [Fitting a Theater out](theaters.md#fitting-a-theater-out)) |
| Harness | in field mode, the Theater lists `requires.harnesses` and the Agent's handler is not among them or is not installed there; that Agent is ruled out on that Theater only |
| Labels | `station_labels` is not satisfied. Patterns are globs matched against the Station's labels overlaid by the Theater's |
| Checkout | in field mode on the Station's own host, the Operation has a local `path` and the Station does not hold it. On another host, and in remote-hands mode, the checkout is on the Theater, so the Operation must be bound to the Theater or the Theater must set a `workdir` |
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

The first process of this build to open the database (a Station, the gateway or an `ai6` command) moves the rows, in one
transaction, and any other that starts meanwhile waits for it. Stop the Stations and gateways of the earlier build first: while the rows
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
each Station reaches and the current Headquarters Station; host and process details are
omitted.

## Chief of Station

A Station answers for **running**, and for **providing** what the Operations that work on it ask of
it. The **Chief of Station** (`head_of_station` in code and in the settings) is the
[charge](charges.md) that does this: one standing Run, `station:<id>`, kept by an Agent of your
choice on that Station. It is not a Mission and no Sleeper queues it; the Station wakes it with what
happened, and it takes a turn. It keeps the Station fit (its free space, its safe houses, its
Theaters), watches its Runs' progress, and answers the 00 Agents who ask it for an Agent, a Theater,
an account or capacity. It never judges an Operation's work: that is the Operation's 00 Agent's
([Missions](missions.md#verifying)).

```toml
# charge records (Roster, Charges)
[charge."station:hq-1"]
agent = "chief"           # any Agent whose handler this Station can start
stall_after = 1800        # seconds a Run may make no progress before it is told of; "none" leaves it to the Run's watchdog
```

The charge's other settings (`wake_every`, `max_turns_per_hour`, `lease`, …) are the ones every
charge has ([Charges](charges.md#configuration)); like them, `stall_after` is a record edited live,
never a restart-only setting. A Station's charge sends and receives Cables only once its table names an `operation` for them.

Every Station has a Chief of Station: its own `station:<id>` record, else the `station:*` template
under its own scope ([Charges](charges.md#scopes-and-where-a-charge-runs)). A Station with neither,
or whose charge's Agent has no handler it can start, reports `charge-missing` or
`charge-unstartable` in its `degraded` list, takes no new Missions until it is covered (the
Headquarters places none on it, and its own queued ones wait with the reason) and goes on with the
Runs it has; adding the record lifts the hold at the next provider poll.

A harness may start a program from the directory of its own executable. A Station looks, on its own `PATH`, for each program a loaded handler names (`AgentHandler::companion_programs`) and reports `tool-host` in its `degraded` list, naming both paths, for one that is not there: Codex's `codex-code-mode-host`, without which every `exec` call of a Codex thread fails. A harness on another host is that host's to find, and the same goes for each file a handler says its harness's installation needs (`AgentHandler::companion_files`: for a Codex package its `codex-package.json`, the exec server that file names and, on Linux, `codex-resources/bwrap`), named as a path in the same entry. `ai6 config check` loads the provider libraries as a Station does (nothing is started) and prints each one missing as a `harness` notice.

- **One Run, a logbook.** A single endless Run would hit context limits and spend tokens idling, so
  the Station wakes the charge only for events (and every `wake_every`); the Run is resumed across
  turns and restarts, and a fresh one is given the charge's logbook. The Station's own logbook of
  filed reports (the newest 20, kept in the Registry as `logbook/<station>.json` or the `ai6_rec_logbook`
  table) is what the next check-in publishes.
- **What wakes it.** A Run that has made no progress for `stall_after`, or that its own watchdog
  judged stalled (`health`, flag `run-stalled`, told once per Run); a request of an Operation's 00
  Agent (`request`, below); a quarantine of an Agent it works with; a Cable to the charge's Agent; a
  person's control; the timer.
- **Untrusted text.** `station_report` quotes what other Missions' Agents wrote (commit subjects,
  branch names) and a request carries the asker's words, so a charge that reads them is treated as
  exposed to untrusted input: it sends no Cable that is not a reply, and its requests always go to a
  person.

### Station tools and reports

The charge's Cable endpoint also lists tools that no other Run has. Every call checks again that this
Station still runs the charge.

- `station_report`: the Station's capacity and the Missions not over, each with how long its Run has
  made no progress and whether that counts as `stalled`; the **queue** (Missions this Station holds
  the claim on that have no Run here yet, and the briefs no Station has claimed); free space where
  its state and safe houses are; its resources; each Theater it reaches and why placement would not
  use it; every safe house it keeps (the Mission's state, age, size, cache directories and whether its
  work exists anywhere else, as the safe-house provider tells it); provider libraries loaded without a
  pin; and the limits below. It carries no secret: no environment value, token, loadout or brief text.
- `file_report { summary, findings }`: findings are typed (`disk`, `theater`, `safe-house`,
  `provider`, `other`) with a severity (`info`, `warning`, `critical`). The report goes into the
  logbook, is published with the Station's next check-in (`head_of_station` in
  `GET /v1/stations` for people with `station.read` on `station:ID`, since it covers every
  Operation there, and on the Station's card in Outer Office), and is sent as a Cable to the
  `heads-of-station` channel when the `cables` record defines it and lets the Agent send there:

```toml
# cables.toml
[[grants]]
agent = "008"
action = "send"
scope = "channel"
name = "heads-of-station"

[channels]
heads-of-station = ["007", "008"]
```

The same report is also kept as a [Report](reports.md) of the Station (kind `station`, filed by the
charge, linked to no Mission), read with `station.read` on `station:ID`; when it cannot be stored,
the logbook entry stands and the answer says why.

- `tidy_safe_house`, `provision_theater`: below.
- `surrender_claim { mission, reason? }`: gives up this Station's claim on a **stalled** Mission. See
  [Runs that make no progress](#runs-that-make-no-progress).
- `answer_request { request, operation, kind, name?, decision, reason? }`: see
  [What an Operation asks of a Station](#what-an-operation-asks-of-a-station).

### Keeping the Station's Missions working

The Chief of Station is told of `stuck` Missions whose Run is its Station's (a Run lost or ended
without settling its Mission, a Mission `blocked` or `held` for long; see
[Stuck work](charges.md#stuck-work)) and fixes what it can with the area tools: `board` and
`mission_detail` (state and Runs, never the Operation's brief or report), `settle_mission` to file a
Mission nothing holds as failed or stalled, `retry_mission`, `resume_mission` and `cancel_mission`
for the Missions it holds, `wake_charge` to ask the Operation's charge to look, and `notify_person`
for what it cannot fix. Each act is audited with `charge:station:<id>` as the actor before it is taken.
It decides no outcome: a Mission waiting to be verified is its Operation's 00's, and when the
Operation has no charge the Chief says so with `notify_person`. A Mission of another Station answers
as one that does not exist. The thresholds are settings of the charge record
([Charges](charges.md#configuration)).

### Runs that make no progress

A Run counts as stalled when it has made no progress (output, or an operator's input) for the charge's
`stall_after`, or when its own watchdog already judged the Mission stalled. A Run that waits on a
person (green ink, a question) is never stalled. The charge is told once per Run, and `station_report`
shows `quiet_secs` and `stalled` for every Run.

### Sources that do not poll

Each Source's poll is in the check-in's `source_polls`: when one last began (`last_started`), when one last returned,
failed or not (`last_completed`), when one last succeeded (`last_ok`), its `state` (`never_ran`
for a Source that has not polled yet, `running`, `ok` or `failed`) and, for a failed poll, the step it
failed at (`build`, `cursor`, `fetch`, `deliver` or `cursor-store`) with the error, which is cut at 1024 bytes. A failed poll degrades the
Station (`source-poll`) with that step as the reason. When an item cannot be taken by the Registry the
poll fails at `deliver` and the cursor stays where it was, so the next poll offers the item again. An entry also
carries `cursor_updated` and `cursor_age_secs`, when its cursor was last stored and how long ago (`null` when none
is), and the check-in lists `charges`, each charge the Station runs with `last_turn_ended` and `age_secs`, so a
frozen cursor or a charge that stopped taking turns shows as an age. Neither is compared with a limit.

A poll runs under `[sources] poll_deadline` (default 120 seconds, read live; `none` waits without end and is
reported at start-up). Past it the poll is abandoned: it counts as failed at `fetch`, the desk goes on to
the other Sources, the charge is told the poll froze, and what the abandoned fetch returns later is dropped. A Source
whose abandoned fetch is still running is not polled again until it returns.

A tracker that answers a poll with a rate limit and a wait (`Retry-After`) is left alone for that wait: the poll fails at
`fetch`, and the Source is not polled again before the wait is over, cut to `[sources] retry_after_max` (default 3600
seconds; 0 ignores what the tracker asks and is reported). A wait no longer than the Source's own
interval changes nothing. The entry's `deferred_until` is when the Source is polled next while such a wait holds.

Only the Headquarters Station polls, so any other Station reports no Sources: the board is cleared whenever a
Station does not hold the lease, and a Station that takes it again starts from a fresh one. That clearing is the
acknowledgement: there is no verb to dismiss a `source-poll` entry. A poll that finds nothing still finishes and
clears it.

### Trackers that do not take writes

The Headquarters Station checks every `canary_every` that each tracker instance of an Operation's
Sources still takes writes ([Configuration](configuration.md)). A failing check degrades the Station and
tells the Chief of Station of the instance (`health`, flag `source-write-failing`, with the instance as
`<operation>/<instance>`, the reason and when the failure began), once per failure: the same instance
failing again at the next check is the same failure, and a check that passes clears it, so a later
failure is told afresh. `station_report` lists the failing instances as `source_writes` while they
fail. The reason can quote what the tracker answered, so the event is untrusted text; it never carries
a credential. The Chief acts with `notify_person`.

`surrender_claim` is the one way the charge ends a Run, and the Station, not the charge, decides
whether it may: a Mission that is not stalled, one that waits on someone, one that is over, or one
this Station does not keep is refused and nothing is touched. When it is accepted the Station stops the
Run and lets its leases lapse, and the Registry queues the brief again (the Mission is `abandoned` here)
or files it under the Operation's `on_lost`, exactly as for a Run whose harness is gone. The surrender is
audited (`head_of_station.surrendered`).

### What an Operation asks of a Station

The Operation's 00 Agent in charge asks with `request_resources { kind, name?, detail?, station?,
idempotency_key? }`, `kind` being `agent`, `theater`, `account` or `capacity`. The request is a record
in the Registry addressed to the Station's charge (default: the Station that runs the 00's charge), so
the two charges can be on different Stations. The Station's charge is woken with a `request` event that
carries the asker's words (untrusted) and **the Station's own check** of what it can provide:

| Kind | `can_provide` | `cannot_provide` |
| --- | --- | --- |
| `theater` | the Theater and an Agent M's placement would put a Mission on here | busy (the Operation's or Agent's `max_concurrent` or the Station's places are taken), not fitted (the Theater is not among the places that fit, with the unmet requirement), outside the Operation's allowance |
| `agent` | the Agent and the Theater it would run on | as above, plus a handler this Station lacks |
| `capacity` | a place, with the Theater and Agent | as above |
| `account` | the pools with an account that has room (no account is named or claimed) | no room, or outside the Operation's allowance (its `pools`) |

It answers with `answer_request`: `provide`, or `refuse` with the reason. The Station verifies a
provision again before it is promised, so a charge that says `provide` for what the Station cannot give
sends a refusal with the Station's reason. The answer is a record addressed to the Operation's charge,
which wakes with a `resources` event. Both are audited (`resources.requested`, `resources.answered`).
Being outside the Operation's allowance means the Operation's `stations` does not name this Station, a
`station_labels` entry does not match, or a pool does not admit it; the Station never judges the
Operation's work, only what it can run and provide.

The Station answers only a request the Operation's charge made of it: `answer_request` for a request
ID that is not among the Station charge's controls from that Operation, so one the charge was not woken
with in this turn, is refused and audited (`resources.answer_refused`), and nothing reaches the
Operation's charge.

### The Station charge acts on its host and its Theaters

To keep its Station and the Theaters it manages working, the Station's charge has five tools, and
only a Station's charge has them (M reaches other Stations' hosts instead, and each call checks again
that this Station still runs the charge): `host_exec` (one command, never a shell line), `host_read`,
`host_write` (replace a file or add to its end), `host_list` and `host_terminal`. Each takes a
`target`: `local`, this Station's own host, or the ID of a Theater this Station manages, as
`station_report` lists it. Any other target answers as unknown and nothing is asked of any host: a
Theater of another Station is not one of its own.

The tools reach a host the way a Mission's Run reaches its Theater, through the transport the Station
holds for it (`agentic-host`'s sources, or another Station's node for a Theater whose `access` names
a Station), so a command, a file or a terminal behaves as it does for a Run, as the account the
Theater runs as; AI6 holds no exec, file or terminal code of its own. `host_terminal` is the nearest
thing to a terminal a charge can drive from tool calls: one terminal is open per target, `open`
starts a program on it, `send` types input, `read` reads what it printed since the last call and
`close` ends it; each call answers the output and whether the program still runs.

Every act is written to the audit log first as `station.host.act` with the actor
`charge:station:<id>` (the command or path, a written file's size and SHA-256 but never its text, and
`theater=<id>` for a Theater), and is refused when the record cannot be written. The profile in force
judges each act by two facts, the way it judges a repair: `host.unattended` lists the verbs (`exec`,
`read`, `write`, `list`, `terminal`) that run without a person, and `host.permitted` lists the verbs
it allows at all. The `default` profile takes them all, since AI6 works and heals by default; a
profile that holds `exec` files a request instead (the answer says `waiting`, with the rule that
asked), a person decides it as they decide a repair, and the charge asks again with the request's ID
and the same arguments, which runs it once. A verb outside `host.permitted` is refused, naming the
profile, its layer and the rule.


### Healing

A Station is kept working by two charges, each healing what it answers for. Each act is audited
first, judged by the profile in force, and told to a person in a [Report](reports.md) that says what
was done and what came of it.

**A Station's charge heals its own Station.** It restarts a failing Source (`restart_source`), clears
space (`tidy_safe_house`, and `host_exec` on `local`) and re-provisions a Theater (`provision_theater`
with `apply`), looks again, and says what it did with `file_report`. A Source's or Tracker's provider is
built afresh for each poll, so a restart has no process to stop: `restart_source { source:
"<operation>/<name>" }` drops the wait to the Source's next poll (its interval, or a rate limit's
delay) and answers whether that poll finished, what it failed with (the provider's words, as data)
and when a poll last succeeded, waiting `[scheduler] interval` plus `[sources] poll_deadline` at most.
It is audited first as `station.source.restart` by `charge:station:<id>`, and only a Source this
Station polls (Headquarters polls them) is accepted; any other is refused with the Sources it
polls. A Theater provider is built for each use too, so re-provisioning is its restart.

**M heals a Station that went dark.** When a Station that checked in stops (`health`, flag
`station-dark`), M calls `station_heal { station }`: it asks the Station's node for `status`, then
`logs`, then `restart`, and looks at the Registry for a check-in later than the one the heal began
from. A Station that does not check in within `[node] health_wait` is rolled back to the release
before (`rollback`), and given the same wait again. Every ask is `station.host.act` by `charge:m`,
judged by the repair profile (`status`, `logs`, `restart` and `rollback` run unattended under
`default`), and the heal is bracketed by `station.heal.begin` and `station.heal.end`. A step the
profile holds for a person files a request and ends the heal there; M is woken `repair_decided:<id>`
and goes on with `station_repair`. A Station found running and checking in is left alone.

Each outcome is a Report of M's scope, kind `station-dark`, tied to the check-in the heal began from
(`evidence` link `dark:<station>:<seen>`): *restarted, and it checks in again*, *rolled back to
`<release>`, and it checks in again*, or *is dark and is not healed* (critical), with the steps in
order and the last lines of the Station's log as data. The Report closes itself, as `no_action` by
`charge:m`, when the Station has checked in after that point: at once when the heal brought it back,
and at M's next pass when it came back by itself later.

**M's charge moves with Headquarters.** M's charge runs on the Headquarters Station only. When that
Station dies, its lease runs out, another certified Station takes the Headquarters lease, and once
M's own charge lease has lapsed that Station claims M's charge and resumes its Run, so the healing
goes on from the new Headquarters.

### A Station stopped on purpose

A planned stop (a deploy, a disk swap) looks to the rest of AI6 like a failure: the Station stops
checking in, goes dark after `[registry.limits.stations] gone_dark_after`, and M files a critical
Report and tries to heal it. A person or a deploy can say instead that the Station is **stopped on
purpose** until a time, for a reason, and until then nobody is woken for its silence.

```bash
ai6ctl stations stopping station-a --for 15m --reason "deploy 20261224a"
ai6ctl stations stopping station-a station-b --reason "disk swap"     # the usual time
ai6ctl stations stopping --all --for 30m --reason "network work"  # every Station that checks in now
ai6ctl stations resuming station-a                                  # no longer stopped on purpose
```

`PUT /v1/user/stations/{id}/stopped` with `{"seconds": 900, "reason": "..."}` sets the mark and
`DELETE` on the same address ends it; `ai6ctl` makes one call for each Station and exits with a
failure if any was refused. `--all` leaves out a Station that is silent already, and says so: that
silence is not the planned one, so it is marked only by name. The mark does not stop anything: it only
says the silence is expected.

- **Who may.** `station.configure` on the Station, the permission that already governs its
  configuration; an Agent, M's charge or Moneypenny included, holds it only if a rule grants it. Each
  call is audited first (`station.stop` with the time and the reason, `station.stop.clear`).
- **How long.** One mark for each Station; a later one replaces it. Without a time the mark lasts
  `[registry.limits.stations] stop_usual` (15 minutes); a time past `stop_longest` (2 hours) is refused
  with `422`, naming that limit, because the mark hides a Station's silence and so cannot be
  open-ended. `stop_text_bytes` bounds the reason (512 bytes). The Registry's clock decides every
  time: the mark's end, when it was set and whether it is in force.
- **When it ends.** At its time; when a person or a deploy ends it; or when the Station checks in
  again *after having been silent*, that is when its previous check-in was older than `gone_dark_after`
  (or it had none). A Station's last check-ins just after the call do not end it.
- **Where it shows.** On the Stations board and wherever a Station is shown: `ai6ctl stations` prints
  `stopped on purpose until <time>, by <who>: <reason>` under the Station's row, and Outer Office's
  Stations page says the same instead of "No check-in for N s", and its Overview row says "stopped on purpose" instead of "dark". The mark is
  visible to everyone who sees the Station, whatever else they may read.
- **What stays quiet.** Only the Station's silence. While the mark is in force it is not reported dark to
  M, so M files no Report and `station_heal` refuses it naming the mark; a charge whose lease lapsed or
  whose wake was missed since the Station's last check-in is not reported; the Headquarters files no
  Report for a verifying Mission on it; and the Mission leases that lapsed since its last check-in are
  not recovered (below). Anything else is reported as always, marked or not: a charge whose turns
  fail, a lease that lapsed although the Station checks in, a health signal. A Report that was open
  when the mark was set stays open, and one that was opened for the Station in the seconds before it
  was set is closed by its return, as before.
- **A fault in the same minutes.** A Station that never comes back is reported dark to M in the first
  round after the mark ends, with its last check-in: at the latest `stop_longest` after the call. Keep
  `[head_of_station] dark_window` (a day) above that, since M is told only of Stations heard from within it.
  A Station that is back before it counted as silent keeps the mark until its time, so end it with
  `resuming` when the work is done: a deploy does that as its last step.
- **A Run that was active.** The Station is not there to renew its leases, so each lapses at its time
  and stays the Station's own. For `[registry.limits.stations] stop_keeps_work` after that (15 minutes,
  `none` for as long as the mark lasts) the Headquarters does not requeue or fail the Mission, does not
  hand its Run to another Station and does not mark the Run lost; the Run's record stays as the Station
  left it. **Past that time, a Mission another Station could take goes to it** as when a Station is
  lost: its Run is handed over where another Station reaches its Theater, or the Mission starts again as
  a new run from its last checkpoint. A Mission no other Station could take, or whose Operation files a
  lost Run as failed (`on_lost = "fail"`), waits until the mark ends. A Station that is back renews
  the leases it still holds before its first check-in and goes on as after any restart (re-attaching a
  Run whose runner or wrapper survived, giving up a claim with no live Run behind it); of a Run that
  went to another Station it is fenced out, and its harness is detached and kept, never cancelled. When
  the mark ends by time and the Station is still silent, the next Headquarters round recovers the
  lapsed leases as it would have without a mark. Placement is unchanged: a Station silent for more
  than `gone_dark_after` takes no new Mission, marked or not.

The mark is a row of `ai6_rec_station_stops` in the SQL Registry (its own record schema,
`ai6_records_stops`; no schema version change, since no row moves: a database of an earlier build gets
the empty table when a Station or gateway opens it) and a file in `stops/` in a file Registry.

### Safe-house hygiene: fixed limits

Kept safe houses (the working directories of Missions that held work when they ended) grow
with their build caches. `tidy_safe_house { mission, action }` tidies them within limits the
Station enforces in its own code, whatever the prompt or the Operation's policy says:

| What | When |
| --- | --- |
| Read anything `station_report` shows | always |
| `caches`: remove the cache directories (`target`, `node_modules`, `.dart_tool`; the `station` record's `safe_house_caches` replaces the list); in a Git safe house only those Git ignores whole | unattended, for a Mission that is over whose safe house has been left alone for 7 days (`safe_house_cache_age`) |
| `remove` a safe house whose work all exists elsewhere (every commit on a remote, checked against the remote itself; nothing uncommitted or untracked; ignored files only inside cache directories) | unattended, for a Mission that is over |
| `remove` a safe house holding anything else (unpushed commits, uncommitted or ignored files such as `.env`, submodules, Git LFS objects), or whose provider cannot tell (the `copy` provider) | green ink, kind `safe-house-delete`, asked of the Operation the safe house belongs to; no class authorisation approves it. The charge carries on; a later call, in this wake or a later one, removes it once a person approved, spending that approval on that one removal |
| `provision_theater` with `apply`: the steps a Theater's declaration calls for | unattended; anything outside the declaration is a finding |
| `surrender_claim` on a Mission whose Run is stalled | unattended |
| Change configuration, the roster or policy; read a secret; act on another Station; touch the safe house of a Mission that is not over | never: the tools cannot, or refuse |

`provision_theater { theater, apply }` checks a Theater this Station reaches against its
declaration, or with `apply` runs exactly the declared steps (see
[Provisioning](theaters.md#fitting-a-theater-out)); that is unattended because the operator
declared them, and a run that changed something is audited (`head_of_station.provisioned`).

A green ink request for a removal is made even when the Operation's green ink policy would let
the Agent delete unattended. A tidy holds the Mission's start reservation while it works, so a
retry or resume of that Mission waits for it, and a tidy of a Mission being started is
refused. Applying a Theater's provisioning is refused while a Mission of this Station works on
it, and a failed step's output is withheld from the charge (`ai6 theater provision` shows it). Every removal is audited (`head_of_station.caches_removed`,
`head_of_station.removed`) with the Station as its resource.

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

## Station identity

Stations do not connect to each other: they coordinate through the Registry, and each publishes to
Universal Exports. With the `station-tls` feature a Station still has an identity of its own, a
persistent certificate kept in `identity.pem` in its state directory, with the peers it trusts under
`peers/`, and beside it the [sealing key](agents.md#logins-kept-in-the-registry) logins are sealed to, published
in the Registry and signed by this identity. `ai6 identity` prints its fingerprint (`sha256:` and 64 hex digits), `ai6 peer waiting` lists
what is waiting in that store, and `ai6 peer accept FINGERPRINT` pins one; any spelling of a
fingerprint is read, grouped base32 included.

Every file of the Station that holds a private key (`identity.pem`, `identity.next.pem`, `sealing.key`, `sealing.sign` and `gateway-link-identity`) is made readable by its owner alone: mode `0600` given when the file is made on Unix, and on Windows an access list of its own, not inherited from the directory, that allows the account the Station runs as and nobody else (a group that the directory names, such as the one a Codex sandbox runs as, gets nothing). At start the Station takes the access off a private file in its state and identity directories that has more, as an earlier release or a restored backup can leave it, and prints one line, `ai6: info: made these private files readable by their owner alone: ...`, naming them. A file it cannot restrict is reported at check-in, as a notice in the Station's `settings`, and the Station goes on.

`ai6::station::identity` also holds the mutual TLS configurations for a link between Stations, the
`ai6-station/1` protocol, on the shared [coqui-peer-tls](https://boriken-dev.github.io/coqui-peer-tls/)
crate. What a handshake accepts is set by the [`tls` record](configuration.md#configuration-providers); by
default that is the crate's intermediate preset (TLS 1.2 and 1.3, SHA-2 pins). A Station listens for other
Stations only when `[station.peers] listen` (or `ai6 serve --peer-listen ADDRESS`) names an address;
see the next section for how two Stations come to accept each other.

## Pairing Stations

Two Stations meet without anyone copying a fingerprint. Both pin each other's certificate in their
`peers/` store; pairing is how that happens. One port serves two ALPN protocols: `ai6-station/1`, strict (a
peer whose certificate this Station has not accepted is refused at the handshake and left waiting, as
`ai6 peer waiting` lists it), and `coqui-pair/1`, which takes a certificate nobody trusts yet, carries only
the pairing exchange, and ends with each side accepting the other's certificate. An unknown key that offers
`ai6-station/1` is still refused. The listener answers a connection that completed `ai6-station/1` with the
protocol's name, then takes and gives one successor-certificate announcement
(see [Rotating a Station's certificate](#rotating-a-stations-certificate)) and closes: the point is that both
ends pinned each other.

Three ways in, each switchable live in the `station` record's `[peers]` table (edited through
Universal Exports; `ai6 serve` restarts its peer listener loop itself when modes, lifetimes,
`pin_attempts` or `max_connections` change, and applies `handshake_timeout` on the next
connection):

| Mode | How | Default |
| --- | --- | --- |
| Invitation | `ai6 peer invite` makes a one-use link (`--uses N`, `--valid-for 24h`, `--label L`, `--address HOST:PORT`) and prints `ai6-join:sha256:ID/SECRET@HOST:PORT`. The joiner runs `ai6 peer join LINK`. The joiner pins the inviter's id first and sends the secret only to that certificate, so a wrong address leaks nothing. | on |
| Device flow | `ai6 peer join ai6-join:sha256:ID@HOST:PORT` (a link with no secret) prints a code and waits. The operator at the other Station runs `ai6 peer pending CODE` (the joiner's id, address and label, which is its own word and proves nothing), then `ai6 peer approve CODE` or `deny CODE`. | on |
| PIN | `ai6 peer pin` at the listening Station shows a PIN; the joiner runs `ai6 peer join --pin PIN ADDRESS`. | off |

`ai6 peer ping ID ADDRESS` connects over `ai6-station/1`, pinned by id, and prints what the Station says, to
check that both ends accepted each other. `invite` needs no running Station (the invitations are files in the
store); `pin`, `pending`, `approve` and `deny` call the running Station's `/internal/pairing` routes with its
API token, so they run on its host.

Beyond the host, operators enroll and pair peers through Universal Exports (`/v1/user/stations/pairing/*`,
each audited and gated by `station.enroll` on `station:<id>`). Universal Exports relays requests to the
named Station or the active Headquarters Station. The relay requires a Station proof unless the gateway
operator explicitly allows the shared Station token (`AI6_EXPORTS_SHARED_STATION_TOKEN=on`), which is
reported.

- **CLI (`ai6ctl`):** `ai6ctl stations pair [--station ID]` with `invite [--uses N] [--valid-for D] [--label L] [--address HOST:PORT]`, `pin [--clear]`, `pending [CODE]`, `submit [--slot N]` (reads the PIN from stdin or a hidden prompt, never from argv), `approve CODE --peer-id PEER_ID` and `deny CODE`.
- **Outer Office:** each Station's **Pairing** tab (`#/stations?station_id=ID&tab=pairing`, visible to people with `station.enroll`) shows the listener state, non-secret status, waiting PIN slots, and the `[peers]` settings that are outside the policy in force (the `peers.*` findings, also in the Station's `settings` on `/v1/stations`, and shown as risk status where they widen credential reach), lets the operator mint invitations (automatically cleared on Refresh and at expiry), show/withdraw/submit PINs (cleared on Refresh and at expiry), and look up a device-flow code to see its peer ID, address and claimed label (marked unverified) before approving (bound to the inspected peer ID) or denying.
- **Moneypenny:** reads pairing status through the gateway and can propose withdrawing a PIN with operator confirmation. Both require `station.enroll`. Invitations, PINs and device-flow codes are credentials handled directly by operators.

| Key | Where | Default | |
| --- | --- | --- | --- |
| `listen` | `[station.peers]` (`ai6.cfg`) | none | Where it listens for Stations. With none it listens nowhere. |
| `invitation`, `device` | `[peers]` (`station` record) | true | Turn a mode off to refuse it (stricter). |
| `pin` | `[peers]` (`station` record) | false | **Reported at start and on change:** a short secret, with `pin_attempts` as its only guard. Enables both Station-shown PINs and submitting a joiner-shown PIN (`submit`). |
| `pin_ttl`, `device_ttl` | `[peers]` (`station` record) | 600 | Seconds a PIN or a device code lasts; `none` never expires, reported. |
| `pin_attempts` | `[peers]` (`station` record) | 1 | Tries a shown PIN allows; more is reported. A wrong PIN spends the try, so the right one then finds none. |
| `invitation_uses` | `[peers]` (`station` record) | 1 | Maximum uses an operator-minted invitation may allow; more is reported. |
| `invitation_ttl` | `[peers]` (`station` record) | 86400 | Maximum lifetime in seconds (24 hours) for an operator-minted invitation; more is reported. |
| `max_connections` | `[peers]` (`station` record) | 256 | Connections served at once; more are closed unanswered. |
| `handshake_timeout` | `[peers]` (`station` record) | 10 | Seconds to finish the TLS handshake. |

| `rotate_margin` | `[peers]` (`station` record) | 2592000 | Seconds before its certificate ends that this Station makes a successor and announces it (30 days). |
| `rotate_check` | `[peers]` (`station` record) | 3600 | Seconds between the Station's looks at whether its certificate is due and its peers have the successor. |
| `retire_after` | `[peers]` (`station` record) | 604800 | Seconds a peer's old certificate stays accepted here after its successor is promoted (7 days); more is reported, `0` ends it at once. |
| `require_approval` | `[peers]` (`station` record) | false | A peer's successor waits for an operator here (`promote_successor` in the trust store) instead of being promoted by the first handshake that proves it. |
| `switch_without_peers` | `[peers]` (`station` record) | false | A peer this Station has no address for and that has not connected holds the switch until it does. `true` switches anyway and that peer refuses this Station until an operator pairs it again; **this is reported**. |

Not yet available: `ai6 serve --join`. A device-flow joiner cannot be listed, only found by the code it shows: the pairing library keeps no list of them.

## Rotating a Station's certificate

A certificate ends, and a key can leak, so a Station replaces its certificate without becoming a new Station.
Nobody runs a command: the Station looks every `rotate_check` seconds, and when its certificate ends within
`rotate_margin` it makes a successor (a new key, kept in `identity.next.pem` beside `identity.pem`).

1. It announces the successor to each Station that accepted it, over an `ai6-station/1` connection the *current*
   certificate authenticated. Only that key can name its successor: the peer's trust store records the
   announcement against the certificate the connection proved, so a Station it never accepted, an accepted one
   claiming another's successor, and a certificate nobody announced are all refused. The announcement goes in
   either direction of a connection: a Station also hands its successor to a peer that dials it.
2. It connects to the peer again presenting the successor. The peer's handshake proves the successor holds
   its key and promotes it: the successor is accepted and the old certificate is accepted only for
   `retire_after` seconds more. With `require_approval` the peer records the proof and refuses until its
   operator promotes the successor.
3. When every peer that accepted it has the successor, it switches: the successor becomes `identity.pem` in
   one rename and the listener presents it from the next connection. A peer it has no address for (one that
   joined it, so it never dialed) is handed the successor when it next connects, and promotes it when this Station
   presents it. A Station learns where a peer listens from `ai6 peer join` and `ai6 peer ping`.

A peer that is itself rotating is followed the same way: a Station that dials it by the certificate it accepted
accepts the successor the peer announced and promoted, and records where it now answers.

Replaying an old announcement does nothing: once a successor is promoted the old certificate is retiring, and a
retiring certificate cannot announce another. After the retire window the old certificate is refused at the
handshake. The trust store's rotation events (a successor announced, a successor promoted) and this Station's own
(`station.identity.successor.made`, `station.identity.switched`) are written to the Registry's audit log as
`station.peer.successor.announced`, `station.peer.successor.promoted`, `station.identity.successor.made` and
`station.identity.switched`.

The sealing key keeps working across a switch. Before it switches, a Station has its old identity sign a
link to the new one (kept in `identity.succession`) and re-publishes its sealing key signed by the new
identity with those links. A secret grant or `ai6ctl secret grant --trust STATION=FINGERPRINT` that names the old
fingerprint still holds: the check accepts a key signed by the pinned identity or by one it vouched for through
an unbroken chain of links, and refuses a key signed by any other identity. Sixteen links are kept.

The gateway does not pin `identity.pem` (it knows a Station by the certificate a root signed,
[below](#how-a-station-proves-itself-to-universal-exports); that certificate is renewed on its own).

## How a Station proves itself to Universal Exports

Every request a Station makes under `/v1/station/` is authenticated in one place at the gateway, before
any route runs. A Station that holds a [certificate](agents.md#logins-kept-in-the-registry) proves itself with
it: the request carries an `ai6-station-proof` header, the Station's certificate (the one `ai6 secret-trust
certify-station` makes, signed by a root the gateway pins) and a signature of the request's method, path and
query, the time and a random nonce with the key the certificate names. The gateway checks the certificate
against `AI6_EXPORTS_SECRET_TRUST` (its pinned roots, its clock skew and the revocations it has read), the
signature, and that the nonce is new, and the route then knows which Station asked. A proof is used
once for the whole site: gateways that share a Registry and the same `[unex] relay_key` also take its
nonce in the Registry (`station-proof/<name>`, sealed, named by an HMAC of the Station, serial and
nonce, kept until twice the clock skew after the proof's own time), so a proof one gateway accepted is
refused (`401`) at every other, and a Registry that cannot keep the nonce (or does not answer within
`[unex.relay] registry_wait`) answers `503` rather than believe a proof that may have been used. A
process that can write the Registry's factor rows and deletes these documents lets a captured proof
be used at another gateway until it ends; it cannot forge one. A `station` the request
names, in its query or its body, that is not the certificate's own is refused with `403` on every route that
carries one (controls, the assistant desk, attach, pages). The certificate is the one a Station already holds
for its sealing, so there is no second credential to make, rotate or revoke: `ai6 secret-trust revoke`
stops a Station here as it stops it there, within `revocation_refresh` (5 seconds by default).

A certified Station registers Runs in its own name and takes typed input for its own Runs. It can
publish lifecycle updates, terminal output and event frames, and issue attach grants
only for Runs registered in its name. It cannot mint or revoke a person's bearer
(`/v1/station/access-tokens` answers it `403`): only the shared Station token can. Replicas read the same registration from the Registry, so the
Station can publish at any gateway that shares it. A link enrolled with a certificate uses the same
registration checks for lifecycle updates and terminal output. An HTTP request for another Station's
Run gets `403` with the route and the reason. The response leaves the owner's identity private.

Only the shared
token can write a Run registered without a Station. Only the certified Station holding the
live Headquarters lease can take or answer a source read. The shared token works as described below.

A Station proves itself this way when its `sealing.trust` pins a root and it has a certificate that holds. A
Station that has no certificate that holds sends the shared `[unex] station_token` after all, and says so
once on standard error; a gateway that pins a root refuses it. A Station never sends both.

**The shared token.** The `station_token` names no Station: any holder can poll, report and answer for any
other. `AI6_EXPORTS_SHARED_STATION_TOKEN` on the gateway sets whether it is still accepted:

| Value | Meaning |
| --- | --- |
| `auto` (default) | Accepted while the gateway pins no root (`AI6_EXPORTS_SECRET_TRUST` names none), since no certificate could be believed; refused as soon as one root is pinned. |
| `on` | Accepted always. The gateway reports that it accepts the shared token. |
| `off` | Refused always. |

While the token is accepted the gateway says so on standard error at start and `/v1/stations` lists it among the
gateway's degradations (`station-credentials`). `AI6_EXPORTS_STATION_PROOF_NONCES` (100000 by default) is how many
proof nonces the gateway keeps, each for twice its clock skew; a proof is refused when they are all in use.

**Moving a Station off the shared token.** A Station that proves itself and one that sends the token can use
one gateway together, so a deployment moves one Station at a time:

1. Upgrade the gateway first: an older one does not read proofs, so a Station that proves itself is refused by it.
   A gateway that already pins a root refuses the token under `auto` as soon as it is upgraded, so put
   `AI6_EXPORTS_SHARED_STATION_TOKEN=on` in its environment before the upgrade. The gateway reports the
   setting at start-up and in `/v1/stations`. Stations that have not moved keep working.
2. Make each Station prove itself: pin the root in its `sealing.trust` and certify it (`ai6 secret-trust pin` and
   `certify-station`, see [Secrets](agents.md#logins-kept-in-the-registry)), then upgrade and restart it. It sends
   proofs from its first request; with no certificate that holds it sends the token and says so on its standard
   error (`cannot prove itself`).
3. When every Station has moved, restart the gateway with `AI6_EXPORTS_SHARED_STATION_TOKEN=on` and watch its
   standard error: it prints `a Station request used the shared Station token` at the first use after it
   starts, so no such line after a few minutes of polling means no Station uses the token any more.
4. Set `AI6_EXPORTS_SHARED_STATION_TOKEN=off`, or remove the setting (`auto` refuses the token while a root is pinned).
   A Station's `[unex] station_token` is then never sent while its certificate holds; the gateway still needs its own
   copy to start.

TLS protects the request body in transit. A gateway behind a reverse proxy that ends TLS should be
reached from the proxy over a network no one else is on.

### Renew a Station certificate without interrupting it

This procedure is certificate **renewal** with the Station's **same existing keys** (`sealing.key` and
`sealing.sign`) for expiry — for example, the deployed Stations' serial-1 certificates, which expire on
**2027-02-26**. Renew each Station early enough to allow seven days of overlap, one Station at a time.

> **Compromised key:** This renewal procedure does **not** rotate keys. If a Station's sealing or
> signing key is compromised, it needs new keys (revoke the affected serial first, then provision new
> keys; key replacement is not covered by `rotate-station` yet).

1. Upgrade Universal Exports first. It must provide the Station-proof-only
   `GET /v1/station/credential` route, which verifies the candidate and audits a Station and serial
   not already recorded (`station.certificate.verified`).
2. On the Station host, run `ai6 secret-trust station-keys --config STATION_CONFIG`. Carry the
   Station ID and both printed **public** keys to the certifying host over a trusted channel.
3. On the certifying host, sign a replacement using those same public keys, with a higher serial and
   an overlapping validity period (or a new validity period if renewing an already expired
   certificate). Include `--headquarters` if the current certificate has that purpose. This example
   renews serial 1.

   ```sh
   ai6 secret-trust certify-station --issuer ROOT_KEY --station STATION_ID \
     --sealing-key SEALING_PUBLIC_KEY --signing-key SIGNING_PUBLIC_KEY \
     --serial 2 --days 90 --out replacement.cert
   ```

   Keep the root key on the certifying host. Carry `replacement.cert` back to the Station. Use a
   staging path outside the Station's active `sealing.cert` and leave `--publish` off at issuance.
4. Activate the staged certificate on the Station.

   ```sh
   ai6 secret-trust rotate-station --config STATION_CONFIG --certificate replacement.cert
   ```

   The command checks the signed replacement against the Station's pinned root, local keys and
   current certificate (even if the current certificate has already expired, the candidate is still
   verified against the pinned root). It refuses a replacement whose `not_after` is earlier than the
   current certificate's unless `--force` is passed. After verifying the candidate with Universal
   Exports, it writes a `station.certificate.activate.intent` audit record (aborting on failure),
   updates the shared Registry using compare-and-swap on the read revision, keeps the replaced
   certificate as the previous copy (`sealing.cert.prev` locally and `cert.prev` in the Registry)
   until that old serial is revoked (the Station falls back to it only if the current certificate is
   unusable), installs the replacement as `sealing.cert`, and records `station.certificate.activated`.
   Running Station publishers pick up the new serial within 30 seconds. The shared Station token can
   remain disabled throughout. A refusal from the gateway leaves the current certificate active. If
   publication succeeds and the local write fails, rerun with the same replacement file.
5. Confirm that the command reported the new serial. Check the Station and its traffic in Universal
   Exports. In a deployment with multiple gateways, verify that every instance pins the issuer and
   accepts the successor. Keep both serials valid during the overlap (normally seven days for a
   planned expiry renewal; wait until all active Stations/gateways have adopted the new serial and
   in-flight requests using the old serial have finished) so requests still carrying the old
   certificate succeed. Only **after** the replacement serial is verified and active everywhere,
   publish the previous serial's revocation from the root host:

   ```sh
   ai6 secret-trust revoke --config REGISTRY_CONFIG --root ROOT_KEY \
     --subject station:STATION_ID --serial 1 --publish
   ```

   `revoke --publish` writes a `station.certificate.revoke.intent` audit before publishing and
   `station.certificate.revoked` after (removing any kept `sealing.cert.prev` / `cert.prev` copy of
   that serial). It refuses to revoke the serial the Station currently uses unless `--force` is
   passed. Gateways refresh the root-signed revocation within the configured refresh interval (5
   seconds by default). Peer TLS uses the separately pinned `identity.pem`.

## When Universal Exports goes away

A Station publishes each Run's states and terminal output to Universal Exports. A gateway that
stops answering costs the Run nothing: the harness runs on, and the Station tries again with
growing pauses (`[publisher] publish_retry_delay`, `retry_max_delay`). Its `/internal/publisher`
reports it unhealthy, with the reason, until an event gets through.

Universal Exports holds its Runs in memory, so one that comes back has forgotten them. When it
answers, and every `refresh_every` seconds in case it restarted during a quiet spell, the Station
registers each live Run again with its Mission's brief and sends its latest state, and its
sequence goes on from where it was, so a viewer's cursor stays good. Operator controls and terminal
input resume by themselves, since each is a poll the Station keeps making.

What is lost while it is away:

- **Terminal output past the queue.** `[publisher] queue` frames wait, of up to `terminal_bytes`
  each, across the Station's Runs; past that the oldest go. The Station counts them
  (`lost_terminal_bytes` in `/internal/publisher`), and the Run's sequence skips a number there.
- **States in between.** When the queue is full, a Run's newer state replaces its older one, so
  the gateway's timeline can skip a state the Run passed through. Its latest state always
  arrives.
- **Whatever the gateway held, if it restarted**: every Run's scrollback, and any Run that
  ended before the gateway came back and has no state still waiting. The Registry keeps the
  Missions themselves.
- **Input typed into a gateway that went away**, and controls it had queued and not handed over,
  since it holds them in memory too.

The Run itself loses nothing: its harness and its record of the work are on the Station.

A viewer is told when output is missing: a sequence that skips a number, or a position older than
what the gateway holds, [reaches its terminal as a notice](terminals.md#a-viewer-reconnects-from-what-it-has).
A state skipped in the timeline is not announced.

## The link to Universal Exports

A Station holds one link to Universal Exports. Over it the Station publishes its Runs and the
gateway gives it the operators' controls and the terminal input people type at its Runs, in place of
the requests and the long polls those use over HTTP. `[publisher] gateway_link` chooses:

| Value | The Station |
| --- | --- |
| `auto` (default) | tries the link and publishes over HTTP while it is down; why it is down shows only in `link.error` of `/internal/publisher` |
| `on` | insists on it: when it cannot hold one it says why on standard error (once for each reason), in `link.error` of `/internal/publisher` and, once the link has been down longer than `link_proof_wait` plus `link_heartbeat` times `link_heartbeat_misses` or a dial has failed, in its check-in as a `gateway-link` degradation (a fault the operator asked to hear of, not a setting), and publishes over HTTP meanwhile, so nothing waits on it |
| `off` | never dials: every request is HTTP |

The setting is read from the `station` record as it stands, so a change applies to the next link
without a restart. `link_proof_wait`, `link_heartbeat` and `link_heartbeat_misses` bound how long a
link has to prove itself and how long a quiet gateway is waited for.

**What proves the link.** Before it dials, the Station enrols the key of its link with the gateway
over HTTP (`POST /v1/station/link`), proved as every request under `/v1/station/` is, by its
certificate or, while the gateway accepts it, the shared token: a certified Station can enrol only
itself. The key is the Station's own Noise key, made the first time in `gateway-link-identity` in its
state directory; the Station's TLS identity is an X.509 key, which a link cannot prove. The gateway
answers with its own link key, which the Station pins: the proof, not the TLS certificate, says who
answers. The link then proves both keys and the Station names itself in the first message sealed on
it. The gateway serves the link only when the key that proved it is the one enrolled for the Station
it names; any other key, a key enrolled for another Station, and a Station that enrolled another key
since, are refused (`a link was refused` on standard error).

**Where the enrolment lives.** The Station link may be enrolled at one gateway and dialled at
another. The enrolment is a Registry document per Station (`station-links`): the key, the serial of
the certificate that proved the enrolment (none for the shared token), a revision that rises each
time the key or its credential changes, the epoch of the newest link and the time. A key that
changes is audited as `station.link.enrol` (the actor `station:ID serial N`, or `shared-token`)
before it is written; the same key again is read and neither written nor audited. The shared token
may not replace what a certificate enrolled (`403`). `ai6ctl stations unlink ID` (`DELETE
/v1/user/stations/ID/link`, needing `config.manage` on the Station, audited as `station.link.remove`)
removes the enrolment; the Station enrols again by its next request.

A Station that has gone dark is forgotten with `ai6ctl stations forget ID` (`DELETE /v1/user/stations/ID`,
needing `station.configure` on the Station, audited as `station.forget`): `409` while it is still
checking in within `[registry.limits.stations] gone_dark_after`, `404` when none is known. It
removes the check-in record only; a Station that checks in again is known again. Every known Station
must have a charge, so a Station's last charge record is refused its removal until the Station is forgotten.

**What keeps a link served.** Each gateway keeps one in-process copy of the enrolments and refreshes it
once every `[unex.gateway] station_recheck` (on SQL by the rows newer than the last read); a link reads
the copy and never the Registry. The link holds while the copy names its key, its enrolment revision and
its epoch (a newer link of the Station, on any gateway, raises the epoch and ends the older one), while
no root has revoked the certificate that enrolled it, and while the shared token is accepted if that is
what enrolled it. It ends within `station_recheck` of any of these changing, on every gateway. When the
copy is older than `[unex.gateway] station_link_staleness` (3 seconds by default; longer is reported as
reported, 0 is refused) because the Registry could not be read, every link ends and the Stations dial
again: a link is served only on what the Registry said lately. A revocation takes effect once the
gateway's trust has read it, which `[secret_trust]`'s refresh interval paces. The gateway also pings each
link (`station_link_heartbeat`, `station_link_heartbeat_misses`) so a link that went quiet ends.

**What is still per process.** Run registrations (a Station registers its Runs again at the gateway it
publishes to) and viewer connections are kept by the gateway that holds them. The input typed into a
Run is mail in the Registry (`station:<id>`), taken at whichever gateway the Station is linked or
polling at, and the controls are read from the Registry by every gateway.
The input typed into a Run goes to the Station that registered the Run, whichever route that Station
polls (`GET /v1/station/inputs/next` names the Station: a certified one by its certificate, one that
holds the shared token by `station=`).

**Several gateways behind one origin.** Each names the same three secrets in `ai6.cfg`
([The gateway's keys](configuration.md#the-gateways-keys)): `[unex] browser_link_identity` (the key a
Station pins from the answer to its enrolment, which another gateway then answers with), `[unex] pages_key`
(page cookies and view tokens must verify at any of them) and `[unex] agent_link_identity` (a relay pins it).
At start each gateway records its link key in the Registry; one that finds another host's gateway has
recorded a different key reports a `gateway-link-key` degradation.

**What goes over it.** The Station opens a `diptel/1` stream and publishes on it a Run's
registration, lifecycle events and terminal output, numbered as over HTTP, and the gateway answers
each as the HTTP route does (the same status: `404` for a Run it does not hold, `409` for a sequence
it holds, `413` for too much). The gateway opens `orders/1` streams to the Station: each control
and each terminal input is an order that carries its guatiao frame as it is, and the Station answers
with what it did (an applied control, or one it rejected with its outcome and reason; whether a
terminal took the input). Every message is a guatiao value in guatiao's wire form, typed in
`ai6::wire::link`; a terminal frame or a control frame is a bytes field of its message, with no text
form made from it.

**Which transport.** The Station asks the gateway how its link can be dialled (`GET /v1/links`, a
guatiao value) after it enrols. The WebSocket on the gateway's own listener is always offered.
`[unex.link] webtransport` (a UDP address, default none) also makes the gateway listen for Station
links over WebTransport, which needs `[unex.tls]` and UDP forwarded from the public origin's host to
that address's port; the document then lists it first. The Station tries WebTransport and, when the
path to it fails, the WebSocket, with the one proof on either: a certificate or key that is refused
never falls back. With the setting unset no UDP port is opened.

**When the link is lost.** A request that finds the link down, or loses it on the way, is made
over HTTP at once. An event the gateway already held answers `409`, which the Station reads as it
reads it after any lost answer, so nothing is published twice and nothing is skipped; a Run the
gateway no longer holds is registered again and its history replayed, as after a gateway restart.
While the link is up the Station's HTTP polls for controls and input rest, and they resume when it
is not. The link is dialed again with the pauses the other retries use.

**Through the Registry.** The live tracker reads (`/v1/station/source-reads/*`), MCP tool listings and pairing
requests are sealed mail the gateway the person asked at leaves in the Registry and a Station takes at any gateway;
the answer returns the same way. What waits for answers (a pairing request's place, which counts against
`[unex.pairing]`'s per-Station and per-person bounds) is a document in the Registry, so the bounds hold for the site.

**Still HTTP.** Moneypenny's jobs and reports (`/v1/station/assistant/*`), the attach hub, access tokens and
attach grants, and the certificate check are requests, not work the gateway hands a Station, or
need the Station's worker threads rather than one agent; they stay on the routes above.

## The Station's Bohío node

Every Station's host serves a [Bohío](https://github.com/Boriken-Dev/bohio) node: the way in for
other Stations (a Theater on this host), for Headquarters (M can read a dark Station's logs and
repair it) and for people. The node is the Bohío library linked into `ai6`; its settings, its key
and its grants are AI6's own, and it reads no Bohío configuration file.

```toml
# the station record
[node]
listen = []                        # the default: no port of the node's own; ["tcp://ADDRESS:PORT"] opens one more
dial = ["gateway"]                 # the default: Universal Exports, or the ID of a Station whose node listens
refresh = 30                       # seconds between reads of the grants in the Registry
```

The `[node]` table is documented with the other `station` tables in
[configuration](configuration.md). The node reads it when it starts and keeps the last good copy
in `<state>/node/settings.json`, so it starts when the configuration provider is dark; a change
applies at its restart.

### Serving

`ai6 theater serve` runs the node as a process of its own, as the Station's account. It holds
`node.lock` in the state directory for as long as it runs, so it outlives the Station: a Station
that is down or crash-looping can still be reached. `ai6 theater serve id` prints the node's id
(`sha256:` and 64 hex digits), which a client pins.

`ai6 serve` serves the node on its own threads by default, unless a running `ai6 theater serve`
holds the lock (that process takes precedence) or the host's own bootstrap file turns it off with
`[station.node] in_process = false`. The Station says `serving the Bohío node in-process; it
stops with the Station`, makes the node key and publishes its node record, and its check-in carries
`node.hosting = "in-process"`: a node that does not outlive its Station. With `in_process = false` and
no `ai6 theater serve`, a Station serves no node, makes no node key and publishes no node record.

**The node has no port of its own.** A Bohío link is accepted on the ports the Station already
listens on, told apart by the connection's first byte, read inside the listener's handshake wait
(`[node] first_byte_wait`, 10 seconds; on the peers port `[peers] handshake_timeout`):

| First byte | Is | What happens |
| --- | --- | --- |
| `0x00` | a Bohío socket | the node of this process serves it (`[station.node] in_process`, the default); otherwise it is closed and logged at most once a minute |
| `0x16` | TLS | on the peers port, the Station TLS and pairing handshake as before; on the API port, the HTTP server as before |
| an ASCII letter | HTTP | on the API port, the HTTP server as before; on the peers port, closed |
| any other, or none in time | | closed |

Each connection waits for its first byte on its own, so a silent one holds up no other. The API port
keeps at most `[node] first_byte_waiting` (256) silent connections; past it, the one that has waited
longest is closed. An HTTP client that opens a connection before it needs it (a pre-connected
socket) finds it closed after the wait and opens another; a kept-alive connection that has sent a
request is not held to it.

The node's `max_connections`, `max_unproven_per_source` and `max_links_per_peer` count these links
like any other. A node of a separate `ai6 theater serve` cannot take a socket another process
accepted, so such a socket is closed (the logged line says so); that node is reached over the link
it keeps to Universal Exports. The API port is loopback in every deployment: a Bohío client on
another host reaches the node through the peers port (`[station.peers] listen`) or through the
gateway.

**What an existing `listen` does.** A Station whose record lists `[node] listen` still starts, and
the node still binds each listed endpoint beside the shared ports: nothing is removed, and no
default listens (the former default `tcp://0.0.0.0:17630` is gone). Delete the entries once clients
connect through the Station's ports; until then the port stays open, and a firewall rule for it
stays needed.

**The defaults open no port.** `listen` is empty and `dial` is `["gateway"]`: the node keeps a link to
Universal Exports and is reached over it, so no firewall changes and nothing listens for the node.
Another Station reaches a node by an endpoint in its record when it publishes one, else by a link its
own node holds to it, else through the gateway.

### A node reached through Universal Exports

A node whose `dial` lists `gateway` dials the gateway its Station publishes to (`[unex] url`, with
`ca_file`), by the transports the Station's own link uses, and proves `node.key`. The gateway takes the
link when the node record that Station signed names the key and the roots the gateway pins
(`AI6_EXPORTS_SECRET_TRUST`) vouch for the record; it asks again every `[unex.gateway]
station_recheck` and ends the link when the record names another key, or when the Registry could not be
read for `station_link_staleness`. The link does not depend on the Station's: with the node as a
process of its own (`ai6 theater serve`) it is up while the Station is stopped, and M or a person can
still read that host's status and repair it. It is dialled again with the waits of `[publisher]`.

A Station asks for a node on its own link and names the Station; so may a person, on a link signed in
as them, who holds `station.host` on that Station. The gateway joins the two streams and carries what
passes. The Bohío proof and all that follows run from the asker to the node, so:

- the gateway decides who may ask, and ends a person's stream when they lose `station.host`;
- the node decides by its own keys and grants what the asker may do, as on every other way in. A
  Station's repair key, a Station's node key and a person's enrolled key are what they are there;
- the gateway carries sealed records. It keeps none of them and cannot read a command or its output.

Each stream is audited as `station.host.relayed` (the asker as actor, `station:<id>` as resource)
before it is joined, with `join=<id> state=opened`, and once more when it ends, with the bytes that went
each way and which side ended it. One that cannot be recorded is not joined. `[unex.gateway]`
`node_links` bounds the nodes linked at once, `node_joins` the streams carried at once and
`node_joins_per_opener` those of one asker; past a bound the stream is refused with the reason.

`ai6 theater serve` says at start whether its node keeps a link: `linked to Universal Exports`,
`dialling Universal Exports`, or `no link to Universal Exports` and why. A Station that does not
publish has no gateway to dial, so its node keeps none and says so: it is reached on the Station's
ports, on an endpoint in `listen`, or by naming in `dial` a Station whose node listens.

The link is dialled at `/v1/links/node`, which a reverse proxy must pass on as a WebSocket
([access](access.md#behind-a-reverse-proxy)). With several gateways a stream is joined at the one the
node is linked at; a Station linked at another is told that the node has no link there.

The node has two keys of its own in the state directory, Noise identities made at first start with
no access but its owner's (mode 0600, or on Windows an access list of its own). `node.key` is the
node's: what other Stations pin, and what a Theater on another Station's host dials with, so
that work is `station:<this Station>` and nothing more. `repair.key` is the key this Station's
repairs of other Stations' hosts dial with (M's tools and a person's repair route, which go through
`HostService`): it is `headquarters` on the other node, and only while this Station holds the lease.
Neither is the Station's certificate. The Station binds them in the Registry:
`station_nodes/<station>` holds the node's id, the repair key's id, the endpoints, account, version,
the `ai6` the node runs (`<install_dir>/node/bin/ai6`) and the bootstrap file it runs with.

**What the Registry is believed for.** The Registry is a place to keep documents, not a root of trust:
whoever can write it (a Station's own login, a build script that read it) can write any document, so
a node believes a document only when its signature holds against the roots *that node's Station
pins* (`trust.json` in its sealing directory, the roots `ai6 secret-trust` makes, with the
revocations the Station already reads), the same roots a gateway checks a Station's proof against.
`station_nodes/<station>` is signed by that Station, with the key its Station certificate names
(`ai6 secret-trust certify-station`); the grants (`node_grants`, and their tombstones), the people's
answers (`node_people`) and the enrolled keys (`bohio_keys`) are signed by the gateway, with a key a
root certified for `host-grants` (`AI6_EXPORTS_SECRET_REQUESTER`, certified with `ai6 secret-trust
certify --purpose host-grants`); the proof that a key completed a handshake is signed by the Station
whose node saw it. A document that is unsigned, signed by the wrong kind of signer, kept under a
key other than the one it names, signed further ahead of the node's clock than `[node] clock_skew`
allows (300 seconds by default: the difference two machines' clocks may have, so one far-future
signature cannot hold a document's place against every later one), signed under a certificate older
than one the node already saw for the same signer, or older than a copy of the same document the
node already saw is ignored and named in the node's log, and one that cannot be read leaves the
others standing. A Station with no root pinned believes no document of the Registry: only the
grants made on the host answer. A gateway with no such key writes no grant, answer or key.

**What a node keeps so a replay fails after a restart.** The newest signing time the node saw of
each document and the highest certificate serial it saw of each signer (a Station's or the
gateway's) are kept in `<state>/node/floors.json` (private), apart from the copy of the grants, so a
restart, a lost or aged copy of the grants or a fresh process keeps them: an older copy of a
document, and a certificate renewed at a higher serial without revoking the old one, are refused
from then on. A newer serial seen in one read retires the older ones in that same read. Renewing a
certificate is still `certify` at the next serial; `revoke` of the old serial is what ends it on a
node that never saw the new one. **A node with no floor on disk** (a new install, or the file lost)
takes its first read of the Registry as the baseline: it believes only documents not older than
what that read shows, and it says so in its log at start. It cannot tell an older copy that someone
put back before that first read, so install a node while the Registry is read by its owner alone, or
read the Registry's documents once from a node that already holds floors.

**Which Station is Headquarters is this host's decision, and by default a root's.** The lease is not
signed, and a writer of the Registry can write the row that names any Station; what a writer cannot
write is a certificate a pinned root signed. So a Station is Headquarters on a node only when all
hold: the node's file chooses it, its signed record's certificate marks it Headquarters-eligible
(`ai6 secret-trust certify-station --headquarters`, signed by a root this node pins) and it holds the
lease. By default the file chooses every Station: `[station.node] headquarters` is empty and
`[station.node] headquarters_any` is `true`, so the Station M runs on is Headquarters on every node
with no list to keep. **The threat this answers:** someone who can write the Registry (a Station's
own login, a build script that read it) writing the lease row, or a node record claiming to be
eligible, to make their Station Headquarters: neither makes one, because eligibility is the root's
signature and a record or lease row without it gives nothing. What a writer can still do is move the
lease among Stations a root already certified. A host that wants fewer chooses it: naming Stations
in `headquarters` limits Headquarters on that host to them, and `headquarters_any = false` with none
named gives no Station the Headquarters grant on it. To take eligibility away from a Station (for
example one whose account an Agent's Mission can read), certify it again without `--headquarters`
and revoke the old serial. A node that only dials (`listen = []`) publishes no
endpoint, and Headquarters reaches it through the link it keeps to the gateway.

### Who may connect

Every connection and every stream is decided from AI6's grants, and refused when they cannot be
read and no copy was kept.

A grant is a signed Registry document (`node_grants`): the node (`station:<id>`, or `*` for every Station),
the subject (`headquarters`, which is the Station that holds the Headquarters lease now and so
follows M wherever it runs; `station:<id>`; `person:<id>`), Bohío's permission names (`info`,
`fs.read`, `fs.write`, `exec`, `shell`, `session`, `forward.connect`, `forward.listen`, `power`,
...), the directories file operations are confined to, the programs `exec` and `shell` may start,
the rules `forward.connect` may reach and `forward.listen` may bind (`HOST:PORT`, a CIDR network or `unix:PATH`
as Bohío writes them; a permission with no rule allows nothing), an expiry and who made it. A name Bohío does not know is refused where the grant is written. A peer
holds the union of the live grants that name its subjects on this node. Headquarters' key is the
repair key in the signed record of the lease holder, so a Station that took the lease over is let
in and the one that lost it is not. A Station's node key is only `station:<id>`: a Theater that
`access = { station = "a" }` places on the lease holder is not Headquarters there.

The node reads the Registry again every `[node] refresh` seconds and Bohío asks it at every proof,
every stream's open and every `[link] recheck`, so a grant taken away ends a running stream within
a refresh and a re-check. The last good copy is kept in `<state>/node/grants.json` (private): a
dark Registry answers from it, and a node that starts dark starts from it, for `[node] cache_life`
seconds (a day by default) after it was read; past that only the grants made on the host answer,
so a grant taken away while the node was dark ends then at the latest. With neither, nothing the
Registry grants is allowed. The lease's end is judged at each question, not when it was read.

Each node gives Headquarters, as its own, the default grant: `info`, `fs.read`, `fs.write`, `exec`,
`shell` and `session`, with file operations confined to the Station's log directory
(`<state>/logs`), the staging directory for incoming releases (`<install_dir>/incoming`) and what
`[node] file_roots` adds. A `file_roots` entry that is, holds or lies in the state directory, the
identity directory, the directory of the bootstrap file or `<install_dir>/{releases,current,node}`,
or that is not an absolute path without `..`, is left out and named in the node's log at start. It is never in the Registry, so nothing written there adds to it, and
`[node] headquarters_grant = false` takes it away. The Station that holds the lease and is eligible holds it
(unless the host's file narrows that, above). **Never grant file operations on the Station's
state directory, its identity or configuration directory or the installed releases**: `node.key`,
`repair.key`, `identity.pem` and the Registry login are there, and whoever reads them is the Station
on every node, whoever writes `node/local-grants.json` holds any permission with no record. The
`facts.grant.reaches` finding reports `exec` and `shell` as running as the node's account.

Each node also accepts every Station whose signed node record names its key, with no permission, as
its own and likewise never in the Registry: it is what lets the link a Station dials in, and every
stream over that link is judged by that Station's own grants, so it runs nothing, reads nothing and
is not told what the host offers. A Station that places a Theater on this host (`access = { station = ...
}`) still needs the grant of [Theaters on another Station's host](#theaters-on-another-stations-host);
the gateway makes it when the Theater is configured, below.

On the host, `ai6 theater grant PEER --allow info,exec [--fs-root DIR].. [--program NAME].. [--forward-connect RULE].. [--forward-listen RULE].. [--expires 2h]`
adds a grant that needs no Registry (the way in for bootstrap and for a Station whose Registry is
out of reach), `ai6 theater grants` lists them with the Registry's, and
`ai6 theater serve revoke PEER` takes the host's grants to a peer away. They are in
`<state>/node/local-grants.json`, read at every question, and merged with the Registry's (a file that
cannot be read is reported and leaves the Registry's grants in force). The node tells the Registry
of every grant the host's files ever held, by what it says (`station.host.grant.local`: the peer,
what it allowed, the directories, programs and forwards, when it ends, and the operating-system user
who ran `ai6 theater grant`), including one that ended or was taken away before the node next read
the Registry; it remembers what it told by content in `local-grants.told`, and a flag in the file
that says it is audited changes nothing. `ai6 theater grant` is the one way these files change, on
the host.

### People, and what the gateway adds

A person reaches a Station's host with a Bohío client, a key their own client holds. Two actions
at `station:<id>` govern it, both held by the chief and seeded in no other role
([access](access.md)): `station.host.grant` makes and takes away grants to that Station's node
(on every Station, for a grant to every node), and `station.host` is what a person must also hold
there, at every question, for a grant to them to count.

```console
# a person enrols the key their client prints (their own sign-in; an API key may not)
POST /v1/user/me/bohio-keys                      {"id": "sha256:…", "label": "laptop"}
GET  /v1/user/me/bohio-keys                      # pending or proven
DELETE /v1/user/me/bohio-keys/{key}

# a person with station.host.grant on the Station
GET    /v1/user/stations/{id}/host/grants
POST   /v1/user/stations/{id}/host/grants        {"subject": "person:ana", "allow": ["info", "fs.read"],
                                                  "fs_roots": ["/srv/shared"], "forward_listen": ["127.0.0.1:0"],
                                                  "expires_in": 7200}
DELETE /v1/user/stations/{id}/host/grants/{grant}
```

A key stays pending until a node sees it complete a handshake (`[unex.gateway] bohio_key_proof_wait`,
600 seconds): that proves its holder has the private key. One key belongs to one person; another
person enrolling it is refused, so is a key that is a Station's node or repair key, and a person may
hold `[unex.gateway] host_keys_per_person` keys. A node proves a key at its next refresh with its
Station's signature, and audits it (`station.host.key.proved`).

The gateway asks, every `[unex.gateway] host_recheck` seconds, whether each person who enrolled a
key and holds a grant to a node holds `station.host` on that Station, and keeps each answer in the
Registry for `host_answer_life` seconds (`node_people`). A node accepts a person's key only while a
standing answer says yes: a person who lost `station.host`, a person the directory no longer knows
and a gateway that stopped asking are each refused at the node's next question. The same holds when the Registry is dark: the kept copy answers for the Stations and Headquarters, but a person's answer lapses after `host_answer_life`, so the people lose the way in until a gateway asks again.

A grant of `exec`, `shell`, `session`, `forward.connect`, `forward.listen` or `power` is a fact the
policy in force judges (`facts.grant.reaches`): the shipped `default` reports it with the answer
(`findings` in the `201`), a profile a person chose may refuse it by rule (`403`, naming the policy,
the layer and the rule), and `open` asks nothing. Every route is audited before it acts
(`station.host.grant`, `station.host.revoke`, `station.host.key.enrol`, `station.host.key.remove`),
and one that cannot be audited does nothing.

### What is audited

Every event the node reports is an audit record `station.host.<event>` (`link_up`, `link_down`,
`opened`, `refused`, `revoked`, `paired`, `pairing_refused`, `stranger`, `forwarded`, `power`,
`media`, `vscode`). The actor is the peer's subject (`station:<id>`, `headquarters:<id>`,
`person:<id>`, else `unknown:sha256:…`), the resource and the first word of the target
`station:<id>`, followed by what Bohío says of the event (the protocol, the target of a forward).
Bohío's events carry no command or path, so what a person runs with their own client is audited
per stream; what AI6 itself starts over a node (M's tools, the gateway's repair routes, a Theater's
commands) is audited with its command, `station.host.act`, before it runs, and does not run when its
record cannot be written. The record ends with the command, as a JSON array (so `["a b"]` and
`["a","b"]` differ), up to `[node] command_audit_bytes` and to what is left of the 512 bytes the
Registry keeps of a record's target; a longer command is cut there (`truncated=true`). Before it stand
the SHA-256 of all of the command (`argv_sha256`), the working directory, the names of the variables it
sets (never their values), whether its input is a pipe and, for what a charge's harness asks, the
decision and its reason. Every record's
ID names its Station and has a random part, so two nodes' records never collide. Files and forwards
a Theater opens on another host are audited by that node's own per-stream `opened` and `forwarded`
records, not one record per file or forward by this Station.

Keys that prove themselves and are refused are counted, not recorded one by one: the first from a
source in a `[node] stranger_window` is a record, and the window's end files one record with the
count and a few of the keys; the queue holds `[node] audit_queue` records and counts what it had no
room for (`station.host.audit_queue_dropped`). While the Registry cannot be written the records wait
in `<state>/node/audit-spool.jsonl` (private) and go out first, in order, once it can. Past
`[node] spool_max` bytes the oldest go and one `station.host.audit_dropped` record counts them: the
records of refused keys first, then links, and an act, an opened stream or a grant last. The dialing
and the forwards a node keeps up are logged, not audited.

### Theaters on another Station's host

```toml
[theater.build-host]
access = { station = "worker" }
```

A Theater whose `access` names a Station is that Station's host, reached through the node it serves
and no other way in. This Station reads `station_nodes/worker` in the Registry (a record that the
roots this Station pins do not vouch for is ignored), dials its first endpoint pinned to the node id
the record names, and proves itself with its own node key, so the other node's grants to
`station:<this Station>` are what it holds there, and never what Headquarters holds, even on the
Station that holds the lease. The Theater's programs, files and terminals are the node's: it needs `info`,
`fs.read`, `fs.write`, `exec` and `shell` (file operations stay inside the grant's `fs_roots`), and a reverse
`forward` (what an `egress` of `"station"` needs) is offered only when the grant also holds `forward.listen`, which the
probe asks the node for; the grant's `forward_listen` rules say what it may bind, and a bind none allows is refused. The host's own Theater `local` never goes through a node.

A Station that is to place work on another's host publishes its node record (it does when its node
runs, in its own process or as `ai6 theater serve`), because the other node accepts a Station by that
record. When the other node does not grant it, the Theater is unreachable with the node's words and
the grant to make:

```console
$ ai6 theater grant sha256:… --allow info,fs.read,fs.write,exec,shell    # on the other Station's host
```

or a grant to `station:<this Station>` through the gateway.

**The gateway makes that grant when the Theater is configured.** Storing a `theater` record whose
`access` names a Station's host (`PUT /v1/user/roster/theaters/{key}`) writes, for each Station that
manages the Theater (the one it is scoped to, or every other Station in the Registry for a Theater of
all of them), a grant on the host's node to `station:<that Station>`, signed with the gateway's
`host-grants` key like any grant it makes. It holds the permissions of `[unex.gateway] theater_grant`
(`info`, `fs.read`, `fs.write`, `exec` and `shell` by default) with file operations in
`theater_grant_roots` (`/`). The person who stores the record must hold `station.host.grant` on the
host's Station, and the policy in force judges the grant's permissions as it does a grant a person
makes (`facts.grant.reaches`), refusing the write when a rule refuses; both are checked before
anything is stored, by `POST /v1/user/resources/apply` too (a dry run included), for each Station's host
the Theater reaches: the one it names, and those of the Theaters its link goes `through`.

**A Theater names a Station's host in one way,** `access = { station = "<id>" }`. A `node` whose
`server` is the node or the repair key of a Station, this one included, is not opened: the Theater is
unreachable, and its reason names the Station and the form to use. The gateway asks for the same right
and the same judgement of such a record before it stores it. When the node records in the Registry
cannot be read, neither the gateway nor the Station takes the node for nobody's: the record is not
stored, or the Theater not opened, with the reason.

Each grant is audited first (`station.host.grant`, naming the Theater), and
storing the record again changes nothing. Removing the Theater, or storing it again with another
host or none, takes the grants it made away (`station.host.revoke`). The answer's `changes` lists
what was granted and taken away, or why a grant could not be written (the gateway holds no key to
sign host documents, say), which leaves the record stored. A record written in a file, or
stored through `POST /v1/user/resources/apply`, makes no grant: make it as above. The grant that lets
Headquarters dial a Station that only dials (`forward.connect` on Headquarters's node) is still made
with `ai6 theater grant` or through the gateway; Bohío has no rule for a held link to name. A Station whose node publishes no
endpoint dials out (`[node] dial`) and is reached
[through Universal Exports](#a-node-reached-through-universal-exports), which works wherever either
node runs, or over a link it holds to this Station's own node, which works while this Station serves
its node itself (`ai6 serve`, not a separate `ai6 theater serve`). A Theater of it, and a repair by
Headquarters, says why each way failed when neither is there. Each command and each terminal started
on the host is audited first as `station.host.act` (actor `station:<this Station>`, the command in
the target) and is not started when its record cannot be written; the node's own events on the
other side are that Station's audit. File operations are audited per stream by the node, not one
record per file.

`ai6 config check` notes an ssh Theater whose `host` is a host a verified `station_nodes` endpoint
names, since `access = { station = "<id>" }` reaches the same host through the node, with the grants
and the audit AI6 keeps.

### Repair from the host

`ai6 theater repair` is the way in that works on a Station that is dead. Each verb prints one JSON
object (`"verb"`, then its report) and exits non-zero when it did not do what it was asked; a failure
prints `{"ok": false, "error": {"kind": …}}` with `kind` `unsupported` (naming the setting),
`refused` or `failed`.

| Verb | What it does |
| --- | --- |
| `status` | Whether the Station's unit runs, its newest check-in within `[node] health_wait`, the release `current` and `node` name, the installed releases |
| `logs [--lines N]` | The last lines of the Station's log (`journalctl -u <unit>`, or `station.log` on Windows) |
| `config-check` | The current release's `ai6 config check` |
| `restart` | Restarts `[node] station_unit` |
| `manifest --manifest FILE` | Reads a manifest and prints the release, its SHA-256 and every file with its own: what an approver is shown; changes nothing |
| `install RELEASE --manifest FILE [--manifest-sha256 HEX]` | Installs a release delivered to `incoming/RELEASE` |
| `rollback [RELEASE]` | Returns to the named release, else the one before the current |

`install` and `rollback` need `[node] install_dir`; without it they answer `unsupported`, naming
`[node] install_dir`. The directory holds one install:

```text
<install_dir>/releases/<id>/{bin,lib}   a release, read-only once installed
<install_dir>/incoming/<id>/{bin,lib}   files arriving for a release: the one directory a grant writes here
<install_dir>/manifests/<id>.json       the manifest each release was installed under
<install_dir>/current                   the release the Station runs (a link; a junction on Windows)
<install_dir>/node                      the last release that passed the health wait; the node runs it
<install_dir>/history.json              the order `current` moved in, and each release's manifest hash
```

A release's files are put in `incoming/<id>/` first (over the node, with Bohío's file operations,
under the default grant's staging root) and described by a manifest, a version 1 JSON file:

```json
{"version": 1, "release": "r2", "files": [{"path": "bin/ai6", "sha256": "…", "executable": true},
                                          {"path": "lib/station/plugin.so", "sha256": "…"}]}
```

`install` refuses, with nothing changed, a manifest for another release, a path outside `bin/` and
`lib/` or with a `..`, a delivered directory that is itself a link, a file the manifest does not list,
a listed file that is missing, a link, and any file whose SHA-256 differs. `--manifest-sha256` is the
digest a decision approved: a manifest that hashes to anything else is refused. It does not trust a
directory a grant could still be writing: the delivered directory is moved to a staging directory no
grant reaches, each file is opened without following a link and read once while it is hashed and
copied into the release, and the copy is what runs, read-only. Only then is `current` switched (a link
made beside it and renamed over it, so a reader sees one release or the other), the Station's unit
restarted and the Station waited for: its unit running as a process that is not the one that was
running, and `[node] health_stable` check-ins in a row after the restart, within `[node] health_wait`.
A release that does not get there is taken back (`current` returns, the unit restarts,
`rolled_back` is true and `ok` false) and `node` never moved. `rollback` goes only to a release an
install made: it hashes the release again against the manifest recorded then and refuses one that
was never installed or has changed. A release that does
moves `node`, then the oldest releases past `[node] releases_keep` are removed (never the ones
`current` and `node` name), and the node restarts its own unit once its answer is out, to run the
new release. A first install has no earlier release to go back to, and the report says so.

The Station restarts through the host's service manager: `systemctl restart <unit>` or, on Windows,
`schtasks /End` then `/Run`. A Station whose check-ins cannot be read (the Registry is down) is never
called healthy.

On Linux the node's account may usually not restart a system unit. Either a polkit rule lets it restart
exactly the Station's and the node's units, or `[node] restart_request` names a file the node makes in
place of asking the service manager. The file is empty and nothing reads it: that it is there is the
request. Two units of the administrator's take it, and a folder only the node's account can write holds it
(a `tmpfiles.d` line, `d /run/ai6-node 0700 ai6 ai6 -`):

```ini
# ai6-station-restart.path
[Path]
PathExists=/run/ai6-node/restart-station
Unit=ai6-station-restart.service

[Install]
WantedBy=multi-user.target

# ai6-station-restart.service
[Unit]
StartLimitIntervalSec=10min
StartLimitBurst=10

[Service]
Type=oneshot
ExecStart=/usr/bin/rm -f -- /run/ai6-node/restart-station
ExecStart=/usr/bin/systemctl restart ai6-station.service
```

`restart`, `install` and `rollback` then wait `[node] restart_request_wait` (100 seconds) in all for the
file to be taken and the unit to run as a new process, and fail otherwise; a request nobody took is
removed again. Past its limit the path unit stops watching until `systemctl reset-failed` for both units
and `systemctl start ai6-station-restart.path`. The node restarts itself, after an install, by ending its
own process, so its unit needs `Restart=always`. If the Station runs under the same account as the node,
keep the folder out of what the Station's unit may write (`ProtectSystem=strict`).

### Repairing a Station's host from Headquarters

M, Headquarters's charge, and people with `station.host` on a Station reach that Station's host
through its node to read its status and log, run a command, and run the verbs of `ai6 theater
repair`. Every act runs on the target's host over its node (a [Theater on another Station's
host](#theaters-on-another-stations-host)), started by the Headquarters Station: the gateway holds no
node key and never reaches the target. The target's node grants Headquarters what the act needs
(`exec`, with `info` and the file permissions), through the repair key: the Station's node key is
only the Station. The repairs run the target node's own `ai6` (`<install_dir>/node/bin/ai6`, which its
record names, with `--config` and the bootstrap file it runs with), not whichever the host's `PATH` finds.

| Who | How |
| --- | --- |
| M | `station_heal` (status, log, restart and, failing that, rollback, with a Report), `station_host_status`, `station_host_logs`, `station_host_exec`, `station_host_read`, `station_host_write`, `station_host_list`, `station_host_terminal` and `station_repair` (restart, config-check, rollback, install), in M's charge only; a Station's or an Operation's charge has none of them ([M on every Station and Theater](#m-on-every-station-and-theater)) |
| A person | `POST /v1/user/stations/{id}/host/status`, `/logs` and `/repair`, relayed to the active Headquarters Station as pairing is; `ai6ctl stations host ID status\|logs\|repair VERB\|requests\|decide REQUEST`; the Host tab of the Station's page in Outer Office |
| Moneypenny | Nothing: she has no host tool, and none of these routes is offered to her; nothing runs in the background |

Every act is written to the audit log before it runs (`station.host.act`, the asker as actor, the
target as `station:<id>`, the command in the record) and does not run when the record cannot be
written. M's acts are audited as `charge:m`, a person's as `person:<id>`.

**The repair profile decides each verb.** The profile in force judges the verb as two facts (`facts`
section): `repair.unattended` lists the verbs that run without a person, and `repair.permitted` lists
the verbs the profile allows at all. The `default` profile ships with `status`, `logs`,
`config-check`, `restart`, `exec`, the file verbs (`read`, `write`, `list`), `terminal`, `install` and `rollback`
unattended (AI6 works and heals by default, each act audited first), and `power` and `account` held
for a person (they are verbs a profile may name; nothing in AI6 runs them yet). `exec` runs any
command as the node's account, which includes `ai6 theater repair install` and the change of a
release link: a profile that takes `exec` unattended takes install and rollback with it, whatever it
says of those verbs; a person who wants a decision for them chooses a profile that holds `exec`. A verb outside `repair.permitted` is refused,
naming the profile, its layer and the rule. Each rule is data a person edits like any other: a profile
may hold `restart` for a decision, refuse `exec`, or take everything (`open` does).

**A verb that waits** files a request (record family `repair_requests`: the Station, the verb, the
SHA-256 of the arguments, who asked, why, and later who decided). The answer to the asker says the
request waits (`202` through the gateway). An install's request carries what the install changes, read
from the host when the request is filed: the manifest's release, its SHA-256 and every file with its
own (`summary`), and nothing is filed when the manifest on the host is not the one named. A person
with `approval.decide` **and** `station.host` on `station:<id>` decides it, and not their own request
(`POST /v1/user/stations/{id}/host/requests/{request}/decide`, `ai6ctl stations host ID decide
REQUEST --approve|--deny`, or the Host tab), and the decision is audited first. M is woken `repair_decided:<request>`;
asking again with the request's ID and the same arguments runs the act once. A decision covers
exactly the Station, the verb and arguments it was made for, each length-prefixed in the digest (an install names its manifest's SHA-256, which
`ai6 theater repair install --manifest-sha256` checks again on the host), is used once, and a request
nobody decided or took lapses after `[node] repair_request_life` (24 hours by default).

Through the gateway, `[unex.gateway] host_act_wait` bounds how long a person's request waits for
Headquarters's answer and `host_acts_waiting` how many wait at once.

Where the gateway still accepts the shared Station token (`AI6_EXPORTS_SHARED_STATION_TOKEN=on`, the
posture before Stations were certified), any Station that holds it can take Headquarters's queue of
people's requests and answer them, which uses up a person's approval. Certify the Stations
(`ai6 secret-trust certify-station`) and leave the token off, so each such request is proven by
a Station's own certificate.

## Provider libraries: pins and publishers

A Station runs every provider library it loads with its own privileges, so it checks them
first (bona fides). The **pin set**, the `plugin` records of its configuration provider
(the `plugins` file, in any format, in a configuration directory, global or in `stations/<id>/`), names the
libraries it accepts:

```toml
[[library]]
file = "ai6_agent_claude.dll"
pin = "sha256:..."               # the library's own digest

[[library]]
file = "ai6_agent_codex.dll"
publisher = "ed25519:..."        # or: whoever holds this key signed it
# require = "both"               # with pin and publisher together: both must hold
```


#### M on every Station and Theater

M's host tools reach a Station's host, and any Theater a Station manages, with the same verbs a
Station's charge has on its own ([a Station's charge](#theaters-on-another-stations-host) acts on its
host and its Theaters; M acts on everyone's). Each takes `station` (the Station whose host it is, or
that manages the Theater) and, for a Theater, `theater`:

| Tool | Does |
| --- | --- |
| `station_host_exec` (`argv`, `cwd?`, `timeout_ms?`) | runs one command to completion; `theater` runs it on that Theater |
| `station_host_read` (`path`, `offset?`, `limit?`) | reads part of a file |
| `station_host_write` (`path`, `text`, `append?`, `create_dirs?`) | writes a file; the record carries its size and SHA-256, never its text |
| `station_host_list` (`path`) | lists a directory |
| `station_host_terminal` (`action`: `open`, `send`, `read`, `close`) | drives a terminal; one is open per Station and Theater |

Each goes through `agentic-host`'s transport, the path a Mission's Run takes to a Theater, and AI6
holds no exec, file or terminal code of its own. A Station that the Registry has never heard of, and a
Theater the Station's configuration (its own `theater` records and the global ones) does not declare,
answer as unknown, and nothing is audited or run.

**How a Theater is reached.** Headquarters dials the Theater itself, the way its record names, with the
repair key it uses for a Station's host; it does not ask the managing Station to act. There is no
Station-to-Station request channel to ask over, one would be a second protocol beside the node, and
the node route already carries per-act grants (Headquarters's grant on each node, `info`, `fs.read`,
`fs.write`, `exec` and `shell` by default) and audits every act at Headquarters, where M runs. So a
Theater whose access is `station = "<host>"` is reached through that host's node, a Theater whose
access is `local` is the managing Station's own machine and so goes through that Station's node, and
any other access (ssh, a container, a guest, a [node of its own](theaters.md#a-machine-with-a-bohio-node-of-its-own),
dialed with this Station's node key) is built from the record as the managing Station builds it,
from Headquarters's machine: where the way in is only the managing Station's (a key file on its disk, a
container on its host), the transport's own error says what is missing, and the managing Station's charge
reaches it instead.

**Judged and audited.** The verbs are judged by the profile's `repair.unattended` and `repair.permitted`
(`terminal` is a repair verb too; the `default` profile takes `exec`, `read`, `write`, `list` and
`terminal` unattended). A held verb files a request (`target=<theater>` or `target=local` leads its
arguments) and M is woken `repair_decided:<request>`; asking again with the request and the same
arguments runs it once. A verb that runs is written to the audit log first as `station.host.act`,
actor `charge:m`, `station=<id>` as the resource and `theater=<id>` in the record, and does not run
when the record cannot be written.

### Signing libraries

Signing is the normal path. A digest pin changes with every build; a signature travels with
the build, so a rebuild changes no record and one entry serves every architecture and both
sides of a rolling upgrade, which a digest cannot:

```console
ai6 plugins keygen --out publisher.key              # once, on the host that builds
ai6 plugins pin --publisher publisher.key lib/*.dll # once for each file name: the plugin records
ai6 plugins sign --key publisher.key lib/*.dll      # in every build: FILE.sig beside each library
ai6 plugins check --config ai6.cfg lib/             # before a restart
```

`keygen` prints the `publisher = "ed25519:..."` line and nothing of the key, and refuses a file
that exists. `pin --publisher` takes that `ed25519:...` text or the key's file. `sign` reads the
key only from its file. `check` says what a `strict` scan would say about each library against
the `plugin` records of this host's Station, printing its path, digest and verdict; it loads
nothing and writes no copy, and exits 1 on any refusal or when it found no library to check.
A pin set's `plugin` family applies at restart, so run it after importing and before restarting.

Copy `FILE.sig` with its library wherever libraries are copied, field runners included. A new
library name still takes one record, once: naming what may load is the policy.

### Storing pins

`pin` prints entries for the `plugins` file, in the format `-o` names. With a configuration provider that takes changes
(SQL), `--import` stores them as its `plugin` records instead, which suits digest pins, renewed
with every build:

```console
ai6 plugins pin --import --config ai6.cfg lib/*.dll                     # the global records
ai6 plugins pin --import --scope station:s1 --config ai6.cfg lib/*.dll  # one Station's own
```

Each entry replaces the record of its file name, and records for other names stay as they are.
It prints a line per library, `added`, `changed` (with the old entry and the new) or
`unchanged`, and how many records it wrote; the change is checked and kept whole, as `ai6ctl
apply` does. A Station's own record of a file overrides the global one, so writing a global pin
(`--import`, or `ai6ctl apply` of `plugin` records, its dry run included) lists each Station whose
own record pins another digest. `--station-pins replace` rewrites those records where that Station
reported the new library in its check-in, and leaves the others; `keep`, the default, changes none.
A refusal and the library's verdict in the check-in name the record the pin came from: `pinned by
the station:s1 record, revision 12; the global record pins sha256:...`, the revision being that of
the configuration the Station read. A directory of family files takes no changes, so `--import` is refused
there and writes nothing: add the printed entries to its `plugins` file. A Station applies
`plugin` records at restart.

### Approving a library from Outer Office

Under `strict`, a library no record accepts does not load. A Station lists each one it found and
did not load in its check-in (`found_libraries`: file name, digest, the kinds it declares, whether
`FILE.sig` sits beside it, and the publisher key among those its records name that the signature
verifies for), read as data without running it. A library declares its kinds, not its provider IDs,
so the IDs are known only once it loads. At most `[scheduler] found_libraries` (64) are listed.

`GET /v1/user/stations/{id}/libraries` answers them (`station.read`). The list is the Station's own
claim: the gateway shows only well-formed entries (a file name and not a path, a `sha256:` digest
of 64 lowercase hex digits, no control or invisible characters) from a Station it heard from within
`[registry] gone_dark_after`. A person who holds
`plugin.manage` on `config:plugin` approves one on the Roster page, in the Provider library records:
Outer Office shows the file name, digest, kinds and publisher, and what the gateway says will
change, before anything is stored. `POST /v1/user/stations/{id}/libraries/approve` takes the file
and digest the Station reported, `"trust": "pin"` or `"publisher"` and `confirm`; without `confirm`
it stores nothing and answers `applied: false` with `changes`, `findings` (what
the record would put outside the policy in force that the stored ones do not), the
`record_revision` it read and, for a publisher trust, the `publisher`; `confirm` has to carry both
back, a record changed since is a 409, and another key is refused.

- A pin stores `{pin = digest}` as that Station's own `plugin` record for the file, keeping a
  publisher the record already named; the answer says which pin it replaces. Only what is approved
  is written: when the Station has no record of its own for the file, a global one is not copied,
  and the preview says that the new record replaces it on that Station. A publisher trust
  stores `{publisher = key}` and is offered only when the Station recognised the signer and the
  gateway finds the key named by a `plugin` record (global or the Station's own); the preview says
  which files it is already trusted for. It admits
  anything that key signs for that file name, and the answer lists that, as for any
  publisher entry. A record requiring both a pin and a publisher is approved by pin.
- The record is the Station's own, never the global one, so approving a library on one Station
  changes what no other Station loads. Promote it by writing the global record.
- Only a file and digest the Station reported can be approved. The gateway takes no library bytes:
  the file reaches the host by deployment.
- The Station reads `plugin` records at its next start. `plugin.manage` is in no built-in role but
  `chief`; the write is audited `plugin.approve` on `config:plugin` with the person, the Station,
  the file and the digest (a refusal, including one for lacking the action, is `plugin.refused`).
  Every other write to the `plugin` family through the gateway needs `plugin.manage` too.
- A rebuild signed by a key a record already names for that file needs no approval.

### What a publisher entry gives up

**A publisher entry admits more than a digest pin does, and the compromise of its key matters more.**
Against a digest pin it gives up:

- **Exact bytes.** Any file that key signed for that name loads, an older vulnerable build
  included: nothing in a signature binds a version, so a signed old build can be put back.
- **Revocation.** A stolen key signs anything until the record changes and each host restarts.
  There is no key server and no revocation list: removing the `publisher` line, or the entry,
  is how a key or a library stops being accepted.
- **Holding no secret.** The key sits on whatever signs, where a digest pin needs none.

So under the shipped `default` policy a publisher whose signature alone is enough is reported
(`a publisher's signature alone admits its libraries: anything it signed loads, older builds
included`): the Station logs the finding at start and sends it at check-in in its `settings`.
An entry with a pin and a publisher accepts either one, so it is reported
too, unless it says `require = "both"`. With `require = "both"` the library must be those exact
bytes and carry the signature: it gives none of this up and is not reported, and every rebuild
is a change to its record, as with a digest pin.

Keep the key on the host that builds, never on a Station, which needs only the public half. On
Unix `keygen` writes it `0600`; on Windows the file takes its directory's access list, so put it
in a directory only you can read. A CI system should get it only for release builds, as a
repository secret. To rotate, sign everything with the new key, copy the signatures out and
change the records together, then restart; one key per entry is the whole model, with no list
of keys to overlap them, so a host restarted between the two steps refuses what does not match.

For development `profile = "report"` is the setting: everything loads from where it was found
and needs no signature, and each library no entry accepts is listed.

### The signature's format

What `sign` writes, for anything that signs without `ai6`: Ed25519 over the tag
`ai6-provider-library-v1`, a NUL, the library's file name, a NUL and the library's 32-byte
SHA-256, shipped as the 64 bytes of `FILE.sig`. The name is part of what is signed, so a library
signed for one slot does not load in another. With OpenSSL and a POSIX shell:

```console
{ printf 'ai6-provider-library-v1\0%s\0' ai6_agent_codex.dll
  openssl dgst -sha256 -binary ai6_agent_codex.dll; } > message.bin
openssl pkeyutl -sign -rawin -inkey publisher.pem -in message.bin -out ai6_agent_codex.dll.sig
openssl pkey -in publisher.pem -pubout -outform DER | tail -c 32 | od -An -tx1 | tr -d ' \n'
```

The last line prints the key's 64 hex digits for `publisher = "ed25519:..."`. `ai6 plugins sign`
and `pin --publisher` read such a key too.

### Providers written in other languages

A provider need not be a Rust library. Guatiao loads providers written in Python, JavaScript, Lua,
Rhai and WebAssembly through a **source file**: a native library that declares `source=<type>`
(`guatiao_source_py`, `guatiao_source_js`, ...). A provider is then a **script library**: a
manifest `NAME.guatiao` (TOML) with `type` naming the source (`python`, `js`, `lua`, `rhai`,
`wasm` or `remote`), the `kinds` its providers serve and the `paths` where its code is, and the
files under those paths. A Station reads both from the same configured plugin paths as native
libraries: a directory's source files, and the manifests in it and in its immediate
subdirectories; a manifest named as a path is read too.

Every way a provider arrives passes the same checks, under the same profiles, with the same
messages and the same approval from Outer Office:

- **A source file** is code the Station maps, so it is pinned by the digest of its bytes (or
  signed) by its own file name and refused when unpinned, exactly as a provider library is.
- **A script library** is pinned, and signed, by its manifest's file name. Its digest is
  SHA-256 over one byte string: for each file in name order (the manifest, then every file under
  its `paths`, with the signature `NAME.guatiao.sig` left out), the length of its name, the name, the length of its
  content and the content, each length 8 bytes big endian. `ai6 plugins pin` and `ai6 plugins sign`
  take the manifest and print or write exactly that. Under `strict` the check of the registry that
  serves it admits the SHA-256 of each file of an accepted library and no other file a source reads
  for it: a file changed after the pin was checked is refused when the source reads it.
- **What is refused** under every profile that checks (`strict` and `report`; only `off` checks
  nothing), since such a library cannot be told from another by its bytes: a `paths` entry that
  is absolute, leaves the manifest's directory, or has a symbolic link on its way; a symbolic
  link, a `__pycache__` directory (in any case), a `.pyc` or `.pyo` file, or a name that is not UTF-8 anywhere under the paths; a
  `module` that is not a plain name (no `/`, `\`, `:` or `..`) or is not a file under `paths`
  that the pin covers (a dotted Python module only as `a/b.py`, with `a/__init__.py` in the bundle
  too; Python, Lua, Rhai and WebAssembly libraries need one); a JavaScript entry
  (`main`, or `main` in `package.json`) that is not a file of the bundle. An empty `paths` is the
  manifest's directory, as guatiao reads it. A library whose `paths` is `["."]` includes
  everything in its directory, so give each library a directory of its own.
- **Limits.** A library is walked by metadata first and refused before any file is read when it
  has more than 10,000 files and directories together (guatiao's limit counts files), 512 MiB,
  directories nested deeper than 8, more than 64 `paths` entries (each once, and none under
  another), or a manifest over 1 MiB; its files are then hashed as streams, each read to
  the length the walk saw and refused if it grew. `PluginPolicy::bundle_limits`
  raises them, and each limit raised is reported. The pin check sees the SHA-256
  only, so a library pinned by another digest never matches.
- **A manifest that names `child`** (a `remote` library's server program) is refused under every
  profile that checks, and nothing is read for it: a program the bundle's digest does not cover is
  code the pin cannot vouch for. Guatiao itself refuses `child` in a peer manifest, so only a
  source setting an operator wrote could reach it. Start a peer server yourself and name it by
  address.
- **Verified load.** Every plugin loads through Guatiao's verified load, held in place (a Windows
  file is held open and unwritable until it is unloaded, a Linux file is mapped from a sealed
  anonymous copy of the bytes that were checked), whatever the profile: nothing is copied, and no
  process mixes verified and unverified loads. A Python source refuses extension modules and zips
  while a check is set, so a Python library holds source files only.
- **Libraries beside a plugin.** A library resolves its own imports beside itself. Guatiao checks
  the imports in its import table and, on Linux, those found through `$ORIGIN`; it does not check a
  delay-loaded import or a library the plugin loads itself at run time (`LoadLibrary`, `dlopen`).
  Under `strict` a plugin directory that holds a shared library (`.so`, `.dylib`, `.dll`) no pin
  accepts is not loaded, and `failed` names the file. A source file's setting that its schema marks
  as giving something up (Python's `paths`, `home` and `isolation = "inherit"`, a lifted limit) is
  refused under `strict` and reported under another profile. What a scan
  writes for its sources (the kind descriptions, copies of a source file for another reach) goes
  under `plugins/` in the state directory, which only the Station's account may change.
- **An upgrade needs a stop.** On Windows a loaded plugin stays held open and unwritable until
  the process ends, so replacing one means stopping the Station first. On Linux the loaded bytes
  are a sealed copy, and the file on disk may be replaced while the Station runs (the running
  process keeps the old build until it restarts).
- **A manifest with no source file** of its type on the paths is reported in `failed`; a source
  file with no manifest to serve is not run.

The sources are handed the kind descriptions of every AI6 kind (`crates/ai6/kinds.json`, kept
current by a test and written by the Station for the scan), which a provider written in another
language builds its kinds from: in Python `kinds.kinds_of(document)`, in JavaScript
`kindsOf(document)`. A source file declares its own settings as a JSON Schema
(`guatiao_source_settings`), which the scan reads without running the file and reports in
`source_settings` of the scan summary with the form over it (a file that declares none is not
served, and `failed` says so). The settings (`isolation`, `paths`, `home`, `limits`, ...) come from
`PluginPolicy::source_settings`; a key the schema does not declare, or a value of the wrong kind,
keeps the source from being added. Each setting given at other than the default the schema
declares is passed to the source and listed in `notices` of the scan summary under every profile,
with its key, value and default (a secret's value is `[secret]`); a source tells what it was given
that differs from its default in `notes` of the scan summary the same way, and the remote source's
TLS differences from the modern profile reach `notes` only, when it first serves.

**Scripts run with the Station's own powers.** A Python, JavaScript, Lua, Rhai or WebAssembly
provider is no more confined than a native one: it runs in the Station's process as the Station's
account, so the pin is the whole defence and a pinned script is trusted like a pinned library.
Every script library of one type shares one interpreter, so one can see
and change what another imported (the Python source runs one CPython per process, whatever its
source files, so it shares one for every Python library; see Reach below). Python starts `isolated` unless the source settings say
otherwise (only the standard library and `paths`, no environment, no user site); under
`shipped` or `inherit` the installation's `site-packages` is read, and any `.pth` file there
runs code at start, so those are settings that an operator chooses. Python's bytecode
cannot be redirected from here (the source ignores `PYTHON*` variables); the verified copy is
read-only, so none is written beside the code, and a library holding `__pycache__` is refused.
Lua's `io`, `os`, `dofile`, `loadfile` and `require` are available to a Lua provider and cannot
be turned off from AI6. `dirs` and `manifests` in a source's settings are dropped and reported:
only the scan names the libraries a source serves.

**Reach.** A script library sees no other provider unless its pin record (`reach` in
the `plugins` file, the provider kinds it may look up or bind) says so, and never because its manifest
does. The kinds are the owner's, set before any library opens, and a source that cannot be scoped
serves no library at all. Reach covers only what a library looks up through its host: objects AI6
passes it as arguments, and calls into a provider it can see that has a wider reach, are outside it.
For JavaScript each library is served at its own reach, which holds because each library has its own
host. It does not hold for Python: every Python library of a process can use any other's host (and
`ctypes`), so all are served at the union of the Python libraries' reaches. A Station whose Python
libraries differ in reach says so at start, naming each library the union
widens and the kinds it adds; give every Python library the same reach, or none, to hold it to what
its pin approved. `ai6 plugins pin`, the gateway's approval of a library and the start report each
show a reach, and a reach is never a default: an empty one is strict.

A *remote* manifest names a peer; the pin covers the manifest (where it connects and how), not the
code that runs there. Guatiao's `watch_dir` loads whatever appears in a directory with no hook for
a check, so a Station does not use it: libraries are read at a scan.

### Profiles

The **profile** (`--plugin-profile`, else `ai6.cfg`'s `[station.plugins] profile`; each host's own,
never the shared provider's) decides what loads:

| Profile | Default when | What loads |
| --- | --- | --- |
| `strict` | a pin set exists | only libraries a pin or publisher accepts. Each is read once, checked, and mapped from those same bytes (Guatiao's verified load), never opened again by its path. A refusal names the expected and found digests or the publisher. |
| `report` | there is no pin set | every library; each one no entry accepts is reported |
| `off` | never | every library, unchecked (itself reported) |

At startup the Station logs configured choices and reports unpinned libraries allowed by the
profile as risk status, at information level. A library loaded despite a pin mismatch produces a
warning that names the mismatch. `GET /internal/plugins` lists each library's digest and verdict,
and what the policy in force finds about the libraries is in the Station's `settings` at check-in. The scan checks libraries
that declare an AI6 provider kind.

Every profile loads through the verified load, so a process never mixes verified and unverified
loads. Where a file is held (Windows: open, shared for reading only; Linux: a sealed anonymous
file) is Guatiao's, and nothing is copied or cleared. A platform that cannot hold a file loads no
provider library and says so in `failed`.

Every command that loads providers checks them the same way, with the same defaults:
`ai6 theater provision`, Universal Exports for its access providers (the provider's `plugin`
records, `[unex.plugins] profile` or `--plugin-profile`), and the field runner
(`ai6 runner serve --pins PATH --plugin-profile P`; a Station starting one on its own host writes
the pins it resolved into the runner's state directory and passes them). Each
prints what it refused and what it reports when it starts. A Station hands every runner it starts its record's `[runner]` and
`[providers.<id>]` tables (`--settings`, [The field runner](theaters.md#the-field-runner)).

What a pin covers is the library file. A library that imports another non-system library
gets it from wherever the operating system's loader finds it; on Windows that includes
the directory of the executable, the current directory and `PATH`, which no pin covers.
AI6's own providers import only system libraries.
