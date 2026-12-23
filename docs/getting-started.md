# Getting started

This page takes a machine that has nothing but one model account and starts AI6 on it: a Station
that finds the account, writes the records it needs to be kept, and checks clean, and the
gateway that people sign in to. It stops before a first Mission, which needs
[one more record](#before-a-first-mission). Every command here is one the AI6 tests run, and every line of
output is one they check for, except the `curl` request, which is the one a test makes with its own client; [what the page leaves out](#not-covered-here) says where it stops.

## What you need

- A harness that is installed and signed in to your model account: Claude Code (`claude`) or Codex
  (`codex`), found on the `PATH` of the user who starts AI6. AI6 does not ask for the account again;
  an Agent it writes uses the harness's own login.
- A checkout of this repository and the Rust toolchain it names (Rust 1.89 or later).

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

A release archive has the same tree, so installing a release is unpacking it. The libraries are the shared libraries Cargo built (`.so` on Linux, `.dylib` on macOS, `.dll` on Windows). A
`[station.plugins] paths` of your own, or `--plugin-path` on the command, replaces the two
directories, and the start-up log names the directories the Station scanned.

## Write the bootstrap file

The bootstrap file says where the Station keeps its state and where its records live. This one
keeps both beside it, the records in a SQLite file. Write it as `ai6-home/config/ai6.cfg`, with the
absolute path of that directory in the `location`:

```toml
[station]
state_dir = "state"

[provider]
location = 'sqlite:/absolute/path/to/ai6-home/config/ai6.db'
```

A relative `state_dir` is relative to the directory of the file.

## Start the Station

```console
./ai6-home/bin/ai6 serve --config ./ai6-home/config/ai6.cfg
```

`--listen` names the address the Station listens on; `ai6 serve --help` shows its default. On its
first start, with an empty roster, the Station writes what it needs to be kept, once, and says so in
its log (`first start: seeded agents 007; charges m station:*`):

- One [Agent](agents.md) for each harness it found on the `PATH`, named `007`, `008` and so on,
  on the harness's own login. With Claude Code alone that is `007`.
- [Charges](charges.md) for M and for every Station (`m` and `station:*`), kept by the first of
  those Agents, so no Mission is refused for want of a charge and `ai6 config check` has no
  `charge-missing` to report.

To see that the Claude handler loaded, ask the Station, with the token it keeps in its state
directory (`state/api-token`, beside `ai6.cfg`), at the address it listens on:

```console
curl -H "Authorization: Bearer $(cat ai6-home/config/state/api-token)" http://ADDRESS/internal/agent-handlers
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

## Start the gateway

The gateway, `universal-exports`, is what people and the `ai6ctl` command sign in to. With no
`ai6.cfg` and a listener on loopback it needs no keys:

```console
cargo run -p universal-exports --features cli -- --listen 127.0.0.1:PORT
```

with a free port for `PORT` (`--listen` must be a 127.0.0.1 address). The gateway makes its Station
token in its state directory as `station-token`, readable by its owner alone, and never prints its
value; a Station run by the same user on the same machine reads the token from there. A listener
beyond loopback is refused until its keys are configured. The tests check these facts on Unix
only.

People sign in with the accounts of the machine, through the `coqui_access_system` library, which the
gateway loads from `lib/ai6` beside its program (the package above holds it). The start says that sign-in is the host's
own accounts, and a password the host does not accept is refused as wrong (401). On Linux the host also needs a PAM service file for it, `coqui-access` in `/etc/pam.d`: without one PAM refuses every password, and the start says so before anybody tries, naming the file to make.

## Before a first Mission

The Agent a first start writes has no `PATH` of its own, and a Run is given only the environment its
Agent's loadout names. Until one is written, a Mission given to that Agent waits, and says why:
``Agent "007" has no PATH in its environment (no `[loadout.007] env`)``. Name the directories that hold
the harness and the programs its work needs:

```toml
# a document for `ai6ctl apply` (the loadout families)
[loadout.007]
env = { PATH = "/home/you/.local/bin:/usr/local/bin:/usr/bin:/bin" }
```

The Roster page of Outer Office edits the same record. The values of `env` are shown to anyone who
may read it: a secret is not written there ([Loadouts](agents.md#loadouts-are-catalog-entries-the-charge-assigns)).

## What a first start writes, and what it leaves

- The Agents and charges above are written once and audited, only into an empty family, through the
  configuration provider; a roster or a charge you write yourself is never overwritten. Deleting the
  charge record is how to go without one.
- Registering an Operation that has no charge of its own writes `operation:<code>`, kept by an Agent
  of its own that holds `00` on that Operation alone and cannot be posted to one whose clearance
  ceiling is below `00`. A new root Operation that sets no `clearance` ceiling is given `00`, which
  its keeper needs; one that sets a lower ceiling keeps it and is told it has no charge. A child that
  sets none keeps its parent's ceiling, which may be locked, and is given a charge only when that
  ceiling is `00`.
- `ai6ctl apply` (`POST /v1/user/resources/apply`) seeds the same charge for each Operation it
  creates, once. It writes only what the document says, so a new Operation whose ceiling is not `00`
  once the records are stored is told it has no charge (write `clearance = "00"` in it), and a
  repeated apply seeds nothing.
- With no bootstrap file at all, the provider is a SQLite file `ai6.db` in the platform's
  configuration directory when that directory is empty (or already holds that file); a directory
  that holds files of yours stays the provider. A provider that takes no changes (a directory of
  files) is left alone, and the Station says it seeded nothing: give `[provider] location` a
  `sqlite:` file, as above, to have the records written.
- Nothing here asks a person to approve, decide or release anything. The stricter choices, where a
  person is asked, are [profiles](profiles.md) you pick.

## Not covered here

These steps are not on this page because no passing test of AI6 runs them yet (`crates/ai6/tests/first_run.rs` walks them from an empty home with a stand-in harness and is ignored until the gateway reads of a Station it has no configuration for answer, see its `ignore` reason):

- Signing in to the gateway as the machine's own account, and so `ai6ctl login` against it.
- Registering an Operation and filing a first Mission with `ai6ctl missions create`
  ([Missions and intake](missions.md#queue-a-mission-through-universal-exports) describes the command), and watching it run
  to its end.
- Stopping a Run or the Station while it works and seeing both recover.
- The terminal and safe house libraries a Mission's Run needs, beyond the Claude handler above.
- The gateway's first start on Windows, and Outer Office.

Next: [Operations](operations.md), [Missions and intake](missions.md), [Charges](charges.md) and
[Configuration](configuration.md).
