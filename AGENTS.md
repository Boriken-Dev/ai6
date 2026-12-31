# AI6 — repository orientation

Contributor guidance for this checkout. Each Rust crate has an `AGENTS.md` API header
beside its README describing its public API.

## Layout

One Cargo workspace (`Cargo.toml`, one `Cargo.lock`).

| Path | What |
| --- | --- |
| `crates/ai6/` | The Station daemon, the field runner and AI6 contracts: `ai6::directorates::{m,registry,q,section_00,medical}` decide, `ai6::station` runs; `ai6` command (`ai6 serve`, `ai6 runner`) |
| `crates/universal-exports/` | Universal Exports: the authenticated public API gateway, Moneypenny's conversations and tools (`src/moneypenny/`), and the `universal-exports` command |
| `crates/ai6-diptel/` | The DipTel wire contract (lifecycle and terminal frames), native and wasm |
| `crates/ai6-api/` | The provider kinds a provider implements without linking the Station (Source, Tracker, safe house) and the values they carry; `ai6` re-exports them |
| `crates/ai6ctl/` | The operator command: reads, and cancels, retries, resumes and interrupts Missions |
| `crates/providers/{agents,terminals,theaters,safehouses,secrets,sources}/` | Guatiao providers (the account providers of API keys and gateways are `coqui-acp-anthropic`, `coqui-acp-openai`, `coqui-acp-gateway`, `coqui-acp-litellm` and `coqui-acp-openwebui`, linked into the Station): Claude, Codex, Antigravity CLI and `acp` (any Agent Client Protocol agent) handlers, the `pty` and `pipe` terminals, the `ephemeral-container` Theater provider, the `git` and `copy` safe houses, the `system` store (Windows Credential Manager, the Linux Secret Service) and `bitwarden` secret providers, GitHub, GitLab and Jira Sources. A Theater's way in (this machine, ssh, adb, a container, a QEMU guest, WSL) is not a crate here: `agentic-host` provides it and `ai6` links it |
| `clients/outer-office/` | Outer Office (short name OO), the Flutter Linux, Windows and web operator app; Moneypenny is the AI assistant inside it. Its `wasm/` is the workspace member `oo-guatiao`, the web page's Guatiao module |
| `examples/config/` | A runnable Operation and Agent roster |
| `docs/`, `mkdocs.yml` | Narrative guides; the Rust API reference is published under `/rust/` |
| `tools/public-api.ps1`, `tools/public-api/` | Checked public API snapshots of the library crates |
| `tools/sdk/` | `sdk.lock`, every SDK a build needs at exact versions; `bootstrap.sh` and `bootstrap.ps1` install them under one directory; `check_lock.py` holds the lock to the repository; `crates.py` keeps the `deps` branch's `crates/` equal to `Cargo.lock` and builds offline from it |
| `tools/build.py`, `tools/build.cfg` | The shared build tool, copied unchanged from `Boriken-Dev/agent-overlays` (`self check` compares it); AI6 uses its `deps subset`, which writes what builds some packages offline from only their crates (`tools/sdk/README.md`) |

## Commands

From the repository root:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo clippy -p ai6 --no-default-features -- -D warnings
cargo check -p ai6 --features postgres --lib
cargo check -p ai6 --features sqlite --lib
cargo build -p ai6 -p ai6-agent-acp -p ai6-terminal-pipe -p ai6-safehouse-git -p ai6ctl --features ai6/cli
cargo test --workspace --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
pwsh -File tools/public-api.ps1 -Mode check
cargo run -p ai6 --features cli --example settings_reference -- --check
```

No test starts Cargo. Some tests of `ai6` and `universal-exports` start another package's program:
the `cargo build` line builds them, into the profile the tests run from (add `--release` for a
release run), and a test that finds one missing fails with the command.

The settings tables in `docs/` and Outer Office's copy of `[oo]` are generated from the settings'
structs; that command fails when one differs, and without `--check` it writes them.

A gitignored `.env` at the root holds this machine's SDK paths and switches (`.env.example` lists the keys: `AI6_SDK_HOME`,
`AI6_SDK_DEPS`, the mirror URLs, `AI6_OFFLINE`); `tools/sdk/bootstrap.*`, `crates.py` and `check_lock.py` read it, and a
variable already in the environment wins. `tools/sdk/README.md` has the rules.

Builds are offline by default: the bootstrap points the `CARGO_HOME` that `env.sh` / `env.ps1` export at the `deps`
mirror (`AI6_OFFLINE=auto|on|off`; `off` builds online), so cargo needs no flags. A stale mirror says what to run, and
the app starts with `flutter pub get --offline --enforce-lockfile` in `clients/outer-office`.

`sh tools/sdk/bootstrap.sh` (`pwsh -File tools/sdk/bootstrap.ps1` on Windows) installs every SDK
at the versions `tools/sdk/sdk.lock` names; `tools/sdk/README.md` has the flags. The Flutter app
needs the Flutter `main` commit named there (from the Boriken-Dev/flutter mirror), because native desktop windowing is not in stable
Flutter. A change to that commit is one change: refresh the `deps` branch, then update the lock and
the defaults of the Dockerfiles in `containers/` on `deps`. `python3 tools/sdk/check_lock.py` fails
when they differ, when the lock disagrees with the workflows, `Cargo.toml` or `tool/cdn_files.json`,
or when the `deps` commit it names does not hold every crate `Cargo.lock` does. A change to
`Cargo.lock` needs `python3 tools/sdk/crates.py refresh DEPS_DIR`, with a worktree on `deps`.

The Registry test suite runs every case on the file Registry and SQLite. With
`AI6_TEST_POSTGRES_URL` set to a `postgres://…?sslmode=disable` server whose user may
create schemas, it also runs them on PostgreSQL (one schema per case, dropped afterwards),
as do the SQL roster and connection tests and `crates/ai6/tests/ha.rs` (two `ai6 serve`
Stations failing over); `AI6_TEST_POSTGRES_TLS_URL` names a TLS-only server, with
`sslrootcert=` pointing at its CA, for the TLS test. Unset, they pass without running and
`cargo test -- --nocapture` prints how many were skipped. CI's Linux legs start both
servers in Docker. Building the `sqlite` feature compiles SQLite, so it needs a C compiler.

The `tests/live.rs` of `crates/providers/sources/{github,gitlab,jira}` run a provider against the real
service. They are ignored by default and need `AI6_TEST_LIVE_SOURCES` and the settings each
file names; asked for without them, they fail. Their fixtures are recorded and scrubbed:
`tests/fixtures_scrubbed.rs` refuses a token, an address or an account ID in one.

`AI6_TEST_LIVE_GIT` lists `https` and `ssh` addresses of bare repositories with a branch `main` that
the user running the test can push to: `nothing_a_checkout_names_is_used_with_a_real_remote`, in
`ai6`'s lib tests and in `crates/providers/safehouses/git/tests/live_remote.rs`, are ignored
without being asked for, and show that no configuration or hook of a checkout is used there.

## Rules

- Work and infrastructure are separate: Operation → Mission → Run is the work;
  Station → Theater is where it runs. Operations are global; no Station owns one.
- The Station (`ai6`) owns Missions, Runs and policy. Universal Exports owns the
  authenticated public API; Outer Office and `ai6ctl` are its clients and never reach a
  Station directly.
- An Agent (codename) owns its handler, model and effort, or several routes to its model
  (`[[agent.<id>.route]]`), each a handler, a model name and an account source; a role is purpose
  and policy only. The Station picks an available terminal provider that meets the handler's stdio
  requirement (a JSON handler gets one without a terminal, `pipe`; otherwise `pty` is
  preferred) unless the `station` record pins `terminal`, and refuses a pin that does not meet it; the
  handler declares the requirement, and neither the Agent nor the handler names a provider.
- Agent identity, role, Operation policy, Mission ID, Run ID and provider ID are
  distinct contracts.
- A Run is one AI6 agent run of a Mission or a charge, named by one UUID (`id`); a Mission or a Run is
  executed; a watch is a charge; Moneypenny's chats are conversations. "Session" stays only where another
  protocol or product owns the word (ACP's `sessionId`, the Claude Code and Codex CLIs' own session ids,
  a person's sign-in session, MCP's `Mcp-Session-Id`); a Run is never called a Session.
- Directorates are modules of the `ai6` crate. Providers live under `crates/providers/` and
  carry their own Guatiao entry point; do not add forwarding-only crates.
- How a Station runs commands, reads files and opens terminals on a Theater is `agentic-host` (its `native`, `ssh`, `adb`, `container`, `qemu` and `wsl` providers, linked into `ai6`), and the tools, Codex's native environment and the take-over of Claude Code's shell are `coqui-acp-env`: AI6 keeps Theater records, placement, `ai6 theater provision`, the green ink policy and the `ephemeral-container` Theater provider. Do not copy exec, file or tool code back; a gap goes to those crates.
- Access kinds, the role authorizer, the access providers and Station mutual TLS are the shared
  `coqui-access`, `coqui-roles`, `coqui-peer` and `coqui-peer-tls` crates, pinned by git revision
  beside Guatiao at the revisions the other libraries name, so one copy of each builds with no
  `[patch]`. AI6 keeps only its scope kinds, actions and where it stores things.
  The host's tests build the access plugins as dev-dependencies and load them from beside the
  test binary: clean `target/` after a plugin is renamed, since the host loads every library.
- Clearance is how far an Agent may act in its own work; a Compartment is what one may know of, and
  say to, other Operations' work. A compartment carries no policy authority and its action list is
  closed. Ask `compartments::current` for every decision: nothing that crosses an Operation answers
  from memory, and each crossing is audited first.
- A project's `.ai6/` configuration is read only for a registered Operation.
- Names come from the Bond / SIS lore in `docs/organization.md`; use a field name only
  where the code has the thing.
- Rust 1.89 is the minimum; stable and 1.89 are checked in CI.
- MPL-2.0. Outside contributors sign `CLA.md`.
- A harness on a remote Theater runs under the field runner (`ai6 runner`) or the
  Station's detached wrapper over the transport; remote safe houses, cross-Station adoption
  of a running Run and federated Registry placement are not implemented, so do not
  describe them as available.

## CI and release

- `.github/workflows/test.yml` runs the workspace matrix, public API snapshots and the
  Flutter app, on demand and on `ci-*` tags, with one leg on floating stable Rust so a new compiler
  is still noticed. The app's jobs and, on `ci-*` tags, a `bootstrap` job on all six platforms
  install their SDKs with `tools/sdk/bootstrap`, through `.github/actions/sdk`.
- `.github/workflows/docs.yml` strictly builds the narrative site and Rust API reference,
  then deploys Pages.
- `.github/workflows/release.yml` gates a source release on tests and a strict docs build.
  Every `v*` tag needs the maintainer's explicit go-ahead for that release.
