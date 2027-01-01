# `ai6ctl` — command header

Reference for the `ai6ctl` binary: every command, its inputs, output contract and
gotchas, so it can be scripted without reading the source. Development documentation
lives at <https://github.com/Boriken-Dev/ai6>.

## Build

Cargo feature `negotiate`: `--negotiate` outside Windows, by the system's GSSAPI (building needs the Kerberos
development files and libclang); on Windows it is always there. MSRV: Rust 1.89. Depends on clap, reqwest (rustls), tokio-tungstenite, tokio-rustls, serde and Tokio, and, for `liaison loopback`, `coqui-a2a` and the `agentic-peer` link crates, and for `agent dial` and `agent pair`, `coqui-acp-bridge`.
The crate has no library target.

## Commands

All commands accept `--server <ORIGIN>` (env `UNEX_URL`), `--config <PATH>`, `--ca-file <PATH>`
(env `UNEX_CA_FILE`), `--client-cert <SELECTOR>` (env `UNEX_CLIENT_CERT`), `--negotiate` (env
`UNEX_AUTH=negotiate`) and `--timeout <SECONDS>`
(default 5, fractions allowed, `0` for no limit: the time one HTTP request may take). The origin
is `--server`, else `UNEX_URL`, else `[unex] url` of the `ai6.cfg` the `ai6` command would read
(`--config`, `AI6_CONFIG`, the user's then the system's configuration directory; nothing else
of it but `ca_file`, `client_cert` and `spn` is read), else `http://127.0.0.1:7082`. The origin must have no credentials or path; HTTP is accepted
only for loopback, HTTPS is required elsewhere. Redirects are not followed. The system's proxy settings apply (a PAC script, the proxy's login, `HTTPS_PROXY`), and so does the system's trust store, with the PEM authorities of `--ca-file`, else `UNEX_CA_FILE`, else `[unex]
ca_file` of that `ai6.cfg`; a file that cannot be read or holds no usable certificate is refused
before any request, naming the path. An `ai6.cfg` that cannot be read when `--server` gave the
origin leaves the system's roots alone.

For HTTPS requests and WebSocket attachments to Universal Exports, the client certificate
selection is `--client-cert`, else `UNEX_CLIENT_CERT`, else `[unex] client_cert` of that file,
else `auto`. Auto answers a server's certificate request only with a sole usable certificate
whose issuer is in the server's CA list. Several matching certificates fail the command and
name their subjects, thumbprints and keystore labels. Choose a SHA-1 or SHA-256 hex thumbprint
(spaces and colons are accepted) or a case-insensitive substring of the subject to select a
certificate explicitly. A query must identify exactly one valid client certificate. Use `none`
to send no client certificate. Windows CNG, macOS Keychain and PKCS#11 keys stay in their
keystores; the keystore handles any PIN entry. HTTP requests keep the proxy the environment
names (`HTTPS_PROXY`, `ALL_PROXY`, `NO_PROXY`) in every mode: through an `http://` proxy's
`CONNECT` tunnel the TLS session, certificate included, is end to end with Universal Exports;
an `https://` proxy that asks for a certificate is answered by the same selection rule.
WebSocket attachments connect directly. API requests continue to use the person's bearer.

`--negotiate` gets the command's token with the Kerberos ticket the computer holds (`POST /v1/auth/negotiate`, asked for
60 seconds, renewed for 60 at a time while the command runs) and revokes it (`POST /v1/auth/logout`) when the command ends, fails or is
ended by Ctrl-C (exit code 130). `UNEX_ACCESS_TOKEN` wins when set; `health` and `login` take no notice of it. The ticket
is for `HTTP/` and the origin's host, or `[unex] spn` (`HTTP/NAME`). NTLM is never sent. The ticket is not bound to the
server's certificate and the server's proof is not checked, so a gateway that requires the binding answers `401`. A code
the policy asks for after it comes from `UNEX_CODE` or standard input, as for `login`.

- `ai6ctl health` checks `GET /health` and prints `Universal Exports is healthy`, then `GET /ready` and prints `Universal Exports is ready`, or fails with the reason it gives; a gateway without `/ready` is said so.
- `ai6ctl stations` lists visible Station health, HQS status, running/capacity, roles,
  authorized Operations and last check-in from `GET /v1/stations`, then the host's
  resources: header `STATION\tHEALTH\tHQS\tRUNNING/CAPACITY\tROLES\tOPERATIONS\tSEEN_UNIX\t
  CPU_PERCENT\tCPUS\tLOAD_1M\tMEM_FREE_MB\tMEM_TOTAL_MB\tSAMPLED_UNIX` (one line, no
  spaces); a figure the Station did not report prints `unknown`. Under a Station, a line for each Source it
  polls: `  source OPERATION/NAME: STATE[ at STEP[: ERROR]]; began …, finished …, succeeded …`, `never` for none.
- `ai6ctl stations off ID... --reason TEXT [--for 15m]` turns Stations off (`PUT /v1/user/stations/ID/stopped`; without
  `--for` until they are turned on; `--all`: each that checks in now) and `ai6ctl stations on ID...` (`--all`: each that is
  off) turns them on. One call per Station; exits 1 when any was refused. `ai6ctl stations` prints what is off.
- `ai6ctl stations forget ID` forgets a Station that has gone dark (`DELETE /v1/user/stations/ID`;
  needs `station.configure` on it; `409` while it checks in, `404` when unknown): its charge record
  may be removed afterwards, since every known Station must have a charge.
- `ai6ctl stations renew-certificate ID` asks for a new certificate of the Station (`POST
  /v1/user/stations/ID/certificate`; needs `station.enroll` on it): the Station that holds M's key signs it at its
  next check-in, also when the old one has ended. `409` when it has none to renew.
- `ai6ctl stations pair [--station ID]` manages a Station's peer-pairing desk through Universal
  Exports. The default target is Headquarters. Requires `station.enroll`.
  `invite` prints a one-use link by default. `pin [--clear]` shows or withdraws a PIN.
  `pending` shows pairing status and PIN slots, and `pending CODE` inspects a device joiner.
  Use `approve CODE` or `deny CODE` after inspection, or `submit [SLOT] PIN` for a PIN slot.
- `ai6ctl stations host STATION status|logs [--lines N]|repair VERB|requests|decide REQUEST [--deny]` reads and repairs a Station's host through
  Universal Exports, which mails the ask to Headquarters (needs `station.host`; `decide` needs `approval.decide`). `repair` takes
  `restart`, `config-check`, `rollback [--release R]` or `install --release R --manifest PATH --manifest-sha256 HEX` with `--reason` and
  `--request ID` (a request a person approved). What the host printed goes to standard output with control characters replaced; the
  command fails when the act ran and failed, or when the profile refused it. A verb the profile holds prints the request and exits `0`.
- `ai6ctl station <STATION_ID>` prints one visible Station row (no header); exit `1` if absent.
- `ai6ctl agents --operation <OPERATION_ID>` prints `GET /v1/user/operations/{id}/agents`
  as tab-separated `AGENT POSTED DONE FAILED BLOWN ABANDONED STALLED LOST QUARANTINED BUDGET_STOPS
  GREEN_INK_REJECTED LAST_MISSION_UNIX MODEL RETIREMENT CLEARANCE PROMOTION HOLDS` (one header line):
  counts in that Operation (`LOST`: Runs lost with their Station or runner, never
  failures), `QUARANTINED` adding quarantines of every Operation, `LAST_MISSION_UNIX` `-`
  before any, `MODEL` the current occupant (`default` for the handler's own, `-` before any
  record), `RETIREMENT` `status:YYYY-MM-DD` (`retiring`, `desk_duty`, `retired`) or `-`,
  `CLEARANCE` the clearance it works at there (`field(configured:desk)` when a grant moved it,
  `-` unknown) and `PROMOTION` `REQUEST_ID:AGENT:CLEARANCE@OPERATION` while M's promotion
  request waits for green ink, else `-`. A refusal names `agent.read`.
- `HOLDS` of `ai6ctl agents` lists the holds that keep the Agent (`agent`) or a route
  (`HANDLER/MODEL/POOL`, `-` unset) out of use, each `WHAT:BY`, comma-separated; `-` for none. A
  route hold needs `roster.read` to be shown. `ai6ctl agents lift <AGENT> [--handler H [--model M]
  [--pool P]] --operation <ID>` deletes `.../agents/{agent}/hold` (the whole Agent's hold, or that
  route's) and prints `AGENT: hold by WHO lifted in ID: REASON` (`404`, no such hold, exits 1);
  needs `agent.configure`, audited as `agent.hold.lifted`.
- `ai6ctl models` prints `GET /v1/user/models` as one block per account or route (`STATION SOURCE (HANDLER)`,
  a `token cap:` line when it has one) with a line each for `models`, `efforts`, `modes`, `config` and `sessions`:
  `known: ...` with the ids, `unknown: <the handler's reason>` or `not supported`. Needs `roster.read`.
- `ai6ctl agents scorecard --operation <ID> [--window-days N] [--show JUDGMENT]` prints
  `GET .../agents/scorecard` as a `#` line (the window and small-sample line) and tab-separated
  `AGENT ROUTE JUDGED FAILURE_RATE SAMPLE` then one column per judgment (`DONE FAILED BLOWN STALLED
  WAITING_ON_PERSON BUDGET_STOP PARKED LOST HANDED_OFF WITHDRAWN RUNNING UNRECORDED`) and
  `REFUSED_TOOLS TOKENS COST_USD WALL_SECS`: per Agent (`ROUTE` `all`), per route (`HANDLER MODEL
  POOL`) and per model (`AGENT` `(model)`). `SAMPLE` is `SMALL` under the Operation's line. `--show`
  adds one line per run behind that judgment (`MISSION`, `RUN`). Needs `agent.read` and
  `roster.read`.
- `ai6ctl agents lower <AGENT> <CLEARANCE> --reason <TEXT> [--expires-in-secs N] --operation
  <ID>` puts `.../agents/{agent}/clearance` and prints `AGENT: held at CLEARANCE in ID`;
  `ai6ctl agents restore <AGENT> --operation <ID>` deletes it and prints `AGENT: grant to
  CLEARANCE removed; configured clearance applies in ID` (404, no grant, exits 1). Both need
  `agent.configure`. Raising a clearance is signing M's promotion request with `ai6ctl
  green-ink approve` (which then also needs `agent.configure`).
- `ai6ctl agent-roles --operation <OPERATION_ID>` lists role purpose, policy and whether
  the Operation overrides the Station definition (`agent.read` on that Operation). The
  Operation ID is encoded as one URL path segment.
- `ai6ctl pages list` prints `GET /v1/user/pages` as tab-separated `ID KIND BYTES EXPIRES_UNIX
  TITLE SHARED_BY` (`EXPIRES_UNIX` is `remembered` without an expiry; `SHARED_BY` is `-` for
  your own pages, else whose the shared page is);
  `pages open <ID> [--network none|own]` prints the address with a hand-off that
  `POST /v1/user/pages/{id}/open` gives (single-use, seconds long: open it at once in a browser);
  `pages remember <ID>` and `pages forget <ID>`
  post `.../remember`; `pages share <ID> [SUBJECT...]` puts `.../shares` (`person:`, `group:`,
  `account:`, `compartment:` or `operation:` and an ID; none shares with nobody) and prints
  `ID: shared with SUBJECT...` or `ID: shared with nobody`; `pages public <ID> on|off` puts
  `.../public` and prints `ID: public at URL` or `ID: no public link`; `pages rm <ID>` deletes. The ID is encoded as one path segment; 404 reads "no such page of yours" (another
  person's page too); a refusal with a reason prints the gateway's reason.
- `ai6ctl pools --operation <OPERATION_ID>` prints `GET /v1/user/operations/{id}/pools`
  as tab-separated `POOL ACCOUNT KIND RUNS WINDOWS READ_UNIX LIMITED_UNTIL_UNIX TOKENS_TODAY` (`READ_UNIX`: when the newest window was last read):
  `RUNS` is `active/max_concurrent` (or the count without a limit), `WINDOWS`
  `name=42.5%` per window (`name=?` without a figure) or `-`, `LIMITED_UNTIL_UNIX` `-`
  unless in the future; `RUNS` counts other Operations' Runs too. When an account needs a sign-in, a blank line and
  `SIGN_IN_NEEDED WHY` rows (`POOL/ACCOUNT` and the provider's words) follow. A refusal names
  `pool.read`.
- `ai6ctl pools usage <POOL> <ACCOUNT> --operation <OPERATION_ID>` posts `.../pools/{pool}/{account}/usage`, which asks a
  Station holding the account to read its usage from its provider now (a reading made a moment ago is reused), and prints the
  account's row and a `usage:` line (`read`, `reading from Ns ago`, `not read: why`, or that no Station has answered yet);
  403 names `pool.read`, 404 an account not declared for the Operation.
- `ai6ctl pools --assistant` gets `/v1/user/assistant/pools`, the board of accounts no Operation draws
  from (Moneypenny's routes), printed as `pools` is; `ai6ctl pools clear-limit <POOL> <ACCOUNT>
  --assistant` posts `/v1/user/assistant/pools/{pool}/{account}/clear-limit`. 403 names `config.read` or
  `config.manage` on `config:assistant`; 404 an account an Operation declares.
- `ai6ctl pools clear-limit <POOL> <ACCOUNT> --operation <OPERATION_ID>` posts
  `.../pools/{pool}/{account}/clear-limit` and prints `pool/account: limit cleared`; 403 names
  `pool.manage`, 404 an account not declared for the Operation.
- `ai6ctl pools add-station|remove-station <POOL> <ACCOUNT> <STATION> --operation <ID>` and
  `ai6ctl pools remove-login <POOL> <ACCOUNT> --operation <ID> [--sign-out]` change which Stations hold
  an account's sealed login, or forget it, through `.../pools/{pool}/{account}/login[/stations[/{station}]]`
  (`pool.manage`, audited first; 404 for an account not declared for the Operation or one that holds no
  login). A change that needs a Station holding the login is queued (202) and made at its next
  check-in. `ai6ctl pools` also lists the logins' standing after the table: Stations, end, renewal,
  lease holder, last result, changes waiting and what a person must run.
- `ai6ctl pools login [SERVICE]` reads `/v1/user/sign-in/services` and holds `/v1/socket/sign-in`. Without SERVICE it lists the
  services. It prints the page's address on a line of its own, then the code to type there; asks what the method and its forms
  ask (a secret without echo); and ends with one line: `added: account A of pool P, on …` or `signed in again: …`. Defaults:
  the first method that can be used, the service's own pool and account names, every certified Station, the Operations whose
  pools the person manages (`--operation '*'` for every one). Not at a terminal, or with `--json`, it asks nobody: `--input
  NAME=VALUE` answers, `--secret-stdin` reads one line for each secret, and what is missing is named, the sign-in cancelled
  and the exit status 1. `--json` prints one object a line, told apart by `step`: `service`, `started`, `said`, `page`,
  `ask`, `done`, `cancelled`, `failed`, `refused`. Ctrl+C cancels at the Station and exits 130; when the connection drops the
  sign-in goes on there.
- `ai6ctl pools rename <POOL> [ACCOUNT] --to <NAME>` and `pools move <POOL> <ACCOUNT> <TO_POOL>` post `/v1/user/pools/{pool}[/{account}]/rename`.
  `pools remove <POOL>` deletes the pool's record with its logins; with ACCOUNT it forgets the login first, then saves the pool
  without the account (a pool's last account takes the pool along). All name `config.manage` on `config:pool` when refused.
- `ai6ctl login --first-start` signs in the account that runs a first-start gateway without a password (see Gotchas). `ai6ctl login --name NAME [--password-file FILE] [--recovery] [--output FILE]` signs in at `POST /v1/auth/login` and
  prints the token (the only thing on standard output). The password is `UNEX_PASSWORD`, the file's first line or the
  first line of standard input; on a `202` it asks for a code (`UNEX_CODE`, else the next line; `--recovery`
  presents a recovery code). `ai6ctl factors status|enrol|confirm CODE|reset PERSON` use `/v1/user/factors` and
  `DELETE /v1/user/access/factors/{person}` (`account.manage`); `enrol` prints the provisioning link and the
  recovery codes once.
- `ai6ctl missions [--operation <ID> [--subtree]]` lists visible Missions as `STATION MISSION
  RUNS NAME UID`: `MISSION` the handle (the ID when the gateway gives none), `NAME` the name
  beside it (`-` before a Station published one; an issue's title, as data) and `UID` the
  Mission's ID; `--operation` asks the gateway for that Operation's (`GET
  /v1/missions?operation=`), and `--subtree` also for every Operation under it
  (`&subtree=true`).
- Wherever a command takes a Mission (`<MISSION_ID>`, `<MISSION>`, `--mission`), it takes its UID
  or any handle it had, compared without case; the gateway looks it up (`GET
  /v1/missions?mission=`), so a handle from before a rename still finds it.
- `ai6ctl missions verdict <MISSION> <confirmed|disputed|failed-verification> [--note <TEXT>]
  [--run <RUN>] [--operation <ID>] [--override-deliverables <REASON>]` (`mission.verify`) posts `.../verdict` (`--run`, a Run's UID or handle, judges that Run; a Run that is not the one holding verification is refused, naming it) and prints `MISSION run N: VERDICT by
  PERSON`; a refusal prints the gateway's words. `ai6ctl mission <ID>` also prints a `VERDICT` line under
  a run and, from the Mission's detail, a `FINAL REPORT`, the latest run's `DELIVERABLES` and its
  `EVIDENCE` (`DELIVERABLE RESULT DETAIL RUN COLLECTED FRESHNESS`: the Run and interval a finding was read for, and `fresh` or why it is not fresh coverage of this run: `other-run`, `before`, `prior`, `unattributed`). A file or comment written before a standing order's Run was given its input ends its row with `older than the input, dated UNIX`, and an `INPUT` line before `DELIVERABLES` names the Sleeper's definition revision and the Source items listed.
- `ai6ctl missions probe <MISSION> [--wait <SECS>] [--run <RUN>] [--operation <ID>]` (`mission.verify`, default wait
  60 s) posts `.../probe` (with `?run=`, and waits on that Run), waits for the Station to answer (`probe_requested` clears in the Mission's
  detail) and prints the findings made since; at the end of the wait it says the Station has not
  answered. `ai6ctl missions verify <MISSION> <done|redispatch|failed> --reason <TEXT> [--amend <TEXT>]
  [--run <RUN>] [--operation <ID>] [--override-deliverables <REASON>]` posts `.../verify` and prints `MISSION run N: DECISION by PERSON`; `--reason` is
  required, `--amend` only with `redispatch`; a `done` (or a `confirmed` verdict) over open deliverables is refused with each named and why unless `--override-deliverables` gives the reason to pass over them (audited); a `RECOMMENDED` line shows what an Operation charge at `desk` clearance advises. `ai6ctl missions create` takes `--loadout ID`, repeatable (the catalog loadouts it asks for, in the order they combine; the charge that assigns the Mission chooses its Agent and loadouts) and `--deliverable KIND[:TARGET]`,
  repeatable.
- `ai6ctl reports show ID -o md` prints a Report's Markdown document; `reports export DIR (--scope|--words|...)` writes each
  Report the listing names as `DIR/KIND/ID.md` (Reports listed by their markings alone are counted, not written);
  `reports import FILE|DIR... [--dry-run]` and `apply -f FILE.md|DIR` post documents to `/v1/reports/import` and print
  `ID CHANGE TITLE`, stopping at the first the gateway refuses.
- `ai6ctl reports file|list|show|clearance` use the gateway's `/v1/reports` routes (see its page); `file` takes
  `--summary` and `--topics` (a known `--kind`: memory, tradecraft, rule or contact stands, or waits), `list` takes
  `--words`, `--topics`, `--title` and `--kind` to search, `revise ID --revision N`, `forget ID` and `versions ID`
  write, forget or retire, and read what a known Report held; `assess` takes `accepted`;
  `ai6ctl reports assess <REPORT> <mission|duplicate|related|no_action|awaiting|later|decision>
  --reason <TEXT> [--of <WHAT>] [--mission <ID>] [--question <TEXT>] [--ask <WHO>] [--via <MARK>]
  [--condition <TEXT>] [--wait-seconds <N>] [--credibility <1-6>] [--priority <P>] [--likelihood <WORDS>
  --confidence <high|moderate|low>]` (`mission.control` on the Operation, and reading the Report) puts
  `.../assessment` and prints `ID STATE VERDICT`. It assesses an open Report the Operation's charge has
  not (an Operation with no charge holds its Reports for this); `--of` is required for duplicate and
  related, `--question` for awaiting and decision, `--wait-seconds` for awaiting; a refusal prints the
  gateway's words and exits `1`. `ai6ctl reports reopen <REPORT> --reason <TEXT>` posts `.../reopen`
  and prints `ID STATE`; `ai6ctl reports source <KEY>` prints a source's reliability and tally, then
  the closed Reports behind it as `reports list` does.
- `ai6ctl missions rename <MISSION> <HANDLE> [--operation <ID>]` (`mission.control`) posts
  `.../missions/{mission}/rename` and prints `UID: OLD is now NEW`; a refusal prints the
  gateway's words and exits `1`. The Operation is looked up when not given.
- `ai6ctl missions delete <MISSION> [--operation <ID>] [--if-revision N]` (`mission.delete`) sends `DELETE
  .../missions/{mission}` (the Operation is looked up when not given) and prints `deleted HANDLE: KIND=N ...`;
  `ai6ctl missions delete --operation O --state done|failed [--no-runs] [--yes]` gets `/v1/missions/search`,
  prints `would delete<TAB>HANDLE<TAB>N runs<TAB>TITLE` per match (`--no-runs`: only those with no Run record) and
  deletes nothing without `--yes`; with it each is deleted on its own, one refused is reported on stderr and
  the command exits `1` after the rest. `ai6ctl runs delete <RUN> [--if-revision N]` (`run.delete`) sends
  `DELETE /v1/user/runs/{run}`.
- `ai6ctl missions purge --operation O [--dry-run] [--yes]` posts `{"dry_run": ...}` to `.../missions/purge` and prints
  `would delete<TAB>HANDLE<TAB>UID` per Mission the Operation's retention makes due, or with `--yes` `deleted HANDLE: ...`
  per Mission (a refused one on stderr, exit `1`), and `kept<TAB>HANDLE<TAB>UID<TAB>standing Sleeper NAME runs in it` per
  Mission it passes over; `--dry-run` and `--yes` conflict.
- `ai6ctl missions search [--operation O] [--agent A] [--state new|held|claimed|done|failed]
  [--handle H] [--ticket K] [--text WORDS] [--limit N]` gets `/v1/missions/search` and prints
  `HANDLE<TAB>STATE<TAB>OPERATION<TAB>TITLE` per Mission, and `<TAB>OUTCOME` after a finished one (how the
  Registry filed it: `done`, `failed`, `already_implemented`, ...), then a line saying more matched.
- `ai6ctl missions backfill --operation ID` posts to `/v1/user/operations/ID/missions/backfill`
  under `mission.control` on that Operation. It prints counts for scanned Missions, new Reports,
  added links and unfilled records, followed by each unfilled Mission, Report and reason.
- `ai6ctl missions create --operation <ID> --title <T> --prompt <P> [--agent A] [--role R]
  [--tag T]... [--station S]... [--handle H | --issue TRACKER:ITEM | --create-issue TRACKER [--issue-title T]
  [--issue-body B]]` (`mission.create`; `--create-issue` also `issue.create`) posts
  `.../operations/{op}/missions` and prints `HANDLE (UID) queued`, or for `--create-issue`
  `waiting for its ticket: issue proposal ID`. `--issue` that is not `TRACKER:ITEM` is refused
  before anything is sent.
- `ai6ctl operations` reads `GET /v1/user/profile` (a sign-in or an API key) and prints `OPERATION\tACTIONS`, each
  Operation indented two spaces under its `parent` (the nearest one the person may read; a
  hidden ancestor is never named), roots and siblings in ID order.
- `ai6ctl operations show <ID> [--effective]` prints `operation`, `parent` (`-` for none) and
  `actions`; `--effective` also reads `GET /v1/user/roster/operation/{id}/effective` (needs
  `roster.read`) and prints `lineage` (`A > B`), `inherit` and each written key as
  `key = <JSON value>\town` or `\tfrom <Operation>`, then `exposure restrictions` with what an exposed
  Run is held to once the preset applies (`proposals,approvals,...`, or `none`; absent from an older
  gateway). An Operation not in the profile is an
  error.
- `ai6ctl access show [--operation X]` prints the policy (`GET /v1/user/access` or the
  Operation's): `revision`, `role`, `rule N`, `delegable`, `chief stored`, `chief host` (and
  `inherited`, `binding`, `orphaned` for an Operation). `access role set NAME --actions a,b
  [--description T] [--operation X]` and `access role remove NAME` read the revision, then write
  with it. `access rules export FILE [-o cfg|toml|json|yaml]` writes the `revision` and the rules in the
  format `-o` names, else the one FILE's extension names; `access
  rules import FILE` reads FILE in the format its extension names and sends the whole list under that revision and fails when the policy changed
  since. `access sign-in show`, `access sign-in set [--provider ID] [--config FILE.json] [--revision R]` and
  `access sign-in clear [--revision R]` (R is sent as it is, so a change since is a `409`; without it the current one is read) read and change which methods a sign-in may use (`/v1/user/access/sign-in`,
  `access.manage` at `config:access`; a key holding it still works when the policy offers no
  sign-in). `access delegable set a,b`, `access chief set SUBJECT…` (chief only) and `access check
  SUBJECT ACTION RESOURCE` (prints `allowed|denied`, tier, rule and role). A refusal prints the
  gateway's reason and exits `1`.
- `ai6ctl overlays list|show NAME` (the overlay records with each Station's held digest, skills, `bin/` and Python: `/v1/user/roster/overlays` and `/v1/user/overlays`) and `ai6ctl mcp list|show NAME|tools NAME [--station ID]` (`/v1/user/roster/mcps`; `tools` is `POST /v1/user/mcp/{name}/tools`, the server's words printed with control characters replaced).
- `ai6ctl secret migrate NAME --to registry [--dry-run] [--scope S] [--station ID] [--wait N]` asks a Station to move a file-read secret into the sealed Registry (preflight of the trust root and every recipient, seal, repoint the record, one lease checked by digest, rollback to the file on a failed check; the file is kept). `secret list` prints a third table `SECRET HELD STORAGE SCOPE`; `would` lines print for a dry run.
- `ai6ctl loadouts open --operation ID` prints `ID\tDESCRIPTION` of the loadouts a Mission filed there may name with `mission.create` alone (`/v1/user/operations/{id}/loadouts`).
- `ai6ctl loadouts list|show ID` reads `/v1/loadouts`: catalog entries and their equipment (secret references and scopes), with uses of an entry on `show`. `ai6ctl loadouts preview --agent A --operation O [--loadout L]... [--station S] [--exposed]` calls `/v1/loadouts/preview` to read the allowed grants at the current clearance and exposure. Both use `config.read` on `config:loadout`; the preview and Mission uses also need `mission.read` on the Operation.
- `ai6ctl keys create --scope ACTION@SCOPE... [--expires 30d|never] [--name N] [--output FILE]`, `list [--all]` and `revoke ID` use `/v1/user/keys`; a created key's value is the only thing on standard output (or a new mode-600 file), shown once.
- `ai6ctl accounts [list]`, `create NAME [--groups g,h]`, `disable NAME`, `enable NAME`, `groups
  NAME g,h` and `reset-password NAME` use `/v1/user/accounts`; a generated password is printed
  once as `password\t…`, to stdout only. Accounts are never deleted through the API.
- `ai6ctl accounts unlock NAME` forgets the wrong tries counted against an account from everywhere
  (`POST /v1/user/accounts/{name}/unlock`, `account.manage`), so a person held off signs in at once.
- `ai6ctl accounts pins NAME [--add PIN] [--remove PIN] [--map-add field=value] [--map-remove field=value]` shows an account's
  certificate pins and explicit map (`pin\t…`, `map\tfield=value`, `max\tN`), or changes them, removing first and then adding
  (`/v1/user/accounts/{name}/pins`, `account.manage`).
- `ai6ctl mission <MISSION_ID> [--operation <ID>]` shows a Mission (the `missions` row), its
  runs (`RUN STATUS ROUTE`, `RUN` the run's handle, else its UID) and its Runs
  (`RUN STATE REASON SEQUENCE EXPOSURE`; `REASON` is the lifecycle reason the Station
  published, such as `permission-denied`, or `-`); `--operation` disambiguates a Mission ID
  used by several Operations.
- `ai6ctl runs [--operation <ID>] [--mission <ID>] [--state <STATE>]` filters the
  authorized `GET /v1/board` response.
- `ai6ctl ledger context <MISSION_ID> --operation <ID> [--full]` prints the Run ledger's current context (a `summary	...` line when the ledger has a compaction summary, then the lines after it), `--full` every line; `ai6ctl ledger export <MISSION_ID> --operation <ID> -o <FILE>` writes the history file (the file must not exist). Needs `run.context` on the Operation.
- `ai6ctl run <RUN_ID>` prints one Run and, from the Mission's detail, its starts.
- `ai6ctl mission <ID>` prints a `START` line per start of each run, under it: `AT HANDLER STATION HISTORY
  PROMPT_CHARS PROMPT_SHA256 PROMPT` (`HISTORY` is `fresh`, `resumed PROVIDER_ID` or `hand-off RUN`; `PROMPT` is
  the excerpt, as data). A run whose record kept them also prints `RAN`, the roster revision it started on (`-` when
  unversioned) and the restrictions it ran under (`none`, or `-` when not recorded), tab separated; the `ROUTE`
  column is the route as it started. A standing Mission also prints `NEXT`, the roster revision and the
  restrictions its next Run will start under, in the same layout, before its runs.

Run listings end with an `EXPOSURE` column: the untrusted input the Run read,
comma separated, or `-`. A Run state is free text from the board and includes
`queued`, `parked`, `quarantined` and `abandoned`.

Mission lists include only Missions with a Run registered at the gateway.

- `ai6ctl missions --compartment <ID>` keeps what that compartment covers;
  `ai6ctl missions products <MISSION_ID>` prints a Mission's outcome, CX report and refs, and to who may read the
  Mission what its Run waits for and its final report.
- `ai6ctl mission <ID>` prints `WAITS` (a check, by whom and since when, or why it is parked and when it goes on) and
  `FINAL REPORT`, `no final report` when its Agent left none; a start's `WORKSPACE old-base` says a base could not be fetched.

### Records

The records of the configuration provider (`docs/configuration-providers.md`), through the gateway's
`/v1/user/roster/{kind}` and `/v1/user/resources` routes. A KIND is a family's name or its
plural (`charge`, `agents`); every verb takes `--station ID` for a Station's own records.

- `ai6ctl api-resources` prints `KIND ROUTE READ MANAGE RESOURCE STATION SINGLETON LIVE ALLOWED`,
  one line per kind the gateway serves; ALLOWED is the actions you hold.
- `ai6ctl get KIND [KEY] [FIELD] [-o cfg|toml|json|yaml] [--revisions]` prints the records as a
  document `apply` reads (`[kind.KEY]` tables), or FIELD (dotted) of one record: a string or
  number on a line, a table or list in the format. `--revisions` prints `KEY<TAB>REVISION`.
  A singleton's key is `settings`.
- `ai6ctl apply -f FILE|DIR|- ... [--format toml|json|yaml] [--dry-run] [--replace [KIND/KEY...]] [-y] [--station ID]`
  An apply that removes a field the stored record holds is refused, naming them, unless `--replace` names the record (none named: every record). The answer lists each record's `removes`, `changes` and, for an Operation, what it loses; a `_revision` key (written by `get`) is the revision the record was read at, and a stale one stores nothing (409 `stale`, `changed`). `history KIND KEY [--show] [-o FORMAT]` lists the kept versions (`REVISION<TAB>TIME<TAB>PERSON`); `restore KIND KEY --revision R [--dry-run] [-y]` applies one with `replace`.
  reads every document (a directory's, but `ai6.cfg`; `-` is standard input named `stdin.cfg`)
  with `ai6::config::parse_document`, sends them to `POST /v1/user/resources/apply` and prints
  `KIND/KEY created|changed|unchanged` (`would be` for a dry run), then `revision` and each
  `finding	<report|refuse>	<sentence>` (what the stored records are outside the policy in
  force that the ones they replace were not) and each `change	<sentence>`. All or none; exit 1
  with `refused: REASON` when the configuration they would leave is not acceptable, or when a rule of
  the policy in force that refuses is unmet (REASON names the policy, its layer and the rule). A
  record of a trust-root family (or an `assistant` record) with a new finding is held: the findings
  are printed and the command asks `Store them? [y/N]` on a terminal, else refuses unless `-y`.
  So is one that approves a place where a secret is sent; the yes, `-y` too, gives back the answer's
  `approves`, the digest of the `change` lines printed. When other lines are held by then they are
  printed and asked again; with `-y` nothing is stored and the exit is 1.
- `ai6ctl set KIND KEY FIELD=VALUE ...` changes fields of the stored record (made when there is
  none), a dotted FIELD for a nested table. VALUE is read as the field's type in the kind's
  `/schema` (`4`, `true`, `a,b` or JSON for a list, JSON for a table, `none` for an unbounded
  limit); a kind with no schema yet reads a number or `true`/`false` as written and anything
  else, a codename like `007` included, as text; a JSON string (`'"3"'`) forces text. A field the schema does not have is refused,
  listing the fields.
- `ai6ctl unset KIND KEY FIELD` removes a field so it has its default. `ai6ctl edit KIND KEY
  [-o cfg|toml|json|yaml]` writes the record to a temporary file, runs `$EDITOR` (else `$VISUAL`)
  on it and stores what it holds, or prints `unchanged`; the document must hold that one record.
- `set`, `unset` and `edit` write against the revision they read (`If-Match`) or `--if-revision
  REV`; a record changed meanwhile is refused (`the record changed meanwhile and is at revision
  X`). `ai6ctl delete KIND KEY [--force] [--if-revision REV]` is refused while other records
  name it, listing them; `--force` removes it and the audit record says what named it.
- Every write prints `KIND/KEY configured|deleted`, `revision` (the configuration revision) and
  any `finding` and `change`. A person without the kind's action is refused naming the family
  (`the charge family needs config.manage on config:charge`).
- `ai6ctl config policy show NAME [-o cfg|toml|json|yaml]` prints a policy, shipped or recorded, as the
  `policies` record holds it. `ai6ctl config policy derive NAME [--from POLICY] [-y]` stores a skeleton of
  a new policy that derives from POLICY (default `default`) into the record. `ai6ctl config policy
  effective` prints the policy in force (`GET /v1/user/policies/effective`): `policy NAME`, then each
  section as `[section]` with its rules as `KEY<TAB>RULE<TAB>report|refuse<TAB>LAYER<TAB>NOTE`.
- `ai6ctl stations` prints, under each Station, its `finding` lines (what its configuration is outside
  the policy in force) and `notice` lines, and a Theater's; the gateway's own under `gateway finding`.

### Compartments

- `ai6ctl reviews show --operation OP MISSION` prints each gate's review: `GATE POLICY STATUS iteration round sent back turns tokens`, then `why`, each seat (`seat N AGENT weight W [veto] MODEL`), each vote (`ITERATION.ROUND AGENT VOTE weight W MODEL REASONS`) and an overrule. `ai6ctl reviews overrule --operation OP MISSION [--gate output|plan] --decision pass|redo|refuse --reason TEXT` needs `mission.review`.
- `ai6ctl compartments` lists what the person may read: `COMPARTMENT ACTIONS COVERS READ_IN`.
- `ai6ctl compartments show <ID>`.
- `ai6ctl compartments set <ID> [--description TEXT] [--actions a,b] [--min-clearance LEVEL]
  [--max-fanout N|none]` makes one or changes it; what is not named stays.
- `ai6ctl compartments cover <ID> operation:<ID>|mission:<ID> [--no-propagate]`, `uncover`.
- `ai6ctl compartments read-in <ID> <SUBJECT> [--no-propagate]`, `read-out`.
- `ai6ctl compartments remove <ID>`.

A refusal prints the gateway's reason and exits 1.

### Controls

Each control needs `mission.control` on the Mission's Operation. It posts
`POST /v1/user/operations/{operation}/missions/{mission}/actions`, then polls the
control's status route every `--poll-interval` (0.5 s) until the Station reports or `--wait` runs out.

- `ai6ctl mission cancel <MISSION_ID>` stops the live Run, if any, and abandons the
  Mission; one no Station has taken yet is withdrawn, and one that already ended stays as it is, and
  the control comes back `applied`.
- `ai6ctl mission retry <MISSION_ID> [--agent <CODENAME>]` queues a stalled or finished
  Mission again as a new run, for `--agent` when given, else for the Agent the roster gives
  it now.
- `ai6ctl events --operation OP [--mission ID|--station ID|--sleeper NAME|--charge SCOPE|--run ID] [--since T] [--follow] [--interval S] [--limit N] [--cursor C] [-o text|json]` reads `GET .../operations/OP/timeline` (needs `audit.read`): the newest page (printed oldest first, with `older --cursor C` on standard error), or forward from `--since` (Unix seconds or `90s`, `15m`, `2h`, `3d`) until caught up; `--follow` goes on from the cursor of the newest item it was given, from `--since` or from now, polling every `--interval` seconds (default 5). While the gateway is away (not reached, or 502-504) it says `AWAY` once on standard error and asks again from the same cursor, so a restart of the gateway loses and repeats nothing; any other refusal ends it. An item recorded late with a time before the cursor is not seen. Text is `TIME KIND.ACTION STATION MISSION RUN ACTOR TARGET detail` per item; a page the gateway could not read in full prints `PARTIAL READ` with the sources on standard error; `-o json` prints the gateway's page, one per line. Every text shown, the JSON's too, has anything shaped like a credential masked.
- A time inside a reason is printed in this machine's zone with how far off it is (`2026-12-30 14:05, in 2 h 5 min`), as are the times `describe` and `stations` say in words; `-o json` and the `_UNIX` columns keep the number.
- `ai6ctl describe station|operation|sleeper|charge|mission|run ID [--operation OP] [-o text|json]` joins the Station board, the Mission list and detail, a charge and an Operation's Sleepers into `STATE`, `BLOCKED`, `REVISION`, `LEASE`, `TURN`, `INPUT`, `START`, `BASE`, `WAITS`, `REPORT`, `VERDICT` and `DELIVERY` lines; a Station-side cause (no hosting Station, none healthy, all full) is told apart from a Mission's own, and a leg it could not read is `PARTIAL READ` first. `-o json` prints the answers read (`stations`, `missions`, `sleepers`, `charge`) and `not_read`.
- `ai6ctl sources follow-up --operation OP REPORT` posts `.../source-items/REPORT/follow-up` (needs `mission.create`) and prints the new Mission's key.
- `ai6ctl mission retake <MISSION_ID>` posts the `retake` control (needs `mission.create` on the
  Operation, not `mission.control`): the failed Mission of a Source's item is queued again, once
  per failed Run. A second ask for the same Run comes back `rejected`, naming who retook it and
  when, and the command fails. It does not count against the Source's `retakes`.
- `ai6ctl mission withdraw <MISSION_ID> [--note <TEXT>] [--operation <ID>]` posts
  `POST /v1/user/operations/{operation}/missions/{mission}/withdraw` and prints
  `MISSION STATE REASON`: a Mission whose brief is queued or held is filed as failed with who
  withdrew it and the note. HTTP 404 (none queued or held) and 409 (a Station took it, or it ended:
  use `mission cancel`) fail the command with that said.
- `ai6ctl mission settle <MISSION_ID> --reason <TEXT> [--operation <ID>]` files a claimed Mission's brief
  as failed with the reason when its Station no longer answers (HTTP 409 otherwise: use
  `mission cancel`); prints `MISSION STATION STATE`.
- `ai6ctl station queue list <STATION>` prints the Missions waiting in that Station's own queue
  (`MISSION OPERATION STATE FAILURES RETRY_IN AGENT WAITING`, as it last checked in);
  `ai6ctl station queue drop|reload <STATION> <ENTRY> [control options]` ask the Station to end an
  entry (a Mission waiting to start fails with a reason, one waiting to resume is abandoned) or to
  clear its retry wait, and print the control's outcome as `mission cancel` does.
- `ai6ctl sleeper list <OPERATION>` prints `SLEEPER TRIGGER ENABLED AUTHORIZATION NEXT LAST LAST_MISSION LAST_STATE WHY PIN LOADOUTS LOADOUT_PROBLEM SWEEP DELETED_MISSION LAST_REASON`
  (`mission.read`; WHY is why the latest window has not fired, PIN why the Agent it is pinned to cannot take
  it, DELETED_MISSION the handle of its standing Mission when that was deleted,
  LAST_REASON the last window's outcome reason, or why no Station has taken it while it is `new`, each `-` when there is nothing to
  say). `ai6ctl sleeper authorize|revoke|disable|enable|renew <OPERATION> <NAME>` and `ai6ctl sleeper fire
  <OPERATION> <NAME> [--supersede]` print `SLEEPER STATE WINDOW` (`mission.control`): authorize approves the roster's
  current definition, revoke withdraws it, disable and enable stop and resume it, renew gives
  one whose standing Mission was deleted a new Mission (409 otherwise), fire runs it now outside
  its schedule. A refusal prints the gateway's words (409 for an unauthorized or edited Sleeper, or a standing one
  whose Run is in flight without `--supersede`, 422 for authorizing one whose pinned Agent is retired, not posted
  to the Operation or without its role).
- `ai6ctl mission resume <MISSION_ID> [--message <TEXT>]` resumes a parked, blocked or
  stalled Mission now, sending `--message` to the Agent.
- `ai6ctl charge show <SCOPE>` reads `GET /v1/user/charges/{scope}` and prints `SCOPE AGENT REVISION ROUTE`: the Agent and the roster revision and route (handler, model, pool) of the Run that took its last turn, `-` for what is not recorded. Then a line per wake asked for: `WAKE ID waiting|started TURN_AT REASON`.
- `ai6ctl charge acknowledge <SCOPE>` posts to `/v1/user/charges/{scope}/acknowledge` and prints `CHARGE	ACKNOWLEDGED` and the scope; exit 1 on a refusal.
- `ai6ctl charge wake <SCOPE>` (also `charges wake`) posts to `/v1/user/charges/{scope}/wake` and prints `CHARGE	WAKE` and `SCOPE<TAB>STATE`, `STATE` being `requested`, `pending` or `running`; then `TURN running SINCE`, or `BLOCKED REASON` for a wake no Station can take yet. `--wait [--within SECS=60] [--every SECS=2]` looks at the charge until a Station starts the turn and prints it (`CHARGE TURN`, then `SCOPE TURN_AT STATION RUN`). Exit 0: started, or nothing to wait for; 1: refused, or the wake is gone; 3: the time was up.
- `ai6ctl charge attach <SCOPE> [OPTIONS]` and `ai6ctl mission attach <MISSION_ID> [--operation <ID>] [OPTIONS]`
  (`OPTIONS`: `--after <SEQ>`, `--connect-timeout <SECONDS>`, `--hello-timeout <SECONDS>`, `--leave-wait <SECONDS>`) attach to a live Run through the gateway's `GET /v1/socket/attach` WebSocket: a charge's
  standing Run (`SCOPE` is `m`, `operation:CODENAME` or `station:ID`; needs `charge.converse` on it) or a
  Mission's live Run (needs `mission.control` on its Operation; the Operation is looked up when not
  given, as for `mission cancel`). The Run's history is replayed, then what it shows follows, one
  line each on standard output: `attached as CLIENT` first, then `[SEQ] KIND: TEXT` (`SEQ` is `-` for a frame
  meant for this client alone). `KIND` is `text`, `tool`, `plan` or `completed` for what the Agent does
  (a tool call or a plan is shown as such), else `prompt from WHO`, `turn begun|ended by WHO`,
  `permission N: TOOL (DETAIL) options: ID (LABEL), ...`, `answered N by WHO: OPTION`, `PERSON attached|detached`,
  `interrupted by WHO`, `ready: busy B, attached N, last SEQ` (the replay is over), `closed: REASON`
  and `error: REASON`; a kind not known prints as `KIND: DATA`. Newlines in text show as `
`. `--after SEQ`
  replays only frames after that number. `--connect-timeout` (default 10; 0 for no limit) bounds the TCP
  connection, TLS and the WebSocket handshake each, `--hello-timeout` (default 15; 0 for no limit) the gateway's answer
  once attaching, and `--leave-wait` (default 2; 0 does not wait) the closing handshake after you leave; the
  global `--timeout` does not apply to an attachment, which lasts as long as you stay. An error code the printer
  does not know is shown as the gateway sent it. Lines read from standard input: text is a prompt to the
  Run (`//text` sends `/text`); `/answer N OPTION`, `/allow N`, `/refuse N` (options `allow`, `refuse`) answer
  permission request `N` (the first answer decides); `/interrupt` stops the turn under way (needs
  `mission.control`, or `station.configure` for a Station's charge, beyond attaching);
  `/detach` or the end of input leaves. A request the gateway refuses (`forbidden`, `bad_request`,
  `busy`, ...) prints `gateway: CODE: MESSAGE` on standard error and the attachment goes on, as does a
  mistyped `/` line. Leaving, by either way or by closing the connection, does not stop the Run. Exit `0`
  on leaving or when the Run closes; `1` with `ai6ctl: refused: CODE: MESSAGE` when the gateway refuses
  the attachment, and with a message when the connection fails or ends first. The token is sent in the first
  WebSocket frame only, never in the URL, and is printed nowhere. `https` gives `wss` with the same
  trust as the other commands (public roots and the CA file); `http` gives `ws`.
- `ai6ctl agent dial <URL> (--peer <ID>... | --trust-store <DIR>) [--identity <FILE>] [--method noise|webcrypto]
  [--dial-timeout-seconds <N>] [--proof-timeout-seconds <N>] [--max-line-bytes <N>]` (defaults 10 s, 15 s and
  16 MiB) connects to a person's own
  agent over a coqui-agentic-peer link and carries its ACP lines, one JSON-RPC message per line, on standard
  input and output until either ends. It reads no Universal Exports origin or token and needs no sign-in.
  The agent must prove a key named by `--peer` (repeatable) or accepted by the trust store `--trust-store`
  names, or the command exits `1` with `ai6ctl: the remote did not prove itself: ...` before anything of the
  agent reaches standard output; an address alone is never trusted. Standard error holds `this side's peer
  ID: ID`, `proving by METHOD` and, once the key is proved, `connected to ID`: a program that starts it waits
  for that line before it speaks. Standard output holds only the agent's lines. It does not reconnect; exit
  `0` when the caller closes standard input or the agent closes the link, `1` otherwise. The identity and
  the trust store are the home's the environment variable `AGENTIC_PEER_HOME` names, else this user's;
  `--identity` names a key file instead. The global `--ca-file` is the roots a `wss://` certificate must
  chain to (without it the in-band proof alone decides who the remote is).
- `ai6ctl agent pair <URL> [--identity <FILE>] [--store <DIR>] [--pin-file <FILE>] [--ca-file <FILE>]
  [--timeout-seconds <N>] [--method noise|webcrypto]` pairs with an agent's waiting `pair-accept` using the
  PIN it shows. The PIN is read from `--pin-file`, else from the first line of standard input, never from an
  argument, and is neither written nor printed. Prints the agent's peer ID on standard output and records its
  key in the trust store (`--store`, else the home's), so `agent dial` can then name it with `--peer`.
- `ai6ctl liaison loopback --url <URL> (--peer <ID>... | --any-paired-peer) [--identity <FILE>] [--listen <ADDR>]
  [--token-file <FILE> | --no-token] [--origin <ORIGIN>...] [--forward-header <NAME>...] [--answer-timeout <SECONDS>]`
  serves the standard A2A HTTP binding on a loopback address and carries it over a proven agentic-peer
  link to Liaison. It reads no Universal Exports origin or token and needs no sign-in. `--url` (env
  `COQUI_A2A_URL`) is the link, `ws://` or `wss://`; `--peer` pins the remote's id, repeatable (the gateway
  prints its id at start), and `--any-paired-peer` instead accepts every peer paired in the user's link trust
  store; `--identity` is this side's key file (default: the user's, in the link home); `--listen` (env
  `COQUI_A2A_LISTEN`) must be a loopback address, default `127.0.0.1:0`; the global `--ca-file` is the roots a
  `wss://` certificate must chain to (without it the in-band proof alone decides who the remote is). Every
  request must present the bearer token in `--token-file` (env `COQUI_A2A_TOKEN_FILE`; default
  `a2a-loopback.token` in the link home, made the first time, refused when other users can read it);
  `--no-token` serves without one. `--origin` (repeat) lets a page from that Origin use the endpoint,
  `--forward-header` (repeat) passes a header to the remote, `--answer-timeout` is how long the remote has to
  say anything to an operation (default: the library's). Standard output: the endpoint's URL, then the token
  file's path unless `--no-token`; it runs until stopped and dials again after the link ends. Timings, all in whole seconds with no floor or ceiling: `--dial-timeout-seconds` (default 10), `--proof-timeout-seconds` (15), `--heartbeat-seconds` (15) with `--heartbeat-misses` (3 intervals unheard, a count) after which the link is taken as lost, and the wait before dialing again, `--backoff-start-seconds` (1) doubling up to `--backoff-max-seconds` (30).
  Exit `1` when the remote proves a key that is not a peer named, or its certificate is refused.
- `ai6ctl exec <MISSION_ID|RUN_ID> [--agent <CODENAME>] [--message <TEXT>]` executes a Mission or a
  Run through the same controls: a Run ID found on the board resumes (`resume`, `--message`), anything else
  is a Mission and starts its next Run (`retry`, `--agent`). Needs `mission.control`. The Station takes both
  through its one execute step.
- `ai6ctl run interrupt <RUN_ID>` stops the Run's current turn; it finds the
  Run's Operation and Mission on the board and names the Run, so the request is
  refused (HTTP 409) if the Mission has moved on to another one.

Shared options: `--operation <ID>` (Mission commands only; found from the board when
omitted, and required for a Mission with no registered Run), `--idempotency-key
<KEY>` (default: unique per invocation; repeating a key returns the first request's
control) `--wait <SECONDS>` (default `10`; `0` returns once queued) and `--poll-interval <SECONDS>` (default `0.5`).

Output: a header `CONTROL\tACTION\tMISSION\tSTATION\tSTATUS\tSTATE\tREASON` and one row;
`STATUS` is `queued`, `delivered`, `applied`, `rejected`, `expired_undelivered` (no Station took it) or
`expired_unanswered` (a Station took it and never answered), `STATE` the Mission state the Station reported and
`REASON` why it rejected or expired (an expired control names the Station and, when none took it, its last check-in);
`-` for empty values. A control a Station has taken is followed by `delivered: N s after it was asked, applied: ...`
(`never` until it applies), a cancel routed past unreadable records by one `passed over, unreadable: FAMILY "KEY" (POSITION)` line each, and an open one by its `waiting:` line.
Exit `1` when the control was rejected or expired (the message says whether a Station took it), or the request was refused.

### Green ink and class authorisations

`--operation <ID>` is required; IDs are encoded as single path segments. Every decision is
signed by the token's person and audited with the step, never the Agent's reason.

- `ai6ctl green-ink list --operation <ID> --expired` (`approval.decide`): the requests that
  expired undecided, the newest first, from `GET .../green-ink/expired`. Header
  `REQUEST\tMISSION\tAGENT\tSTEP\tTARGET\tEXPIRED_UNIX\tREASON\tRECOMMENDED\tRECOMMENDED_BY\tPARKED_BECAUSE\tREJECTED_BEFORE`, the last
  three for a question a charge referred, `-` otherwise. `ai6ctl green-ink rearm <REQUEST_ID>
  --operation <ID> [--expires-in <SECONDS>] [--note <TEXT>]` opens one again and prints it as
  `list` does; `ai6ctl green-ink revoke` takes `--reason <TEXT>`, kept on the record.
- `ai6ctl green-ink list --operation <ID>` (`approval.decide`): the steps waiting for a
  decision, oldest first, from `GET .../green-ink`. Header
  `REQUEST\tMISSION\tAGENT\tSTEP\tTARGET\tEXPIRES_UNIX\tON_EXPIRY\tRECOMMENDED\tREASON\tRECOMMENDED_BY\tRECOMMENDED_WHY\tPARKS_BECAUSE\tREJECTED_BEFORE\tNO_REWORK`;
  the reason is the Agent's untrusted text, `RECOMMENDED_BY` to `PARKS_BECAUSE` are a charge's of a question it referred
  (`-` otherwise), `REJECTED_BEFORE` is `BY at UNIX: NOTE` of the last question about the same Report a person rejected,
  and `NO_REWORK` says why `rework` and `say` are refused for it, `-` when they are not.
- Every green ink decision (`approve`, `reject`, `rework`, `say`, `answer`) names the revision read:
  `--revision N`, or, when it is omitted, the request is read, its revision shown on stderr and
  sent; a revision after the first is signed only at a terminal (asked `[y/N]`) or with `--revision`.
  A refusal prints the gateway's sentence (`409`: another revision waits, the request was sent back,
  or it was decided, and by whom).
- `ai6ctl green-ink approve <REQUEST_ID> --operation <ID> [--expires-in <SECONDS>] [--note
  <TEXT>]` (default one hour, at most a year), `ai6ctl green-ink reject <REQUEST_ID>
  --operation <ID> [--reason <TEXT>]` and `ai6ctl green-ink revoke <REQUEST_ID> --operation
  <ID>` (withdraws an approval; the Station then revokes a credential leased against it)
  print `REQUEST\tSTEP\tTARGET\tDECISION\tSIGNER\tEXPIRES_UNIX\tREVOKED_BY`. A request
  already decided another way, or expired, is HTTP 409; revoking an undecided one is 404.
- `ai6ctl class-authorizations list --operation <ID>` (`approval.class`) and
  `ai6ctl class-authorizations revoke <ID> --operation <ID>` print
  `CLASS\tKINDS\tTARGET\tAGENTS\tROLES\tCLEARANCE\tUSES\tEXPIRES_UNIX\tSTATE`; `USES` is
  `uses/max` or `uses`, `STATE` `live`, `used up`, `expired` or `revoked`.
  `ai6ctl class-authorizations grant <OPERATION> <CLASS>... --target <PATTERN> --expires-in
  <SECONDS> [--agent <ID>]... [--role <ID>]... [--proposed-role <ID>]... [--clearance-min <LEVEL>]
  [--max-uses <N>]` (`POST .../class-authorizations`) signs one as the caller, audits it as
  `class_authorization.created` and prints the new row; the expiry is required, and the gateway
  refuses one with neither an Agent nor a role, or beyond `green_ink_max_grant`.

### Held briefs

- `ai6ctl mission issues <MISSION> --operation <ID>` (`mission.read`): from `GET
  .../missions/<MISSION>/issues`, tables `ISSUE\tRELATION\tSTATE\tPHASE\tQUESTION\tURL` and
  `ENTRY\tKIND\tISSUE\tSTATE\tURL_OR_REASON`; never an issue's text.
- `ai6ctl issues link|unlink|accept|comment|update <TRACKER:ITEM> --mission <ID> --operation <ID>`
  and `ai6ctl issues create <TRACKER> --operation <ID> --title <TEXT> [--body] [--label]...
  [--issue-type] [--priority] [--parent] [--mission]`: the routes of the same names; prints the
  issue or proposal and its state.
- `ai6ctl issue-proposals list --operation <ID>` (`mission.read`): header
  `ID\tSTATE\tPROPOSER\tMISSION\tISSUES\tFINDINGS\tDROPPED`, never their text.
  `ai6ctl issue-proposals approve <ID> --operation <ID> [--mark-ready]` and `reject <ID> --operation
  <ID> [--reason <TEXT>]` (`issue.create`; `--mark-ready` also `mission.create`).
- `ai6ctl mission-proposals list|show --operation <ID>` (`mission.create`): `list` prints
  `ID	PROPOSER	PARENT	TITLE	AGENT	ROLE	VETTING`, `show <ID>` one `name	value` line per field and
  a `finding` line each; both from `GET .../mission-proposals` (the first 100), text shown with
  control characters replaced. `approve <ID>` and `reject <ID>` print `ID	STATE	HANDLE`; an
  approval the placement dry run refuses is HTTP 409 with the reasons.
- `ai6ctl quarantine lift AGENT --reason TEXT (--operation <ID> | --all) [--reset | --keep]`: the
  answer is `AGENT	LIFTED	MISSIONS	STALLS	BUDGET_STOPS	BLOWN	COUNT` (the incident counts held at
  the lift and `reset`, `kept` or `default`); `quarantine list` adds the same three counts.
- `ai6ctl held-briefs summary --operation <ID>` (`mission.read`): `GET .../held-briefs/summary`, with no text of the
  brief. Header `KEY\tSOURCE\tTITLE\tHELD_UNIX\tKINDS\tHANDLE\tELIGIBLE_UNIX\tREASON`; the title is `-` when the gateway left it out; `ELIGIBLE_UNIX` (when a rate hold ends and the brief is vetted again) and `REASON` (the Station's words for the rate) are `-` for a brief held for anything else;
  kinds are joined by `,`; source and title are shown with invisible characters made visible, as `list` does.
- `ai6ctl held-briefs list --operation <ID>` (`mission.create`): the briefs vetting held,
  oldest first, from `GET .../held-briefs`. Header `KEY\tSOURCE\tTITLE\tHELD_UNIX\tFINDINGS`;
  findings are `kind: detail (related)` joined by `; `. The brief's body is never printed;
  its source and title show each character that renders as nothing by code (`<U+200B>`) and
  a run of tag characters as the text it spells (`<tags: ...>`).
- `ai6ctl held-briefs release <KEY> --operation <ID>` and `ai6ctl held-briefs refuse <KEY>
  --operation <ID> [--reason <TEXT>]` print `KEY\tSTATE` (`queued` or `refused`); repeating
  one prints the same, a key the Operation neither holds nor decided is HTTP 404, and a brief
  already placed or finished is HTTP 409.
- `ai6ctl held-briefs confirm <KEY> --operation <ID>` files a brief held with a `landed` finding (its tracker proved
  the work already on its branch) as done, `already_implemented`, naming who confirmed it, and prints `KEY	already_implemented`;
  a brief held for anything else is HTTP 409.

## Environment variables

| Variable | Effect | Default |
| --- | --- | --- |
| `UNEX_URL` | Universal Exports origin; overridden by `--server`. | `[unex] url` of `ai6.cfg`, else `http://127.0.0.1:7082` |
| `UNEX_CA_FILE` | PEM certificate authorities trusted besides the system's roots; overridden by `--ca-file`. | `[unex] ca_file` of `ai6.cfg`, else the system's roots alone |
| `UNEX_CLIENT_CERT` | Keystore client certificate selection; overridden by `--client-cert`. | `[unex] client_cert` of `ai6.cfg`, else `auto` |
| `AI6_CONFIG` | The `ai6.cfg` to read `[unex] url`, `ca_file` and `client_cert` from; must exist when set. | The search of the `ai6` command |
| `UNEX_ACCESS_TOKEN` | User bearer; required by every command except `health`, unless `--negotiate` gets one. | None |
| `UNEX_AUTH` | `negotiate`: `--negotiate` for every command. Any other value is an error. | None |

## Exit status

`0` on success, `1` for connection/API errors (the message names the permission a `403`
needs), a missing item or a rejected or expired control, `2` for invalid arguments.

## Gotchas

- The only writes are the controls, green ink decisions and access and account changes above; no flag accepts the
  Station channel bearer or a terminal-attachment token. `login --first-start` reads the Station token file of a
  first-start gateway itself (owner-only, never printed or taken from a flag) and asks `POST
  /v1/station/first-start-access-tokens` for the sign-in of the account that owns the file; a gateway that is not a
  first start refuses it (403) and the way in is the password. A gateway that takes no shared Station token answers
  `401` naming that sign-in, and it is passed on. Any other refusal, such as the `401` of a second
  install's gateway, names the token file that was read and `AI6_CONFIG` (or `--config`) as the way to name that
  install's `ai6.cfg`.
- `mission <ID>` and `run <ID>` still show; a Mission or Run literally named
  `cancel`, `retry`, `resume` or `interrupt` is shown with `ai6ctl missions` or
  `ai6ctl runs` instead.
- A control that times out under `--wait` exits `0` with its open status; the Station may
  still apply it.
- The access token is read only from the environment, never from an argument, so it
  does not appear in shell history or process listings.
