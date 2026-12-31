# Getting started

This page takes a machine that has nothing but one model account to a first Mission that AI6
has run and verified: a Station that finds the account, writes the records it needs to be kept,
and checks clean; the gateway that people sign in to; an Operation for one of your repositories;
and a Mission filed to it, which runs with nobody asked for anything. Every command here is one
the AI6 tests run (`crates/ai6/tests/first_run.rs` walks them from an empty home, with a stand-in
for the harness, on each of the three stores [below](#write-the-bootstrap-file), PostgreSQL only
where a test server is named), and every line of output is one they check for, except the `curl`
request, which is the one a test makes with its own client; [what the page leaves out](#not-covered-here) says
where it stops.

## What you need

- A harness that is installed and signed in to your model account: Claude Code (`claude`) or Codex
  (`codex`), found on the `PATH` of the user who starts AI6. AI6 does not ask for the account again;
  an Agent it writes uses the harness's own login.
- A checkout of this repository and the Rust toolchain it names (Rust 1.89 or later).
- A git repository to work on, with one commit in it.

## Build

From the repository root:

```console
cargo build --workspace --all-features
```

## Lay the program out

A Station looks for its provider libraries (the handlers of Claude and Codex, the terminals and
the safe houses) in the directory that holds the `ai6` program and in `../lib/ai6` beside it, so no
setting names them. One command makes that layout, with the programs in `bin/` and every provider library (the handlers of Claude and Codex, the terminals, the safe houses and the host's own accounts) in `lib/ai6/`:

```console
cargo run -p ai6 --features cli --example package -- ai6-home
mkdir -p ai6-home/config
```

The command also builds the library that checks the passwords of the host's own accounts, which on
Linux needs PAM's development files (`libpam0g-dev` on Debian, `pam-devel` on Fedora).

The command then loads what it laid out the way a Station does and refuses a layout a Run could not use: a handler whose harness has no terminal provider to suit it (`pty` for one that may want a terminal, `pipe` for one that speaks JSON), or no safe house. It names the library to build (`ai6_terminal_pty`, `ai6_terminal_pipe`, `ai6_safehouse_git`), which `cargo build --workspace --all-features` builds along with the rest; a build of some of the packages alone leaves them out.

A release archive has the same tree, so installing a release is unpacking it. The libraries are the shared libraries Cargo built (`.so` on Linux, `.dylib` on macOS, `.dll` on Windows). A
`[station.plugins] paths` of your own, or `--plugin-path` on the command, replaces the two
directories, and the start-up log names the directories the Station scanned.

## Write the bootstrap file

The bootstrap file says where the records live. This one keeps them in a SQLite file beside it.
Write it as `ai6-home/config/ai6.cfg`, with the absolute path of that directory in the `location`:

```toml
[provider]
location = 'sqlite:/absolute/path/to/ai6-home/config/ai6.db'
```

Nothing else is needed. The Station and the gateway keep their state in the user's state
directory (`AI6` under `$XDG_STATE_HOME`, by default `~/.local/state/AI6`, on Linux), which is how
a Station finds the token the gateway makes for it.

That file holds the configuration and the Registry (the Missions, their Runs and the audit). The
rest of this page is the same with the Registry kept either of two other ways:

- **In files.** Add the absolute path of a directory as the Registry's:

  ```toml
  [registry]
  location = '/absolute/path/to/ai6-home/registry'
  ```

  The configuration stays in the database above. A directory of configuration files takes no
  changes, so a `[provider] location` naming one leaves the first start nowhere to write the
  records below, and `ai6ctl set` nowhere to register an Operation.
- **In PostgreSQL**, with the configuration: give `[provider] location` a `postgres://` URL in place
  of the SQLite file. [Shared Registry](stations.md#shared-registry) says how the server is
  verified over TLS, and where its password goes.

## Start the gateway

The gateway, `universal-exports`, is what people and the `ai6ctl` command sign in to. With a
listener on loopback and no keys configured it needs none:

```console
./ai6-home/bin/universal-exports --config ./ai6-home/config/ai6.cfg
```

It listens on `127.0.0.1:7082` unless `[unex] listen` in the bootstrap file or `--listen` names
another loopback address (the rest of this page says `PORT` where it matters). A listener beyond
loopback is refused until its keys are configured. The start says that sign-in is the host's own
accounts and that the account running the gateway is its chief:

```text
sign-in is the host's own accounts, and person:1000 (the account running the gateway) is chief
```

The gateway makes a token for Stations in its state directory as `station-token`, readable by its
owner alone, and never prints its value; a Station run by the same user on the same machine reads
the token from there. The tests check these facts on Unix only.

Passwords are checked by the host's own accounts, through the `coqui_access_system` library, which the
gateway loads from `lib/ai6` beside its program (the package above holds it). A password the host
does not accept is refused as wrong (401). On Linux the host also needs a PAM service file for it,
`coqui-access` in `/etc/pam.d`, with an `auth` and an `account` line
([the host's own accounts](access.md#the-hosts-own-accounts)). Without it the gateway serves and signs
nobody in with these accounts, and the start says so before anybody tries. Where the host has a `login`
or `system-auth` service of its own, the gateway checks under it instead and says so (make `coqui-access`
for a service of its own); where it has none, the start prints the one command the host's administrator
runs as root. That service's own rules hold (under `login`, for
one, `/etc/nologin` and what `pam_access` allows), so an account can sign in here with its password only if
it could log in at the host; what it may do then is what the access rules give it, and they name nobody but
the account that runs the gateway. The next steps need no password.

## Start the Station

In another terminal, as the same user:

```console
./ai6-home/bin/ai6 serve --config ./ai6-home/config/ai6.cfg
```

`--listen` names the address the Station listens on; `ai6 serve --help` shows its default. On its
first start, with an empty roster, the Station writes what it needs to be kept, once, and says so in
its log (`first start: seeded agents 007; charges m station:*`):

- One [Agent](agents.md) for each harness it found on the `PATH` or in your `~/.local/bin`, named `007`, `008` and so on,
  on the harness's own login. With Claude Code alone that is `007`. A Run is given the `PATH` the
  Station was started with, so the Agent needs no setting for it.
- [Charges](charges.md) for M and for every Station (`m` and `station:*`), kept by the first of
  those Agents, so no Mission is refused for want of a charge and `ai6 config check` has no
  `charge-missing` to report.

To see that the Claude handler loaded, ask the Station, with the token it keeps in its state
directory (`api-token`, in `AI6` beside the gateway's `station-token`), at the address it listens on:

```console
curl -H "Authorization: Bearer $(cat "${XDG_STATE_HOME:-$HOME/.local/state}/AI6/api-token")" http://ADDRESS/internal/agent-handlers
```

The answer names `claude` among its handlers.

## Check the records

Stop the Station and run:

```console
./ai6-home/bin/ai6 config check --config ./ai6-home/config/ai6.cfg
```

It loads the records as a Station starting on this build would and changes nothing. It exits 0, and
its last line is `every record reads and the policy refuses nothing`. A finding the policy only
reports (the Agents run on the harness's login, which the `default` policy reports) is printed
above that line and does not fail the check; one it refuses does, and the check exits 1.

Start the Station again with the same command: the second start writes nothing, because the
records are written only into a family that has none, never over a record, and each writing is
audited as `config.seeded`.

## Sign in

On a first-start gateway (the one above: on loopback, with no `[unex] station_token` of its own)
the account that runs it is its chief, and `ai6ctl` signs in as that account without a password,
by reading the owner-only token file the gateway keeps. The token it prints is the one every
other `ai6ctl` command is given:

```console
export UNEX_ACCESS_TOKEN=$(./ai6-home/bin/ai6ctl login --first-start)
```

`ai6ctl` finds the gateway at `http://127.0.0.1:7082`; for another address, give `--server` to
each command, or set `UNEX_URL`. The token lasts what an ordinary sign-in does. A gateway that
listens beyond loopback, or has its keys configured, refuses this sign-in and `ai6ctl` says to use
the password.

## Register an Operation and file a Mission

An [Operation](operations.md) is the work a repository is for. Register one for yours, then file a
Mission to it (the repository's path must be absolute):

```console
./ai6-home/bin/ai6ctl set operation demo name=demo path=/absolute/path/to/your/repository
./ai6-home/bin/ai6ctl missions create --operation demo --title first --prompt "Write hello.txt that says hello, and commit it."
```

The first prints `operation/demo configured`, the revision it made, and what it also seeded
(`seeded agents 007-demo; charges operation:demo`): registering the Operation writes a charge for
it, `operation:demo`, kept by an Agent of its own (`007-demo`) that holds `00` on that Operation
alone. The second prints the Mission's handle and its UID, as `demo-1 (UID) queued`; the handle is
what you type from then on. The Mission may be filed the moment the Operation is: a Station that has
not read the Operation yet reads the records again before it decides anything about it.

Ask what became of it:

```console
./ai6-home/bin/ai6ctl describe mission demo-1
```

It is queued, then claimed, then working; when its work is finished the Operation's charge reads
what the Run wrote, and the answer says so:

```text
STATE	demo-1 done, done
VERDICT	confirmed by charge:operation:demo: ...
```

Nobody was asked for anything. The work is in your repository, on a branch the Run made for the
Mission (`git branch -a` lists `demo-1-...`, with the commit `hello.txt` was written in), and the
Run's own record is in the same answer.

## A second install on the same machine

Two installs of one user share nothing when the second has a directory, two addresses and a state
folder of its own. Write its `ai6.cfg` in that directory, and start both of its programs with
`--config` naming it:

```toml
[unex]
listen = "127.0.0.1:7182"
state_dir = "/absolute/path/to/second/state"

[station]
listen = "127.0.0.1:7181"
state_dir = "/absolute/path/to/second/state"
```

Its records are in `ai6.db` beside that file. Without the `state_dir` of its own the second Station would
take up the first one's identity and tokens, and without a `listen` of its own it doesn't start. `ai6ctl`
reads the first-start token from the state folder too, so point it at both:
`AI6_CONFIG=/absolute/path/to/second/ai6.cfg UNEX_URL=http://127.0.0.1:7182 ai6ctl login --first-start`.
With only the address, the gateway refuses the first install's token (`401`), and `ai6ctl` names the
file it read it from.

Each program keeps in its state folder which bootstrap file it uses the folder for (`made-for.station`,
`made-for.gateway`). A start that finds another file's there says so and goes on: a bootstrap file that was moved is told
once, and a second install that shares the folder is told each time the two take turns. Nothing is said for two programs
of one Registry that lies outside the folder. A listener whose address is taken names the address and the setting, such as
`cannot listen on 127.0.0.1:7081 ([station] listen, or --listen)`.

## A Station on another host

Wake M's charge with a note that names the host: it adds a Station to a Linux host it reaches over ssh or as a Theater, with
the release, the database and the Universal Exports its own Station uses
([Adding a Station](chief-of-station.md#adding-a-station)).

## When a Run or the Station is stopped

- **A Run is killed.** Kill a harness while it works (the process of the `claude` the Station
  started): the Station sees that a signal ended it while nothing asked for that, counts the Run
  as lost, and the Mission goes on as a new run that starts where the old one left the work. It
  ends the same way, and its timeline says `lost` for the first Run.
- **The Station is killed.** Start it again with the same command: it finds the Mission it was
  running, re-attaches to the harness that is still there, and it ends the same way.

Nothing is left behind by either: no Report open for the Operation, no brief held, no lease, and
no harness process of a Run that ended.

## What a first start writes, and what it leaves

- The Agents and charges above are written once and audited, only into an empty family, through the
  configuration provider; a roster or a charge you write yourself is never overwritten. Deleting the
  charge record is how to go without one.
- Registering an Operation that has no charge of its own writes `operation:<code>`, kept by an Agent
  of its own that holds `00` on that Operation and the Operations under it, and on no other: its record
  says `posted_only_to` that Operation, so a roster that names it, or another Operation whose ceiling is `00`, does not
  make it theirs, and no other Operation's charge can name it. It cannot be posted to one whose clearance ceiling is
  below `00` either. A keeper written before `posted_only_to` existed holds `00` wherever a ceiling allows; no
  record is changed for it. `ai6 config check` and the Station's check-in say which, as `facts.charge.keeper_holds_elsewhere`
  (outside the `default` profile), and `ai6ctl set agent AGENT posted_only_to=OPERATION` narrows it (a keeper of several Operations is
  first split: an Agent for each, which extends it and is posted to that Operation, named by its charge). A new root Operation that sets no `clearance` ceiling is given `00`, which
  its keeper needs; one that sets a lower ceiling keeps it and is told it has no charge. A child that
  sets none keeps its parent's ceiling, which may be locked, and is given a charge only when that
  ceiling is `00`. An Operation left without a charge is [kept by the nearest one
  above](charges.md#an-operation-with-no-charge-of-its-own); only one with none above it is left to M.
- `ai6ctl apply` (`POST /v1/user/resources/apply`) seeds the same charge for each Operation it
  creates, once. It writes only what the document says, so a new Operation whose ceiling is not `00`
  once the records are stored is told it has no charge (write `clearance = "00"` in it), and a
  repeated apply seeds nothing.
- With no bootstrap file at all, the provider is a SQLite file `ai6.db` in the platform's
  configuration directory when that directory is empty (or already holds that file); a directory
  that holds files of yours stays the provider. A bootstrap file that names no `[provider]
  location` (one that sets only `[unex] listen`, say) does the same for its own directory: the
  provider is `ai6.db` beside it unless that directory holds family files (`agents.toml`,
  `operations.yaml`, `stations/<id>/...`), which then stay the provider as they are. The directory
  also stays the provider, and the start and `ai6 config check` say why, when something there may be
  meant for it: a family's name with another suffix or in capitals (`agents.toml.bak`), family files in a
  folder, a `stations` folder, a link that leads nowhere, something that cannot be read, or a table of
  the bootstrap file AI6 does not know. An `ai6.db` an earlier start made stays in use. To choose
  yourself, name the provider in `[provider] location`. A provider that takes no changes (a directory of
  files) is left alone, and the Station says it seeded nothing: give `[provider] location` a
  `sqlite:` file, as above, to have the records written.
- A start with no configuration says what it has not set up once in the log, in plain words: the
  gateway that secrets are not set up (a request for a secret value is refused until
  `AI6_EXPORTS_SECRET_TRUST` and `AI6_EXPORTS_SECRET_REQUESTER` name who may ask), the Station that
  it pins no root certificate (`ai6 secret-trust pin`; its policy findings and its status go on
  showing it), and a node with no Registry that it answers by the grants made on its host
  (`ai6 theater grant`). Pin a root, or name a Registry, and each line comes back where it applies.
  [Certificate trust across a fleet](certificate-trust.md) sets the root up.
- Nothing here asks a person to approve, decide or release anything. The stricter choices, where a
  person is asked, are [profiles](profiles.md) you pick.
- A Mission that cannot start, for the same reason several times in a row (a loadout that cannot be
  applied), is not failed: it goes on being tried, and after `[scheduler] start_report_after` tries one
  Report tells the Operation's charge and a person what to put right; it closes when the Mission starts.
  One whose harness is not installed where the Station looks says so at once, and starts by itself once it is.

## Not covered here

These steps are not on this page because no passing test of AI6 runs them:

- Signing in to the gateway with a password, as the machine's own account (the first-start sign-in
  above needs none), and PAM service files on hosts other than Linux.
- A real model account: the test runs the whole path with a stand-in for the harness that signs in
  to nothing, so how a real Claude Code or Codex answers a Mission is not shown here.
- The `pty` terminal beside the `pipe` one the stand-in's harness runs in, and the safe house
  libraries beyond what a first Mission uses.
- The gateway's first start on Windows, and Outer Office.

Next: [Operations](operations.md), [Missions and intake](missions.md), [Charges](charges.md) and
[Configuration](configuration.md).
