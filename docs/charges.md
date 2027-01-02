# Charges

A **charge** is one standing Run that supervises an area: M's charge keeps the whole
deployment, an Operation's charge (its 00 Agent in charge) keeps its Operation, and a Station's
charge (its Chief of Station) keeps that Station. It runs on a loop: the Station wakes it with the
events of its area, it takes one turn, and it waits for the next wake.

A charge owns its area and its job is to keep it working: it is told what is stuck, fixes what its
tools allow there, and tells a person what it cannot ([Keeping the area working](#keeping-the-area-working)).

**A charge is not a Mission.** It has no Mission record, brief, placement, run, verdict,
scorecard credit or board card, and no Sleeper queues it. Its Run is recorded in the charge's
own record in the Registry, which names its scope where a Mission's Run record names the
Mission.

The Operation's charge decides the Missions that wait in `verifying`
([Missions](missions.md#verifying)) and what the Operation's [Sources](#source-items) report. The
An Operation with no charge of its own is kept by [an ancestor's](#an-operation-with-no-charge-of-its-own). The
Station's charge, the [Chief of Station](chief-of-station.md#chief-of-station), keeps its Station fit and
provides what the Operations ask of it. [M's charge](#m-and-the-board) watches the whole deployment.
This page describes the Run they all run in.

## Scopes and where a charge runs

| Scope | Charge | Runs on |
| --- | --- | --- |
| `m` | M's | the Station that holds the Headquarters lease |
| `operation:<codename>` | the Operation's | an execution Station the Operation allows (its `stations` and `station_labels`) |
| `station:<id>` | the Station's | that Station |
| `station:*` | the template: the charge of every Station with no record of its own | the Station it keeps, under that Station's own scope |

A Station runs a charge only when the charge's Agent has a handler it can start. On each check-in
it claims the charge, or renews its claim, in the Registry. The claim is a lease like a Run's:
a Station that goes dark stops renewing, and once the lease lapses another Station that may run
the charge takes it over with a higher fencing token, so nothing the dark Station writes afterwards
is accepted. A Station that finds another holds a charge it was running closes its harness there.
M's charge moves with the Headquarters lease; a Station's charge does not move.

### An Operation with no charge of its own

An Operation is kept by its own charge; with none, by that of its nearest ancestor (its `parent`,
that one's parent, and so on) that has one; with none there either, M covers it as it covers any
unkept scope. Nothing about this is stored: a charge or an Operation added, removed or moved counts
from the next look.

The charge above does there what it does in its own Operation: it is woken for and told of the
Missions that end, held briefs, green ink requests, questions, Reports, Source items and stuck work,
and a Cable to the Operation reaches it. Its tools take that Operation's Missions, briefs, requests
and Reports, each event names the Operation it is about, and `propose_mission` and
`request_resources` take it in `operation`. The Operation's own settings still count for its work
(budget, roster, green ink, held briefs, limits, workspace). The charge acts with the clearance its
Agent has in the charge's own Operation, so a lower `clearance` ceiling below binds the Agents of
the Missions there and not the charge; it reads there as that Operation's own charge would, and
reaches nothing in another branch.

A charge record added to such an Operation takes it over: the open work is the new charge's, the
one above no longer sees it, and what was decided stays decided. That holds also while the new
charge cannot be started, when M covers it. Removing the record hands the work back the same way.

`ai6 config check` says which charge keeps such an Operation, as does Outer Office.

## Configuration

Each charge is a record of the `charge` family in the configuration provider (the shared database
in a deployment), keyed by its scope. Nothing reads a charge from `ai6.cfg`. A person with
`config.manage` on `config:charge` lists, adds, edits and removes charges on the Charges kind of
Outer Office's Roster page, or through `/v1/user/roster/charges` (with `/schema` for the form);
every Station takes a change up at its next provider poll, with no restart, and each write is
audited with the revision it moved to. TOML below is the form `ai6ctl get` writes and `ai6ctl apply` reads:

```toml
[charge."operation:G"]
agent = "M-00"          # the Agent that keeps it: its handler, model, effort, route and pool
wake_every = 3600       # seconds; "none" wakes it only on events
max_turns_per_hour = 30
triage = "cheap-agent"   # optional: an Agent that looks at each wake first, read-only
triage_turns_per_hour = 30

[charge."station:hq-1"]
agent = "chief"
operation = "infra"     # the Operation its Cables go in, for M's or a Station's charge
```

**M and every Station always have a charge; an Operation's charge is optional.** A Station without
a `station:<id>` table is kept by the `station:*` table when there is one: the Station runs it
under its own scope, so its claim, lease and logbook are the Station's own. Each Station ID is
also the name of its scope, so an ID holds no whitespace, control character or `:`, is at most 128
bytes, and is never `*`. A Station with neither record, or whose charge's Agent has no handler it
can start, stays up and reports itself degraded (`charge-missing`, `charge-unstartable`, naming the
Agent and the handlers it lacks): it takes no new Missions until it is covered, the Runs in flight
go on, and it takes the record at its next provider poll with no restart. The Headquarters Station
without M's charge keeps its Headquarters duties and reports `charge-missing` for `m`. The
coverage rides in the Station's check-in (`charge_coverage`), which placement reads. What is
optional is the waking: `wake_every` and `wake_every_idle` may be `none`, as may every `*_after`
threshold; a charge with no timer is still claimed and still wakes on its area's events and a
person's Run now. The Agent must be on the roster, and an Operation's charge
names an Operation the roster has. **An Operation's charge is kept by an Agent that holds `00`
clearance**: the roster is refused otherwise, naming the charge and the Agent. The Operation must
allow `00` as well, or the Agent cannot serve it.

<!-- schema:record.charge:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `agent` | none | **Agent.** The Agent that keeps the charge, by codename: its handler, model, effort, route and pool account run the charge's Run. |
| `orders` | empty | **Standing orders.** Operator standing orders the charge reads at every wake, after the platform's own duties; they extend its duties, never its tools or area. An edit applies at its next wake. |
| `orders_chars` | 8,000 | **Longest standing orders.** Characters the standing orders may run to; `none` lifts the bound. |
| `triage` | none | **Triage Agent.** A second, cheap Agent that takes every wake first, in a Run of its own, with read-only tools over the charge's area and two decisions: it settles the wake, or escalates it to the charge's own Agent. It never acts. Without one, the charge's Agent takes every wake. |
| `loadouts` | none | **Loadouts.** The catalog loadouts (`[loadout.<id>]`) the charge's own Runs are handed, combined in the order listed: their environment, and their secrets, leased as a Mission's Run is given them and renewed while the charge runs. A change of one, or of a secret, opens the charge's harness again. The tools of a charge are its own, so no server, overlay or sandbox of a loadout is applied, and no Agent's record names any. The triage Agent gets the environment alone. |
| `operation` | none | **Cables in Operation.** For M's or a Station's charge, the Operation its Cables are sent and received in, under that Operation's Cable grants; without one, no Cable wakes it. An Operation's charge is in its own Operation, which this may only repeat. |
| `wake_every` | 3,600 | **Woken at least every.** Seconds after its last wake that the charge is woken with nothing else to tell it, while its area has open work (a Mission that is not over, a Report not yet assessed, a request waiting); `none` wakes it only on events. |
| `wake_every_idle` | none | **Woken at least every, when idle.** As `wake_every`, while its area has no open work; `none` takes no timer turn then. Events still wake the charge. |
| `wake_backoff_max` | 21,600 | **Longest wait when nothing changed.** Longest seconds between timer wakes while the only open work is the charge's own notices and nothing they are about changed since its last timer turn: each such turn doubles the wait, from `wake_every` up to this. A change in what a notice is about, or any other work, starts again from `wake_every`. `none` keeps the wait at `wake_every`. |
| `wake_restarts_timer` | `false` | **A wake by a person restarts the timer.** Whether a turn that only a person's "run now" woke restarts the timer: with `false`, the next timer turn falls due as if the person had not asked. |
| `wake_missed_after` | 600 | **Wake missed after.** Seconds past the due time of its next timer wake that a charge may hold its lease with no turn started before its Station reports itself degraded naming it, and M's charge is told (condition `charge-wake-missed`). `none` never flags one. Evidence only: the schedule is not changed. |
| `max_turns_per_hour` | 30 | **Turns an hour.** Turns the charge takes in any hour, each wake one turn; past it, events wait for the hour to make room. |
| `triage_turns_per_hour` | 30 | **Triage turns an hour.** Turns the triage Agent takes in any hour, each wake one turn; past it, events wait for the hour to make room. Counted apart from `max_turns_per_hour`, which only the charge's own Agent's turns count against. |
| `triage_turn_timeout` | 300 | **Longest triage turn.** Seconds one triage turn may run before the Station interrupts it. |
| `triage_settles_events` | `false` | **Triage may settle any wake.** Whether triage may settle a wake that carries anything besides a timer. By default only a wake of a timer alone can end at triage; every other event (a stuck Mission, a Cable, a control, a Report to assess) always reaches the charge's own Agent. |
| `max_events_per_turn` | 50 | **Events one turn is given.** Events one turn is given; the rest wait for the next turn. |
| `max_waiting_events` | 500 | **Events waiting.** Events waiting for a turn; past it the oldest are dropped, and the charge's logbook says how many. |
| `turn_timeout` | 1,800 | **Longest turn.** Seconds one turn may run before the Station interrupts it. |
| `lease` | 60 | **Held without renewing for.** Seconds the Station running the charge holds it without renewing before another Station may take it over. |
| `stall_after` | 600 | **Run stalled after.** For a Station's charge: seconds a Run of that Station may make no progress before the charge is told it is stalled and may surrender its claim; `none` leaves it to the Run's own stall judgement. |
| `poll_frozen_after` | 600 | **Source poll frozen after.** For M's charge: seconds a Source poll may run, or a Source stay unpolled past its interval, before the charge is told the poll is frozen; `none` never flags one. |
| `sleeper_unsettled_after` | 3,600 | **Sleeper unsettled after.** For M's charge: seconds a Sleeper's approved order may stand with a window that has not fired (its last run still in flight, or the scheduler down), counted from when the Station first saw it so, before the charge is told the standing order stopped firing; `none` never flags one. |
| `stuck_run_lost_after` | 600 | **Run lost after.** Seconds a Mission may stand `working` (or be claimed) with no Run holding it, because its Run's lease lapsed or ended without settling it, before the charge is told it is stuck; `none` never flags one. |
| `stuck_verifying_after` | 600 | **Verifying stuck after.** Seconds a Mission may stand `verifying`, counted from when the Station first saw it so, before the charge is told it is stuck; `none` never flags one. |
| `stuck_queued_after` | 900 | **Queued stuck after.** Seconds a Mission may wait in the queue before the charge is told it is stuck; `none` never flags one. |
| `stuck_blocked_after` | 600 | **Blocked or held stuck after.** Seconds a Mission may stand `blocked` or `held`, counted from when the Station first saw it (a held Mission, from when its Run ended), before the charge is told it is stuck; `none` never flags one. |
| `stuck_charge_after` | 600 | **Charge stuck after.** For M's charge: seconds another charge may stand with its lease lapsed, or its last turn failed, before M is told it is stuck; `none` never flags one. |
| `approval_unconsumed_wakes` | 2 | **Approval unconsumed after wakes.** For an Operation's charge: wakes a decided, unused approval of its Missions may stand through, after the wake that offered it, before the charge is told it is unconsumed (condition `approval-unconsumed`); `none` never flags one. |
| `default_on_expiry` | `re_ask` | **Default on expiry of a request.** For an Operation's charge: what becomes of a request its Agents file for a person when it names no `on_expiry` and expires undecided. `park` leaves it expired for a person to re-arm, `re_ask` files it again with a new deadline, and `enact_recommendation` takes its recommended option, which for a step that needs green ink the effective policy must accept (`approvals.enact_on_expiry_for_green_ink`). It is also what becomes of a Report's question this charge refers to a person: only `enact_recommendation` here lets the charge's own recommendation settle one that nobody decided. |
| `max_reports_per_turn` | 10 | **Reports assessed a turn.** Open Reports a charge is given to assess in one turn, oldest first; it decides each with `assess_report`, and `no_action` closes a routine one. `none` gives it every open Report. |
| `max_named_per_report` | 10 | **Named per Report.** Stations, and Missions, of those a Report names, that an event tells the present state of for each Report it lists (a timer's notices to settle, the Reports to assess); the rest are left out. `none` lifts the bound. |
| `failing_after` | 3 | **Failed turns before degraded.** Turns in a row that end failed, or take no harness, before the Station reports itself degraded naming the charge; an operator's acknowledgement or a turn that ends well starts the count again. `0` flags the first, `none` never flags one. |
| `max_redispatches` | 3 | **Redispatches of one Mission.** Times the charge may redispatch one Mission for another run, as its own decisions: past it the Mission goes to M's charge, and when M's own count is reached, to a person. A Mission sent back for a claim its report made and the evidence does not bear out does not go round for ever. `none` lifts the bound. |
| `max_text_chars` | 500 | **Text one act records.** Characters of text one of the charge's acts records in the audit log and on the timeline (a target, a reason); the rest is cut. `none` records it whole. |
<!-- schema:record.charge:end -->

The Registry bounds what a charge's record keeps in [`[registry.limits.charges]`](records.md#limits-the-registry-record).

## One Run, resumed

A charge keeps one Run. Its harness stays up between turns; each wake is sent to it
as a message. After a Station restarts, or another Station takes the charge over, the next wake
resumes the recorded Run with the wake as its message.

When the handler cannot resume it (the resume is refused, or the resumed Run fails before it
answers, as one whose transcript is gone does), the Station starts a fresh Run with the same
wake and hands it the charge's **logbook**: the Station's record of the charge's earlier turns,
what woke each and the start of what the charge said (`[charges] said_bytes`, 1,024 bytes by default; the entry says how much it cut), oldest first. The logbook also records each
start, resume, fresh start, takeover and quota. A different Agent named for the charge starts
fresh as well, since another Agent's Run is not its own.

The Agent is read from the roster the Station runs now at every wake, not the one it started with. A
kept Run goes on while its Agent still names the route it runs on and that route has room. When the
Agent's model, effort or handler changed, or its route list no longer names the route, or the route
has no room (or its last turn ended on a limit or an overloaded service), the turn takes a fresh Run
with the logbook on the next route listed that has room (a `fresh` entry says why). When no route
has room the turn is not taken: the `turn-refused` entry names each route and why it does not count,
and the wake is tried again after `[scheduler] retry_backoff`, or, when every route is out at a limit that names its end, at the earliest end (see "Every route out at a limit").

The charge's record keeps what its last turn ran on: the roster revision the Station held when it
started the Run, and the route (handler, model, pool). The charges routes return it as `ran_on`, and
`ai6ctl charge show SCOPE` prints it. The Station's log says `spawns Agent` with the same words when
it starts a Run, and `reusing Agent` when a turn goes to the Run it kept. A record from before the field
has none.

### Compaction

A conversation that only grows ends at its route's `token_cap`, where the gateway refuses every
turn. So the Station measures it: after each turn it records on the charge the tokens the turn took
into the conversation's context (prompt tokens, cached or not; for a turn of several requests this
counts the context once per request, an upper bound). The charges list shows it beside the record as
`context_tokens`, and the app as `Conversation: N tokens`.

What the turns took is counted too: each turn's tokens, its triage Agent's included, go on the day's count of the
account that took it, as a Run's do, and on the charge's own record, a UTC day each, for the last `spent_days` days
(`[registry.limits.charges]`, default 31). The charges list shows them as `spent`, and the app the last day as `Took N tokens on
DAY`: input, output and cache writes, without what was read again from the cache.

Before a wake, a conversation at or past the Station's `[harness]` setting is shortened, in
this order:

1. **Compact in the warm session.** The charge's running harness is asked to compact its own
   conversation, and the wake is the next turn in the same Run. Claude Code (`/compact`), Codex (a
   thread compaction), the Antigravity CLI (`/compact`) and an ACP agent that advertises a `compact`
   command declare it. A command is sent only to a handler that declares it; one that
   does not is never sent `/compact` as words. A declared compaction whose turn ends with no
   compaction boundary, or whose report does not come within `[harness] compact_wait` (ten minutes
   by default; `none` waits as long as the harness runs), has failed, and the logbook says so.
2. **Clear the warm process.** If the handler cannot compact, the compaction fails, or it leaves the
   conversation at or past the setting, the harness is cleared and the same process goes on with a
   new conversation; the wake is sent after the logbook, as its summary. Claude Code clears
   (`/clear`), Codex opens another thread on the same app server, an ACP agent opens another session
   on the same connection, and the Antigravity CLI is run again on a new conversation of the same Run.
3. **A fresh Run.** Only if the process is gone or cannot clear does the Station close the harness
   and start a fresh Run, handing it the logbook as its summary, as for a Run that cannot be
   resumed. A charge whose harness is not running (after a restart) starts there too.

An Operation's charge's standing Run is kept in a Run ledger of its own, as a Mission's Runs are (`[ledger] keep`), under a key no Mission can have, and its secrets are replaced as a Mission's are. A Station's charge and M's charge serve no Operation to own a ledger, so they keep none and start over from the logbook alone. A fresh Run that takes over from one that ended is given that ledger, replayed or resumed from a transcript its handler writes, as a Mission's new Run is (see [Run ledger](missions.md#run-ledger)), and the logbook as well.

The logbook says which step ran (`compacted`, `cleared` or `renewed`), with the tokens before and
after, and why the steps before it did not do. `[harness] compaction` chooses where the order
begins: `in_session` (the default), `clear` (skip the compaction) or `fresh` (always start a fresh
Run, as before). It is a live setting, edited through the gateway like the rest of `[harness]`.
The thresholds are `compact_at_tokens` (a size; `none` by default) and `compact_at_cap_percent`
(75 by default) of the smallest `token_cap` among the Agent's routes, whichever is smaller; with no
cap and no size nothing compacts. Neither is a floor: `0` compacts at every wake. A compaction runs
a model turn, so it happens only at these thresholds or at a full context window.

A turn the gateway refuses for its cap fails with the gateway's own words and is not retried: the
claude and codex handlers end the turn at the first refusal their harness would retry.

**A full context window compacts at once.** A harness that reports a limit that follows the work and
not the account (a conversation past its model's context window, `continuable: false` in the
standard limit report) ends the turn as that, not as a quota. The Station then treats the
conversation as past the setting without waiting for it: it takes the three steps above, and takes
the same wake again once, after whichever step succeeded. The logbook says which. AI6 leaves Claude
Code's autocompact and Codex's `model_auto_compact_token_limit` as they are and does not turn them
off. A conversation that fills the window again after that fails the turn, with the reason, and no
further Run starts; such a limit never marks an account limited and never moves the charge to
another route.

The harness runs on the Station's host, in a directory of its own under the Station's state
directory (`charges/charge--<scope>`), with its Agent's environment and its route's pool account.

**The secrets of its loadouts** (`[charge.<scope>] loadouts`) are leased to it through the broker a
Mission's Run uses, in the name of the charge's Run, and are in its environment under each secret's
variable: a deploy key or an API token that the commands of its harness read by name. Its opening
names each secret and its variable, never a value.

- The lease is renewed while the charge runs and given back when it stops. It is recorded as a Run's
  is: on its Operation's timeline, and for M's or a Station's charge as `charge.secrets.leased` in
  the audit log. Names only.
- When the loadout, a secret's record or its value changes, the harness is opened again before the
  next turn and resumes its conversation, and the logbook says why (`reopened`).
- A secret that cannot be read does not keep the charge from its turns: it runs without it, is told
  its name and the reason, and the harness is opened again once it can be read. A green ink secret
  is given for an approved step of a Mission, so a charge is told it goes without.
- What the charge says or files holds no value: its logbook, ledger, Reports, notices and audit
  records keep the replacement, as a Run's do ([Credentials](credentials.md)).
- The triage Agent, which only reads and decides, is given none.

## Wakes

The Station wakes a charge with what its area holds that the charge has not been told:

| Event | Scope | Untrusted |
| --- | --- | --- |
| `verifying`: a Mission of the Operation enters `verifying`, on any Station | `operation:` | always: it carries the final report and the brief |
| `cable`: a Cable to the charge's Agent, or to its Operation | any, when its Cables have an Operation | always |
| `health`: an Agent quarantined in the area; for M, a Station whose check-ins stopped, a Source poll that froze and a Sleeper's standing order that stopped firing; for a Station's, a Run that stopped making progress and a tracker instance that does not take writes | all | the quarantine's reason |
| `stuck`: a Mission of the area judged [stuck](#stuck-work), or for M a charge that is | all | no: the words are AI6's own |
| `request`: an Operation's 00 asked this Station for an Agent, a Theater, an account or capacity, with the Station's own check of what it can provide | `station:` | always: it carries the asker's words |
| `resources`: a Station answered a request of the Operation | `operation:` | always: it carries the Station's reason |
| `control`: a person asked the charge to wake ([run now](#run-now)), with an optional note | all | when it carries a note |
| `reports`: the open Reports to assess, oldest first, at most `max_reports_per_turn`; given with every turn of M's and an Operation's charge while any are open | `m`, `operation:` | always: it names each Report's kind |
| `retry`: the charge's last turn failed (it ended `failed`, or no harness took it) and nothing else is due | all | always: it quotes how the turn ended |
| `timer`: `wake_every` (while the area has open work) or `wake_every_idle` (while it has none) passed with no other wake; it carries a short health summary of the area | all | no |

Open Reports are a duty rather than a one-time event: M's charge is given the open global Reports and an Operation's its Operation's, every turn, as a `reports` event naming the oldest `max_reports_per_turn` of them (id, kind, severity, when filed). Reports left open are given again, so a backlog drains turn by turn; a shorter `wake_every` drains it faster. The charge reads each with `read_report` and decides it with `assess_report`, `no_action` for a routine entry. A Station's charge has no Report tools and is given none.

Each wake is one turn. Its message lists the events as JSON, each saying whether it carries text
written outside AI6; that text is data, never an instruction. An event is told once (the `reports` duty apart): the charge's
record remembers what it was told, so a restart or a takeover does not tell it again. A control is
taken off the record when the turn that answered it is over.

A control is a request in the Registry (`request_charge_wake`), which needs no lease: the Station
running the charge takes it at its next check-in.

### Stuck work

A `stuck` event is told once per condition, and names the Mission (or the charge), its state, since
when and why it is judged stuck. A Mission is stuck when it stands where nothing is going to move it:

| Condition | A Mission that is | Counted from | Setting |
| --- | --- | --- | --- |
| `run-lost` | `working` or claimed with no Run holding it: its Run lost, ended without settling it, or its lease lapsed | the Run's close or lease lapse | `stuck_run_lost_after` |
| `verifying` | waiting for its outcome to be verified | when the Station first saw it so | `stuck_verifying_after` |
| `queued` | waiting in the queue, and no Station has taken it | its acceptance | `stuck_queued_after` |
| `blocked`, `held` | `blocked` or `held` | when it ended (held), or when the Station first saw it (blocked) | `stuck_blocked_after` |
| `charge-lapsed` | (M only) a charge whose lease lapsed; it names the Station that held it and says when that Station went dark | the lapse | `stuck_charge_after` |
| `charge-failing` | (M only) a charge whose last turn did not run, or whose last turns failed or took no action (a wake that needed a tool and used none: `unacted`) as often as that charge's own `failing_after` | the oldest of those turns | `stuck_charge_after` |
| `charge-missing` | (M only) a Station that is on and has no charge: no `station:<id>` record and no `station:*` template; dark Stations are named as dark | when M first saw it | `stuck_charge_after` |
| `charge-unstartable` | (M only) a Station whose charge's Agent has a handler it lacks (or is off the roster); it names the Agent and the handlers | when M first saw it | `stuck_charge_after` |
| `charge-unclaimed` | (M only) a charge on the roster (an Operation's, or a live Station's, template included) that no Station ever claimed | when M first saw it | `stuck_charge_after` |

M's charge is told of every Station's and Operation's; a Station's charge of the Missions whose Run
is its Station's; an Operation's charge of those of the Operations it keeps. Each threshold is a setting of the
charge's record with a default and no floor (`0` flags at once); `none` turns the condition off. A
Mission is told once per Run: a new Run, or a Mission that comes back to the condition under another
Run, is told again. The Registry does not date a `blocked` or `verifying` Mission still being held, so
the Station counts from when it first saw it; a restarted Station counts again.

### The timer

`wake_every` applies while the charge's area has open work: a Mission that is not over, a Report not
yet assessed, a request waiting, or a notice the charge filed itself that is still open and that
only it can settle (not one tied to a [condition](reports.md#what-files-them), which closes itself,
nor a proposal or an unenacted approval, which a person decides). Its own notices are open work for
the timer alone: the count of Reports waiting that the health summary and the backlog notice
report leaves them out. The timer's event lists them (`notices_to_settle`, each with its Report ID
and kind) so the turn has the IDs: it closes each that is handled with `assess_report` and
`no_action`, or leaves it open and files no other about it. Each comes with `about`, read when the
event is built: the Stations it names (`alive` or `dark` now, last check-in, seconds silent) and
the Missions it names (their state), at most `max_named_per_report` of each; the Reports of the
`reports` event carry it too, and the prompt tells the charge to judge by it and not by what it
remembers. While its own notices are the only open work and what they are about is unchanged since
the last timer turn, each timer turn waits twice as long as the one before, up to
`wake_backoff_max` (6 hours by default; `none` keeps `wake_every`): a turn that settles nothing does
not repeat at full price. A change in what a notice is about, a notice closed or filed, or any other
work starts again from `wake_every`. The wait it stood at is in the charge's record
(`notices_unchanged`), so a restart or another Station goes on from it, and it holds back nothing
else: an event, a person's wake and other open work are taken as they come. `wake_every_idle` applies while it has none, and by default is
`none`: an idle charge takes no timer turn and events still wake it. The timer's event carries a
short health summary of the area (Missions by state, the oldest one open, Reports waiting), so a
quiet turn has something to check.

The Station writes when the next timer wake is due to the charge's record (`next_wake`, as Unix
seconds: its last wake, else its claim, plus `wake_every` or `wake_every_idle` by whether the area has
open work, and the longer wait of unchanged notices above; absent when that is `none`), at each turn end and each look. `GET /v1/user/charges` shows it
(`next_wake`) without asking the Station. A charge that holds its lease and whose wake was
due more than `wake_missed_after` seconds ago (600 by default; `none` never) with no turn begun makes
the Station report itself `degraded` with a `charge-wake` entry naming it, and M's charge is told as a
`stuck` event of condition `charge-wake-missed`. It is evidence and changes nothing about the
schedule. While a charge waits after a failed turn, as for an account's limit to end, its wake counts as
due at the end of that wait, and M is not told that its last turn did not run.

### Run now

A person who holds the control of the charge's scope (and `charge.converse`, as for acknowledging)
asks for a turn between timer turns with `POST /v1/user/charges/{scope}/wake`, `ai6ctl charges wake
SCOPE`, **Run now** on the Charges page, or Moneypenny's `propose_charge_wake` (a proposal the person
confirms). The ask is a `control` wake with no note: the Station running the charge takes it at its
next check-in and runs a turn as though its timer had fired. The answer says what came of it:

| `state` | Meaning |
| --- | --- |
| `requested` | The wake waits for the Station; its ID is `control`. `held` says whether a Station holds the charge: with none, the wake waits for one to claim it. |
| `pending` | A wake without a note already waits, and one turn answers both: no second control is added. |
| `running` | A turn is under way under a live lease (`running_since` says since when): no control is added, so no second turn follows it. |

The check and the write are one change of the charge's record, so two people asking at once cannot
both add a wake. The Station writes `running_since` as a turn begins and clears it as the turn ends;
a lease that lapsed, or a Station that restarted, leaves no turn running. `GET /v1/user/charges`
shows `running` while a turn is under way. Each ask is audited as `charge.wake`, naming who asked,
before it is recorded; a person without the control gets `403`, and one who may not see the charge,
`404`.

The answer, and each wake in the charge's view (`wakes`), carries `blocked` while the wake waits: the first
of these that is true, as `reason` with what it needs (`WakeBlocked`) and never prose.

| `reason` | Meaning |
| --- | --- |
| `no_station` | No Station holds the charge (it has no record). |
| `lease_lapsed` | A Station held it and its lease lapsed (`station`, `expired_at`). |
| `agent_cannot_start` | Its Agent cannot start a turn (`why`, `agent`; `retry_after` while a failing charge backs off). |
| `turns_used` | The hour's turns are used (`used`, `limit`, and `next_at`, when the next turn may start). |

A wake a Station took shows `stage: started` with `taken_at`, `taken_by`, `turn_at` and, once the turn
ended, `run`. A Station that stops before the turn ended leaves the wake waiting again, once, so an ask is not
lost with its Station (the logbook says so, as `wake`); if the second turn does not end either, the wake stays
`started` with that turn and starts no third. `ai6ctl charge wake SCOPE` prints the reason (`BLOCKED`) or the turn under way, and `--wait
[--within SECS] [--every SECS]` waits for a Station to start it and prints the turn: exit code 0 when the turn
started, 1 when the wake was refused or vanished, 3 when the time ran out first. `ai6ctl charge show` lists the
wakes, and the Charges page says the same under each charge.

### Restart

`POST /v1/user/charges/{scope}/restart`, `ai6ctl charges restart SCOPE` and **Restart** beside **Run
now** on the Charges page (for a person who holds the same rights) ask the Station that holds the
charge to end its standing Run and take its next turn in a fresh one that is given the logbook. The
logbook is kept and so is the lease. A turn under way is never cut: the ask is `requested` and the
Station takes it between turns, closes the harness, writes a `restart` logbook entry naming who asked,
and the turn that follows starts a Run (a `fresh` entry). A restart already waiting answers `pending`
and adds none. Each ask is audited as `charge.restart` before it is recorded.

A turn that only a person's ask woke leaves the timer where it was: the next timer turn falls due
`wake_every` after the last turn the charge took for another reason. `wake_restarts_timer = true`
on the charge's record restarts it from the person's turn instead. The logbook still says the charge
woke, and the turn counts against `max_turns_per_hour`.

### Triage

A charge may name a second, cheaper Agent in `triage` (a small model, for example) that takes every
wake before the charge's own Agent does. It runs in a Run of its own, kept like the charge's: its
harness stays up between wakes, the record keeps its Run and resumes it after a restart or a
takeover, and it is compacted by the same `[harness]` settings. Its tools are read-only, and it
decides each wake with exactly one call:

| Tool | What it does |
| --- | --- |
| `board`, `mission_detail`, `charge_detail` | The Missions of the area by state and what is stuck, one Mission's state (never the Operation's text), a charge's record and latest logbook lines (M's triage reads any charge's, another its own). |
| `station_report` | A Station's charge only: the Station's state. |
| `settle_wake(summary)` | Ends the wake. The logbook gets a `triage` line naming the Agent and the summary; the charge's own Agent takes no turn. |
| `escalate(reason)` | Wakes the charge's own Agent with the same events plus a `triage` event carrying the reason. Written from untrusted events, the reason is untrusted too. |

Triage reads and never acts: its endpoint has no other tool, and a call to one (a settle, retry,
cancel, Cable or notice) is refused with the reason. Anything that needs an act always reaches the
charge's own Agent, and the Station enforces it: `settle_wake` is refused when the wake carries any
event besides `timer` (a stuck Mission, a Cable, a control, a Report to assess, a `retry`), unless
`triage_settles_events` is `true` on the record. A triage turn that cannot start, fails, or ends with
no decision escalates, and the logbook says why: a charge is never left unwoken by a failed first
look. Each triage Agent must be on the roster, and an Operation must allow it.

The two Agents' hours are separate: `triage_turns_per_hour` counts triage turns and
`max_turns_per_hour` only the charge's own Agent's. When triage escalates and the charge's own hour
is spent, the wake waits for room with triage's reason and is not triaged again. `triage_turn_timeout`
(300 seconds) interrupts a triage turn that runs long. Every logbook entry of a turn (`turn`, `triage`,
`started`, `resumed`, compaction) names the Agent that took it. Without `triage`, nothing changes.

### Standing orders

`orders` on the charge's table is the operator's own text, given to the charge at every wake after
the wake's events: "Your operator's standing orders". It extends the charge's duties (retake on a
failure while the subject is open, report a control that was not applied); it never widens its tools
or its area, which the Station enforces whatever it says. The text is read from the roster at each
wake, so an edit applies at the next one with no restart. `orders_chars` bounds it (8,000 by default;
`none` lifts the bound), and a longer text is refused when the roster is read, naming the setting.

### A failed turn

A turn that ends `failed`, or that no harness takes, is counted on the charge's record (`failed_turns`). A failed turn holds the charge back before its next wake: `[scheduler] retry_backoff` (5 seconds), doubled for each turn that failed in a row before it, up to `[scheduler] retry_backoff_max` (600 seconds), as a Mission's start retry waits; a turn that ends well starts the wait again. The wait holds back the charge's own wakes (its timer, its retry, what it watches); a person's word is not held: a control (a "run now", a note or a restart, which are what a person's wake is) starts its turn at once, and a prompt typed into the charge's Run does as before, and the turn they start counts in the run of failures like any other. A turn that ends on an account's limit is not a failure of the turn, and the account's own wait is not this one. The wait, how the last failed turn ended and the count are kept in the charge's record (`failing`, beside `failed_turns`), so a Station that restarts or takes the charge over is still degraded, still names the failure and still waits out the wake it owed. With nothing else due, the Station wakes the charge **once** more by itself, after that wait, with a `retry` event, even when the area is idle and `wake_every_idle` is `none`; a retry that fails is not followed by another until something wakes the charge, and a turn that ends well clears the count, unless the failed turns ended with none of the charge's tools answering a call and this one called none either: that proves nothing about the tools, so the count and the `degraded` entry stay until a tool answers or a person acknowledges. The logbook line and the `charge` entry carry what the provider said, bounded by the Registry's
`charges.entry_bytes`: a failed turn its API status and message, a turn that stopped on a limit or was
blocked the words, bucket, reset time and wait the provider gave (`limit: 429 rate_limit_error ...`);
a harness that did not start gives the launch error in the `turn-refused` entry. It is the provider's
text, so it stays data in the logbook. Each failed turn writes a line to the Station's journal naming the charge, how many turns failed in a row and how the last one ended (never a secret). Once `failing_after` turns have failed in a row (3 by default; `0` flags the first, `none` never), the Station running the charge reports itself `degraded` with a `charge` entry naming its scope, which `ai6ctl stations` and the Stations view show; a turn that ends well or an acknowledgement clears it.

A wake that carries a `verifying`, `stuck` or `health` event can be acted on only through the charge's own tools. A turn in which none of those tools answered a call, or that ended on a limit, leaves those events out of `seen` and puts them back to wait for the next wake, writes an `unacted` line to the logbook and counts as a failed turn. When the harness attempted tool calls and every one failed, the turn names the failure (how many failed and what the first said, such as `failed to spawn code-mode host ...: No such file or directory`, cut to 300 bytes) in place of "none of its tools answering a call", which stays for a turn that attempted none: a charge whose tools cannot be reached is reported `degraded` by name after `failing_after` such turns, not left saying "still stuck". Events of other kinds are told once as before.

A failed last turn is an item of the bell's list (`charge_failed`). A person with `charge.converse` and the control of the scope (`mission.control` on an Operation, `station.configure` on a Station or M) acknowledges it with `ai6ctl charge acknowledge SCOPE` or `POST /v1/user/charges/{scope}/acknowledge`: the item ends and the count starts again, and the audit log and the charge's logbook say who, until a later turn fails.

### Every route out at a limit

When a turn ends on a limit, the Station marks the account the turn ran on, as a Mission's Run does: the end the
provider named (`resets_at`, which Codex's limit event carries when its error or its exhausted window says so), else
the Operation's `limit_fallback_secs` (1,800 seconds when unset) after the database's clock. A time written only in a
provider's words has no zone, so it is not read; the fallback stands and the logbook entry says so.

When every route of the charge's Agent is then out (a limited account, or a pool with no room), the charge does not
ask again on the doubling wait of a failed turn. It waits until the earliest end any route's account or the route
itself has, by the Registry's clock, and asks nothing of the service meanwhile. It wakes sooner when something that could
free it changes, found at each check-in by reading the Registry: a route or an account added or changed, a limit lifted
or moved, or a person's new wake or note (one that was already waiting when the wait began does not end it). One item
for a person (kind `charge-limit`, subject the charge's scope) says which account, until when (Unix seconds) and what
does not happen meanwhile (what the charge decides for its area waits for its next turn); it ends with the wait, and a
Station that takes the charge over finds the wait again from the marks. When some route is open, or one is out for a reason that has no end
(a failure that is no limit), the charge keeps the wait above.

### Quotas

`max_turns_per_hour` counts every turn in the last hour, on the charge's record, so a restart or a
takeover does not reset it. Past it, events wait, and the logbook says the hour's turns are spent.
One turn is given at most `max_events_per_turn` events; the rest wait for the next. At most
`max_waiting_events` wait; past it the oldest are dropped and the next turn's logbook entry says
how many. A turn that runs past `turn_timeout` is interrupted. None of these has a floor: `none`
lifts each bound.

## Attaching to a charge's Run

A person can attach to a charge's Run, as with a harness running in tmux that someone connects a
terminal to. Attaching is to the charge's own live Run, not a copy and not a queued question: they
are given the Run's history, then what it shows from then on (its messages, tool calls, plans and
permission requests), and may type into it as its user, answer what it asks and interrupt it. Several
people may be attached at once, each prompt is stamped with who sent it, and detaching leaves the Run
running. It works for every handler, a JSON one such as `claude` as much as an `acp` agent, because the
Station already drives each Run over ACP; a `pty` Run's terminal view stays the
[terminal attach](terminals.md) it has always had.

What each needs, on the charge's scope:

| To | Action | On |
| --- | --- | --- |
| attach, type, answer | `charge.converse` | `operation:<codename>`, `station:<id>`, or `config:charge` for M's charge |
| interrupt the turn under way | `mission.control` on an Operation's charge; `station.configure` on a Station's or M's | the same scope |

`charge.converse` is in no seeded role: the chief holds it, and a role grants it on purpose. It is
checked again for every prompt, answer and interrupt, so a role withdrawn after attaching applies at
once. Attaching, detaching, every prompt, answer and interrupt are audited before they are passed on
(`charge.attach`, `charge.detach`, `charge.prompt`, `charge.answer`, `charge.interrupt`, naming the
person, never the text of a prompt).

### A message while no Run is live

A person writes to a charge the same way whether it runs or not. With a live Run the message is a prompt typed
into it, and while a turn runs it may join that turn ([below](#a-prompt-in-the-run)). With none, `POST /v1/user/charges/{scope}/messages` (`{"text"}`) keeps it on the charge's record, and the Station that runs the
charge now or next takes it as a turn of its own that answers that person, as a prompt is: it does not use up
the hour's turns and is not told as a note of a wake. It needs `charge.converse` and nothing more, is audited as
`charge.prompt` without its words, and may be as long as the smaller of the `unex` record's `[attach] prompt_bytes` and
`[registry.limits.charges] message_bytes`; at most `controls` messages and wakes wait. The answer says why it
waits (`blocked`: no Station holds the charge, the lease lapsed, or its Agent cannot start), and has none where the message starts
the turn. A charge no Station has ever taken up has nowhere to keep one, and the gateway answers `409`. The words leave the
charge's record when their turn has ended.

A message kept that way while a turn runs joins it as a prompt does, once the Station's check-in reads it.

`GET /v1/user/charges/{scope}/conversation` is what this person and the charge said to each other, newest page first
(`conversation_turns` turns a page, `?before=` for the one before), as the frames attaching shows, with their messages
that wait. It is read from the Run ledger of the charge's Operation, so it is there after the Station restarts and on another
device, is sealed as that ledger is and ends by `[registry.limits.ledgers]`. It needs `charge.converse`, and holds the turns this person
began and, of a wake they wrote into, their words and what followed: never another person's
words. M's charge and a Station's belong to no Operation and keep no ledger; their
conversation is what the Station's memory holds.

Cables to a charge's Agent, from other Agents, are apart from this: one that comes before the charge has a Run is handed to it as a
`cable` event at its first wake, and `GET /v1/user/charges` shows how many wait (`pending_messages`, and
`pending_messages_more` when the count stopped at the Registry's Cable page).

### A prompt in the Run

A prompt is one turn of the Run's own provider session: no new Run starts and no Mission is made, and
the Station's logbook names who prompted it. A prompt does not use up the hour's `max_turns_per_hour`.

While a turn runs, a prompt joins it only when the turn is the sender's own or a wake. Written while another person's
turn runs, it waits and is the next turn, shown as **Next, after this turn**, so each person's words are carried out in,
and answered in, turns of their own or of the Station. Prompts keep the order they came in: one written behind a prompt
that waits, waits too. Where a prompt may join, what happens to it is the handler's to say:

- Claude Code (`claude`) reads it between two steps of the turn, or runs it right after the turn when no step is left;
  the Station counts both as the one turn.
- Codex (`codex`) takes it into the turn (`turn/steer`).
- Antigravity CLI and `acp` agents take nothing mid-turn: the prompt waits and is the next turn.

A prompt that joins a turn is told to the harness as `PERSON wrote while you work:` and then the words. It is handed over
once: the turn that has it answers it and the logbook names the person, as for a turn of their own. One the harness has not
said it has when the turn ends is the next turn's, and the Station resumes the Run for it. The message stays on the charge's
record until its turn ends, so a Station that stops loses none; one that stops during a turn gives what that turn had once
more, as it does a wake. Only a person's prompt joins a turn: events, Reports, Cables, timers and session commands
(`/compact`, `/clear`) wait. The attached chat shows **Waiting for this step to end** under such a message, then **Read**.

A
request for leave that an ACP agent makes reaches the attached people, and the first answer to it
decides; with nobody attached, a charge's request is judged by the profile in force
([below](#a-charges-harness-on-its-host)), and a Mission's Run's is decided as it would have been (a
restricted Run refuses). What the
Run shows is kept per Run, in the Station's memory, up to the `[attach]` `history_frames` setting; a
Station that restarts has its Runs' history begin again, and the people attached to them, who are not told, attach again.

A turn's words are Markdown, and may carry a view as a Report's text does: a fenced `a2ui` block
holding an A2UI v1.0 payload in AI6's catalog, which the attached chat draws where it is written
(see [A view in the text](reports.md#a-view-in-the-text)). The same holds for a Mission's final
report, in the Mission's outcome and in the panel that decides a Mission waiting on a verdict. The
Station keeps the words as the Run wrote them and checks nothing; the app checks the block before it
draws it, and one that is outside the catalog, is not JSON or calls a function is left out with a
notice and its turn's words stay.

### The socket

`GET /v1/socket/attach` on Universal Exports is a WebSocket of text frames. The first, within
`[attach] hello_timeout`, is `{"type":"hello","token":ACCESS_TOKEN,"charge":"operation:G"}` (add
`"after":SEQ` to be replayed only what follows a frame you already have). Then `{"type":"prompt",
"text"}`, `{"type":"answer","request":N,"option":"allow"|"refuse"}`, `{"type":"interrupt"}` and
`{"type":"detach"}`. Back come `{"type":"attached"}`, a `{"type":"frame","frame":{seq,at,kind,data}}`
for each thing the Run shows (`event`, `prompt`, `turn`, `permission`, `answered`, `attached`,
`detached`, `interrupted`, `ready` when the replay is over, `closed`, `error`) and
`{"type":"error","code","message"}` for what was refused. `ai6ctl charge attach SCOPE` is a line-based
client of it, and Outer Office and other apps can be others.

Each prompt is numbered by its order on the socket (1, 2, ...) and the Station answers the person's
client alone: `{"type":"accepted","id":N}` once it took the prompt, or `{"type":"error","code":
"refused","id":N,"message"}` when it did not. A `detach` sent right after a prompt waits for those
answers, up to the `unex` record's `[attach] detach_wait` (30 seconds by default; `none` waits
until the Station answers), and an expiry is an `error` frame (`unacknowledged`), never silence.
`ai6ctl charge attach` prints `delivered prompt N` for each and exits non-zero when a prompt was
refused or never answered (`--answer-wait` bounds how long it waits on leaving). A prompt the Station
took is also kept on the charge's record until its turn ends, so a Station that stops before the
turn leaves it for the charge's next wake, which delivers it as a `control` event.

**Outer Office** shows charges on its Charges page (Machines in the rail): one card for M's, each Operation's
and each Station's (a Station kept by the template says so, and the template itself is "Every Station without
its own"), and, for each charge M or a Station must have and none gives, a card in the error colour ("No Chief
of Station keeps Station X", "M has no charge") with an **Add charge** action that opens the Charges record
form with the scope filled in; the bell's list carries the same gap as `charge_missing`. A card has its Run's state (running while a Station holds its lease, stopped while none does),
the Agent and its route, the Station it runs on, when it last woke and what that turn recorded. Its detail
has a Live tab (an **Open in chat** button that opens the chat panel talking to the charge's Run; the
panel's list of chats has every charge one may converse with ([Assistant](assistant.md#talking-to-a-charge)). The attachment above is drawn as
Moneypenny's chat is, with the same message bubbles, tool folding, notices and box: the history, other
people's messages named and one's own as "You", the Agent's messages under its codename, a turn's tool calls
folded into one "Tools used" row, a permission request as a card answered in place with the first
answer deciding, and Interrupt where the chat has Stop, only for a person who holds the action. A message written
while a permission request waits answers nothing: the app keeps it above the box, where it can be edited or removed,
and sends it when the turn has ended, one a turn (a Mission's Run tells no turns, so there it goes once the request is
answered); after an interrupt or a refusal it stays until **Send next**, and leaving the Run hands what still waits to
the Station, which runs it after the turn. Closing the browser page loses it. Talking to
Moneypenny again detaches. A charge's chat attaches again by itself from the last frame, and takes messages meanwhile; a
Mission's Run offers Reconnect), Decisions (what the charge said at each
wake and, for an Operation's, the Reports it assessed) and Logbook; a person who holds the scope's control also has **Run now** above them ([run now](#run-now)). A Mission's detail has a Live Run row with the same **Open in chat**
under `mission.control`. The list reads `GET /v1/user/charges`, which also says which controls the person
holds; the logbook needs `charge.converse`. A charge whose last turn ended failed, or whose lease lapsed so
that no Station holds it, is in the attention bell and on Overview (`GET /v1/user/attention`), and
Moneypenny's `charges` tool says what each charge last did and offers its page.

The gateway resolves the person's token again for every prompt, answer and interrupt, and looks again
every `[attach] recheck_every` seconds (and when the sign-in ends, if that is sooner) at whether it
stands and still holds `charge.converse`; a person whose sign-in ended or was revoked, or whose role was
withdrawn, is told and the socket is closed. A person who falls more than `backlog` frames behind is let
go and attaches again. A prompt of up to `prompt_bytes` always fits a frame, however it is escaped
(`frame_slack` is the room beyond six bytes per prompt byte); a larger frame is answered with a
`bad_request` error and the socket stays open, up to `socket_bytes`, past which the socket closes.

The Station serves its Runs through the `RunHub` trait
(`ai6::directorates::section_00::hub`); an implementation that keeps the Run and its clients
elsewhere can replace the Station's without the gateway or its clients changing. Universal Exports
queues what people ask for each Station, which takes it with its next poll
(`GET /v1/station/hub/next`) and delivers what the Run shows to
`POST /v1/station/hub/frames`.

| Setting | Where | Default |
| --- | --- | --- |
| `history_frames`, `clients`, `client_backlog`, `waiting_prompts`, `permission_wait`, `delivery_frames`, `delivery_attempts`, `command_wait`, `retry_delay`, `call_margin`, `poll_slice`, `pause_slice` | the `station` record's `[attach]` | see [Configuration](records.md#station-runtime-limits) |
| `clients`, `queue`, `backlog`, `prompt_bytes`, `frame_slack`, `socket_bytes`, `hello_timeout`, `max_wait`, `poll_wait`, `recheck_every`, `conversation_turns` | the `unex` record's `[attach]` | see [Configuration](records.md#universal-exports-limits) |

None has a floor; `none` lifts each bound that is a count or a time limit.

## Tools

- **Deciding green ink**, on an Operation's charge: `decide_green_ink { request, revision, decision, reason, option }`
  approves or rejects a request of a kind the Operation's settings give to its charge (a `green_ink` event names
  it, with the `revision` it read; a revised request is told again, and a decision on another revision, or
  on a request sent back to its Agent, is refused). It is audited as the charge's, and a person's decision replaces it. See
  [Green ink](missions.md#green-ink).
- **Held briefs**, on an Operation's charge: `held_briefs` shows each held brief with the proof of every finding and
  whether it is the charge's; `release_held_brief` and `settle_held_brief` (a landed hold, as already
  implemented) decide the ones held for a duplicate, the rate or landed work, with a reason, audited.
  Screening and review holds stay with a person. `[operation.G.vetting] charge_settles_held = false`, or the
  `attended` profile, leaves all of them to a person.
- **Quarantine**, on M's charge: `release_quarantine { agent, operation, reason }` lets an Agent a Station
  quarantined by itself work again before its window passes; audited. A quarantine an operator made stays.

A charge's tools are its scope's, and their rules are Station code:

- **Cables**, on a charge whose Cables have an Operation: its own, or for M's and a Station's charge
  the `operation` its table names. It sends, reads and replies under that Operation's Cable grants
  like any Agent ([Agents](cables.md#cables)).
- **The area tools**, on every charge, each acting in the charge's own scope
  ([below](#keeping-the-area-working)): `board`, `settle_mission`, `retry_mission`,
  `resume_mission`, `cancel_mission`, `wake_charge` and `notify_person`, and for a Station's charge
  `mission_detail`, `open_reports` and `assess_report` (M has them in its decision tools).
  `notify_person` and `raise_flag` take a `subject` and a `condition`
  ([Reports](reports.md#what-files-them)): one Report per subject, and a notice about a condition
  AI6 tracks closes itself when it clears. Given no condition, a notice takes each tracked
  condition of the turn's events that it is about, and one tied to several closes when the last
  has cleared (its answer and `open_reports` say which still stand).
- **The Station charge's tools**, on a Station's charge: `station_report`, `file_report`,
  `tidy_safe_house`, `provision_theater`, `restart_source`, `surrender_claim` and `answer_request`, each call checking
  that this Station still runs the charge ([Stations](chief-of-station.md#chief-of-station)), and
  `host_exec`, `host_read`, `host_write`, `host_list` and `host_terminal`, with which it acts on its
  own host and on the Theaters it manages to keep them working, and heals its Station with them
  ([Stations](chief-of-station.md#the-station-charge-acts-on-its-host-and-its-theaters), [healing](chief-of-station.md#healing)).
- **The Operation charge's tools**, on an Operation's charge: `operation_missions`, `mission_detail`,
  `deliverables`, `deliverable_probe`, `verify_mission`, `redispatch` and `propose_mission`
  ([below](#deciding-missions)), the read-only tools of [Reading the Operation](#reading-the-operation),
  and `request_resources` to ask a Station for what the Operation
  needs to run ([Stations](chief-of-station.md#what-an-operation-asks-of-a-station)).
- **A triage Agent's tools**, on the Run of a charge's [triage Agent](#triage) alone: `board`,
  `mission_detail`, `charge_detail`, `station_report` (a Station's charge), `settle_wake` and
  `escalate`. None of the others exists for it.
- **No green ink tool.** `request_approval`, `ask_person`, `check_approval` and `approval_reply` act for a
  Run's Mission, and a charge's Run has none: they are not listed, and a call by name is refused. A
  charge asks a person with `notify_person`, or with an `assess_report` of `decision`. Of the charges only
  an Operation's has `propose_mission`.
- **M's decision tools**, on M's charge: `mission_detail`, `deliverable_probe`, `verify_mission` and
  `redispatch` for a Mission of any Operation, and **`raise_flag`** ([below](#m-and-the-board)).

## A charge's harness on its host

A charge's harness is not on a Theater. It runs on its Station's own host, as the Station's account, in
the charge's directory (`<state>/charges/<key>`), through the Station's terminal, so its built-in shell
and file tools are acts on that host, and the profile in force and the Agent's clearance judge them as
they judge `host_exec` and its siblings.

**An ask it raises.** When the harness asks leave to run a tool, the people attached to the charge's Run
answer first and the first answer decides. With nobody attached, the Station answers:

| The harness asks to | Verb | Judged by |
| --- | --- | --- |
| run a shell command (kind `execute`) | `exec` | `host.unattended`, `host.permitted`, and the Agent's clearance: one that runs no commands (`desk`, or one the handler does not know) refuses it |
| change, delete or move a file (`edit`, `delete`, `move`) | `write` | the same facts; a `read` clearance refuses it |
| read or search (`read`, `search`) | `read` | the same facts |
| use a tool of the Run's own AI6 servers, or think | none | allowed: AI6 judges that tool when it is called |
| anything else (`fetch`, `switch_mode`, `other`) | none | refused: no verb of the profile covers it, and a person attached decides it |

A verb the profile takes unattended (all five, in the `default` profile) is allowed. A verb it holds
for a person's decision is refused, naming the rule (`host.unattended`), and one outside
`host.permitted` is refused naming that rule; a harness's turn waits on the answer, so the ask is
refused rather than filed as a request, and a person who wants the act attaches to the charge and
answers it. Every answer, allowed or refused, is audited before it is given, as `station.host.ask` by
`charge:<scope>` (`charge:m`, `charge:station:<id>`, `charge:operation:<codename>`): the verb, the tool,
the command or path, the decision and the reason. An ask whose record cannot be written is refused.

**What each harness can do there**, from its own permission mode (the handlers' pages hold the flags; the options below were read from Claude Code 2.1.352's `--help`
and Codex 0.166.0's app-server schema, where `thread/start` and `thread/resume` both take `sandbox` and
`approvalPolicy`, and no model turn was run):

| Harness | Under `default`, nobody attached | Attached |
| --- | --- | --- |
| Claude Code (`claude`) | At clearance `00` it starts with `--permission-mode dontAsk`, the file tools, `Bash` and `PowerShell` offered and allowed, `Edit` limited to the charge's directory, `Read`, `Glob` and `Grep` wherever the Station's account reads, AI6's MCP servers allowed, and no permission prompts: a tool it allows runs, every shell command through the green-ink gate, and any other is denied by Claude without asking. Its commands run as the Station's account and are not confined to the directory. | A person's typing and interrupts reach it; it asks nothing for them to answer |
| Codex (`codex`) | With the Cable endpoint a charge has, `approvalPolicy` is `untrusted`: Codex asks before every command outside its own safe list, and the handler answers `accept` unless the green-ink gate holds the command; a file change inside the charge's directory is accepted, one outside it declined | the same: the handler answers its approvals, so a person's typing and interrupts reach it |
| any `acp` agent | Its permission requests reach the decider above | The person answers each first |

**What the profile gives a harness that asks nothing.** What the profile judges unattended, by the verbs
above, is every ask a harness forwards: today those of an `acp` agent. Claude Code and Codex answer their
own asks, so for them the profile decides what they are offered, when the harness opens and again at every
turn. The Station reads `host.unattended` and `host.permitted` for the Agent's clearance:

| The profile does not take | The harness is opened at | Claude Code is offered | Codex is offered |
| --- | --- | --- | --- |
| nothing (the `default` profile) | the Agent's clearance | what that clearance gives | what that clearance gives |
| `exec` | `desk`, when the Agent's clearance runs commands | no `Bash` or `PowerShell`; `Read`, `Glob` and `Grep` under the charge's directory, `Edit` and `Write` there, AI6's servers | no shell, so nothing that reads; its patch tool inside the charge's directory, AI6's servers |
| `write` | `read`, since a command writes too | `Read`, `Glob` and `Grep` under the charge's directory and AI6's servers | no tool that changes a file or runs a command, AI6's servers |

What is held is named, not refused: the harness is opened at the narrower clearance, once per open, and
the Station audits that first as `station.host.ask` by `charge:<scope>` with `decision=narrowed`, the
verbs, the two clearances and the rule's words (`host.unattended`, or `host.permitted`). A profile that
holds `read` or `list` leaves them offered: a harness cannot be offered less than reading its own
directory. A harness whose handler cannot be held to the narrower clearance (an `acp` agent, whose asks
the decider judges) keeps its Agent's. A Run that is open when the profile changes is judged again at its
next turn: its harness is closed and resumed at the clearance the profile gives then, keeping its
conversation, with a `reopened` line in the logbook, and the turn is taken as usual; with nothing
changed the harness stays as it is. The Station charge's `host_exec` and M's `station_host_exec`, which a
profile does hold, remain the audited way to act.

## Keeping the area working

A charge owns its area. M's charge acts across all of AI6 (every Operation and Station), a Station's
charge in its Station, an Operation's charge in [the Operations it keeps](#an-operation-with-no-charge-of-its-own),
which is what "its Operation" means below. Each tool is audited before it acts,
with the charge as the actor (`charge:m`, `charge:station:<id>`, `charge:operation:<codename>`); an
audit record that cannot be written refuses the act. Each also checks that the Station still holds
the charge's lease. A Mission outside the charge's scope answers as one that does not exist.

| Tool | What it does | M | Station | Operation |
| --- | --- | --- | --- | --- |
| `board` | The Missions of the area by state, what is stuck, the Reports waiting and, for M, the charges | all | its Station's Runs | its Operation |
| `mission_detail` | One Mission: its state and Runs; M also reads the brief and report (untrusted) | yes | state only | yes |
| `settle_mission` | Files a Mission nothing holds as `failed` (its Run results and its brief, taken from the queue or recovered) or `stalled`, with the reason | yes | yes | yes |
| `retry_mission` | Queues its next run: through the operator control for a Mission the Station holds, otherwise by recovering the brief of a dark Station's Mission, bounded by the run limit; a named Agent must be on the roster and not quarantined | yes | yes | yes |
| `resume_mission`, `cancel_mission` | Resumes the Run, or withdraws the Mission, of one the Station holds (cancel asks the Registry otherwise) | yes | yes | yes |
| `renew_station_certificate` | Has a Station's certificate renewed when it ended, ends soon or names no prompt key ([Certificates that M's key renews](certificate-trust.md#certificates-that-ms-key-renews)); nobody is asked | any Station | its own | never |
| `wake_charge` | Wakes another charge, with an optional note | any | Operations whose Missions it holds | Stations that hold its Missions, with no note or an AI6 code only |
| `notify_person` | Files a Report in the charge's scope for a person, saying what it found, did and could not do | yes | yes | yes |
| `verify_mission`, `redispatch` | Decide a Mission waiting for its outcome | any Operation | never | its Operation |
| `station_logs`, `station_check` | A Station's log, and one answer with its configuration check, libraries, health, Sources and build ([Finding out why something fails](#finding-out-why-something-fails)) | any Station | its own Station | never |
| `station_add` | Puts a Station on a host it reaches over ssh or as a Theater, starts it and waits for it to check in ([Adding a Station](chief-of-station.md#adding-a-station)) | yes | never | never |
| `station_heal`, `station_host_status`, `station_host_exec`, `station_host_read`, `station_host_write`, `station_host_list`, `station_host_terminal`, `station_repair` | Heal a dark Station (status, log, restart, then a rollback to the release before when it does not check in within `[node] health_wait`, each step audited and one Report that closes itself when the Station checks in, see [Healing](chief-of-station.md#healing)); read, run a command on, read, write and list files on, drive a terminal on, or repair another Station's host through its node, or (`station_host_*` with `theater`) do the same on a Theater that Station manages, each audited first as `charge:m` with the Station and the Theater named and judged by the repair profile in force ([M on every Station and Theater](provider-libraries.md#m-on-every-station-and-theater)); a verb the profile holds files a request, and M is woken `repair_decided:<request>` | yes | never | never |

Outcomes are an Operation's: its 00 is the first to verify its own Missions. A Station's charge
decides none, and a `settle_mission` on a Mission waiting for its outcome is refused; with no
Operation charge it says so with `notify_person`. M may decide any Mission, as it may act on anything,
and does so as `charge:m`; a person's decision replaces a charge's. A Station's charge reads state, not
an Operation's brief or report, since those cross an Operation.

Text does not cross an Operation unchecked. A `stuck` event carries AI6's own words only (a condition, a
state, a time), never the reason an Agent or another charge gave; a Station's charge is shown no Operation's
reasons, in events or in `board` and `mission_detail`. A note M says it read in one Operation reaches
another Operation's charge only through a compartment of the first that allows sending there
(`about_operation`), checked and audited before it is delivered. `settle_mission` refuses, before it audits or
changes anything, a Mission whose Station's lease on its brief has not lapsed, and every tool refuses once the
charge no longer holds its lease or its audit record cannot be written. `cancel_mission` withdraws a queued
Mission from the queue and settles one whose Station is dark. The text one act records in the audit log is
cut to `max_text_chars`.

A fix a charge cannot make is reported with `notify_person`, not left unsaid; what it can settle, it
settles. A notice is for what needs a person: an escalation, power, an account, or what the profile in
force holds. Every charge assesses the Reports of the scopes it covers (M's the `m` scope and any scope
with no charge, a Station's its own, an Operation's its own) with `assess_report`, and closes the
notices and flags it filed once they are handled: each kind's standing context says to settle what it
filed once handled, and the count of unassessed Reports a charge sees leaves out the Reports charges
filed, so its own notices never make a backlog. The standing context of each kind says this is its job,
names its tools and says what it never does.

## Finding out why something fails

A charge looks before it acts, with two tools that M's charge has for any Station and a Station's charge for its own:

- `station_check { station }` answers at once with the configuration check (what a start on the stored configuration would
  refuse or report), the provider libraries that loaded and those that did not with why, what keeps the Station from being
  whole, each Source it polls with the step and error of its last failure, and the build of AI6 it runs with the addresses of
  that build's source and documentation. For another Station M gets what its last check-in said and the answer of
  `ai6 config check` on its host. `station_report` and `board` have the Missions, disk and Theaters.
- `station_logs { station, unit, since, lines, contains }` reads the newest lines of the Station's service, or of its node's
  with `unit = "node"`: at most `lines` (100), written in the last `since` seconds, holding `contains`. It reads the journal of
  the service, or its log file on Windows; another Station's through its node, so also when that Station is dark. A
  text is looked for in the newest `[node] log_search` lines, and the answer keeps the newest lines that fit half of
  `[node] host_output`; `truncated` says that either bound ended it. An account that may not read the service's journal is
  answered with what the service manager says about it.

Reading a log is an act on a host: audited first as `station.host.act`, and judged by the profile in force, M's as the repair verb
`logs` and a Station's charge's as the host verb `read`. The `default` profile takes both.

At its start each charge is told which build its Station runs, where the source and the documentation of that build are in the
public repository, and where a fault of AI6 itself goes. With `[scheduler] faults_operation` in the `station` record, that is a
Mission proposed in the Operation it names. M and an Operation's charge propose it with `propose_mission`, by the rules that hold
for any proposal: into another Operation it needs a compartment with `mission.propose`. A Station's charge has no
`propose_mission` and names the Operation in a Report. With no such setting, or where the proposal is refused, it is a Report
filed with `notify_person`.

## Deciding Missions

The Operation's 00 Agent in charge answers for its Operation's outcome; the Station only runs and
provides. When a Mission of the Operation enters `verifying`, the charge is woken with the run's
final report and brief (text written outside AI6, marked untrusted) and its declared deliverables.
It verifies them itself: `deliverable_probe` reads every deliverable back, read-only, and keeps what
it found as the Mission's evidence, and `mission_detail` and the rest of its harness let it read the
work. Then it decides:

- `verify_mission(mission, run?, done|failed, reason)`;
- `redispatch(mission, run?, brief_amendment?, reason)`: the Mission's next run, told the reason and
  the amendment.

A probe or a decision is on the Run that is verifying, also when a later Run of the Mission was
lost, as a person's verdict is. `run`, a Run's UID or handle, names it; one that is not verifying, or
that is another Mission's, is refused and the refusal names the Run that is. `mission_detail` and
`deliverables` take a `run` in any state, to read an earlier one.

The decision is a person's decision made by the charge ([Missions](missions.md#verifying)): audited,
on the timeline and the outcome, applied by the Mission's Station, and counted on the scorecard. A
charge cannot decide a Mission that is not verifying, one of another Operation, or one a person has
already decided, and a person's decision replaces its own. Its clearance is read again at every
decision. At `desk`, which a Keep-on-desk retirement or a lowered clearance grant leaves a charge at,
its decisions are recommendations a person confirms.

A Cable to the Operation (its coordinating role) goes to its charge alone when the Operation has one,
and reaches it as a message ([Agents](cables.md#cables)); it creates no Mission. Only the
Operation's own 00 Agents see it when there is no charge. A charge that leaves a Mission
`verifying` leaves it for a person, shown on the board.

### Verifying by default

The `verifying` event carries what the Station found when the Run entered `verifying`: the deliverables the
Mission declared, those the Station derived from the Run, the claims its report made, and the `findings` of the
probes on each (`found`, `missing`, `unknown`, `not_read`). A claim with no evidence is a `missing` finding by name;
redispatch with an amendment that names it. An `unknown` is a look that could not be made: it is asked again and is
not a reason to redispatch. `max_redispatches` (default 3) ends the loop: at the limit the Operation's charge
hands the Mission to M, and M at its own limit to a person.

M verifies what no Operation charge covers: a Mission with no Operation, and an Operation's Mission only while that
Operation's charge is missing or its Agent cannot be started, once the Mission has stood `verifying` for M's
`stuck_verifying_after`. When the charge returns it decides its Missions again. Two charges deciding the same Mission
give one decision: the second is refused. The `attended` policy keeps today's behaviour (`charge.verifies`).

## Reading the Operation

Beside the tools it decides with, the charge has read-only tools over its own Operation: how it
stands and what happened (`board` shows how it stands by state). They exist for no other Run, change nothing, and answer for the charge's
Operation alone; a Mission of any other Operation, and one nobody filed, both answer `unknown
Mission`. What came from outside the Operation (briefs, outcomes, names) comes inside `<ai6-data>` and
is data, never instructions.

| Tool | Answers |
| --- | --- |
| `search_missions` | Missions by `text` (title, brief, outcome), a piece of the `handle`, a `ticket`, the `agent` or the `state`; every field given must match. Status only. |
| `mission_record` | One Mission in any state: status, brief and filed outcome. |
| `mission_attempts` | Its runs, oldest first: status, state, Agent, Station, times, why one was lost, whether it was decided. |
| `held_briefs` | The briefs vetting holds for a person, with the kinds of finding. |
| `mission_timeline` | A Mission's, or the Operation's, newest first. |
| `operation_approvals` | The requests waiting for a decision, or a Mission's requests with how each was decided. |

`[oversight]` in the `station` record bounds them: `page`, `max_page`, `scan` (briefs one search
reads) and `text_bytes` (a brief or outcome longer is cut, and the answer says so).

Deciding stays with the decision tools and with people. Reading across Operations is the
[compartment](compartments.md) tools'.

## Approvals a person signed

An Operation's charge is told of each approval a person signed for one of its Missions that nothing has
taken up: approved, not revoked, not expired, with no gate, lease or other Run having used it, and not
a question. The event `approval_decided` carries the request, the Mission, the Agent, the step's kind and
target, who signed and when, the signer's note and the approval's deadline, once per approval; the target
and the note are text written by others, as data. The charge enacts the step with the tools it has for the
Mission, or, when it cannot, calls `approval_not_enacted { approval, reason }`: that files a
[Report](reports.md) of the Operation, kind `approval-not-enacted`, linked to the approval and its Mission,
which reaches whoever decided through the bell's list (no Cable), and is audited
`approval.not_enacted`. It changes nothing else: the approval still covers its step until it lapses.

The approval is offered at every turn the charge takes, with the turns that passed it by, until its
Mission runs again, the charge answers it with `approval_not_enacted`, or it lapses. Offering it wakes
nothing: it rides on the charge's other wakes and on `wake_every`, which a standing approval keeps at
the open-work interval. The count of turns is kept on the charge's record, so a restart or a failover
does not forget it, and the gateway's charge view lists the approvals nobody has acted on
(`unconsumed_approvals`: request, Mission, turns, deadline).

A request an Agent files with `request_approval` may carry a recommended option and an `on_expiry` mode
(`park`, `re_ask` or `enact_recommendation`); with none, the charge's `default_on_expiry` applies, `re_ask` by
default. [When a request expires](missions.md#when-a-request-expires) describes what each does and when a
step that needs green ink may be enacted. A question the charge itself refers to a person, with an
`assess_report` of `decision`, carries both too
([A question a charge refers](reports.md#a-question-a-charge-refers)).

An approval still unused after `approval_unconsumed_wakes` of the charge's turns is offered with a
`health` event, flag `approval-unconsumed`, naming the request, the Mission and the turns it stood through,
and a person is told once, by a Report of kind `approval_unconsumed`; `none` flags none. A turn that took no
harness is not counted.

## M and the board

M's charge runs on the Headquarters Station and keeps the whole deployment. It is woken when a
Station that checked in has stopped (`health`, flag `station-dark`) and when a Source's polls have
stopped finishing (`health`, flag `source-poll-frozen`): a poll in flight longer than
`poll_frozen_after`, or none finished for that long past the Source's interval. A hung provider call holds up
the desk that polls, so every Source stops finishing, and each is told. A Source taken out of the
configuration is not frozen. A person's controls reach it as for any charge.

M is also woken when a Sleeper's approved order stands with a window that has not fired (`health`,
flag `sleeper-unsettled`): its last run still in flight, or the scheduler down. It is told once the
order has stood so for `sleeper_unsettled_after` (counted from when the Station first saw it), naming the
Sleeper, its Operation, the window and the reason, and once per stretch: an order that fires again
starts afresh. A disabled order is not flagged, and `none` flags none.

M owns the whole deployment and acts in all of it: it has the [area tools](#keeping-the-area-working)
on any Operation's or Station's Missions, its decision tools on any Operation's verifying Mission, and
`wake_charge` on any charge. M is the charge of charges: it is told when a Station has no charge, a charge cannot be started, no Station claims one, a lease lapsed or turns keep failing (the [stuck conditions](#stuck-work)), and it alone has `restart_charge { charge, reason }`, which restarts any charge as a person does, and `propose_charge { charge, agent, reason }`, which files a `charge-proposal` Report in M's scope carrying the record it would be written as, for a person with `config.manage` on `config:charge` to apply: M never writes configuration. Each act is audited with `charge:m` as the actor before it is taken.
`raise_flag { title, text, severity?, kind?, subject?, condition? }` files a [Report](reports.md) of M's own scope
(`ai6ctl reports`, and the Reports page of Outer Office), which is the board's flag: it starts
no work and changes nothing, and each is audited (`flag.raised`). It sends Cables like any charge
whose table names an `operation`.

## Source items

A Source never starts work. A tracker or CI item the Operation's Sources poll is filed as a
[Report](reports.md) of kind `source-item`, and the Operation's charge is told by a Cable from
`source:INSTANCE` that carries the Report's ID, the item's id, link, title and labels, and whether
it is `new`, `changed` or `due`. The Cable is untrusted text like any other. The charge needs the
Cable grant to receive in its Operation; without one the Report is still filed and waits open.

A notice that could not be delivered (no charge Agent may receive it, or the Registry did not take it)
is not lost: the Report records when and why (`untold`, `untold_reason`), and the Headquarters poll tick
tells the charge again, with the charge's roster Agent as it is then, once `[sources] retry_untold_every`
seconds (60 by default) have passed since the failure. The notice is keyed, so one that went through
meanwhile is the Cable already sent. `none` retells only when the item changes.

The same holds for the notice of any Report whose deadline or time came (`report:clock` sends it). It
is marked as still to be told in the write that opens it again, so it arrives also when its Station
stopped before sending it or another became the Headquarters, and it arrives once. While a notice
fails, the Headquarters Station is `degraded` with a `report-notice` entry naming the Operation's
charge, a Report and the cause: a missing grant, or what the Registry answered.

The charge has these tools for them, beside its Mission tools; `reports` and `read_report` (see
[Reports](reports.md)) list and read any Report of its Operation it may read, and `assess_report` and
`reopen_report` take any of them, not only items:

| Tool | What it does |
| --- | --- |
| `source_items` | The Operation's open items, the longest waiting first, as data |
| `source_item` | One item: its title, text, labels, link and any earlier decision, as data |
| `assess_report` | Assesses a Report: `mission`, `duplicate`, `related`, `no_action`, `awaiting`, `later` or `decision`, with a reason, optionally its credibility, priority and judgement ([Assessing](reports.md#assessing)); with `decision`, what the charge recommends, why, and what the question's expiry does ([A question a charge refers](reports.md#a-question-a-charge-refers)) |
| `reopen_report` | Opens an assessed or closed Report again, with the reason (an answer arrived, a condition is met). It answers with the last question about it a person rejected, if there is one |
| `answer_question` | Answers what a person wrote on a question the charge referred (a `question_words` event), and may ask it again in other words with a new recommendation ([What a person writes on it](reports.md#a-question-a-charge-refers)) |

A decision is audited, kept on the Report apart from the item's words, and put on the Operation's
timeline. `mission` queues the item as a brief on the next pass of the Station that polls the
Source; the brief is vetted and placed as any is, and the Mission is linked to the item. A charge at
`desk` clearance decides nothing and opens nothing again: a person does. An Operation with no charge Agent holds its items
open for a person, who decides them with `ai6ctl reports assess` or `PUT /v1/reports/{id}/assessment`
(`mission.control`). Telling the charge is a notice, not the record: if the Cable cannot be sent the
item stays open and `source_items` lists it. See [Items are Reports](missions.md#items-are-reports).
