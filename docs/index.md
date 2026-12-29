# AI6

![The AI6 seal](assets/ai6-seal-light.svg#only-light)
![The AI6 seal](assets/ai6-seal-dark.svg#only-dark)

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

A machine with one harness (Claude Code or Codex) signed in to a model account is enough: AI6 finds
the harness, writes the Agents and [charges](charges.md) it needs to be kept, and asks a person for as
little as it can. [Getting started](getting-started.md) walks through starting a Station and the
gateway, and says what each start writes. The stricter choices, where a person is asked, are
[profiles](profiles.md) you pick.

## Learn more

- [Architecture](architecture.md): work versus infrastructure, the runtime, and what is
  not implemented yet.
- [Organization](organization.md): the directorates, the names and what each one owns.
- Guides: [Operations](operations.md), [Stations](stations.md),
  [Theaters](theaters.md), [Missions and intake](missions.md), [Agents](agents.md),
  [What a Run may call](run-tools.md), [Cables and Reports](cables.md),
  [Credentials](credentials.md), [Loadouts and overlays](loadouts.md),
  [Chief of Station](chief-of-station.md), [Identity and pairing](identity.md),
  [the Bohío node](bohio-node.md), [provider libraries](provider-libraries.md),
  [Charges](charges.md),
  [Reports](reports.md),
  [Terminals](terminals.md), [the Watchdog](watchdog.md), [Hooks](hooks.md) and
  [Examples](examples.md).
- Rust API: [ai6](https://boriken-dev.github.io/ai6/rust/ai6/),
  [universal-exports](https://boriken-dev.github.io/ai6/rust/universal_exports/),
  [ai6-diptel](https://boriken-dev.github.io/ai6/rust/ai6_diptel/).
- [Changelog](changelog.md).
