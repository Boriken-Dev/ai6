# Medical: usage, exposure and quarantine

Medical watches the health of Agents. The [watchdog](watchdog.md) catches a Run that
stalls or loops. This page covers the rest: what Runs consume, which Runs have read
input an attacker could have written, and how an Agent that misbehaves is stopped
everywhere. Every setting here has a default and can be overridden; changing a default is
a choice the configuration makes visible, never a silent one.

## Usage

Handlers report what the provider reports. Claude Code's `result` events carry token counts
and `total_cost_usd`; Codex reports tokens per model request (it reports no cost, so Codex
Runs are limited by tokens only). The Station turns the reports into additions and keeps
one ledger per Mission in the shared Registry (`usage/<operation>/<mission>.json`), so every
Station sees the same spend and a resumed Run is never counted twice.

Measuring is always on. The Mission detail of Universal Exports shows the ledger:

```console
GET /v1/operations/G/missions/mission-7
{ "usage": { "total": { "input": 1200, "output": 340, "cache_read": 90000,
                         "cache_write": 6000, "cost_micro_usd": 48000 },
             "runs": { "<run id>": { "...": 0 } },
             "daily_cost_micro_usd": { "2026-10-26": 48000 } } }
```

Money is an integer count of millionths of a dollar. A token budget counts input, output and
cache-write tokens; cache reads re-count the same context on every turn, so they stay
visible but are not counted against a limit.

## Budgets

Limits are set per Operation and per Agent (the Agent's keys layer over the Operation's, and
over the Agent it extends):

```toml
[operation.G.budget]
mission_cost_usd = 5.0
operation_cost_usd_per_day = 40.0 # a UTC day, summed over the Operation's Missions
warn_at = 0.8                     # fraction of a limit that raises a warning

[agent.007.budget]
run_tokens = 2000000
mission_tokens = 5000000
```

`[operation.<id>.budget]` and `[agent.<id>.budget]` take the same keys. `strict` sets 2M
tokens per Run, 5M per Mission, $10 per Mission and $50 per Operation per day, and a key
written beside it replaces its value.

<!-- schema:record.operation.budget:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `preset` | `observe` | **Starting point.** A starting point the values below are laid over. Measuring only sets no limit. |
| `run_tokens` | the preset's | **Tokens per Run.** The tokens one Run may use. Leave it empty for no limit. An Agent takes its Operation's, and the Agent it extends. |
| `mission_tokens` | the preset's | **Tokens per Mission.** The tokens all of a Mission's Runs may use. Leave it empty for no limit. An Agent takes its Operation's, and the Agent it extends. |
| `mission_cost_usd` | the preset's | **Dollars per Mission.** The dollars all of a Mission's Runs may spend. Leave it empty for no limit. An Agent takes its Operation's, and the Agent it extends. |
| `operation_cost_usd_per_day` | the preset's | **Dollars per day.** The dollars an Operation's Missions may spend in one UTC day. Leave it empty for no limit. An Agent takes its Operation's, and the Agent it extends. |
| `warn_at` | 0.8 | **Warn at.** The share of a limit at which a warning goes out, above 0 and at most 1. |
<!-- schema:record.operation.budget:end -->

No limit is set unless you set one or choose `strict`: subscription quotas are already
handled by [parking](missions.md#provider-limits-park-and-resume). A negative, fractional
(for token counts) or non-numeric value fails the load with an error naming the key.

Crossing `warn_at` emits a `budget` event on the Mission and writes an audit record
(`budget.warn`). Reaching a limit writes `budget.limit`, interrupts the Run and moves the
Mission to `blocked` with `blocked_reason: "budget"`, never `failed`. The safe house and the
Run stay, so an operator who raises the limit can resume the same work. When a
Mission cost limit is set, Claude Code is also started with `--max-budget-usd` for what the
Mission may still spend, as a second stop.

## Exposure

A Run is **exposed** once it has read input someone else could have written:

| Source | When |
| --- | --- |
| `brief:source` | The Mission came from a [Source](missions.md#sources) item |
| `brief:registry_drop` | Its brief was found in the queue with no [provenance](missions.md#provenance) |
| `brief:compartment` | Its Mission was proposed from another Operation through a [compartment](compartments.md#agents) |
| `product:OPERATION` | It read a brief or a product of that Operation through a [compartment](compartments.md#agents) |
| `tool:NAME` | It called a tool the Operation lists (default `WebFetch` and `WebSearch`) |
| `cable:SENDER` | It read a Cable from another Operation or from an exposed Run |
| `issue:TRACKER` | It was given a reply from a linked issue of that tracker instance, read an issue's text with `issue_read`, or is a [standing Sleeper's window](missions.md#sleepers) told of new comments on its source issue, which marks it before its credentials are issued |
| `review` | It read review text written by someone else |

This is for an Agent doing work: [Moneypenny's conversations carry no exposure](assistant.md#what-she-reads-and-what-that-gives-up),
and a Cable from her exposes no one.

Exposure is recorded in the Run's Registry record, never goes away, and is inherited by
a later run at the same Mission. Outer Office shows an `EXPOSED` chip on the Run and
`ai6ctl` lists the sources. Marking is always on; what an exposed Run may then do is the
Operation's policy:

```toml
[operation.G.exposure]
preset = "strict"                      # default; "observe" only marks; "strict-except-secrets" leaves leases alone
restrict = ["proposals", "cables"]     # choose restrictions one by one (optional)
tools = ["WebFetch", "WebSearch", "Browse"]
```

`[operation.<id>.exposure]` takes these keys:

<!-- schema:record.operation.exposure:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `preset` | `strict` | **Starting point.** A starting point the values below replace. |
| `restrict` | the preset's | **Restrictions.** What applies to a Run once it has read outside text. |
| `tools` | `WebFetch`, `WebSearch` | **Tools that read outside text.** The tools whose results count as outside text. |
<!-- schema:record.operation.exposure:end -->

What each restriction does:

| Restriction | Effect on an exposed Run |
| --- | --- |
| `proposals` | Mission proposals carry its exposure into the Mission they become, so they are never auto-promoted |
| `cables` | It may send a Cable only as a reply inside an existing conversation (`send_cable` is refused, naming the exposure) |
| `approvals` | Its requests for authorization always go to a human, never to a class authorization |
| `secrets` | It is given no new secret leases, except the credential its harness reaches its model with: its pool account, or a loadout secret in a provider credential variable. Without that one it could not run. A loadout's [`env`](credentials.md#values-that-are-no-secret) is no secret and stays |
| `issues` | It posts directly only on the issue whose text exposed it (the source) and the children it created; any other post waits for a person's green ink (`issue-comment`) |

`strict` applies all five; `strict-except-secrets` applies all but `secrets`, for an Operation whose
exposed Runs must keep drawing leases (tracker writes from Runs that read untrusted text); `restrict` replaces
the preset's set. The Station enforces `proposals`,
`cables` and `approvals` (a [green ink](missions.md#green-ink) request from an exposed
Run waits for a person even when a class authorisation would cover it) itself;
`secrets` is carried by `ExposureGate::restricts` for the part of AI6 that issues leases to
ask.

The Operation's policy is read again when each Run starts, so a change reaches a standing Mission at
its next Run. Each Run's record keeps the restrictions it started under (`restrictions` in the
Mission's history, shown by `ai6ctl` on a `RAN` line), and a Run that starts under another set than
the Mission's previous Run writes an `exposure-changed` event on the Operation's timeline, naming the
restrictions `added` and `removed`. A change reaches the next Run and nothing before it: a Run that
ended keeps the restrictions it ran under, and a Mission's detail for a standing Mission adds
`next_exposure` (the Operation's restrictions now and the `roster_revision` they were read at),
which `ai6ctl mission` prints as a `NEXT` line beside each Run's `RAN` line. There is no verb to
re-mint a Mission's exposure: a retry, or the next window of a standing Mission, is the re-mint.
`GET /v1/user/roster/operation/ID/effective` returns the
resolved set as `exposure_restrictions`, so a preset's meaning is there before it is applied, and
`ai6ctl operations show ID --effective` prints it.

## Quarantine

A quarantine stops an Agent in an Operation (or in every Operation). It is a record in the
shared Registry, so it takes effect on every Station:

- the Agent's running Runs are interrupted and its Missions become `quarantined`, with
  their safe houses kept (never finished or cleaned up);
- Cables the Agent sends are held until an authorized release;
- the roster skips the Agent, so the next qualified Agent takes new briefs and queued Missions.

An Operation's settings trigger it automatically from the Agent's recent incidents in that
Operation:

```toml
[operation.G.quarantine]
stalls = 3          # stalls or loops within the window; 0 turns the trigger off
budget_stops = 2    # budget hard stops within the window; 0 turns it off
blown = true        # one blown cover
window_hours = 24
reroute = true      # move its Missions to the next qualified Agent for their role
reset_on_lift = false  # a lift that does not choose keeps the incidents (the strict default)
```

`[operation.<id>.quarantine]` takes these keys:

<!-- schema:record.operation.quarantine:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `window_hours` | 24 | **Counting window.** How far back incidents count. |
| `stalls` | 3 | **Stalls and loops.** Stalls or loops within the window that take an Agent off work; 0 turns this off. |
| `budget_stops` | 2 | **Budget stops.** Budget hard stops within the window that take an Agent off work; 0 turns this off. |
| `blown` | `true` | **A blown cover.** Take an Agent off work for one blown cover. |
| `reroute` | `true` | **Reroute Missions.** Move a Mission whose Agent is quarantined to the next qualified Agent for its role; off holds it until an operator lifts the quarantine. |
| `reset_on_lift` | `false` | **Reset the count on lift.** A lift that does not choose drops the incidents before it from the count; off keeps them, so a lifted Agent with a full count trips again at its next incident. |
| `lift_after_hours` | 24 | **Lift by itself after.** Lift the quarantine by itself once this long has passed with no new incident; 0 leaves it to an operator or M. Default: the counting window. |
<!-- schema:record.operation.quarantine:end -->

An operator can quarantine an Agent at any time:

```console
ai6 quarantine add 007 "writes outside its brief" --operation G
ai6 quarantine list
ai6 quarantine release 007 --operation G --reason "checked its page history"
```

or through Universal Exports (needs `agent.configure` on the Operation):

```console
POST /v1/user/operations/G/quarantine/007           { "reason": "..." }
GET  /v1/user/operations/G/quarantine
POST /v1/user/operations/G/quarantine/007/release   { "reason": "..." }
GET  /v1/user/quarantine                                 (every record, with the Missions it holds)
POST /v1/user/quarantine/007/release                     { "reason": "..." }   (the record of every Operation)
```

The last two need `agent.configure` on `config:agent`. A lift states why (1 to 512 characters): the
reason and who lifted it are audited as `agent.quarantine.release` and kept in the Registry's audit
history. `ai6ctl quarantine list [--operation OP]` and `ai6ctl quarantine lift AGENT --reason TEXT
(--operation OP | --all)` do the same from a workstation, and the Agents view of an Operation shows
`quarantined` (why, who, when) for an Agent held.

Lifting does not by itself forget the incidents that caused the quarantine: the Agent's history
still holds them, so with a full count the next incident quarantines it again at once. A lift
chooses: `reset: true` (`--reset`) starts the count again from the lift, `reset: false` (`--keep`)
keeps the incidents. A lift that says neither follows the Operation's `reset_on_lift`, which is off
by default, so the strict choice (keep) is the default and `reset_on_lift = true` lets a lifted count start over.
`GET /v1/user/quarantine` and the lift's answer show the counts the Registry holds (stalls and
loops, budget stops, blown covers: the history it keeps, not only the window), and the audit entry
says `[reset]`, `[kept]` or `[default]` before the reason.

By default a quarantine reroutes: a Mission of the Agent that has a role moves to the next qualified
Agent (the timeline says `rerouted`), and a brief pinned to the Agent is placed on the next one. With
`reroute = false`, or when nobody else qualifies, the Mission stays `quarantined` with
`Agent "007" quarantined: <reason>` on it and the Station reports `quarantine-held` until an operator
lifts the quarantine.

A quarantine lifts by itself when its Operation's `lift_after_hours` (the counting window, unless written; `0`
keeps the quarantine for a release) has passed since its last incident with no new one. The Station audits that as
`agent.quarantine.lift` and leaves the usual mark in the Agent's history. M's charge may release one a Station
raised earlier with `release_quarantine`, audited, and an operator may release any. Under the `attended` policy
nothing lifts by itself (`quarantine.lifts_itself` is `false`): only an operator, or M, releases it. Releasing it returns each stopped Mission to the
queue, assigned to the next qualified Agent when there is one; an operator can instead
abandon the Mission. A quarantine of every Operation (`ai6 quarantine add` without
`--operation`) is released with `ai6 quarantine release AGENT --all --reason TEXT` on a Station, or
with the gateway route above.
