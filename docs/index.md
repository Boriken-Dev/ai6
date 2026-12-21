# AI6

AI6 is a self-hosted control plane for coding agents. You register **Operations**
(projects and their policy), hand it **Missions** (briefs), and its **Stations** (nodes
running the `ai6` daemon) post an Agent to each Mission and run it as a provider
**Run** of Claude Code or Codex, in an isolated Git worktree, under a watchdog.
Operators follow and steer the work through **Universal Exports**, the authenticated
public API, from the **Outer Office** desktop and web app or the `ai6ctl` command.

## Build and run

From the repository root:

```console
cargo build --workspace --all-features
cargo run -p ai6 --features cli -- serve --config ./examples/config/ai6.cfg
cargo run -p universal-exports --features cli -- --help
cargo run -p ai6ctl -- --help
```

Outer Office, the operator app, needs the Flutter `main` SDK; see
[its README](https://github.com/Boriken-Dev/ai6/blob/main/clients/outer-office/README.md).

## Getting started

A fresh install needs one harness logged in on the machine, and nothing else configured. Start
`ai6 serve` with no `ai6.cfg`, and then:

- The Station looks for provider libraries (the Claude and Codex handlers, the `pty` and `pipe`
  terminals, the safe houses) in the directory of the `ai6` program and in `../lib/ai6` beside it.
  A `[station.plugins] paths` of your own replaces those two directories, and the start-up log names
  the directories it scanned.
- It finds each harness on the `PATH` (`claude`, `codex`) and, on an empty roster, writes one
  [Agent](agents.md) for each (`007`, `008`, ...) on the harness's own login; each harness found is
  reported as `route.ambient_login`.
- With no charge at all, it writes `[charge.m]` and `[charge."station:*"]`, kept by the first of
  those Agents, so M and the Station are kept and no Mission is refused for want of a
  [charge](charges.md); `ai6 config check` has no `charge-missing` to report.
- Registering an Operation that has no charge writes `operation:<code>`, kept by an Agent made from the
  first one that holds `00` on that Operation alone. A new root Operation that sets no `clearance`
  ceiling is given `00`, which its keeper needs; one that sets a lower ceiling keeps it and is told it
  has no charge. A child that sets none keeps its parent's ceiling, which may be locked, and is given
  a charge only when that ceiling is `00`. Deleting the charge record is how to go without one.

With no `ai6.cfg`, and a configuration directory that is empty, the provider is a SQLite file
(`ai6.db`) in that directory, so there is a writer for the records above; a directory that already
holds files of yours stays the provider, and a directory takes no change, so a Station on one says it
seeded nothing (give `[provider] location` a `sqlite:` file to have them written).

All of it is written once, only into a family that has no record, through the configuration
provider, and audited as `config.seeded`; no record is ever overwritten, so a roster or a charge you
write yourself is left as you wrote it. The stricter choices are profiles you pick: `use = "attended"`
in the `policies` record ([Configuration](configuration.md#policies-the-policies-record)) refuses
Moneypenny beside Missions that run on her own host, where `default` reports it.

## Learn more

- [Architecture](architecture.md): work versus infrastructure, the runtime, and what is
  not implemented yet.
- [Organization](organization.md): the directorates, the names and what each one owns.
- Guides: [Operations](operations.md), [Stations](stations.md),
  [Theaters](theaters.md), [Missions and intake](missions.md), [Agents](agents.md),
  [Charges](charges.md),
  [Reports](reports.md),
  [Terminals](terminals.md), [the Watchdog](watchdog.md), [Hooks](hooks.md) and
  [Examples](examples.md).
- Rust API: [ai6](https://boriken-dev.github.io/ai6/rust/ai6/),
  [universal-exports](https://boriken-dev.github.io/ai6/rust/universal_exports/),
  [ai6-diptel](https://boriken-dev.github.io/ai6/rust/ai6_diptel/).
- [Changelog](changelog.md).
