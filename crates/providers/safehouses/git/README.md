# ai6-safehouse-git

[![Version](https://img.shields.io/badge/version-0.1.0--dev-blue.svg)](https://github.com/Boriken-Dev/ai6/blob/main/CHANGELOG.md#unreleased)
[![Rust version](https://img.shields.io/badge/rust-1.89%2B-blue.svg)](https://github.com/Boriken-Dev/ai6/blob/main/Cargo.toml)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/Boriken-Dev/ai6/blob/main/LICENSE)
[![Docs](https://img.shields.io/badge/docs-latest-blue.svg)](https://boriken-dev.github.io/ai6/rust/ai6_safehouse_git/)
[![CI](https://img.shields.io/github/actions/workflow/status/Boriken-Dev/ai6/test.yml)](https://github.com/Boriken-Dev/ai6/actions/workflows/test.yml)

The `git` safe-house provider for [AI6](https://github.com/Boriken-Dev/ai6): **each Mission
works in its own Git worktree on its own branch**, cut from the Operation's checkout. An
untouched worktree and its branch are removed when the Mission ends; one that holds
commits or edits is kept and reported. See the
[API header](https://github.com/Boriken-Dev/ai6/blob/main/crates/providers/safehouses/git/AGENTS.md).

## Features

- A worktree per Mission under AI6's state directory, never inside the checkout.
- Branch names from a template (`{id}`, `{slug}`, `{operation}`), made safe for Git refs.
- A base such as `origin/main` fetched before a copy is made; when the remote does not answer, the copy starts from the
  last fetch and says how old it is.
- Commits since the base, with author, committer and message, for cover checks.
- Re-attaches to a kept worktree after the daemon restarts.
- Reads and writes every checkout, copy and clone through a private Git directory made for each
  command, so nothing their configuration, hooks, attributes or submodules name is started; what a
  command made is carried back under Git's own lock files.
- Can work in place (`isolate = false`): the checkout's index and refs are not written.
- Clones a repository (URL or local, created bare on request) on one branch and saves to
  that shared branch by fast-forward, replaying once and falling back to a branch of its
  own; Moneypenny's personal and shared repositories use it.

## Installation

Part of the AI6 workspace; built with it. It needs `git` on the `PATH` of the Station
that loads it, and nothing else does.

```bash
cargo build -p ai6 --features cli -p ai6-safehouse-git
```

## Quick start

```bash
cargo run -p ai6 --features cli -- serve --plugin-path target/debug
```

and in the `operations` file (TOML here, any format works):

```toml
[operation.G]
path = "~/work/project"
workspace = { provider = "git", settings = { base = "main", branch = "ai6/{id}-{slug}" } }
```

## Development

```bash
cargo test -p ai6-safehouse-git
cargo clippy -p ai6-safehouse-git --all-targets -- -D warnings
```

## License

MPL-2.0. See [LICENSE](https://github.com/Boriken-Dev/ai6/blob/main/LICENSE).
