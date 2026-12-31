---
kind: tradecraft
topics: [loadout, overlay, mcp, sandbox, skill]
summary: What a loadout and an overlay give a Run.
---

# Loadouts and overlays

What a Run is given to work with: its loadout, MCP servers, a sandbox profile and overlays.

## Loadouts are catalog entries the charge assigns

An Agent is the persona; a loadout is the tools. A `[loadout.<id>]` is an entry of a catalog, named
for the kind of work it equips (`review-tools`, `read-only`), with no Agent field, and an Agent
record names no loadout: its servers, sandbox profile, overlays, secrets and `env` are what a Run
handed it gets, whichever Agent runs it. A `loadout` key left in an Agent record by an earlier
version is read and ignored, and no entry applies because it is named for an Agent's codename.

```toml
[role.reviewer]
purpose = "Reads and comments"
policy = "Comment; change nothing."
loadouts = ["read-only", "review-tools"]    # the entries its Agents may be assigned; unset accepts any
```

- **The charge chooses both.** The charge that assigns a Mission picks its Agent and its loadouts
  together: `assess_report` with a `mission` verdict takes `agent` (a codename) and `loadouts` (a
  list of catalog entries, which may be empty). An empty list gives the Run only its harness's own
  tools. A charge's own Runs are handed the environment and the secrets of `[charge.<scope>] loadouts`
  ([Charges](charges.md)).
- **The creator may ask.** Whoever may create the Mission (`mission.create` on its Operation) may
  name entries [open to that Operation](#which-loadouts-a-person-may-name), or any they may read
  (`config.read` on `config:loadout`):
  `POST /v1/user/operations/{operation_id}/missions` takes `loadouts`, and `ai6ctl missions create
  --loadout ID` sends it, once for each entry. It is a request: the brief carries it, and it stands
  when no charge decides. A choice that differs from the request is written on the Mission's
  timeline as `loadouts-assigned`. The Mission keeps the assigned list for every Run, a retry and a
  resume included.
- **A Sleeper may name them.** `loadouts` on a [Sleeper](missions.md#sleepers) is the same request, made
  by a standing order: each brief it queues carries the list, and the Mission and its Run are handed
  them as a person's would be. One check decides it for a person's Mission, the preview
  (`/v1/loadouts/preview`, `ai6ctl loadouts preview`) and a Sleeper's order, when it is authorized, listed,
  run now, and at each window or event: whether the author may read the entries, whether the role
  accepts them, whether the Station's catalog declares and combines them, and what the Agent is
  handed at its clearance and exposure. A window it refuses is not queued; the reason is on the
  timeline as `skipped`.
- **Several loadouts combine in the order listed.** Their MCP servers, overlays, secret references
  and accepted parts are joined, each once, in that order, and their `env` is laid together. Two
  that give one variable different values (in the same Operation, when it is an Operation's) or
  set different sandbox profiles are refused at the assignment, naming both loadouts and the item;
  nothing is merged silently. A name no entry is declared under is refused, never swapped for another.
- **A role restricts.** A role that lists `loadouts` refuses an assignment outside the list, naming
  the role, when the Mission is assigned; the Station checks again when the Run starts.
- **An entry named for an Agent goes into that Agent's open work, once.** A Station that starts
  with an entry whose ID is the codename of an Agent (what an Agent was handed when its Mission
  named none) adds it, after the loadouts they already name, to its queued and claimed briefs, the
  Missions it holds that are not finished and the charges whose `agent` it is; no Agent default is
  set, and the entry stays an entry like any other. A brief or Mission whose loadouts a charge
  assigned (none included) keeps them, a finished Mission is left alone, and the step writes records
  only, so a Run in progress and its leases are untouched. The step runs once: the Registry keeps
  that it ran (the briefs and charges the Stations share once, and each Station's Missions once),
  so work a person creates afterwards with an Agent and no loadouts is never given the entry. A
  charge kept in files by hand is not rewritten. The shared pass reads the catalogs of every
  Station scope before marking that part done, regardless of which Station starts first.
- **A Run records what it was handed.** `loadouts` on a Run record is each entry's `id` and its
  `revision`, a digest of the servers, sandbox profile, accepted parts, overlays, secret names (never
  values) and `env` the Run was given. `ai6ctl missions show` prints a `LOADOUT` line for each beside
  the roster revision, and a later change to an entry does not rewrite it. A harness started again
  records the entries it was handed then.

### Which loadouts a person may name

An entry says what it is for and which Operations it is open to:

```toml
[loadout.review-tools]
description = "Reads the repository and its reviews"
operations = ["guatiao"]        # and the Operations under it; unset opens it to none
mcp = ["files"]
```

Whoever holds `mission.create` on an Operation may name the entries open to it in a Mission they file there,
and may read their IDs and descriptions, nothing of what they hold: `ai6ctl loadouts open --operation ID`, or
`GET /v1/user/operations/{operation_id}/loadouts`. An entry that is not open, and one that names a secret
(itself, or for an overlay it issues), takes `config.read` on `config:loadout` as well; the refusal says which
of the two it is and who can change it. An ID that a Station's scope also declares is open only when each of
its entries is, since which Station takes the Mission is not known when it is filed. Opening an entry is a change
of its record (`config.manage` on `config:loadout`). A Sleeper's order names only what its author may read.

`ai6ctl loadouts list` reads the catalog, including entries in a Station scope. Use
`ai6ctl loadouts show ID` to see its MCP grants, sandbox profile, overlays, secret reference names
and scopes, and where it is used. Open Mission uses are visible to people who may read their
Operation. Quartermaster's **Loadouts** page shows the same information. The Agent hub's
**Loadout and MCP** tab lists the entries chosen for that persona's open charges and Missions,
with links to their catalog pages.

For a proposed Mission assignment, use `ai6ctl loadouts preview --agent A --operation O
--loadout L` (repeat `--loadout` to combine several entries, add `--station S` to use that
Station's catalog and `--exposed` when the work has already read untrusted input). The read-only
preview applies the current clearance and Operation exposure policy to the catalog grants.
It shows server names and tool exclusions, sandbox and overlays, and allowed secret references.
It makes no tool call, leases no secret and does not start a harness. The preview of a charge
reflects its harness and Station tools, which are supplied separately from Mission loadout tools.

## MCP servers and a sandbox profile

For each Mission Run, the handler applies the parts of the loadout's `mcp` and `sandbox` that
the harness supports. The harness enforces those controls.

```toml
[loadout.007]
mcp = ["files"]
sandbox = "tight"

[mcp.files]
command = ["mcp-files", "$WORKTREE/docs"]   # $WORKTREE is the Run's working directory
deny = ["delete"]                            # tools the Run may not call
optional = false                             # true: the Run goes on when the harness does not attach it

[sandbox.tight]
read_write = ["$WORKTREE", "/var/scratch"]   # the only places the Run may write
read_only = ["$WORKTREE/.git"]               # inside those, still not writable
network = []                                 # the hosts it may reach; none is no network
```

- **Servers start where the harness does**, as the Run's own commands, beside AI6's `ai6-cables`
  and `ai6-theater`, whose names a server may not take. A Run working through a Theater's tools
  from the Station (remote-hands mode) is refused a server, and a sandbox profile: the harness
  would start them on the Station, not the Theater.
- **Only Runs that run commands get a loadout's servers and profile**: at `field` and `00`. A
  `desk` Run, and a Run held to reading until its plan passes, run no command, and a server is
  one; the Station logs that it handed them nothing. A review and an assistant take none.
- **A granted server is checked attached when the Run starts.** The handler reads its harness's
  own initialisation report. Claude Code lists each server of `--mcp-config` in `system/init`
  `mcp_servers` with a `status`; one that is absent from the list or not `connected` ends the
  harness before its first model request, and the Run fails with `loadout-server-missing`, naming
  the server and the harness's word for it (`failed`, `needs-auth`, `pending`, ...). Claude Code
  writes nothing, `init` included, until it reads its first message, so the brief is written
  before the report, which still comes before Claude Code's first model request. A server defined with `optional = true`
  does not end the Run: its absence is told as a `loadout-server-optional-missing` event and
  written on the Operation's timeline under that name, never left out silently. An `init` that
  lists no servers at all counts as not reporting them. Codex is handed each server that is not
  `optional` as `required` with a start wait (`mcp_start_wait_ms`, 30000 by default): a server that
  does not come up ends the thread's start, and the Run fails with `loadout-server-missing`.
- **ACP and Antigravity report no per-server status, so the Station asks each server itself**
  before the harness starts, and again before it is started to resume. It starts the server's
  command in the Run's working directory with the environment and secrets the harness gets, sends
  MCP's `initialize`, and stops it. A server that does not answer within `[harness]
  mcp_tools_timeout`, or whose answer lacks a member MCP requires (`protocolVersion`,
  `capabilities`, or `serverInfo` with its `name` and `version`), fails the Mission with
  `loadout-server-missing`, naming the server and why; an `optional` one is written on the
  timeline and the Run goes on. An answer here does not show
  that the harness then attached the server. A harness on another host (a runner, or a remote
  Theater's wrapper) is not asked for: its timeline carries `loadout-server-unverified` for each
  server that is not `optional`.
- A loadout dropped because the Agent's clearance runs no command is written as `loadout-dropped`.
- **A part a handler cannot apply is declared, never guessed.** Each handler answers
  `loadout_support`, per part, with `None` or a reason; the Station refuses a Run whose loadout
  needs a part declared unsupported (the Mission waits, with the reason, until the configuration
  changes), and a handler on a runner refuses it again at its own start.
- **What goes unenforced is accepted by the loadout and reported.** `accept` lists what may go unenforced:
  `mcp_deny_unenforced`, `sandbox_write_unenforced`, `sandbox_network_unenforced`. Each such part
  is logged and recorded on the Operation's timeline
  (`loadout_weakened`) when the Run starts. A server a handler cannot start is never accepted
  away.

| Handler | MCP servers | `deny` | Write limit | Network limit |
| --- | --- | --- | --- | --- |
| `claude` | `--mcp-config` stdio entries, allowed as `mcp__<name>` | `--disallowedTools mcp__<name>__<tool>` | Claude Code's sandbox (`allowWrite`, `denyWrite`) and Edit rules; where it runs (macOS, Linux and WSL2 with `bwrap` and `socat`), and only with the working directory in `read_write`, since its commands may always write there | the sandbox's `allowedDomains`, none for an empty list |
| `codex` | `mcp_servers.<name>` overrides, tools approved | `disabled_tools` | declared unsupported for Mission loadouts | declared unsupported for Mission loadouts |
| `acp` | `session/new` `mcpServers` stdio entries | declared unsupported: ACP cannot deny a tool | declared unsupported: the agent applies its own sandbox | declared unsupported |
| `antigravity` | stdio entries in the Run's `mcp_config.json` | `mcp(<server>/<tool>)` permission rules | declared unsupported | declared unsupported |

- **`deny` holds the model's tool list, not the server.** A Run that can run commands (a field Run's shell) can start the same server's command itself and call the denied tool, so `deny` is no boundary against it. What holds it is the sandbox profile, or a server that checks a credential of its own.

- **Codex and escalation.** Codex runs a command or file change a person approves outside its
  sandbox, so the Codex handler's `escalation_under_sandbox` decides what an approval request of a
  Run whose loadout sets a sandbox gets: `refuse` (the default) declines it before green ink is asked
  and records `codex.escalation_declined` on the Run's timeline, naming the command; `allow` asks
  green ink as it does without a sandbox, and what green ink approves runs outside the sandbox. The
  default policy reports `allow` as outside the profile. Measured on Codex 0.164.0 (below).

The following measurements used real CLIs on FedoraLinux-44 (WSL2, ARM64), a throwaway Station,
scripted loopback model APIs and a stdio MCP server. Both tools were requested. The server recorded
the permitted call and received no call for the denied tool.

| Harness | Version | Command write outside `read_write` | MCP tool in `deny` | HTTP fetch to a host outside the allowlist |
| --- | --- | --- | --- | --- |
| Claude Code | 2.1.335 | Refused with a read-only filesystem error. The working-directory write succeeded. | Refused with “No such tool available.” | Refused with HTTP 403 and a sandbox allowlist message. The allowed-host request reached the same test listener. |
| Codex | 0.173.0 | The baseline command succeeded after green ink approval. AI6 now declares the loadout write limit unsupported. | Refused as an unsupported call. | The baseline host-list request was refused at launch. The fetch reached the listener in a comparison Run with an empty network list. AI6 now declares both loadout network controls unsupported. |
| Antigravity CLI | 1.4.12 | Declared unsupported at launch. The command wrote the file when the loadout accepted the unsupported sandbox controls. | Refused by the named MCP permission rule. | Declared unsupported at launch. The request reached the listener when the loadout accepted the unsupported sandbox controls. |

The Theater's own sandbox (the container profile) is not driven by a loadout.

## Overlays

An overlay is a directory of what an Agent works with: rules, context, skills, knowledge files,
programs and environment. A loadout issues overlays to its Agent, and an Operation adds its own,
since which standards apply belongs to the project. The format is the
[Agent Overlay Spec](https://boriken-dev.github.io/agent-overlay-spec/) (AOS), edition
`0.1.0-draft`: a tree with an optional manifest, `overlay.cfg` or `OVERLAY.md`. Reading, validating,
composing and the tree digest are the shared `coqui-aos` crate's.

A Station fetches each overlay to a store keyed by its digest, verifies it at every Run start,
and gives the Run a read-only copy outside its working directory, so no commit can hold it.

```toml
# a document for `ai6ctl apply` (the loadout families)
[overlay.engineering]
source = "https://github.com/example/agents.git@4b825dc642cb6eb9a060e54bf8d69288fbee4904#overlays/engineering"
pin = "sha256:5d0c..."                     # what `ai6 overlay pin DIR` prints
secrets = ["agents-deploy-key"]            # [secret.<name>] names a private source is fetched with
private = true                             # its text stays off routes whose source trains on input

[overlay.rust]
path = "/srv/overlays/rust"                # a directory on the Station
pin = "sha256:9a41..."

[loadout.007]
overlays = ["engineering"]

# a document for `ai6ctl apply` (the operation family)
[operation.G]
overlays = ["rust"]
```

- **`[overlay.<name>]`** names exactly one of `source`, in AOS's
  `[git+]<location>[@<ref>][#<path>]` form, or `path`, and the `pin` its files must have. The
  name is the overlay's identity, compared in lower case with `_` and `.` as `-`: `Team_Review`
  and `team-review` are one overlay, and two records naming it are refused. `default`,
  `overlay`, `system`, `user`, `project`, `project-root` and Windows device names are refused.
- **`private`** marks an overlay whose text must not reach a route that trains on its input
  (`trains_on_input`, [Routes](credentials.md#routes)); an overlay fetched with `secrets` counts as private too.
  A Run that carries a private overlay, one an overlay it names `requires` among them, is never
  placed on such a route.
- **`overlays`** on a loadout and on an Operation name records by identity, each once. A
  loadout's must name records its document defines.
- **Order.** A Run gets the loadout's list, then the Operation's. Each overlay's `requires`
  is resolved first and each overlay is issued once; they then contribute in AOS composition
  order, ascending `(priority, name, identity)`, so the overlay with the higher `priority` wins
  a conflict. An Operation's list only adds: no name takes away what the loadout issues.
- **Refusals.** A name that is no overlay name or that no record defines, a `requires` no record
  offers, and a cycle (`a -> b -> a`) each refuse the Run, naming the overlay: a Run is
  never given part of what it was meant to have.
- **The pin** is the AOS tree digest: one line per file, `path NUL sha256:<hex> LF`, sorted by
  path bytes, hashed with SHA-256, over the bytes as published. `.git`, `node_modules`,
  `__pycache__`, the other excluded names and `.pyc` files are not part of it; a link, a
  special file, a name a platform would alias and two paths equal under ASCII case make the
  tree unreadable. A changed, added or renamed file changes it. A mismatch refuses and nothing
  overrides it: to accept other bytes, change the pin. An overlay with no pin is refused unless
  the `station` record's `[overlays] unpinned = true`, reported as `unpinned` for
  each such overlay every time it is issued.
- **`OVERLAY.md`.** When there is no `overlay.cfg`, the manifest is the front matter of `OVERLAY.md`
  (YAML unless a `#!` format line names another format) and its body is the overlay's context. An
  overlay with both files is refused (`two-manifests`).
- **Hooks.** An overlay's hooks (a `[hooks]` table, or a `hook.<ext>` script at the root;
  `spec/v0/hooks.md`) run through **Claude Code** on the Station's own host, and through no other
  handler yet: a Run through another handler, or whose harness is not on the Station's host, is
  refused when an overlay declares any, naming the table or the file, rather than run without the
  checks its author wrote.
  - *Off until allowed.* A hook runs only when the overlay's record allows hooks at the digest the
    overlay has (`hooks = "sha256:..."` in `[overlay.<name>]`, the same text `ai6 overlay pin`
    prints). At any other digest they are off and each is reported as `hook-not-allowed`. An
    overlay with a guard (`on_failure = "refuse"`) whose hooks are off is not issued: its Run
    waits, since it would run without the guard.
  - *Events.* Claude Code fires `session-start`, `session-end`, `prompt` (`UserPromptSubmit`),
    `turn-end` (`Stop`), `pre-tool` and `post-tool`. `cd`, `pre-compact` and `pre-env` are not
    fired: each overlay that has one is reported as `hook-unsupported`, and a guard on one, or on
    an event whose refusal Claude Code cannot enforce (only `prompt` and `pre-tool` can be), refuses
    the Run, since it would fail open. A Run that may not run commands runs no hook.
  - *How.* Each event is one hook entry in the Run's `--settings` running `ai6 overlay-hook` with
    that event's hooks, beside the green ink gate. It tells each hook the payload of the
    specification (`harness` is `claude-code`; `session` is the Station's own name for the Run, never
    Claude Code's; a tool's kind is ACP's: `Bash` is `execute`, `Edit` is `edit`, and a tool it
    does not know, an MCP server's included, is `other` and so runs every `pre-tool` hook). The hook
    runs in the Run's working directory, outside the harness's sandbox, with the Run's environment
    but for `CLAUDE_CONFIG_DIR` and `CODEX_HOME`, and with `AOS_OVERLAY_ROOT`, `AOS_OVERLAY_NAME`,
    `AOS_OVERLAY_STATE` and `AOS_HOOK_EVENT`.
  - *Answers.* A `pre-tool` `deny` stops the call and an `ask` asks the person; the tightest answer
    among the overlays' hooks and the green ink gate wins (a deny beats an ask). A `prompt`
    `block` stops the prompt. `context` reaches the agent from `session-start`, `prompt`,
    `pre-tool` and `post-tool`. **An `allow` is never passed on**, and neither is the `input` it
    carries or an `env` output: Claude Code would take an allow as leave to skip its permission
    rules and the gate, so each is reported as `hook-not-applied` on the command's standard error.
    A failed hook (it did not start, ran past its timeout, exited non-zero or wrote output the
    event does not read) is reported as `hook-failed`; a guard's failure denies.
- **`ai6 overlay pin DIR`** reads an overlay as a Station does, running nothing: it prints each
  file with its SHA-256 and the `pin`. It exits non-zero, printing no pin, when the manifest
  does not read or validate against the files, or a skill fails the `SKILL.md` checks. Problems
  under `about`, which is informational, are printed and do not stop it. `ai6 assistant
  pin-skill` is gone: Moneypenny's skills come from overlays ([her skills](assistant.md#her-skills)).

### What an overlay holds

Files in conventional places take effect without a manifest, each turned off by a `[defaults]`
key set to `false`:

| Key | Default |
| --- | --- |
| `bin` | `bin/` prepended to `PATH` |
| `lib` | `lib/python/` prepended to `PYTHONPATH`, `lib/node/` to `NODE_PATH`; a bare `lib/` means nothing |
| `env` | the root file `env`, read as dotenv: literal text with `${NAME}` substitution, never run |
| `env_scripts` | one root `env.<ext>`: `.py`, `.js`, `.mjs`, `.cjs`, `.ps1` on Windows, `.bash`, `.sh` elsewhere, the first present whose interpreter is found |
| `setup` | one root `setup.<ext>`, chosen the same way, taken to need the network |
| `deps` | `lib/python/requirements.txt` and `lib/node/package.json` |
| `context` | the root `CONTEXT.md` |
| `skills` | every `skills/<name>/SKILL.md` |
| `rules` | every `rules/<name>.md` directly in `rules/` |

What a manifest declares adds to these, and an entry naming a default's file or directory
replaces that default. Every skill an overlay offers passes the checks Moneypenny's catalog
applies to `SKILL.md`: front matter naming the skill with a description, and no key that grants
tools or injected command.

- **Reported.** A default env script or setup that runs, a setup with the network, a
  dependency file installed (`deps-network`) or not locked (`unlocked-dependencies`), a secret
  read, a sensitive variable set and the others AOS lists are computed for each overlay, with the
  overlay and the variable or path, never a value.
- **Secrets** reach an overlay only by reference (`{ secret = "name" }` or
  `{ provider = "env", key = "VAR" }` in `env` or an `aos` env file, never in dotenv), and only
  when granted to that overlay; a placeholder never reads a secret.

### Knowledge

An overlay's `kb/`, `flows/`, `references/` and `rules/` files, `CONTEXT.md` and the files its manifest
names are its knowledge. A Run whose overlays serve any has three more tools beside `reports`:

- `kb_list` lists the files, by overlay, with their sizes and lines.
- `kb_read` reads one by its path, by lines when it is long. A file whose first line names a template
  format (`#!envsubst`, `#!mustache`, or `aos`, the default, with `@path` includes and `${NAME}`) is rendered for
  the call by [coqui-aos](https://boriken-dev.github.io/agent-overlay-spec/), never by AI6; one that
  names `#!raw` or `#!markdown` is read as written.
- `kb_search` finds the files that hold the words, best first, ranked as the Report search ranks Reports.

What they may read and how much is bounded by the `knowledge_*` settings of
`[overlays]` of the `station` record ([Configuration](records.md#station-runtime-limits)) (`knowledge_file_bytes`, `knowledge_read_bytes`,
`knowledge_rendered_bytes`, `knowledge_query_characters`, `knowledge_top`, `knowledge_context_bytes`,
`knowledge_context_depth` and `knowledge_include_depth`).

### What a Run gets

- **The root.** `<NAME>_OVERLAY_ROOT` for each overlay, its identity in upper case with `-` as `_`,
  and `<NAME>_OVERLAY_STATE`. A root is read-only: `0555` and `0444`, with `0555` on a file under
  `bin/` or opening with `#!`, or on Windows an inherited deny on writing, adding and deleting. A
  process running as the same user can take that off, so what stops it is the check at the next
  start. A limited Windows token is stopped by that deny; an elevated one gets past it for a delete, a
  new directory and whatever asks to back up (Git Bash wrote a new file through one), and root gets past
  file modes. Each is reported as `read-only-not-enforced`.
- **The session variables** of the Agent Overlay Specification, in the base environment the overlays are applied
  to, so an overlay written once adapts to the harness: `AGENTS_HOST` (`ai6`), `AGENTS_HARNESS` and `AGENT` (the
  harness id of the table below), `AGENTS_VENDOR` (`anthropic` for Claude Code, `openai` for Codex, `google` for
  Antigravity; none for `acp`), `AGENTS_MODEL` (the route's model) and `AGENTS_PROJECT_ROOT` (the Run's working
  directory). The Run's pool account adds `AGENTS_ACCOUNT` (its name in the pool), `AGENTS_ACCOUNT_KIND`
  (`subscription`, `api-key` or `gateway`) and `AGENTS_ACCOUNT_PROVIDER` once it is leased, so the harness and its commands see them and
  an overlay's setup does not. A variable whose value is not known is not set, never empty, and one the Agent's `env`, a
  route or an overlay already set is kept. A charge's turn and an assistant conversation get them too. None holds a credential.
- **`bin/`** first on `PATH`, `lib/python/` on `PYTHONPATH` and `lib/node/` on `NODE_PATH`, with the
  rest of the overlay's `env` and `env_files`, in the order of application. An Agent with no `PATH`
  keeps where a process given none looks; on a Theater, the login `PATH`. An overlay may not set a
  variable starting `AI6_`: that refuses the Run.
- **The text.** Rules, routing and context in the initial context, each file marked, in composition
  order, the whole no more than `[overlays] context_bytes`: past it the Run is refused, naming the
  setting, rather than its text cut.
- **Skills**, loaded natively where the harness loads them, and otherwise named by a routing line
  (`Skill <name> (overlay <overlay>): ... Read <root>/skills/<name>/SKILL.md`). Two overlays offering a
  skill of one name, without regard to case: the later in composition order is delivered and
  `skill-collision` is reported. `[harness.<id>] skills = false` in the manifest makes the routing
  line the delivery for that harness, `context` adds files for it alone, and no other key of the table
  applies. While an `OVERLAY.md` body is the context, a root `CONTEXT.md` is left out wherever it is
  named (a harness's `context` included) and the delivery reports `context-ignored` naming it; the
  overlay stays usable.
- **A `desk` Run** gets the root and the text, and no `bin/`, `lib/` or anything run for it. The
  same goes for a Run held to reading until its plan passes.

| Handler | Harness id | Skills | Checked with |
| --- | --- | --- | --- |
| `claude` | `claude-code` | Native: `--plugin-dir` of a plugin the Station lays out, `Skill` offered | Claude Code 2.1.318 |
| `codex` | `codex` | Routing line: Codex takes no root of skills but its home and the project. At `desk` it has no tool that reads a file, so there it cannot open what the line names | Codex 0.164.0 |
| `acp` | `acp` | Routing line, in the first prompt | Grok 1.0.70 |
| `antigravity` | `antigravity` | Native: a workspace of the Run's own holding the skills; each root may be read | agy 1.4.12 on Linux |

**A resumed Run** is given its overlays again, checked again. If its digests differ from those it
started with (a changed pin), it gets the new ones, and the timeline says so (`overlay`, `changed`).
One taken up as it runs, on its runner, keeps what it has.

**A tree that changed** refuses the start, naming the directory, on the Station as on a Theater, and
the Mission waits with the reason. Nothing fetches over it: remove the directory and the next start
fetches it again. Reading a plain URL as a source is not implemented; name a Git repository or a
directory. A Git source's bytes are its blobs, with no checkout filter. `secrets` on an
`[overlay.<name>]` names the secret a private HTTPS source is fetched with, in the environment of that
one `git`.

### Distributing helper tools

A helper program, an interpreter or a script every Mission needs is an overlay with the program under
`bin/`, pinned, and named by the loadout or the Operation: each Station fetches it from its Git source
or directory, verifies the tree digest, and gives each Run a read-only copy with `bin/` first on its
`PATH`. The store is `overlays/` under the Station's own state directory, never the install directory,
so a release install leaves it, and a Station that already holds a pin fetches nothing. To change a
tool, publish the new tree and change the pin; every Station follows at its next Run, and a Run
that is resumed with a changed pin says so on its timeline. `examples/config/loadouts.toml` is a
complete one.

A value of a loadout's, an Agent's or a start request's `env` may write `${overlay.<name>}`, which
is replaced by the directory that overlay is issued in on the Run's site, for a program that is not
looked up on `PATH` (`TEAM_HELPER = "${overlay.team-tools}/bin/team-helper"`). Only an overlay the Run is issued
can be named, compared by identity as everywhere; naming another, or leaving the `${overlay.` open, refuses the Run
with the variable and the overlay named. The overlay's own `<NAME>_OVERLAY_ROOT` is set too.

### Code in an overlay

Code needs what runs it where the Run runs. Text does not: an overlay with only text goes anywhere.

- **What is looked for.** On a Run that may run commands, a Station looks on the Agent's `PATH`
  (the login `PATH` when it names none) at most once per `[scheduler] check_in`, for each interpreter
  and command the overlay's manifest and files call for: Python (`python3`, or `python`, answering
  `Python 3`) for `lib/python/`, `cmds/` or a requirements file, what a setup or env script names, and
  `npm` for a `package.json`. A Theater lacking one is passed over: the Mission waits, and says what
  is missing and which overlay needs it, until it is there.
- **Dependencies** go into an environment of each overlay's own, keyed by its digest, whatever
  `environment` the overlay chooses, so a pin covers exactly the packages its Runs get. AOS
  allows a consumer this policy, and it is not reported, since it shares less. It is built before
  the harness starts, outside its sandbox, and is read-only after. A file with an option in it, a
  direct URL, or only some requirements hashed is refused. `deps-network` is reported for each
  install, and `unlocked-dependencies` for a file not locked. npm runs no package's install scripts.
- **Setup** runs in its phases: `install` for an overlay with no record on a Theater, `sync` for a
  digest other than the recorded one, nothing for the recorded one. The record is kept per Theater, on
  the Station, and a Theater that lost the environment or state it speaks of starts again from
  `install`. A digest whose preparation failed is not issued, and the Mission fails with the step, its
  exit status and its last line of standard error. A step runs in a process group of its own with its
  timeout (on Windows, its process tree at the timeout), its environment the Agent's path and locale
  variables and its own overlay's, never a credential. A Station cannot deny it the network, so
  `network-not-enforced` is reported for a setup that declares none.
- **The state directory** is per overlay identity and Theater, kept across digests, emptied before
  `install`, and read-only to the Run.
- **Env scripts** run at each start, outside the Run, and what they print joins the environment;
  `env-script` is reported each time.
- **`AGENTS_PYTHON`** names the interpreter found, for an overlay with Python code.
- **`cmds/`** runs under `dotagents`: `[overlays] dotagents_pyz` names the `dotagents.pyz` on the
  Station and `dotagents_pin` its SHA-256. A Run then has `dotagents` on `PATH`, `AGENTS_CMDS_PATH`
  naming each overlay's `cmds/`, and an empty `AGENTS_HOME` of its own, removed with its Mission. An
  overlay with `cmds/` and no such setting is refused, naming it.

### What a Station holds, and an MCP server's tools

A Station reports at each check-in what its overlay store holds of the overlays its catalog names:
for each pinned `[overlay.<name>]` whose tree is in the store and still has its digest, the digest,
the skills, and whether it has a `bin/` or Python (`lib/python/`, `cmds/` or `setup.py`). Nothing is
fetched to make the report, an overlay without a pin is not in it, and no path or secret is.
`GET /v1/user/overlays` (needs `config.read` on `config:overlay`) lists it by Station, and
`ai6ctl overlays list|show NAME` and Outer Office's Quartermaster section read it beside the
records.

Whether an `[mcp.<name>]` server works, and what it offers an Agent, can be asked before a Mission
finds out. `POST /v1/user/mcp/{name}/tools` (needs `config.read` on `config:mcp`; audited as
`mcp.tools`; the body may name one Station as `{"station_id": ID}`) waits until a Station takes the
request. The Station starts the server's `command` with the private environment a model look gets
(never its own), leases the secrets of the loadouts that issue the server for this listing alone
(a secret that waits on green ink is left out) and revokes them after, speaks MCP over the server's
standard input and output (`initialize`, then `tools/list` for every page), and stops the server.
The answer is `{server, station_id, at, server_info, tools: [{name, description, input_schema}],
error}`; a server that cannot be started, refuses, stops or does not answer is the `error`, in its
own words where it gave any (the end of its error output is included). Every leased value and
anything shaped like a credential is replaced in the answer. What a server says is its author's
text and is shown as data, never rendered. `[harness] mcp_tools_timeout` (20 seconds; `none` waits
as long as the server runs) bounds the listing, and `[harness] mcp_tools_bytes` (4 MiB) each line
the server sends and the listing together; each refusal names its setting. A Station that has no
such server answers so; `404` means no `[mcp.<name>]` is configured, `504` that no Station answered
within `[assistant.gateway] source_wait`. `ai6ctl mcp tools NAME [--station ID]` prints the answer.
