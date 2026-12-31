---
kind: tradecraft
topics: [cable, report, message]
summary: How Agents send each other Cables, and file Reports.
---

# Cables and Reports

The messages Agents send each other while they work, and the Reports they leave.

## Cables

AI6's **Cable** relay supports Agent unicast and permission-scoped Station, Theater,
Global and named-channel broadcasts. Its MCP tools provide peer discovery, sending,
inbox reads, acknowledgements, replies and explicitly authorized held-Cable release. An
authorized 00 Agent, and an Operation's charge, also has the `propose_mission` tool for submitting
work to M; this does not make the proposal a Cable or scheduler input. The Station checks the Agent's clearance
again on every proposal, so a lowered clearance or a retirement stops a running Run's
proposals at once. Every Agent at work on a Mission has `request_approval`, which
asks a person for [green ink](missions.md#green-ink) before an irreversible step; a charge's Run is of
no Mission and has neither it nor `ask_person`, `check_approval` and `approval_reply`.
The relay supplies sender identity outside the tool schema and rechecks recipient
permissions at delivery. Cables are durable messages; terminal output and live stream
events are DipTels.

A Mission linked to tracker issues ([Linked issues](missions.md#linked-issues)) also gives its
Agent the **issue tools**; a Mission linked to none is not listed them, since each acts on a linked
issue or starts from one, and the listing is read when the harness connects. Every `issue` argument
is `TRACKER:ITEM` and must be an active link of the Agent's own Mission; anything else answers "not
linked to this Mission".

Use `issue_comment`, or an AI6 skill that calls it, to post to a linked issue. The
Headquarters Station sends the post using the Source's tracker identity.

| Tool | What it does |
| --- | --- |
| `issues` | Lists the Mission's links: relation, whether the Agent may write, the title (untrusted), the last status and whether a question is open |
| `issue_read` | One issue's title and body as last read, and the recent comments from people allowed to answer for it, each fenced as untrusted data; reading exposes the Run |
| `repo_ref` | What one ref of the Run's own Operation's repository points at: `ref` is a branch, a tag or `pull/N` or `merge-requests/N`, never a URL, remote or path; `expect` is an object ID to compare with. Answers `object_id`, `observed_at` and, with `expect`, `matches`; what it cannot read or find is `refused` with the reason |
| `issue_comment` | Comments. `queued` (the Station sends it), `pending` (green ink first) or `refused` with the rule. Takes an optional `reason`, which the person approving reads |
| `issue_request_info` | Asks a question and blocks the Mission (`blocked`, reason `issue`, the Watchdog paused) until a permitted reply or the timeout; the Agent ends its turn |
| `issue_update` | Labels within the instance's `agent_labels`, a transition the instance lists in `agent_transitions`, assignees, close or reopen. The last three, and any other transition, need green ink (`issue-assign`, `issue-close`); an optional `reason` is what the person approving reads |
| `issue_link` | Proposes a `related` or `parent` link; a person accepts it before the Mission may write there |
| `issue_create` | Asks for a new issue in one of the Operation's trackers; `proposed` until a person approves, or `queued` |
| `issue_split` | Asks for up to 10 children of a linked issue, in its tracker |
| `issue_mirror` | Asks for a copy of a linked issue in another tracker, and lists what the copy cannot carry |

`repo_ref` is a read tool, the one of these that names no issue, so a reviewer can bind a review to
a commit. It falls under the same grants as `issue_read`: listed to a Mission linked to an issue,
and held by `desk` Agents too, since it writes nothing and reads only the Run's own Operation (an
`operation` argument naming another is refused). The Station reads the ref at the address the
Operation's record names (see Deliverables in missions.md), outside any
checkout, using the credentials its own `git` holds; the Agent is lent none,
names no remote, and what a refusal says of a failure carries no address's user or password. Its
arguments and answer have guatiao schemas (`RefCheck`, `RefAnswer`).

`desk` Agents have the read tools and may ask for issues, never create them directly. The Mission's source issue, a related issue a person
accepted and a child the Agent created are writable; a parent or a mirror is read-only. The
intake labels are never settable. Every call repeated with its `retry_key` returns the first
answer. What an Agent writes passes a check before it is queued: the values of secrets the
Station holds for the Mission, anything shaped like a credential (GitHub and Atlassian tokens,
AWS keys, PEM headers, JWTs), characters a reader cannot see, and links or images to any host
but the tracker's and the Operation's git remote are refused, naming the rule and never the
value; `@` mentions are put in backticks so nobody is pinged. The Station, never the Agent,
appends the footer the Operation's cover policy allows.

Each managed Run receives a separate loopback MCP endpoint when AI6 is built with
`cables-mcp`; its tools answer only once AI6 binds the provider ID. Every
handler connects it: Claude Code and Codex take the bearer from their launch environment,
never from process arguments or persisted configuration; an ACP agent finds it in its
Run's `mcpServers`; the Antigravity CLI in the launch's private MCP config
([Antigravity CLI](run-tools.md#what-an-antigravity-cli-mission-may-call)). It works wherever the harness runs:

| Where the harness runs | How it reaches its endpoint |
| --- | --- |
| On the Station's own host, or in remote-hands mode | The endpoint itself, on the Station's loopback |
| Under a [runner](theaters.md#the-field-runner), on this host or another | The runner's relay on the Theater's loopback, with a token of its own. The runner carries each request over the connection the Station reaches it by, and the Station answers from the Run's endpoint with that endpoint's bearer, which never leaves the Station. No forward is needed |
| Under the [detached wrapper](theaters.md#the-detached-wrapper) | A reverse forward from a loopback port on the Theater (the transport's `forward`) |

A Theater where the wrapped harness would have no way to its endpoint (no runner, and a
transport without `forward`) is ruled out for field mode at placement, with that reason;
`agents = "auto"` then runs the harness on the Station in remote-hands mode. A Theater with
`cables = "optional"` starts such a Run without Cables instead, and so without the other
tools on that endpoint (`request_approval`, the issue and memory tools). The shipped `default`
policy reports that setting as a finding on the Theater, and each such start is on the
Operation's timeline (`configured`, `cables`).

An `operation` recipient (`operation:P`) reaches the live Agents of that Operation and of
every Operation under it. It needs an explicit send grant for the sender, and each receiver
a receive grant on its own Operation or on one it is subordinate to; nothing is granted by
default.

It also reaches that Operation's [charge](charges.md): while the charge's own Run is not live,
the Cable waits for it, whoever else is. An Operation with no charge has its 00 Agents wait for
it only when nobody there is live.

A Cable to a group (`operation`, `station`, `theater`, `global` or a channel) never comes back
to the Run that sent it. So the question of an Operation's only live Run goes to the charge, and
with nobody else to reach, the send is refused.

### A reply to a broadcast

A reply to a Cable sent to one of those groups goes on the grants that carried the question,
and needs no grant to the Agent or Station: it is allowed while the asker may still send to
that audience and the one replying may still receive in it. Grants that let the two Agents
exchange a Cable directly work too. Either way it reaches only the Agent that asked, in the
Operation it asked from: the asking Run while it is live, else that Agent's next Run there. It
reaches no other Run, Agent or Operation, and only a recipient of the question can answer it.

A refused `reply_to_cable` says when the Cable has expired, or was never delivered to this
Run; any other refusal says only that the Cable is unavailable or not authorized.

### Waiting for an answer

`read_cables` with `wait_seconds` answers as soon as a Cable not read before is there, and with
an empty list when the time is up, so waiting costs one call instead of a turn for each look.
Without it, it answers at once with what is delivered and not acknowledged. `reply_to` narrows
either to the answers to one Cable and leaves the others unread. A wait ends with the Run or
when the harness stops reading, counts as activity for the watchdog, and counts against no
wake or send quota.

The `cables` record's `max_wait` (default 300 s; `none` for no bound) caps one wait. Harnesses
end a tool call sooner on their own: Codex after 60 s, Antigravity CLI after 180 s, and Claude
Code after 300 s with no answer. AI6 raises those three for its Cable tools to `max_wait` and
30 s more, as it is when the Run starts. Another ACP agent keeps its own limit, so ask it for a
shorter `wait_seconds` if its calls are cut off. With `none`, no harness limit is raised.
Antigravity's `mcp_timeout_secs` setting, when set, is used instead.

Moneypenny has Cable tools of her own, acting for the person she talks to, within that
person's `cable.send` and `cable.read` and the Station's Cable policy; a Cable she sends
shows as `moneypenny for <person>` and reaches only Agents of its Operation ([Moneypenny's
Cables](assistant.md#cables)).

Incoming message text is untrusted input. It cannot grant tools, clearance, secrets or
authority. See [Agent Cables](architecture.md#agent-cables) for the message and
permission contract.

### A Cable that finds nobody at the prompt

A Cable reaches an Agent whether or not it is polling:

- **A Run between turns is woken.** A live Run waiting at a prompt (its Mission
  `blocked` with no reason of its own) takes a turn with the Cable as its input, marked
  untrusted as in `read_cables`, and its Mission is `working` again. The Cable shows `delivered`
  when the turn starts. The Agent's `wake_on_cable = false` opts out: its Cables wait for its own
  `read_cables`. `wakes_per_hour` (default 60, no floor; `0` wakes none) bounds the wakes of
  an Agent, counted across Stations and against its Cable quota; a wake the count refuses leaves
  the Cable queued for the Run's own read.
- **An Agent with no Run has it in the brief of its next.** A Cable to an Agent that is not
  running, to an `operation` whose charge's Run is not live, or to one with no charge and none
  of whose Agents run (it waits for that Operation's 00 Agents), stays queued in the Registry
  until its `expires`. The next Run of that Agent
  (a Mission's, or a standing Sleeper's window, which takes the Cables sent since the last one)
  starts with them in its brief, in the order they were sent, and the sender's Cable shows
  `delivered` then. A Cable bound to the Run of a thread (a Liaison peer's) waits for that
  Run's own read.

```toml
[agent.007]
wake_on_cable = true   # the default; false leaves its Cables for its own read_cables
wakes_per_hour = 60    # the default; 0 wakes none
```

An Agent that keeps a [charge](charges.md) takes its Cables in the charge's Run instead: each
is a `cable` event of a wake, counted against the charge's own `max_turns_per_hour`, not
`wakes_per_hour`. A charge is not a Mission, and its Agent is best kept for the charge alone: a
Cable to the Agent goes to whichever of its Runs reads it first.

Neither path adds authority: the relay asks for the sender's and the receiver's grants and for
any compartment again when it wakes a Run or fills a brief, so a grant revoked since the
Cable was sent refuses it. A Cable never creates a Mission, a brief or a placement; it waits for
whatever the addressee's next Run was started for.

Agents outside AI6 reach these Cables over A2A through [Liaison](liaison.md). A peer's message
arrives as a Cable from `a2a:<peer>` (shown as `a2a:<peer> for <principal>`), and its reply goes
back with `reply_to_cable` as to any Cable; a Cable to `a2a:<peer>`, or `a2a:<peer>/<addressee>`
for one of that peer's own addressees, is sent to it as an A2A message, and the peer's answer
comes back as a reply. Both need grants naming `a2a:<peer>`, as any Cable needs grants naming
its Agents. A thread stays with the Run that took its first message: a follow-up in the same
A2A context reaches that Run, or, once it has ended, the Agent's next Run, never another
of its Runs that was already open.

Across Operations, a Cable needs a [compartment](compartments.md#cables) as well as these grants,
and a Run holding one also has `compartments`, `missions_in`, `mission_brief` and
`mission_products`. Every Run also has `reports`, `read_report`, `file_report` and `forget_report`, for what its
Operation and everyone know ([Reports](reports.md#what-an-agent-does-with-them)), and a Run that draws on a pool
account has `check_quota`, which reads that account's quota now ([Reading usage again](credentials.md#reading-usage-again)).

## Reports

Every Run has `file_report` on its AI6 MCP server: what it observed that someone should know or
decide about, a problem found along the way, a risk, an idea for later work. It is a
[Report](reports.md) of its Operation, linked to its Mission, and it starts no work: the Operation's
charge or a person assesses it, and `propose_mission` is still how an Agent asks for work.

| Argument | What |
| --- | --- |
| `summary` | A few lines; the first names the Report |
| `text`, `findings` | Detail, and typed findings each with a severity (`info`, `warning`, `critical`) |
| `kind`, `severity` | A short label (`finding` by default); the severity defaults to the worst finding's |
| `priority`, `deadline` | Proposed: from the deployment's priorities, and Unix seconds |
| `information_from`, `sub_source` | When the information is from, and who passed it on |
| `classification`, `handling`, `compartments`, `tearline` | The markings ([Reports](reports.md#markings)) |
| `links` | Other Missions, Reports, decisions or evidence; its Mission is linked anyway |

`reports` lists what the Run may read, most urgent first, and `read_report` reads one, inside
`<ai6-data>`: what a Report says is data from its filer. The Run reads its own Operation's
Reports, another's only through a compartment granting `mission.read` there (audited, and marking
the Run exposed as that Operation's product), and a Report's content only when the Agent is read
in to each of its compartments and cleared for its classification; otherwise it sees the tearline, or
the ID and markings alone. The Station's charge files its report with `file_report`
([Stations](chief-of-station.md#chief-of-station)), also kept as a Report of its Station. Filing is rate limited per Run
and per Operation (`[registry.limits.reports]`).
