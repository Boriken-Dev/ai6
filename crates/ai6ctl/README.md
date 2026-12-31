# ai6ctl

[![Version](https://img.shields.io/badge/version-0.1.0--dev-blue.svg)](https://github.com/Boriken-Dev/ai6/blob/main/CHANGELOG.md#unreleased)
[![Rust version](https://img.shields.io/badge/rust-1.89%2B-blue.svg)](https://github.com/Boriken-Dev/ai6/blob/main/Cargo.toml)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/Boriken-Dev/ai6/blob/main/LICENSE)
[![Docs](https://img.shields.io/badge/docs-latest-blue.svg)](https://boriken-dev.github.io/ai6/)
[![CI](https://img.shields.io/github/actions/workflow/status/Boriken-Dev/ai6/test.yml)](https://github.com/Boriken-Dev/ai6/actions/workflows/test.yml)

The AI6 operator command. **`ai6ctl` reads and controls Stations, Agent roles, Missions
and Runs through Universal Exports, AI6's authenticated public API** — never on a
Station directly. See the [command header](AGENTS.md).

## Features

- Reads health, Stations and the Headquarters Station, Operation-scoped Agent roles,
  Missions and Runs.
- Manages the configuration records kubectl-style: `get`, `apply -f` (any documents, all or
  none, `--dry-run`), `edit`, `set`, `unset`, `delete` and `api-resources`, each under the
  person's own actions.
- Cancels, retries and resumes Missions and interrupts Runs; the Station holding the
  Mission decides and reports, and `ai6ctl` waits for its outcome.
- Signs green ink: lists the steps Agents wait to take, approves, rejects or revokes them,
  and lists or revokes class authorisations.
- Serves Liaison's A2A link as the standard A2A HTTP binding on loopback (`liaison loopback`).
- Carries ACP over a proven peer link to a person's own agent on its standard input and output (`agent dial`), and pairs with its PIN (`agent pair`): what Outer Office's desktop app starts as a child.
- Uses only a user bearer token; it never accepts M's credential or a
  terminal-attachment token.
- Signs in for one command with the Kerberos ticket the computer holds (`--negotiate`), and revokes the
  token at its end.
- HTTPS everywhere except loopback HTTP, with client certificates from the OS keystore.

## Installation

`ai6ctl` is part of the AI6 workspace and is not published separately:

```console
cargo install --path crates/ai6ctl
```

On Linux and macOS `--negotiate` needs `--features negotiate`, which builds with the system's Kerberos
development files and libclang (`libkrb5-dev` and `libclang-dev` on Debian). On Windows it is always there.

## Quick start

```console
export UNEX_URL=https://exports.example   # or [unex] url in ai6.cfg
export UNEX_ACCESS_TOKEN=...              # from POST /v1/auth/login, or `ai6ctl login --name NAME`
ai6ctl health
ai6ctl stations
ai6ctl station station-007
ai6ctl agent-roles --operation G
ai6ctl missions --operation G
ai6ctl mission mission-007
ai6ctl runs --state working
ai6ctl run provider-id-007
ai6ctl run interrupt provider-id-007
ai6ctl mission resume mission-007 --message "The review is unblocked; carry on."
ai6ctl mission cancel mission-007
ai6ctl mission retry mission-007 --agent 008
ai6ctl green-ink list --operation G
ai6ctl green-ink approve green-ink-5c1e... --operation G --expires-in 1800 --note "main only"
ai6ctl green-ink reject green-ink-9a02... --operation G --reason "not before the audit"
ai6ctl class-authorizations list --operation G
ai6ctl held-briefs summary --operation G
ai6ctl held-briefs list --operation G
ai6ctl held-briefs release source_jira--OPS-12 --operation G
```

## Command line

| Command | Does |
| --- | --- |
| `health` | `GET /health` (liveness), then `GET /ready`; fails with the reason when the gateway is not ready |
| `events --operation <ID> [--mission \| --station \| --sleeper \| --charge \| --run <ID>] [--since <T>] [--follow] [-o json]` | Read the Operation's timeline (needs `audit.read`), newest page or forward from `--since` (Unix seconds or `15m`, `2h`), going on from its cursor with `--follow`; a partial read is marked `PARTIAL READ` |
| `describe station\|operation\|sleeper\|charge\|mission\|run <ID>` | State, why it is blocked, revisions, lease, last turn and start, verdict and delivery, joined from what the gateway answers you may read; `--operation` names a Sleeper's Operation |
| `sources follow-up --operation <ID> <REPORT>` | Queue follow-up work on a Source item whose Mission was deleted (needs `mission.create`) |
| `stations`, `station <STATION_ID>` | Station health, HQS status, capacity, roles, authorized Operations, and the host's CPU, load and memory with their sample time (`unknown` when not reported) |
| `agent-roles --operation <ID>` | Role purpose and policy visible with `agent.read` |
| `pools --operation <ID>` | Pool accounts the Operation may draw from: Runs, quota used, limited until and tokens today (`pool.read`) |
| `pools usage <POOL> <ACCOUNT> --operation <ID>` | Reads an account's usage from its provider now (`pool.read`; a reading made a moment ago is reused) |
| `pools --assistant` | The accounts no Operation draws from, which Moneypenny's routes use, while limited or holding a quota window (`config.read` on `config:assistant`) |
| `pools clear-limit <POOL> <ACCOUNT> --assistant` | Lifts the limit of one of those accounts (`config.manage` on `config:assistant`, audited) |
| `pools login [SERVICE] [--method ID] [--pool ID] [--account NAME] [--station ID] [--operation ID] [--again]` | Lists the services, or adds an account by signing in to one on a Station (`pool.manage`; a key also takes the right to store secrets); `--json`, `--input NAME=VALUE` and `--secret-stdin` for a program |
| `pools rename <POOL> [ACCOUNT] --to <NAME>` | Renames a pool or one of its accounts, with every record that names it (`config.manage` on `config:pool`) |
| `pools move <POOL> <ACCOUNT> <TO_POOL>` | Moves an account with its login to another pool of the same service (`config.manage` on `config:pool`) |
| `pools remove <POOL> [ACCOUNT]` | Removes a pool with its logins, or one account and its login (`config.manage` on `config:pool`, and `pool.manage` to forget a login) |
| `pools clear-limit <POOL> <ACCOUNT> --operation <ID>` | Lifts an account's provider limit (`pool.manage`, audited) |
| `pools add-station <POOL> <ACCOUNT> <STATION> --operation <ID>` | Lets one more Station hold the account's sealed login; a Station holding it makes the change at its next check-in (`pool.manage`, audited) |
| `pools remove-station <POOL> <ACCOUNT> <STATION> --operation <ID>` | Stops sealing the login to a Station, dropping its copy (`pool.manage`, audited) |
| `pools remove-login <POOL> <ACCOUNT> --operation <ID> [--sign-out]` | Forgets the account's login; with `--sign-out` a Station holding it first signs it out at the provider and keeps it if that fails (`pool.manage`, audited) |
| `missions [--operation <ID>]` | Visible Missions and their Run counts |
| `mission <MISSION_ID> [--operation <ID>]` | One Mission and its Runs; `--operation` disambiguates a repeated ID |
| `runs [--operation <ID>] [--mission <ID>] [--state <STATE>]` | Authorized Runs, filtered |
| `run <RUN_ID>` | One Run |
| `mission cancel <MISSION_ID>` | Stops the live Run, if any, and abandons the Mission |
| `charge attach <SCOPE> [--after <SEQ>] [--connect-timeout <SECONDS>] [--hello-timeout <SECONDS>] [--leave-wait <SECONDS>]` | Attaches to a charge's live Run (`charge.converse`): its history and what it shows, a line each; typed lines prompt it, `/answer`, `/allow`, `/refuse`, `/interrupt` and `/detach` act on it |
| `charge acknowledge <SCOPE>` | Records that you saw the charge fail its last turns (`charge.converse` and the scope's control): its "failed its last turn" item of the bell's list ends and the Station stops counting the failure |
| `charge wake <SCOPE>` | Asks the charge to run its next turn now (`charge.converse` and the scope's control); says `requested`, `pending` (a wake already waits) or `running` (a turn is under way, so no second one is asked for), and why a waiting one cannot be taken yet; `--wait` waits for the turn it starts (exit 3 when `--within` is up) |
| `mission attach <MISSION_ID> [--operation <ID>] [--after <SEQ>] [--connect-timeout <SECONDS>] [--hello-timeout <SECONDS>] [--leave-wait <SECONDS>]` | The same for a Mission's live Run (`mission.control`) |
| `mission retry <MISSION_ID> [--agent <CODENAME>]` | Queues a stalled or finished Mission again as a new run |
| `mission retake <MISSION_ID>` | Queues the failed Mission of a Source's item again, once per failed Run (`mission.create`); a second ask is refused naming the first |
| `mission resume <MISSION_ID> [--message <TEXT>]` | Resumes a parked, blocked or stalled Mission now |
| `exec <MISSION_ID\|RUN_ID> [--agent <CODENAME>] [--message <TEXT>]` | Executes a Mission or a Run: a Mission starts its next run (`mission retry`); a Run that ran is resumed with its Mission (`mission resume`) |
| `run interrupt <RUN_ID>` | Stops the Run's current turn; its Mission waits, blocked |
| `green-ink list --operation <ID> [--expired]` | The steps Agents wait to take with green ink (`approval.decide`), or those that expired undecided |
| `green-ink rearm <REQUEST_ID> --operation <ID> [--expires-in <SECONDS>] [--note <TEXT>]` | Opens an expired, undecided step again |
| `missions verdict <MISSION> <confirmed\|disputed\|failed-verification> [--note <TEXT>] [--run <RUN>] [--operation <ID>] [--override-deliverables <REASON>]` | Says what you found when you checked a Mission's outcome (`mission.verify`) |
| `missions probe <MISSION> [--wait <SECS>] [--run <RUN>] [--operation <ID>]` | Asks the Station to read back what a verifying Mission was to deliver and prints what it found (`mission.verify`) |
| `missions verify <MISSION> <done\|redispatch\|failed> --reason <TEXT> [--amend <TEXT>] [--run <RUN>] [--operation <ID>] [--override-deliverables <REASON>]` | Decides a Mission whose Run ended done: settles it, fails it, or queues its next run (`mission.verify`). A `done` over deliverables the Station does not find is refused, naming each with why; `--override-deliverables` gives the reason to pass over them, audited |
| `green-ink approve <REQUEST_ID> --operation <ID> [--expires-in <SECONDS>] [--note <TEXT>] [--revision <N>]` | Signs the revision of a waiting step you read (shown, and asked after the first unless `--revision`), as you, for an hour unless chosen |
| `green-ink reject <REQUEST_ID> --operation <ID> [--reason <TEXT>] [--revision <N>]` | Refuses the revision of a waiting step you read; the Agent is told the reason |
| `green-ink revoke <REQUEST_ID> --operation <ID> [--reason <TEXT>]` | Withdraws an approval before it expires |
| `class-authorizations list\|revoke [<ID>] --operation <ID>` | Standing approvals of a kind of step (`approval.class`) |
| `class-authorizations grant <OPERATION> <CLASS>... --target <PATTERN> --expires-in <SECONDS>` | Grant one (`--agent`, `--role`, `--clearance-min`, `--max-uses`) |
| `mission issues <MISSION> --operation <ID>` | The issues a Mission is linked to and what it posted, without their text (`mission.read`) |
| `issues link\|unlink\|accept\|comment\|update <TRACKER:ITEM> --mission <ID> --operation <ID>` | Link, unlink or accept an issue (`issue.link`), comment (`issue.comment`), change labels, state or assignees (`issue.update`) |
| `issues create <TRACKER> --operation <ID> --title <TEXT>` | Create an issue, optionally `--parent` and `--mission` (`issue.create`) |
| `issue-proposals list\|approve\|reject [<ID>] --operation <ID>` | What Agents asked to create (`mission.read`); approve, with `--mark-ready` (also `mission.create`), or reject (`issue.create`) |
| `mission-proposals list\|show\|approve\|reject [<ID>] --operation <ID>` | The child Missions Agents proposed (`mission.create`); `approve` files one as a Mission, and refuses a brief nothing can place with the reasons |
| `quarantine list` / `quarantine lift <AGENT> --reason <TEXT> (--operation <ID> \| --all) [--reset \| --keep]` | Quarantines with their incident counts; a lift says whether the count restarts (`agent.configure`) |
| `held-briefs summary --operation <ID>` | The briefs vetting holds, with no text of theirs (`mission.read`) |
| `held-briefs list\|release\|refuse [<KEY>] --operation <ID> [--reason <TEXT>]` | Briefs vetting held, with what it found; release one to the queue or refuse it (`mission.create`) |

Every command accepts `--server <ORIGIN>`, `--ca-file <PATH>` and `--timeout <SECONDS>` (default 5,
fractions allowed; `0` waits without limit), the time one HTTP request may take. `--ca-file` names
a PEM file of certificate authorities to trust for the gateway besides the public roots. The control commands need `mission.control`
on the Mission's Operation, take `--operation <ID>` (found from the board when omitted),
`--idempotency-key <KEY>`, `--wait <SECONDS>` (default 10; `0` returns once queued) and
`--poll-interval <SECONDS>` (default 0.5, how often they ask for the status while waiting),
and print the control's `STATUS`, the Mission's `STATE` and any `REASON`.

## Environment variables

| Variable | Purpose | Default |
| --- | --- | --- |
| `UNEX_URL` | Universal Exports origin; overridden by `--server`. | `[unex] url` of `ai6.cfg`, else `http://127.0.0.1:7082` |
| `UNEX_CA_FILE` | PEM file of certificate authorities trusted besides the public roots; overridden by `--ca-file`. | `[unex] ca_file` of `ai6.cfg`, else the system's roots alone |
| `UNEX_CLIENT_CERT` | Keystore certificate selection (`auto`, `none`, thumbprint or subject query); overridden by `--client-cert`. | `[unex] client_cert` of `ai6.cfg`, else `auto` |
| `AI6_CONFIG` | The `ai6.cfg` to read `[unex] url`, `ca_file` and `client_cert` from; must exist when set. | `ai6.cfg` in the user's, then the system's configuration directory |
| `UNEX_ACCESS_TOKEN` | User bearer required by every command except `health`, unless `--negotiate` gets one. | None |
| `UNEX_AUTH` | `negotiate` is `--negotiate` for every command; no other value is taken. | None |

With `auto`, a certificate is sent only on a server's request naming a CA under which
exactly one usable certificate was issued. If several match, the command fails naming them.
Select one by its SHA-1 or SHA-256 thumbprint or case-insensitive subject substring, or use
`--client-cert none` to send no certificate. The private key stays in the OS keystore.
The public roots and any configured CA file are trusted in every mode.
HTTP requests keep the proxy configuration of the environment (`HTTPS_PROXY`, `ALL_PROXY`,
`NO_PROXY`) in every mode: through an `http://` proxy's tunnel the TLS session, and the
certificate, is end to end with the gateway. An `https://` proxy that asks for a certificate is
answered by the same selection rule.

## Exit status

`0` on success, `1` for a connection or API error, a missing item, or a control the
Station rejected or no Station took in time, `2` for invalid arguments.

## Development

```console
cargo test -p ai6ctl
cargo clippy -p ai6ctl --all-targets -- -D warnings
```

The integration tests start a loopback Universal Exports gateway in-process, play a
Station that takes and answers controls, seed green ink requests and a class authorisation
in its Registry, and run the built binary against them.

## License

MPL-2.0. See [LICENSE](https://github.com/Boriken-Dev/ai6/blob/main/LICENSE).
