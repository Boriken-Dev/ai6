---
kind: tradecraft
topics: [tools, permission, claude, codex, antigravity, prompt cache]
summary: The tools each harness may call in a Run, and the prompt cache.
---

# What a Run may call

The tools a Run's harness may use, for Claude Code, Antigravity and Codex, and how long the
model's prompt cache is asked to last.

## The prompt cache of a Run

A Run asks its harness for a prompt cache lifetime, chosen by its kind from the `cache` record (see
[Records and limits](records.md#the-prompt-cache-the-cache-record)): a Mission, a Sleeper window and a review `short`, a charge by
its wake interval, Moneypenny `long`. `AgentStart::cache_lifetime` and `AgentResume::cache_lifetime`
carry it (coqui-acp's `CacheLifetime`: `default`, `off`, `short`, `long`) to the handler, and a field
runner gets it in the launch's `_meta`.

- **Claude Code** gets `CLAUDE_CODE_PROMPT_CACHE_TTL` and `CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL` set to
  `5m` for `short` and `1h` for `long`, and `DISABLE_PROMPT_CACHING=1` for `off`; `default` sets
  nothing. A value the Agent's `env` holds is kept.
- **Codex 0.166** has no control for a cache lifetime. Its handler ignores the hint.
- A handler that has no control for it ignores it: the hint narrows nothing a Run may do.

Measured on Claude Code 2.1.332, `claude-haiku-5-5`, subscription login: a Mission's launch with
`short` wrote only `ephemeral_5m_input_tokens`, Moneypenny's with `long` only
`ephemeral_1h_input_tokens`, and a Mission launched again after six minutes wrote its prefix again.

## What a Claude Code Mission may call

A Mission on the `claude` handler runs under `--permission-mode dontAsk`: a call no rule allows
is refused, with no prompt that nobody is there to answer. Claude Code is offered only the tools
in the first two rows (`--tools`), so anything else is not there to call.

| | By default |
| --- | --- |
| Allowed | Reading and searching: `Read`, `Glob`, `Grep`, anywhere the Station's user can read at `field` and `00` (a command does too). At `desk`, and for a Run held to reading until its plan passes, under the working directory only (`Read(/**)`), on a remote-hands Theater too (`fs_read` and `fs_list`); neither loads a settings file of the Station user (`--setting-sources=`, and `project` at `desk` when the Operation allows project settings), so the user's own `permissions.allow` cannot widen them |
| Allowed | Editing inside the working directory: `Edit`, `Write`, `NotebookEdit`, by the one rule `Edit(/**)`; `.git` and `.claude` stay refused to these tools. A checklist: `TodoWrite` and the `Task` tools that replace it. AI6's own MCP servers. At `field` and `00` clearance, commands: `Bash`, `PowerShell` |
| Not allowed | `WebFetch` and `WebSearch` unless the Operation's `web` offers them ([Web tools](#web-tools-of-a-mission)), `Agent` sub-agents, skills, any other MCP server, every other built-in tool, and writing outside the working directory through the file tools. At `desk` clearance, or a clearance the handler does not know, `Bash` and `PowerShell` too |

A Run that holds the Cable tools is also offered `ToolSearch`, which makes Claude Code defer every MCP tool and the
`Task` and `NotebookEdit` tools: the model sees their names and loads a definition when it searches for it, so a
field Run's first request carries 16.5k tokens, not 29.4k (Claude Code 2.1.330, Haiku 5.5). The allow rules
are unchanged, so a deferred `mcp__ai6-cables` tool is called under the same rule. A Run in remote-hands mode keeps the
Theater's tools loaded, and an Agent whose `denied_tools` names `ToolSearch` keeps everything loaded.

What AI6 tells a Run itself is ordered for a cache: first what is the same for every Run of the Agent and role (the Cable
instructions, the Agent's context, its role's purpose and policy, the Theater's instructions, the overlays' rules), then
the routing lines for the skills the harness does not load, then the Run's own part (a plan-stage notice, a hand-off, the
start request's context, the briefing, a notice of what was withheld, the history a started Run replays, what a Sleeper's
window gained). The Cable instructions name only the tool groups the Run has: the issue tools while the Mission is
linked to an issue, the compartment tools while it holds a compartment, `propose_mission` for a `00` Agent, the green ink tools
for any Run but a charge's.

`PowerShell` is allowed but only there when Claude Code has it on: set
`CLAUDE_CODE_USE_POWERSHELL_TOOL=1` in the Agent's `env`. [Green ink](missions.md#green-ink) stays
the check on commands: its hook decides each `Bash` and `PowerShell` call of a gated Run, under
the same list. In remote-hands mode Claude's own file tools are neither offered nor
allowed, whatever the settings say, so that nothing lands on the Station, and its shell is the take-over's: a
hook of a plugin the Station writes runs each command on the Theater (without the plugin the shell is off too). The
Run's first message waits until that hook reports that Claude Code started with it, within `[theater_tools]
take_over_wait`; past that the Run does not start, and it never goes on with the shell on the Station. At
`desk` it is also denied `exec`, a command, and the Theater's writing tools (`fs_write`, `edit`, `apply_patch`),
which take any path on the Theater, so it reads the Theater with `fs_read` and `fs_list`, which are judged on the path after its links: a link under the working directory that leads out of it (or one the Theater cannot be asked about) is refused, and one that stays inside is read. The Run cannot make a link, so the check and the read are one step for it; another writer on the Theater could swap one in between, which only the environment opening the file beneath the directory closes. Answer-only Runs and
[Moneypenny](assistant.md) have lists of their own, which this does not change.

**What this does not give.** `Bash` runs as the Theater's OS user. On a local Theater that is the
Station's user, so a command reaches whatever the Station can, inside the working directory or
not, and a harness can read its own environment, the model credential among them. A deny rule
matches the command Claude writes, not the program it runs. Where that matters, isolate the work
with a [container Theater](theaters.md); no list of tools does it.

### Web tools of a Mission

A Mission's Run has no web tools by default. An Operation's `web` gives it some, and it is the same
policy on every handler:

```toml
[operation.G]
web = "limited"                                    # denied (the default), limited or open
web_hosts = ["docs.example.com", "*.example.org"]  # the hosts a limited web reaches
web_denied = ["loopback", "link-local", "metadata", "private"]  # the default
```

| `web` | Claude Code | Codex |
| --- | --- | --- |
| `denied` | no `WebFetch` or `WebSearch` (`No such tool available`) | `web_search="disabled"` |
| `limited` | `WebFetch` to `web_hosts` only, behind the `assistant web-gate` hook; no `WebSearch`, since a search takes no host list | `web_search="disabled"`, since Codex's search cannot be limited to hosts |
| `open` | `WebFetch(domain:*)` and `WebSearch`, behind the hook | `web_search="live"` |

A `desk` Run (or one at a clearance the handler does not know) has no web tool on either handler,
whatever the policy: it reads and reports.

**What keeps a fetch to the policy.** `web_denied` defaults to the loopback, link-local, metadata
(cloud instance metadata services) and private networks. Two checks hold a `WebFetch` to it and to
`web_hosts`:

- **The Run's web proxy** (the boundary), for a `claude` Run whose harness runs on the Station's
  host. The Station starts a loopback proxy for the Run and puts it in the Run's environment
  (`HTTP_PROXY` and `HTTPS_PROXY` with a token of the Run's in the URL, `NO_PROXY` empty); Claude
  Code sends each `WebFetch`, and each redirect it follows, through it as a request of its own
  (measured with Claude Code 2.1.335, `crates/providers/agents/claude/AGENTS.md`, "Web egress").
  The proxy resolves the host itself, refuses with `403` naming the host, the address and the
  `web_denied` entry when the host is not on `web_hosts` (`limited`) or any address it resolves to
  is denied, connects, and checks the address the connection reached before it relays a byte. So a
  name that changes its address between a check and the fetch, and a redirect to a denied address,
  are refused. A request without the Run's token is `407`. A redirect to another host is not
  followed by `WebFetch`: the model fetches that URL as a new request, which is checked again.
  The harness's own traffic goes through the proxy too, so its own hosts pass unchecked:
  `harness_hosts` (by default `api.anthropic.com` and `platform.claude.com`, the host Claude Code
  2.1.335 asked to refresh an expired login) and the endpoints the Station itself puts in the Run's
  environment (the model's base URL, the Cable and Theater tool endpoints). A URL in an Agent's own
  environment is not one of them. The Mission's timeline lists each host passed unchecked when the
  Run starts, and records a refused request (at most one entry and one `web.refused` audit record
  in `refusal_report_every`, counting the others). A tunnel (`CONNECT`) reaches ports 443 and 80
  unless `connect_ports` says otherwise, and ends after `tunnel_idle` with no byte or `tunnel_total`
  in all; the Station holds `station_connections` connections and `lookups` name lookups (each
  `lookup_timeout`) across its Runs. The `station` record's `[web_proxy]` table sets all of these,
  and the handlers that use the proxy ([configuration](records.md#station-runtime-limits)). The Run's own `--settings`
  carries the proxy in its `env`, so a user's or a project's settings `env` (`NO_PROXY=*`, another
  proxy) cannot route around it (measured with Claude Code 2.1.335: a settings `env` of
  `NO_PROXY=*` took `WebFetch` and the shell's variables off the proxy until the Run's own
  `--settings` named it).
- **The `assistant web-gate` hook**, which runs before each `WebFetch` and refuses early, in words
  the model reads. It refuses a host that is not on `web_hosts` and a host that names, or resolves
  to, an address of `web_denied`. It checks the name's addresses before the fetch and the fetch
  resolves the name again, and it does not see a redirect, so on its own it is a best-effort check
  and not a boundary. A listed host that does not resolve at the check is refused. It is installed
  whenever `WebFetch` is offered, also when an Agent's own `allowed_tools` rule offers it (to
  `web_hosts` when `web` is `limited`, to any host but `web_denied` otherwise). Under a locked
  `web` its program is always the executable hosting the handler, whatever `AI6_GREEN_INK_GATE`
  says for the Agent.

The hook is the only check, so `web_denied` is best effort there, for a Run whose harness is not on
the Station's host (a field runner's Theater, a harness under the detached wrapper: a loopback
proxy is out of its reach), for a handler not named in `[web_proxy] handlers`, and for Codex, which
has no `WebFetch` and whose `web_search` (offered only at `open`) is not sent through the proxy,
since no request of it was measured to leave the Station's host that way.

**The proxy also holds the Run's commands.** The proxy variables are in the environment of the whole
harness, so the Run's shell commands and the stdio MCP servers it starts inherit them (measured: a
`Bash` call sees `HTTPS_PROXY` with the Run's token and an empty `NO_PROXY`). That is intended:
a command that honours the variables (`curl`, `pip`, `npm`, `git` over https) is held to the same
`web_hosts` and `web_denied` as `WebFetch`. Under `limited`, a package mirror or a Git host a Run's
commands need must be listed in `web_hosts`; under `open`, a private mirror is refused unless it is
taken out of `web_denied` (and the Operation is then reported against the profile it is held to). A command that
ignores the variables (a raw socket, `--noproxy`, `ssh`) is not held: the proxy is not a network
sandbox, and the Theater's network or the loadout's `allowedDomains` are what limit those. **A Run
whose `web` is `denied` gets no proxy, so its commands are not restricted by this proxy at all.**

`WebFetch` and the hook's name resolution run where the harness runs: on the Station, or, under
the field runner (`ai6 runner`), on the Theater's host, so a Run on a remote Theater reaches the
web from there. The Run's shell reaches what the Theater's network allows, as before, and a
Station tool proxied over the transport is not offered. `limited` with no host is `denied`.
`limited`, `open` and an emptied or shortened `web_denied` are each reported in the
Operation's settings notices, and a Run that starts at `open` says so on its Mission's timeline. A
child that leaves out an entry its parent's `web_denied` has is reported against the parent's list.

A locked ancestor's `web` (`locked = ["web"]`) is a ceiling: a child may set it tighter (`denied`
under `limited`, fewer hosts, each within the ancestor's hosts), never more than theirs, and its
`web_denied` must hold every entry of the ancestor's; the roster is refused otherwise. The lock
binds the Operations under the one that locks, not the Operation itself: its own Agents' rules are
not clamped by its own lock. A Mission's brief may narrow `web` too, with `"web": {"policy":
"limited", "hosts": [...]}` in its record, and never widen it: a brief that asks for more, or names
a host that is not a host name or `*.name`, runs at the Operation's value, and its timeline
records the reason (a brief the Registry cannot read is logged and leaves the Operation's value
too). The value is read again at every start and resume, so a change applies to the next Run. A
trial has no web tool whatever the Operation says. On the `claude` handler, a rule of the Agent's
`allowed_tools` for `WebFetch` or `WebSearch` is lifted, and reported, in an Operation that is
not under a lock; under a locked ancestor, a rule that reaches further than the ceiling is dropped
and the handler logs it.

An Agent's `handler_settings` change the list. They take `allowed_tools` and `denied_tools` and nothing
else: `executable`, the program a Station runs, is the Station's, set in the `station` record's
`[providers.claude]`, and an Agent that names it is refused:

```toml
[agent.007.handler_settings]
allowed_tools = ["WebFetch(domain:docs.example.com)", "mcp__docs"]
denied_tools = ["Bash(git push *)"]
```

Each entry is a [Claude Code permission
rule](https://code.claude.com/docs/en/permissions#permission-rule-syntax). A rule in `allowed_tools`
offers its tool and lifts that tool's default denial, and a deny rule beats an allow rule: that is
how a `desk` Agent is given a command, `allowed_tools = ["Bash(git status)"]` or all of `Bash`. Each
allowed rule beyond the default list is reported, and so is a rule for what `desk` keeps out,
however the Agent is configured, since any Agent can come to work at `desk`, and so is a bare `Read`,
`Glob` or `Grep`, which lifts the rooting of a desk Run's reads at the working directory. The policy
in force judges them at its `allowed_tools` rule, and a field runner hosting the handler logs
`allowed_tools adds …`, naming the Agent, at each launch. Three things
the rules do not say for themselves: a bare `Write` or `Edit` reaches outside the working
directory; with any `WebFetch` rule, Claude Code also fetches its own pre-approved documentation
sites; and on Windows with Git Bash any deny rule on `Bash` turns `PowerShell` off unless
`CLAUDE_CODE_USE_POWERSHELL_TOOL=1` is set
([tools reference](https://code.claude.com/docs/en/tools-reference#bash-deny-rules-also-turn-off-the-powershell-tool)).
With an Operation's project settings loaded, their allow rules count too, but neither they nor the
user's settings can lift these deny rules or offer a tool `--tools` leaves out.

A turn that had calls refused by these rules can still end in success: the Agent may have worked
around them, or given up. So it is reported on the Mission whatever its state: a `denied` event
naming the tools, the Mission's `denied_tools` until it works again, the reason
`permission-denied` on its end on the board (`/v1/board`, Outer Office's Mission page), and, unless
the Operation's cover hides it, a line in the report on its source issue. A log line on the Station
says the same. A command the green ink gate held is listed too, since the harness refuses it the
same way; a resume clears the list, so a held command that later ran is not in the report.

A Mission whose Run the Station took up again after a restart (or another Station adopted) and that
would finish done with one of `[denials] core_tools` refused is failed instead, with that said: a
harness that lost its Station refuses every shell call, and finishing "done" with Read and Bash
refused hides it. The list defaults to `Bash`, `PowerShell`, `Read`, `Edit` and `Write`; an empty list
turns the check off.

## What an Antigravity CLI Mission may call

The `antigravity` handler holds a Run to a list the same way, with agy's own means, measured on
agy 1.4.12 on x86-64 Linux. agy is closed source and updates itself, so the handler turns its updater
off during a Run (`auto_update = true` in `handler_settings` lets it run), and its crate's
`AGENTS.md` says what a new version could break. `HOME` in the Agent's `env` is where its login is.

| | By default |
| --- | --- |
| Offered and allowed | `read_file`, `grep_search`, `find_by_name`, `list_dir` in the working directory. `write_file` and `edit_file` inside it, by the one rule `write_file(<working directory>)`; `.git`, `.agents` and `.agent` stay refused to them. AI6's own MCP servers. At `field` and `00` clearance, `run_command` |
| Not offered | `search_web`, which no rule gates, sub-agents, `schedule`, `send_message` and every other built-in tool. At `desk` clearance, or one the handler does not know, `run_command`, and `command(*)` is denied by rule too |

Each launch gets a directory of its own beside the working directory, `<working
directory>.ai6-agy-<unique>`, with what agy has no flag for: a custom agent fixing the tools and
carrying the standing context as its system prompt, the MCP config and the green ink hook. So that
directory's parent must be writable. It is removed when the Run closes. It holds the Run's MCP
tokens, since agy expands no variable in that file: it is private to the OS user and denied to the
file tools, and a command can read it, as a command can read the harness's environment.

- **A conversation keeps its first launch's tools and system prompt.** A clearance that narrows on a
  resume is held by a deny rule, which is read at each launch; one that widens adds no tool.
- **A checkout's own agy files.** agy runs `.agents/hooks.json` and `.agent/hooks.json` and connects
  `.agents/mcp_config.json` in any working directory, trusted or not, and no flag keeps them out. A
  Run in a checkout that carries them is refused unless the Operation allows its project settings
  ([`harness.project_settings`](operations.md#harness-project-settings)), and they are in the manifest
  a pin covers.
- **A refused call.** With no rule for it agy ends the turn there and still says `SUCCESS`, exit code
  0; a deny rule's or a hook's refusal goes back to the model. Either way it is a `denied` event and
  `permission-denied` on the Mission, as above.
- **A limit** is a `limit` event. A turn that fails is one by its words, seen only against a stand-in
  model and in agy's binary: `handler_settings` `limit_phrases` changes them. A turn that ends on agy's
  own notice of a used-up allowance is one too, and the account rests for the wait the notice names.
- **Model names** carry their effort (`gemini-3.8-flash-low`), and agy refuses a different `--effort`
  beside one, so such a name wins over the Agent's `effort`.
- **Interrupting** ends the process, since a pipe carries no signal; the next message resumes the
  conversation.
- **Moneypenny** on this handler has `read_file` and her own MCP tools. A mode asking for scripts,
  directories to write, skills or a network is refused by name. A model reads an MCP tool's schema
  from agy's data directory with `read_file` before calling it, so she keeps that tool.

`handler_settings` takes `allowed_tools`, `denied_tools`, `settings`, `auto_update` and `limit_phrases`, and
not `executable`, which only the `station` record's `[providers.antigravity]` sets. The tool lists are as above, each entry an agy [permission
rule](https://antigravity.google/docs/permissions?tab=cli) (`command(git status)`) or a tool's name
(`search_web`), reported the same way, and `settings`, further `settings.json` keys for the
Run (`modelProvider`), never those that decide what it may do.

## Codex tool check

A Codex release can offer its model tools no setting this handler passes switches off, and
each release adds some: Codex 0.164 enables code mode (`functions.exec`, a JavaScript runtime
whose nested tools include `apply_patch` and `view_image`), computer and browser use, a
plugin's `mcp__cua_repl` tools, collaboration tools, `request_user_input`, `clock.sleep`,
plugins, hooks and skills by default, and ignores a user's `features.unified_exec = false`.
So before an answer-only, assistant or `desk` Codex thread starts or resumes, the handler runs the
same Codex with the same settings, environment and working directory, out of its viewers' sight:
these commands' output goes to the handler alone, since `codex mcp list --json` prints each
server's environment values:

1. `codex features list`, then switches off every enabled feature except
   `secret_auth_storage`, `enable_request_compression`, `system_proxy_fallback` and
   `unbounded_connection_retries` (how it stores its login and reaches its service) and
   `incremental_tools` (`ai6_agent_codex::KEPT_FEATURES`; without it step 3 renders no tool
   while the app server still sends some). A line that is not `name stage state` fails the
   check;
2. `codex mcp list --json` with those settings, then switches off
   (`mcp_servers.<name>.enabled = false`) every server it lists that is not one of the
   thread's: Codex adds the thread's `mcp_servers` to the user's own instead of replacing
   them. Output that is not one JSON array of named servers fails the check, as does a server
   whose name is not a bare TOML key (letters, digits, `_`, `-`), which Codex cannot address
   from the command line;
3. `codex debug prompt-input` with all of those settings and the thread's model, on every
   start, which renders what the model would be given without asking it anything. Its output
   must be one JSON array of input items, at least one a `message` and the rest
   `additional_tools`, with nothing after it, or the check fails.

Steps 1 and 2 are reused for 15 minutes for the same executable, `--version`, settings and
configuration environment (`CODEX_HOME`, `HOME`, `USERPROFILE`, `APPDATA`, `LOCALAPPDATA`,
`XDG_CONFIG_HOME`, `PATH`). `prompt-input` does not show the user's MCP servers, so a server
added to the user's Codex configuration within those 15 minutes stays on until they pass.

The thread starts only when the tools offered are exactly those of its MCP servers
(`mcp__<server>.<tool>`; none for answer-only) and every server offers at least one. **With
Codex 0.164 no answer-only thread and no assistant without scripts passes in `strict`**: every model
in its catalog is sent code mode's `functions.exec` and `functions.wait`, which no setting removes,
so Chief of Staff reviews and such a Moneypenny on Codex are refused, and a review then holds its
brief with a `review-error` finding. That is the safe outcome: `exec` runs JavaScript whose nested
tools include `apply_patch`. Run the Chief of Staff and Moneypenny on Claude Code, or accept the
report with `warn` below.

A `desk` thread is allowed `functions.exec` and `functions.wait`, and `exec` may hold only
`apply_patch`, the tools of the thread's MCP servers and those that list and read their resources,
and the current time. Codex 0.164 passes: with `features.shell_tool` off it nests no command tool,
a direct call of one is refused as unsupported, and `exec`'s JavaScript has no `require`, `process`,
`fetch` or `import` of its own. A release that nests a command tool or offers another tool is
refused, in `strict`, and the error names it.

| `AI6_CODEX_TOOL_CHECK` in the Agent's environment | When the check fails |
| --- | --- |
| `strict` (the default, also when unset) | The thread does not start, and the error names what was found |
| `warn` | The thread starts; what was found is logged on the Station and is the Run's first event (kind `weakened`) |

Any other value refuses to start. The features and the user's MCP servers are switched off in
both modes.

The check is only as good as `codex debug prompt-input`. With Codex 0.164.0 and
`incremental_tools` on, its tools matched what an app-server thread was sent in every case
compared (both modes, default and restricted settings); with `incremental_tools` off it
renders no tool while the thread is still sent `functions.exec` and `functions.wait`. It
never shows the user's MCP servers, which are deferred tools inside `functions.exec`, hence
step 2. A restricted thread that uses a tool anyway is ended ([Chief of Staff](agents.md#chief-of-staff)).
