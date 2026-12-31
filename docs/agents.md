---
kind: tradecraft
topics: [agent, clearance, role, handler]
summary: Agents, clearance, roles, handlers and account pools.
---

# Agents and clearance

An **Agent** is a configured codename that AI6 can post to a Mission. It is separate
from the roles it is qualified for and from the provider ID of any run.

[What a Run may call](run-tools.md), [Cables and Reports](cables.md),
[Credentials and accounts](credentials.md) and [Loadouts and overlays](loadouts.md) have pages
of their own.

## AgentHandler providers

The `AgentHandler` provider owns harness startup, Run resume, initial context,
follow-up messages and event decoding. A command-line process is one implementation
detail; the handler contract can support other harness transports.

Claude and Codex handlers are Guatiao providers under `crates/providers/agents/`.
AI6 resolves an Agent from the roster and the Operation's policy, then supplies the
Mission ID, task prompt, initial context and working directory. The handler returns the
provider ID; AI6 retains that ID when resuming the same Run. A Station
loads handler libraries the way it loads every provider: by pin or publisher signature
under the `strict` profile ([Stations](provider-libraries.md#provider-libraries-pins-and-publishers)).

The `acp` handler (`ai6-agent-acp`) runs any agent that speaks the Agent Client Protocol: the
Claude and Codex adapters, `gemini --acp`, or your own. An Agent configures it with a
`handler_settings` table (`command`, `args`, `env`, `meta`, option ids and timeouts); an Agent may set only
the keys its handler marks as the Agent's (the Codex handler has none), and any other key of the handler's
configuration, such as `executable`, is refused as a Station setting; any
handler's settings reach its provider as values of the type the provider declares, whose schema
refuses a key it does not know, naming the provider and the key. See [the Agent Client Protocol](acp.md).

The `antigravity` handler (`ai6-agent-antigravity`) runs the [Antigravity
CLI](https://antigravity.google/docs/cli/headless), `agy`, through its stream-json mode; see
[What an Antigravity CLI Mission may call](run-tools.md#what-an-antigravity-cli-mission-may-call).

A handler declares how its harness talks over standard input and output
(`AgentHandler::stdio`), never which terminal provider it runs in. Claude Code
(`claude -p --input-format stream-json`) and Codex (`codex app-server`) speak JSON, so both
handlers declare `json`, and the Station starts them in a provider without a terminal,
`pipe`; with `-p`, Claude Code exits at once when its standard input is a terminal. A handler
that declares nothing gets `terminal`, and `pty` is preferred for it
([Terminals](terminals.md#the-station-chooses-the-terminal)).

## Agents and roles

An Agent is a codename that owns its occupant: the `handler` provider, `model` and
`effort`. A **role** is a job description, `[role.<id>]` with a `purpose` and a `policy`,
passed to the Run as initial context. A role holds no model settings and grants no
clearance or permissions. An Agent's `roles` lists what it is qualified for.

When a Mission asks for a role, M posts the highest-priority qualified Agent whose handler
provider is available on the Station. The next qualified Agent is the backup: if Codex is
available and Claude is not, `008` takes the Mission instead of `007`. Whether a provider
can run a particular model is not checked; deployments must verify their Agents' models.

```toml
[agent.007]
aliases = ["JamesBond"]
handler = "claude"
model = "<model-id>"
effort = "high"
clearance = "field"
roles = ["case-officer", "analyst"]
priority = 20

[agent.007.limits]
stall_timeout = 600

[agent.008]
handler = "codex"
model = "<model-id>"
effort = "high"
clearance = "field"
roles = ["case-officer", "analyst"]
priority = 10

[role.case-officer]
purpose = "Own a bounded Mission and coordinate its delivery within the Operation."
policy = "Follow the Mission brief and Operation rules; request authorization for restricted actions."
```

Outer Office shows an Agent's models as one ordered list above the rest of its form. Each entry
says the service, model and effort, the pool when it names one, and whether it can run now (room,
used up and when it is back, a sign-in needed, or not installed on any Station), as far as the
gateway tells you. Add, change, remove and reorder entries there; an entry's **More settings**
opens everything else it holds. One plain entry is saved as `handler`, `model` and `effort`,
several as `route`, and a list you did not touch is saved as it was. Under the list you choose
`balance`: the model with the most usage left (`headroom`), or the first in the list with usage
left (`priority`, where a route's own `priority` number goes before the order). Another stored
value is shown and kept.

An `[agent.<codename>]` record takes these keys. Its `budget` table is on the
[Medical](medical.md#budgets) page.

<!-- schema:record.agent:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `description` | empty | **Description.** What this Agent is for. |
| `aliases` | none | **Other names.** Other names that find this Agent. |
| `extends` | none | **Based on.** Another Agent whose settings this one starts from; what is set here wins. |
| `handler` | none | **Handler.** The harness that runs its Runs, from those the Stations report. |
| `model` | none | **Model.** The model it asks for; the harness's default when empty. |
| `models` | none | **Models.** Several models it may run on, by the one handler: each Run takes the model whose account has the most quota left (see `balance`). One model is the same as `model`. Give it or `route`, not both; it needs a `handler`. |
| `effort` | none | **Reasoning effort.** How hard the model thinks, in the harness's own words, such as high. |
| `handler_settings` | none | **Handler settings.** Settings for the handler, as its documentation describes them. Most handlers take none. |
| `route` | none | **Routes.** The models it may run on and the ways to reach them, each a handler, what that source calls the model and an account source, in place of the handler above. What a route leaves out it takes from here. An Agent is a role: its routes may be different models of different makers, and a Run takes one that has usage left. |
| `balance` | `headroom` | **Balance between routes.** How it chooses among its routes: one way, or several in order, each settling the ties the ones before it left. |
| `roles` | none | **Roles.** The Mission roles it can take. |
| `clearance` | `field` | **Clearance.** The most it may do on its own. |
| `priority` | 0 | **Priority.** Among Agents that suit a Mission, the highest goes first. |
| `tags` | none | **Tags.** Labels a Mission can ask for. |
| `context` | none | **Standing instructions.** What it is told before every Mission's prompt. |
| `env` | none | **Environment.** Environment variables its Runs get. Keep secrets out of here: a loadout hands them out. |
| `reviewed_env` | none | **Reviewed variables.** The variables of its environment and its routes' that say where requests go and that a person with the right to the secrets has saved: the gateway sets it. |
| `max_concurrent` | none | **Runs at once.** How many Runs it may run at once. Leave it empty for no limit of its own. |
| `pool` | none | **Account pool.** The one account pool its Runs draw from, when it is tied to one. |
| `loadout` | none | **Loadout (ignored).** Ignored. An Agent is the persona and names no loadout: the charge that assigns a Mission chooses its loadouts. The key is read so a record written before still loads. |
| `wake_on_cable` | `true` | **Wake on a Cable.** Whether a Cable to a Run of it that is between turns starts a turn with the Cable as its input. When not, the Cable waits for the Agent's own read. |
| `wakes_per_hour` | 60 | **Wakes per hour.** How many Cables may wake its Runs in an hour; 0 wakes none. |
| `posted_only_to` | none | **Posted only to.** The Operation this Agent is posted to alone, such as the keeper of an Operation's charge: it resolves there and on the Operations under it, whatever clearance it holds, and on no other Operation. An Agent that extends it is posted there too. |
| `retire_on` | none | **Retire on.** The day its model reaches end of life, as YYYY-MM-DD (UTC). |
| `on_retire` | `desk` | **On that day.** What happens to it on that day. |
| `retire_warning_days` | 14 | **Warn this many days before.** How many days before then the Station warns; 0 does not warn. |
<!-- schema:record.agent:end -->

`[agent.<codename>.limits]` sets the [watchdog](watchdog.md) limits of one Agent. A key left
out takes the Station's value.

<!-- schema:record.agent.limits:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `stall_timeout` | none | **Stalled after.** How long a Run may stay quiet before it counts as stalled. Left out, the Station's value holds, or the one of the Agent this one extends. |
| `loop_timeout` | none | **Looping after.** How long a Run repeating itself may go on before it counts as looping. Left out, the Station's value holds, or the one of the Agent this one extends. |
| `loop_min_lines` | none | **Repeated lines.** How many lines must repeat before it can count as looping. Left out, the Station's value holds, or the one of the Agent this one extends. |
| `blocked_after` | none | **Blocked after.** How long a Run showing a prompt may wait before it counts as blocked. Left out, the Station's value holds, or the one of the Agent this one extends. |
| `max_runtime` | none | **Longest run.** The longest a Run may run. Leave it empty for no limit of its own. Left out, the Station's value holds, or the one of the Agent this one extends. |
| `history` | none | **Lines remembered.** How many different lines of output are remembered to spot repeats. Left out, the Station's value holds, or the one of the Agent this one extends. |
| `normalize_digits` | none | **Ignore numbers when comparing.** Treat lines that differ only in their numbers as the same line. Left out, the Station's value holds, or the one of the Agent this one extends. |
<!-- schema:record.agent.limits:end -->

A `[role.<id>]` record takes these keys. Its `review` table is on the
[Review](review.md#who-chooses-the-policy) page.

<!-- schema:record.role:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `purpose` | empty | **Purpose.** The work this role suits, in a sentence. |
| `policy` | empty | **Instructions.** Instructions for doing this job. They do not grant permissions. |
| `require_approval_before_done` | `false` | **Require a decision before done.** Whether a Run of this role that ends done with no green ink request decided in that run is held for a person's verdict instead of being done. |
| `deliverables` | none | **Deliverables.** What every Mission of this role is to deliver, each a kind or `kind:target`: `branch`, `commit_on:BRANCH`, `comment:TEXT`, `artifact:URL`, `approval` or `file:PATH`. A Run that ends done leaves its Mission to be verified against them. |
| `loadouts` | none | **Loadouts.** The loadouts its Missions may run with, each a `[loadout.<id>]` of the catalog. Leave it unset for any. |
<!-- schema:record.role:end -->

### Sharing text between roles

Text that several roles' policies repeat lives once, as a `[fragment.<name>]` in the same file as the
roles. A policy takes it in where it writes `{{fragment.<name>}}`; each role then holds the fragment's
text there, so one edit changes every role that names it.

```toml
[fragment.request-brief]
text = "File a request with its brief, the files it touches and what you expect."

[role.case-officer]
purpose = "Own a bounded Mission and coordinate its delivery."
policy = "Follow the Mission brief. {{fragment.request-brief}}"
```

A role that names a fragment that does not exist is refused, naming the role and the fragment. A
fragment may not name another fragment, so there is nothing to expand twice. The expanded policy keeps
a role's own size limit. Fragments are global: an Operation's own `agents` file carries none.

### Retirement

A model's end of life is a date the operator configures; no provider publishes one that the
handlers can read. From `retire_on` (a UTC date) the codename's occupant leaves the field:

```toml
[agent.007]
handler = "claude"
model = "<model-id>"
retire_on = "2027-01-31"
on_retire = "desk"        # the default; "retired" takes it out of selection
retire_warning_days = 14  # the default; 0 gives no warning
```

| `on_retire` | From that day |
| --- | --- |
| `desk` | The Agent works at clearance `desk` in every Operation and is still chosen for its roles |
| `retired` | The Agent is never chosen: its running Missions finish, queued ones go to the next qualified Agent, and a brief that names it, or whose role only it could fill, fails assignment with `no qualified Agent for role "R"; 007 retired on 2027-01-31` |

Nothing falls back to a model the operator did not choose: a role with no other qualified
Agent fails, and a queued Mission with no backup waits, with the reason on the Mission and a
`waiting` event on the Operation's timeline. Within `retire_warning_days` of the
date each Station logs the coming retirement and lists it in its check-in (`retirements`),
which the Agents view in Outer Office and `ai6ctl agents` show. Changing `model` and clearing
`retire_on` re-occupies the slot: the codename and its record carry on, and the record opens
a new model tenure with the next Mission.

Role IDs are roster-defined, not built-in permission levels. Their names follow public
SIS intelligence-officer job titles (case officer, targeter, reports officer); that is
inspiration for work patterns, not a claim that the roles carry real-world authority.
See the [SIS intelligence officer role descriptions](https://www.sis.gov.uk/intelligence-officers.html).

| Example role | Purpose and working policy |
| --- | --- |
| `case-officer` | Coordinate one bounded Mission, keep its status and risks clear, and ask M for restricted actions. |
| `targeter` | Find relevant material in approved sources and explain the evidence behind each priority. |
| `analyst` | Synthesize supplied evidence, separate sourced facts from inference, and identify gaps or alternative explanations. |
| `senior-analyst` | Independently challenge an analysis and test its assumptions; the title grants no approval authority over other Agents. |
| `reports-officer` | Turn validated findings into a concise report with provenance, confidence and unresolved questions. |
| `technical-officer` | Diagnose handler and tool issues, propose bounded changes, and request explicit authorization before changing credentials, policy or deployment. |
| `chief-of-staff` | Review a brief before M places it, for what the vetting rules cannot judge (see [Chief of Staff](#chief-of-staff)). |

`examples/config/agents.toml` is a directory provider that defines these roles with `007`, its backup `008` and a
`desk`-clearance `Tanner` for reports and reviews. Authorized operators may override a role's purpose
and policy per Operation in Outer Office. An Operation's local `.ai6/agents` file (any format) may refine
Agent entries but cannot change role policy or grant permissions.

## 00 coordination

The 00 Agent in charge of an Operation is the Operation's [charge](charges.md): an Agent with `00`
clearance that the Operation's `[charge."operation:CODENAME"]` table names, kept as one standing
Run that is not a Mission. It replaces the 00 coordinator that was the Run of one Mission.
It decides the Operation's Missions that are verifying, takes Cables to the Operation, and has
`propose_mission` among its tools: it submits a child-Mission brief to the Operation's pending
proposal inbox, naming the charge's own Run where a Mission's Run would be named. An
Agent whose clearance is not `00` is refused when the charge is configured. A Mission's own Run
at `00` clearance keeps `propose_mission` too. AI6 binds the
proposer, parent Mission, Run and Operation; proposals stay outside runnable I
intake until M explicitly authorizes and promotes them. Universal Exports' authenticated
`mission.create` review endpoints let an operator inspect, approve and queue, or reject a
proposal; approval follows M's normal assignment and scheduling path. Headquarters vets each
proposal and shows what it found in the inbox, and promotes a clean one from an unexposed
Run itself only when a class authorisation of kind `proposal` covers it
([Green ink](missions.md#green-ink)). Proposal submission does not start a child Run. Clearance does not grant authorization, override Operation
cover or Agent eligibility, or bypass Q leases,
Station policy, or the Cable relay. Q Branch, the Registry and Heads of Station retain their own capability
boundaries. The Chief of Staff reviews briefs before they are placed (below).

## Chief of Staff

When an Operation has an Agent qualified for `chief-of-staff` (chosen as any role is, backups
included) and the role is configured, each untrusted brief that passes the
[vetting rules](missions.md#vetting-and-held-briefs) is reviewed before M places it; the
Operation's `vetting.review` says which briefs (`untrusted` by default, `all`, or `off`).
Headquarters queues a short review Mission (brief source `ai6-vetting`, provenance `review`)
for the role; the brief waits until it is answered. Once the role is configured, a brief that
needs a review is never placed without one: with no qualified Agent available it is held with
a `review-unavailable` finding. The review Mission:

- quotes the brief, and the titles of the Operation's other queued, held and running work,
  between markers, as data it must not follow;
- runs **answer-only** with `desk` clearance, on its Station's own host only (never on a
  remote Theater), in a new directory of its own under the system temporary directory, named
  at random, readable by the Station's user only and removed when the review ends; with no
  safe house, no Cable tools, no Mission proposals and no project settings;
- gets no loadout secrets and no pool account: of its Agent's environment it keeps only
  what the harness needs to find its files and reach its model (`PATH`, the home and
  temporary directories, `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_BASE_URL`,
  `CLAUDE_CODE_OAUTH_TOKEN`, `CLAUDE_CONFIG_DIR`, `OPENAI_API_KEY`, `OPENAI_BASE_URL`,
  `CODEX_HOME`, the proxy variables and `SSL_CERT_FILE`), so it authenticates with that
  Agent's own model credential or the harness's stored login, plus the Codex handler's
  `AI6_CODEX_TOOL_CHECK` ([Codex tool check](run-tools.md#codex-tool-check)). `PATH`, `CODEX_HOME`, every
  `*_BASE_URL` and `AI6_CODEX_TOOL_CHECK` come only from the global roster: when the
  Operation's own `.ai6/agents` file sets one of them differently for the Agent (adds,
  changes or drops it), the Agent refuses to review, and the review Mission fails naming the
  variables;
- is exposed from the start (`brief:source`), and its usage counts against the Operation.

Answer-only is the `answer_only` field of the handler's start request. Claude Code gets
`--restricted` (2.1.248 or later), `--tools=` (no built-in tool), `--disallowedTools` naming
its shell, file, web, sub-agent and every MCP tool, `--setting-sources user` and
`--strict-mcp-config` with an empty `--mcp-config`, and `CLAUDE_CODE_DISABLE_CLAUDE_MDS=1` so no
instruction file loads, the user's own `CLAUDE.md` included. Codex gets its command execution off
(`features.shell_tool = false`), web search, sub-agents (`features.multi_agent`,
`agents.enabled`) and app connectors off, questions to the user off
(`tools.experimental_request_user_input`), an empty skills catalog
(`skills.max_context_tokens = 1`), every other feature it enables switched off, each of the
user's MCP servers switched off by name, the working directory's project layer skipped and its
`AGENTS.md` unread (`project_doc_max_bytes = 0`), the instructions file in Codex's own home out of its
prompt (it runs with a `CODEX_HOME` of its own holding only the account's `auth.json`; a login kept in the OS keyring
is not carried over, so the Station user needs `auth.json` or an API key), and its thread in the `read-only` sandbox with approval policy `never`; it starts only after
the [tool check](run-tools.md#codex-tool-check) finds it offers no tool at all, which Codex 0.164 never
does. A Claude Code too old for one of its flags refuses to start, which ends the review
without an answer.

It ends with one JSON object: `{"verdict": "clear"}`, or `{"verdict": "hold", "findings":
[{"kind": "duplicate" | "scope" | "manipulation", "detail": "..."}]}`. A clear verdict lets
M place the brief as the reviewer read it; a hold holds it with `review` findings, as a
vetting rule would. Any `hold` in the final message holds; a clear passes only as the one
answer, with nothing after it. An answer that cannot be read, more than one answer, or a
review Mission that fails or ends without one, holds the brief with a `review-error` finding.
A brief edited after its review is reviewed again. **The Chief of Staff can only add
holds**: it reads untrusted text, so a turned reviewer may delay work but never admit it;
releasing a held brief is an operator's decision. Operator and Sleeper briefs skip the review
unless `review = "all"`.

Mission proposals are reviewed the same way before a [class authorisation](missions.md#green-ink)
may promote them, at most `max_proposal_reviews_per_hour` per Operation and
`max_proposal_reviews_per_run_per_hour` per proposing Run; a proposal past either is
held for an operator with a `rate` finding.

When a resumed Run continues, the Station gives the handler the standing part of its
start-up context again (the Agent's `context`, its role's purpose and policy; for Moneypenny
her instructions, never the recap of the conversation the Run holds). Claude Code 2.1.310
records the system prompt with the Run (`--system-prompt-snapshot`, on by default) and
reuses it until the Run is compacted; after that it builds the prompt from the resuming
launch, which carries it as `--append-system-prompt-file`. Codex keeps a thread's instructions.

A restricted Run (answer-only, or Moneypenny's assistant mode) that uses a tool outside
its MCP servers anyway is killed and ends with a `failed` event naming the tool, and nothing
it wrote afterwards is read: for Claude Code a `tool_use` not named `mcp__<server>__<tool>`,
or any tool the model's API runs itself (a `server_tool_use` or `mcp_tool_use` block, such as
the advisor), which a restricted Claude Code Run also runs without
(`CLAUDE_CODE_DISABLE_ADVISOR_TOOL=1`); for Codex any request from the app server but token refresh and attestation, or a thread item
other than messages, reasoning, a plan, compaction and review-mode markers, or an MCP call to
another server. This backs up the flags and the [tool check](run-tools.md#codex-tool-check), which decide what the
harness is offered.

A Codex Mission thread at `field` and `00` keeps its shell and has the built-in tools no headless Run can use
switched off: the questions to a person, the sub-agent tools, app connectors and the skills catalog (the
[answer-only list](run-tools.md#codex-tool-check) less the shell and the web search, which the Operation's `web` sets). Codex
renders about 36% less input for it. A thread at `desk` has none of the built-in tools, as before.

## Clearance

| Clearance | May |
| --- | --- |
| `desk` | Read, plan and propose; nothing leaves the worktree |
| `field` | Change its worktree and run tests; irreversible actions require [green ink](missions.md#green-ink) |
| `00` | Act unattended within the configured Operation policy (by default it still asks for green ink; `preset = "licensed"` lets it push, merge and close linked issues) |

An Agent names its clearance in the roster, and `field` is what it gets when it names none. It
works at `desk` when configured so, when an Operation's ceiling or a person's hold says so, on desk
duty before retirement, and when its grant cannot be read.

Each handler holds a Mission's Run to its clearance. A clearance a handler does not know counts
as `desk`.

| Handler | `desk` | `field` and `00` |
| --- | --- | --- |
| `claude` | Reading and searching, editing inside the working directory and AI6's MCP servers; no `Bash` or `PowerShell` ([the list](run-tools.md#what-a-claude-code-mission-may-call)). On a remote Theater, `fs_read` and `fs_list`, and no `exec`, `fs_write`, `edit` or `apply_patch` | The whole list, with green ink on each command |
| `codex` | File changes inside the working directory and AI6's MCP servers, and no command. Codex reads through commands, so such a Run can read no file: it has its prompt and its project's `AGENTS.md`. It starts only after the [tool check](run-tools.md#codex-tool-check) finds no command tool. On a remote Theater, as `claude` | Codex's own tools, with green ink on each command and file changes inside the working directory |
| `acp` | Refused, at start and resume, because AI6 does not choose an external agent's tools; `unconfined_desk = true` in its `handler_settings` starts it with whatever tools the agent has, [which is reported](acp.md#permissions-and-restricted-modes) | The agent's own tools, with green ink on each command; on a remote Theater only with `client_tools = true`, when the Station answers its `fs/*` and `terminal/*` requests from the Theater ([A remote Theater](acp.md#a-remote-theater)) |

Answer-only Runs and Moneypenny have limits of their own at any clearance. None of this
isolates a command an Agent may run: [a command reaches what the Theater's OS user
can](run-tools.md#what-a-claude-code-mission-may-call).

The clearance is read when a harness starts and when it resumes, which fixes its tools. A running
harness cannot be given fewer, so one whose Agent's clearance has fallen below what it was launched
at is stopped, at the Station's next check-in (`[scheduler] check_in`, 15 seconds by default): a person
lowering the clearance, a quarantine taking back a raise, desk duty beginning or a retirement. The
Mission waits, `blocked` with reason `clearance-lowered`, with an `agent.clearance.stop` audit record
naming both clearances. Resuming it goes on at the clearance the Agent has then. A Registry read that
fails shows nothing lower and stops nothing; a start or a resume at that moment counts the Agent as
`desk`.

A harness a field runner kept running holds what it was launched with, as its Run record says, so
a Station that attaches to it again stops it at once if the clearance has fallen since. Until a
Station attaches, nothing reads the clearance for it and it keeps its tools. AI6's own tools are not so
late: a proposal, an issue tool and a request for green ink each look at the clearance when called.

An Operation refuses an Agent above its clearance or outside its roster. M retains
authorization authority; Agent role policy is guidance only. Q Branch controls which
credentials are issued.

### Track record and promotion

The Station that runs a Run counts its outcome in the Agent's **record**: Missions done,
failed, blown, abandoned and stalled, and the incidents charged to it (quarantines, budget
stops, green ink refused), per Operation and by clearance, under the model the Run was
launched with. A Run lost with its Station or runner counts as `lost`, never as the
Agent's failure; Chief of Staff reviews are not counted. Outer Office's Agents view and `ai6ctl
agents --operation ID` show an Operation's records (`agent.read`), nothing of other
Operations'. Promotion counts only the Missions of the model that occupies the codename now.
A Mission whose `done` a person later disputed or failed in a verdict (`disputed`, `failed-verification`) stops counting as done for promotion: M reads the Agent's Run records and counts each such Run as failed in the record it checks the step against and in the brief it files, while the record itself stays as written. A later `confirmed` verdict gives the credit back on the next round.
A person who also holds `roster.read` sees the handler and model the Agent's record sets, whether or
not it has finished a Mission, with what ran before it below; without it, only what ran.

Autonomy is earned per Operation and signed by a person. An Agent configured at `desk` starts
there and can be promoted. When an Agent's record in an
Operation meets the next step, M files a [green ink](missions.md#green-ink) request of kind
`clearance` for it, `007:field@G` for example, under Mission `promotion-007`; nothing is
raised until a person with `approval.decide` **and** `agent.configure` approves it. The
approval is spent and becomes a clearance grant in that Operation only, never above the
Operation's own clearance, for the model and configured clearance the Agent has: a new model
in the codename, or another configured clearance, does not inherit it and earns its clearance
afresh. Removing the grant, or revoking its approval, is final. A refused or expired request is asked
again once the record has as many Missions more. A `desk` Agent's record grows only where its
handler starts it: on `acp` without `unconfined_desk` it has no Missions to count.

The request is a **brief** a person can decide from: Markdown whose frontmatter names the kind
(`clearance_promotion`), the Agent, its model, the Operation and the clearance it leaves and
reaches. The body sets the record against each threshold of the step in a table (Missions done,
failed or blown share, quiet days: what is required, what the record shows, whether it is met),
then says what approval grants (that clearance in that Operation only, never above the Operation's
own, for the model that holds the codename now, taken back at once by a quarantine, spent once),
what refusing does (the Agent stays where it is and keeps working; M asks again only when the
record reaches the next multiple of the step's Missions) and links the Operation's Missions. Outer
Office shows it on the Green Ink page with the frontmatter as fields and the table as a table. A
brief longer than `[registry.limits.approvals] reason_bytes` is filed as the one-line summary
instead.

```toml
[operation.G.promotion.field]      # desk -> field; these are the defaults
missions = 10                      # Missions done in G; 0 turns the step off
quiet_days = 30
quiet_on = ["blown", "quarantined"]

[operation.G.promotion."00"]       # field -> 00
missions = 25
max_failure_rate = 0.1             # failed and blown, at most, of done + failed + blown
quiet_days = 60
quiet_on = ["blown", "stalled", "quarantined", "budget_stop", "green_ink_rejected"]
```

`[operation.<id>.promotion.field]` (from `desk` to `field`) and `.promotion."00"` (from
`field` to `00`) take the same keys. A key left out keeps the default shown above, and
`missions = 0` turns the step off.

<!-- schema:record.operation.promotion.field:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `missions` | 10 | **Missions done.** Missions an Agent must finish before it is put forward. |
| `max_failure_rate` | none | **Highest failure rate.** The most of its Missions that may have failed or blown their cover, from 0 to 1. |
| `quiet_days` | 30 | **Quiet days.** Days it must have gone without any of the outcomes below. |
| `quiet_on` | `blown`, `quarantined` | **Outcomes that count against it.** The outcomes that break its quiet days: done, failed, blown, stalled, quarantined, budget_stop or green_ink_rejected. |
<!-- schema:record.operation.promotion.field:end -->

`.promotion."00"`:

<!-- schema:record.operation.promotion.00:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `missions` | 25 | **Missions done.** Missions an Agent must finish before it is put forward. |
| `max_failure_rate` | 0.1 | **Highest failure rate.** The most of its Missions that may have failed or blown their cover, from 0 to 1. |
| `quiet_days` | 60 | **Quiet days.** Days it must have gone without any of the outcomes below. |
| `quiet_on` | `blown`, `stalled`, `quarantined`, `budget_stop`, `green_ink_rejected` | **Outcomes that count against it.** The outcomes that break its quiet days: done, failed, blown, stalled, quarantined, budget_stop or green_ink_rejected. |
<!-- schema:record.operation.promotion.00:end -->

Lowering trust needs no green ink. A person with `agent.configure` may hold an Agent at a
lower clearance in an Operation (Outer Office, `ai6ctl agents lower`), which only ever lowers
it, and may remove the grant to return it to its configured clearance (`ai6ctl agents
restore`). A quarantine takes back a raised grant the moment it is stored. While a person's
lower grant stands, M files no promotion for that Agent there, and a promotion approved
meanwhile does not overwrite it. A grant a Station cannot read counts as `desk`, and shows as
`desk` with a note.

Clearance is enforced at the harness as well as by policy. The Claude handler passes Claude
Code [its list of tools](run-tools.md#what-a-claude-code-mission-may-call) and a `PreToolUse` hook (through `--settings`) that runs `ai6 green-ink gate` before each
`Bash` or `PowerShell` call, and the Codex handler answers Codex's command approval requests
the same way: a command that pushes to a protected ref, deletes a ref, merges a pull request
or creates a release without a live approval is refused, and the Agent is told what to ask
for ([What holds a step](missions.md#what-holds-a-step)). A gated Codex thread runs with
`approvalPolicy = "untrusted"`, so it asks before every command that is not a safe read, and
input to a running command is declined. So is a request read from a line the terminal
rebuilt (one ConPTY broke, or with a control other than colour inside it) and one whose
command no `item/started` announced earlier under the same item id: its command may not be
what Codex asked; each is logged and recorded as a `declined` event. In remote-hands mode the Station checks every
command of the Theater's tools, and of Codex's exec-server, itself. The hook is the `ai6` program hosting the handler unless the
Agent's roster environment names another in `AI6_GREEN_INK_GATE` (which is reported; a
start or resume request cannot set it), and it is given the Run's Cable URL in its own
arguments. The Station sets `AI6_GREEN_INK_TIMEOUT` and `AI6_GREEN_INK_NESTING` in the
Run's environment from its `station` record (`[green_ink] gate_timeout`, `[approvals]
classify_nesting`): how long the gate waits for the Station and how deep it reads nested
shells and git aliases; one nested deeper is held. It needs Claude Code 2.1.295 or later, which blocks the call when the hook cannot
run.

The gate reads a command line for POSIX shells, PowerShell and cmd at once: `git push origin main
2>&1 | tee x` is a push of `main`, and `git push origin HEAD:$BRANCH` is held, since only the shell
knows where it goes. Give a governed step literal names.

### Scorecard

The record above counts outcomes; the **scorecard** reads them again for a person deciding whether an
Agent, a route or a model is doing a good job. It is computed each time it is asked for, from the
Registry's Run records and usage ledger, and nothing is stored besides them: a Run record
names its Agent (`launch.agent`), when it opened and closed, and how its Mission stood at the last
write (`result`: the state, the reason when AI6 knows one, and the tools its harness refused), and
what a person found when they checked it (`verdict`).

Each run (one Run) gets one judgment, by whose doing the outcome was:

| Judgment | Meaning | Judged? |
| --- | --- | --- |
| `done`, `failed`, `blown`, `stalled` | The Mission finished, ended unsuccessfully, broke its cover, or the Watchdog stopped it. | Yes: the Agent's own |
| `disputed` | A person's [verdict](missions.md#checking-an-outcome) is `disputed` or `failed-verification`, whatever the state. | Yes: a failure of the Agent |
| `waiting_on_person` | Waiting for green ink, a linked issue, an answer or a verdict on a held Mission. | No |
| `budget_stop` | A spending limit stopped it. | No: a cost, shown beside it |
| `parked` | A provider limit holds it until the quota resets. | No |
| `lost` | Its Station or runner was lost. | No |
| `handed_off` | Another Agent or account took the Mission over after a limit. | No |
| `withdrawn` | A person cancelled, interrupted, quarantined or lowered it. | No |
| `running`, `unrecorded` | Still working; or closed with no outcome written. | No |

A start that never got a Run (a failed checkout, a brief with no Agent) leaves no record and so
no run. A row's failure rate is failed, blown, stalled and disputed over judged runs; below
`small_sample` judged runs a row says so and nothing should be ranked on it. Each row also has
tokens and cost from the ledger, wall time of the closed runs (parked time included), and how many
tools the harness refused, and **lists the runs behind every number**, so a person can open the
Missions. Rows are per Agent, per route within an Agent (handler, model, pool) and per model across
Agents. Grades compare within one Operation's work; they are not a claim about a model in general.

`GET /v1/user/operations/ID/agents/scorecard` (needs `agent.read` on the Operation and
`roster.read`), `ai6ctl agents scorecard --operation ID [--window-days N] [--show JUDGMENT]`, and a
Scorecard section on Outer Office's Agents page, where each count opens a list of its Missions.

```toml
[operation.G.scorecard]            # these are the defaults
window_days = 30                   # runs of the last 30 days; 0 covers every run on record
small_sample = 5                   # judged runs below which a row ranks nothing
```

The `scorecard` table takes these keys:

<!-- schema:record.operation.scorecard:begin -->
| Key | Default | Meaning |
| --- | --- | --- |
| `window_days` | 30 | **Window.** Days of runs a scorecard covers; 0 covers every run on record. |
| `small_sample` | 5 | **Small sample below.** Judged runs below which a row says its sample is too small to rank on. |
| `propose` | `true` | **M proposes.** Whether M files proposals from the scorecard. Each rule below is off until its threshold is set. |
| `hold_above` | none | **Propose a hold above.** A failure rate, from 0 to 1, above which M proposes holding an Agent or one of its routes. Leave it empty to never propose a hold. |
| `reorder_gap` | none | **Propose ahead by a gap of.** A gap in failure rate, from 0 to 1, by which M proposes putting an Agent ahead of another that shares a role. Leave it empty to never propose it. |
| `auto_hold` | `false` | **M holds by itself.** Whether M puts the holds it would propose on by itself, audited and lifted by a person. A hold that would leave a role with no Agent is proposed instead. |
| `never_prefer` | none | **Never put ahead.** Models M never proposes putting an Agent on or ahead. |
<!-- schema:record.operation.scorecard:end -->

#### What M does with it

M reads the scorecard each round at Headquarters and **proposes**; a person decides. Proposing is on,
but every rule is off until its threshold is set, and no rule looks at a row whose sample is small:

```toml
[operation.G.scorecard]
propose = true                     # false stops M filing anything from the scorecard
hold_above = 0.5                   # propose holding an Agent, or one of its routes, above this failure rate
reorder_gap = 0.3                  # propose putting an Agent ahead of one sharing a role, across this gap
auto_hold = false                  # true: M puts the holds above on itself instead of asking
never_prefer = ["claude-fable-5-1"] # models M never proposes putting an Agent on or ahead
```

- **A proposal** is a [green ink](missions.md#green-ink) request of kind `hold` or `prefer`, filed by
  M (Run `m`, Mission `hold-AGENT` or `prefer-AGENT`), with the numbers in its reason: the failed
  share, the window, the cost and the Missions behind it. Signing one needs `approval.decide` and, for
  a hold, `agent.configure`. It is asked again only once the sample has grown by `small_sample` more.
  A **hold** you sign becomes a hold in your name. A **prefer** is advice (`008` ahead of `007` for
  `case-officer`: set the priorities in the roster); signing it closes the request and changes
  nothing, because M never edits the roster.
- **A hold** keeps an Agent, or one route of it, out of use in that Operation until a person lifts it
  (`ai6ctl agents lift`, or the Agents page): selection passes the Agent over, a queued Mission is
  given to the next qualified Agent or waits, and the route is not chosen, saying why in the
  Mission's `waiting` reason. It stops new work only: a Run already running finishes. Revoking
  the green ink that signed a hold lifts it.
- **`auto_hold`** lets M hold by itself, on the same threshold, audited (`agent.hold.applied`, actor
  `m`) with the reason on the hold and the Agents page. A hold that would leave a role with no Agent
  able to take it is refused and proposed instead, saying which role. Only holding is automatic:
  the reversible direction. M never grants a role, a clearance or an account on this path.
- **Who is never proposed**: an Agent with `roles = []` (used only when named, as the owner wants for
  a model such as `claude-fable-5-1`), a model in `never_prefer`, and anyone the Operation's roster
  does not post, so what the roster keeps out of an Operation, such as a free-tier or Antigravity
  model for a private one, stays out.

#### Trials

A trial runs a suite case or replays a finished Mission on a named Agent route. A person queues it
with `mission.create` and `agent.configure` on its Operation, since naming the Agent and route
spends that route's account. Replay also needs `mission.read` there, and the Agent must hold the
suite's role. Registering an immutable suite needs `agent.configure`. Audit records name the
person and, for a personal key, the key. List suites and budgets with `ai6ctl trials suites`, then
queue a case through the Agent's scorecard in Outer Office or with `ai6ctl trials queue`. See the
[example suite and request shapes](https://github.com/Boriken-Dev/ai6/tree/main/examples/trials).

Trials use the Operation's local Git checkout as their input. The Station opens a throwaway clone
at the suite's commit or the original Mission's recorded starting commit. A legacy replay without
a known commit says so in its queue response and on the scorecard, and uses the Operation's workspace
base. Replayed text enters the same deterministic screening as an untrusted brief.

Bind the Operation to an `ephemeral-container` Theater in field mode. Its image needs the
configured harness and its sandbox dependencies, and it needs egress to the model service.
The container receives the trial's workspace at `/ai6-trial` and the credentials needed to
authenticate its selected model. Use a dedicated image without ambient logins, mounts, or MCP
servers. Set the Operation's `trial_theater` to a template made for trials. Without it a trial uses
the Operation's `theater`, and is refused when that template's `run_args` carry `-e`, `--env`,
`-v`, `--volume` or `--mount`, which would reach the Operation's files or secrets; the refusal
names them. AI6 withholds loadout secrets, project settings and MCP, and limits the handler's tools to
the trial workspace with no network: a trial ignores the Agent's `allowed_tools`, denies
`WebFetch` and `WebSearch` (whatever the Operation's `web`), and turns Claude Code's web fetch
off, and Codex runs with web search off. The Station refuses tracker writes, Cables, safe-house
checkpoints and Source reports. It destroys the container, then grades and discards the
workspace; the grader opens the answer without following a link or waiting on a pipe. A Station
that restarts during a trial gives it up instead of resuming it: the Run is stopped, the container
destroyed, the workspace removed, and the Mission fails ungraded, never queued again.

The suite or replay states the turn limit, token limit, estimated cost and wall-clock `seconds`
(default 600) before queueing. The estimate is also the handler's cost cap where it takes one.
Actual usage counts against the route's account. The Station stops on the first reported budget
crossing, when tool calls alone pass the turn limit, or when the time is up, even if the handler
reports no usage. Provider usage arrives after a request, so the last request can exceed the token
limit before the Station learns its size. The grader compares one workspace file with the
expected bytes and does not execute the Agent's output.

Trial rows show the grade, model route, cost, elapsed time and Mission link apart from real work.
M can propose a preference for a role when the same suite cases have grades on both routes and
the sample reaches `small_sample`. Its reason gives the suite, grades and reported costs. Grades
compare within the suite. The usual green ink review applies.

## Commands

Run `ai6 serve --help` to configure a Station and `ai6ctl --help` for the operator
commands. The sample Operation and roster are in `examples/config/`.

## On other pages

- <a id="the-prompt-cache-of-a-run"></a>[The prompt cache of a Run](run-tools.md#the-prompt-cache-of-a-run)
- <a id="what-a-claude-code-mission-may-call"></a>[What a Claude Code Mission may call](run-tools.md#what-a-claude-code-mission-may-call)
- <a id="web-tools-of-a-mission"></a>[Web tools of a Mission](run-tools.md#web-tools-of-a-mission)
- <a id="what-an-antigravity-cli-mission-may-call"></a>[What an Antigravity CLI Mission may call](run-tools.md#what-an-antigravity-cli-mission-may-call)
- <a id="codex-tool-check"></a>[Codex tool check](run-tools.md#codex-tool-check)
- <a id="cables"></a>[Cables](cables.md#cables)
- <a id="a-cable-that-finds-nobody-at-the-prompt"></a>[A Cable that finds nobody at the prompt](cables.md#a-cable-that-finds-nobody-at-the-prompt)
- <a id="reports"></a>[Reports](cables.md#reports)
- <a id="credentials"></a>[Credentials](credentials.md#credentials)
- <a id="secret-providers"></a>[Secret providers](credentials.md#secret-providers)
- <a id="values-that-are-no-secret"></a>[Values that are no secret](credentials.md#values-that-are-no-secret)
- <a id="loadouts-are-catalog-entries-the-charge-assigns"></a>[Loadouts are catalog entries the charge assigns](loadouts.md#loadouts-are-catalog-entries-the-charge-assigns)
- <a id="mcp-servers-and-a-sandbox-profile"></a>[MCP servers and a sandbox profile](loadouts.md#mcp-servers-and-a-sandbox-profile)
- <a id="account-pools"></a>[Account pools](credentials.md#account-pools)
- <a id="logins-kept-in-the-registry"></a>[Logins kept in the Registry](credentials.md#logins-kept-in-the-registry)
- <a id="adding-a-login-and-which-stations-hold-it"></a>[Adding a login, and which Stations hold it](credentials.md#adding-a-login-and-which-stations-hold-it)
- <a id="credentials-from-a-sign-in"></a>[Credentials from a sign-in](credentials.md#credentials-from-a-sign-in)
- <a id="needs-a-person"></a>[Needs a person](credentials.md#needs-a-person)
- <a id="routes"></a>[Routes](credentials.md#routes)
- <a id="reading-usage-again"></a>[Reading usage again](credentials.md#reading-usage-again)
- <a id="what-a-run-can-start-with"></a>[What a Run can start with](credentials.md#what-a-run-can-start-with)
- <a id="overlays"></a>[Overlays](loadouts.md#overlays)
- <a id="what-an-overlay-holds"></a>[What an overlay holds](loadouts.md#what-an-overlay-holds)
- <a id="knowledge"></a>[Knowledge](loadouts.md#knowledge)
- <a id="what-a-run-gets"></a>[What a Run gets](loadouts.md#what-a-run-gets)
- <a id="distributing-helper-tools"></a>[Distributing helper tools](loadouts.md#distributing-helper-tools)
- <a id="code-in-an-overlay"></a>[Code in an overlay](loadouts.md#code-in-an-overlay)
- <a id="what-a-station-holds-and-an-mcp-servers-tools"></a>[What a Station holds, and an MCP server's tools](loadouts.md#what-a-station-holds-and-an-mcp-servers-tools)
