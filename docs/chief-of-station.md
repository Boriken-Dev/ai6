# Chief of Station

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

A harness may start a program from the directory of its own executable. A Station looks, where it finds its harnesses (its own `PATH`, then `~/.local/bin` of its user), for each program a loaded handler names (`AgentHandler::companion_programs`) and reports `tool-host` in its `degraded` list, naming both paths, for one that is not there: Codex's `codex-code-mode-host`, without which every `exec` call of a Codex thread fails. A harness on another host is that host's to find, and the same goes for each file a handler says its harness's installation needs (`AgentHandler::companion_files`: for a Codex package its `codex-package.json`, the exec server that file names and, on Linux, `codex-resources/bwrap`), named as a path in the same entry. `ai6 config check` loads the provider libraries as a Station does (nothing is started) and prints each one missing as a `harness` notice.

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

## Station tools and reports

The charge's Cable endpoint also lists tools that no other Run has. Every call checks again that this
Station still runs the charge.

- `station_check` and `station_logs`: why something fails ([Finding out why something
  fails](charges.md#finding-out-why-something-fails)).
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

## Keeping the Station's Missions working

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

## Runs that make no progress

A Run counts as stalled when it has made no progress (output, or an operator's input) for the charge's
`stall_after`, or when its own watchdog already judged the Mission stalled. A Run that waits on a
person (green ink, a question) is never stalled. The charge is told once per Run, and `station_report`
shows `quiet_secs` and `stalled` for every Run.

## Sources that do not poll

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

People read the same in `GET /v1/stations`, as each Station's `source_polls`, in `ai6ctl stations` (a line for each
Source) and on Outer Office's Stations page: how the last poll ended, and when one last began, finished and
succeeded. Only the Sources of Operations the person may read (`mission.read`) are there. A failed poll names its
step to all of them; the error, which may name the tracker's address, is for a person with `station.read` on the
Station. A user name or password in an address is taken out of the error before the Station reports it.

## Trackers that do not take writes

The Headquarters Station checks every `canary_every` that each tracker instance of an Operation's
Sources still takes writes ([Configuration](records.md#station-runtime-limits)). A failing check degrades the Station and
tells the Chief of Station of the instance (`health`, flag `source-write-failing`, with the instance as
`<operation>/<instance>`, the reason and when the failure began), once per failure: the same instance
failing again at the next check is the same failure, and a check that passes clears it, so a later
failure is told afresh. `station_report` lists the failing instances as `source_writes` while they
fail. The reason can quote what the tracker answered, so the event is untrusted text; it never carries
a credential. The Chief acts with `notify_person`. A Station that no longer holds the Headquarters lease
drops its failed checks, and checks again at once when it takes the lease back.

`surrender_claim` is the one way the charge ends a Run, and the Station, not the charge, decides
whether it may: a Mission that is not stalled, one that waits on someone, one that is over, or one
this Station does not keep is refused and nothing is touched. When it is accepted the Station stops the
Run and lets its leases lapse, and the Registry queues the brief again (the Mission is `abandoned` here)
or files it under the Operation's `on_lost`, exactly as for a Run whose harness is gone. The surrender is
audited (`head_of_station.surrendered`).

## What an Operation asks of a Station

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

## The Station charge acts on its host and its Theaters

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


## Healing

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

## Adding a Station

M adds a Station to a host it reaches, with one call and no person's shell on that host:

```text
station_add { id: "east", host: "ai6@east.example", trust_on_first_use: true, labels: { site: "east" }, dry_run: true }
```

The host is `host` (`[user@]host[:port]`, over ssh from Headquarters with `identity` or the account's own keys, and
`host_key` or `trust_on_first_use`), or a `theater` by the way its record says (with the `station` that manages it).
`dry_run` lists the steps and changes nothing. The steps, each told in the answer:

1. **Host.** What it runs, for which CPU, as which account, with how much room. A Linux host with systemd; another is
   refused with why.
2. **Station record.** `station:<id>` is stored, as a copy of the record every Station shares, with `roles`, `labels`,
   `[node] install_dir` and, for an account without root, `[node] user_units`. A configuration that is a directory of
   files is not written: the answer holds the table to put there.
3. **Release.** The programs and provider libraries this Headquarters runs are copied to `<install_dir>/incoming`. A
   host with another CPU needs `release`, a directory on Headquarters with the `bin` and `lib` of a build for it.
4. **Bootstrap file.** `ai6.cfg` opens the database this Headquarters opens and names its Universal Exports; the
   password, the Station token and the certificate authorities are files beside it that the account alone reads. A
   database or a gateway on Headquarters' loopback is not reachable from another host: the first stops the addition,
   the second leaves the Station unpublished and is said.
5. **Certificate.** Where a root is pinned, the host's `ai6` makes the Station's keys and M's key certifies them, for a
   Station that may be Headquarters when its roles have `control`.
6. **Service.** `ai6-station.service`, enabled: the system's for root, else the account's own, which `loginctl
   enable-linger` keeps running while nobody is signed in.
7. **Start.** The host's own `ai6 theater repair install` installs the release and starts it, and M waits `[node]
   health_wait` for the check-in.

What is there already is kept: after a failure the same call goes on from there, and for a Station that checks in it
does nothing. An addition that takes longer than `[charges] heal_answer_wait` goes on, and the next call for that
Station reads how it ended. Everything goes in the directories of the account the way in signs in as:

| | root | another account |
| --- | --- | --- |
| Releases (`[node] install_dir`) | `/opt/ai6` | `~/.local/share/ai6` |
| `ai6.cfg` and the files it names | `/etc/ai6` | `~/.config/ai6` |
| State and keys | `/var/lib/ai6` | `~/.local/state/AI6` |

The repair profile judges the whole call once, as `exec`, `write` and `install` (a dry run as `exec`): the `default`
profile takes it, and one that holds a verb files a single request. Each act on the host is audited first as
`station.host.act`, between `station.add.begin` and `station.add.end`, and no record holds a secret. An added Station
is a Report of M's scope, kind `station-added`, with the steps. A harness on the new host still needs its own login.

## Turning a Station off and on

A Station is **on** unless somebody turned it **off**. One that is on is meant to be there: when it stops checking in
it is down, M is told of it however long ago it was last heard from, files a critical Report and tries to heal it. One
that is off is meant to be away (a deploy, a disk swap, a machine put aside): it takes no new Mission, and nobody is woken
for its silence.

```bash
ai6ctl stations off station-a --reason "a new disk"                   # until somebody turns it on
ai6ctl stations off station-a --for 15m --reason "deploy 20261224a"   # on again by itself
ai6ctl stations off --all --for 30m --reason "network work"           # every Station that checks in now
ai6ctl stations on station-a
```

In Outer Office the switch at the top of a Station's page does the same: turning it off asks for the reason and for how
long. A person without the permission sees how it stands and cannot change it.

`PUT /v1/user/stations/{id}/stopped` with `{"reason": "...", "seconds": 900}` turns a Station off (without `seconds`,
until it is turned on) and `DELETE` on the same address turns it on; `ai6ctl` makes one call for each Station and exits
with a failure if any was refused. `--all` leaves out a Station that is silent already, and says so: that silence is not
the planned one, so it is turned off only by name.

On a host with the Registry's configuration, `ai6 registry station-off STATION... --reason TEXT [--for 15m] [--by NAME]`
and `ai6 registry station-on STATION...` do the same with no gateway and no key, so a deploy can say it while the gateway
is down. They leave a database whose schema is another build's as it is, and say so: use that build's `ai6`.

Turning a Station off stops nothing: its process and its Runs go on. It only says what the Station is meant to be.

- **Who may.** `station.configure` on the Station, the permission that already governs its configuration; an Agent, M's
  charge or Moneypenny included, holds it only if a rule grants it. Who can run `ai6` with the Registry's configuration on
  a host may use the host's command. Each is audited first (`station.stop` with the time and the reason,
  `station.stop.clear`).
- **How long.** Without a time, until it is turned on, whatever the Station does meanwhile: it may restart and check in. With
  a time, until then, or until the Station checks in again *after having been silent* (its check-in before was older than
  `[registry.limits.stations] gone_dark_after`, or it had none), so a deploy's Station is on as soon as it is back. Turning
  off one that is off replaces the time and the reason. `stop_text_bytes` bounds the reason (512 bytes). The Registry's
  clock decides every time.
- **Where it shows.** On the Stations board and wherever a Station is shown: `ai6ctl stations` prints
  `off since <time>, by <who>: <reason>` (or `off until <time>, …`) under the Station's row, and Outer Office shows it as
  Off with the same sentence. Everyone who sees the Station sees it, whatever else they may read.
- **New work.** None is placed on it, also while it still checks in, and a Mission that waits for it says so. The Runs it has
  go on.
- **What stays quiet.** Only the Station's silence. While it is off it is not reported dark to M, so M files no Report and
  `station_heal` refuses it, saying that it is off; a charge whose lease lapsed or whose wake was missed since the Station's
  last check-in is not reported; the Headquarters files no Report for a verifying Mission on it; and the Mission leases that
  lapsed since its last check-in are not recovered (below). Anything else is reported as always: a charge whose turns fail,
  a lease that lapsed although the Station checks in, a health signal. A Report that was open when it was turned off stays
  open, and one that was opened in the seconds before is closed by its return, as before.
- **On and still silent.** It is down: M is told in the next round, again if M was told before it was turned off. That holds
  for one whose time has passed as well.
- **A Run that was active.** A Station that is away does not renew its leases, so each lapses at its time
  and stays the Station's own. For `[registry.limits.stations] stop_keeps_work` after that (15 minutes,
  `none` for as long as it is off) the Headquarters does not requeue or fail the Mission, does not
  hand its Run to another Station and does not mark the Run lost; the Run's record stays as the Station
  left it. **Past that time, a Mission another Station could take goes to it** as when a Station is
  lost: its Run is handed over where another Station reaches its Theater, or the Mission starts again as
  a new run from its last checkpoint. A Mission no other Station could take, or whose Operation files a
  lost Run as failed (`on_lost = "fail"`), waits until the Station is on. A Station that is back renews
  the leases it still holds before its first check-in and goes on as after any restart (re-attaching a
  Run whose runner or wrapper survived, giving up a claim with no live Run behind it); of a Run that
  went to another Station it is fenced out, and its harness is detached and kept, never cancelled. When the
  Station is on and still silent, the next Headquarters round recovers the lapsed leases as for any silent Station.

What is off is a row of `ai6_rec_station_stops` in the SQL Registry (its own record schema, `ai6_records_stops`; no schema
version change, since no row moves: a database of an earlier build gets the empty table when a Station or gateway opens it)
and a file in `stops/` in a file Registry.

## Safe-house hygiene: fixed limits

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
