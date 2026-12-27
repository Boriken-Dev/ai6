# agentic-host-container

**A running Docker or Podman container reached with `exec`, as `host_exec` and `host_files` sources.** A provider of the
[agentic-host](https://github.com/Boriken-Dev/agentic-host) kinds that drives the engine's command line: programs run
with `docker exec` (or `podman exec`), and files are the container's shell's (`ShellFiles` over those programs).

> **Status: alpha.** `0.0.0-alpha.0` is a pre-release: the API may change in any release before 1.0.

## What it offers and lacks

| Kind | Offers | Lacks |
| --- | --- | --- |
| `host_exec` | `start`, `stdin`, `stderr` (apart from standard output), `shell`, `cwd`, `env`, `exit_status`, `signals`, `kill_tree` | `listed`, `x11_forward`. With `guard = false`: `signals` and `kill_tree` too, and `kill` ends the engine's client and not what it started in the container |
| `host_files` | `read`, `write`, `symlink`, `hard_link`, `set_mode`, `set_readonly`, `posix_paths` | `confined`, `atomic_replace`, `set_times`, `sync`, `statvfs`, `list_stats` |

There is no terminal source: `docker exec -t` needs a terminal on the host's side, which a pipe is not.

The container needs `sh`, `cat`, `ls`, `stat`, `tail`, `head` and `dd` (BusyBox has them), and a directory its
program's user may write (`/tmp`) for the guard.

A program starts through a small `sh` script inside the container (the guard), which writes the program's id to a file
under `state_dir` (`/tmp`) and then becomes the program. A signal, a kill and `pid` go to the program's group by a second
`exec`, so a cancel, a time limit and `kill_tree` end the program and everything it started; and a third `exec`, the
keeper, holds a pipe that the host's death closes, and then ends the group within seconds. The program's standard input,
output, exit status and terminal (there is none) are what they were: a program killed by a signal still ends with the
status 128 plus the signal, as the engines report it. A container with no `sh` runs programs with `guard = false`;
guarded, a start there ends 126 or 127 with the engine's words and one line on standard error that names `guard`.
What a host that was killed before this version left behind is not looked for.

## Installation

```toml
[dependencies]
agentic-host-container = { git = "https://github.com/Boriken-Dev/agentic-host" }
```

## Quick start

```rust,ignore
use agentic_host::guatiao::library::Registry;

let mut registry = Registry::new("my-host", "1");
registry.register_local("agentic-host-container", agentic_host_container::library)?;
// then offer::<dyn ExecSource>("container") and instantiate it with
// `ContainerSettings { container: Some("build".into()), engine: Some("podman".into()), ..Default::default() }`.
```

An environment variable's value reaches the program through the engine client's own environment (`-e NAME`), never on
its command line. Every setting has a default (`AGENTS.md` lists them).
