# `agentic-host-container` — API header

Header-file-style reference for the `agentic-host-container` crate: every public item with its signature, contract,
settings and gotchas, so it can be configured and embedded without reading its source. It ships inside the package and
is self-contained. Development documentation lives with the source at <https://github.com/Boriken-Dev/agentic-host>.

No Cargo features. MSRV Rust 1.89. `#![forbid(unsafe_code)]`. Depends on `agentic-host` and `agentic-host-child`. Needs
`docker` or `podman` on the `PATH` (or named in `engine`). Version `0.0.0-alpha.0`, not published.

Items: `Container` (the provider), `ContainerSettings`, `ID` (`"container"`), `library` (written by
`guatiao::local_providers!`: `registry.register_local("agentic-host-container", agentic_host_container::library)`). No
`cdylib` is built: a host links it.

## Provider `container` (`Container`: `ExecSource`, `FilesSource`)

`Container::try_from(ContainerSettings)` checks the settings and starts nothing; it does not reach the engine.

- **Programs.** `ExecSource::start` runs `ENGINE exec [-i] [-u USER] [-w DIR] [-e NAME]... CONTAINER sh -c GUARD ah-guard STATE_DIR TOKEN [env ...] PROGRAM ARG...`
  (the guard, below; `ENGINE exec ... CONTAINER [env ...] PROGRAM ARG...` with `guard = false`).
  `-i` only when `ExecStart::stdin` (otherwise the program's input is empty). Standard output and standard error arrive
  apart; the exit status is the program's (a missing program ends 126 or 127; a program a signal ended, 128 plus the
  signal, as the engines say it). `describe` runs `ENGINE inspect -f
  {{.State.Running}} CONTAINER` and is `available` only when it prints `true`. A script is `sh|bash|zsh -c script`.
  Offers `start stdin stderr shell cwd env exit_status signals kill_tree`; lacks `listed x11_forward` (with `guard =
  false` it lacks `signals` and `kill_tree` too).
- **Environment.** A value set goes in the client's own environment and is named to the engine with `-e NAME`: it is not
  on the command line. These go as `env NAME=VALUE` words instead, visible in the host's process list: every value when
  the environment is cleared (`env -i` inside would clear what `-e` set), and a name the client itself reads (`DOCKER_*`,
  `PODMAN_*`, `CONTAINER*`, `BUILDAH_*`, `XDG_*`, `PATH`, `HOME`, `USER`, `TMPDIR`). A removed variable is `env -u NAME`.
- **The guard.** A small `sh` script writes its own id to `STATE_DIR/ah-TOKEN` and then `exec`s the program, which
  keeps that id: an engine starts each command as the leader of a group of its own, so the id is the group's (where one
  does not, `setsid` makes it one, without a new process). Nothing of the guard stays in front of the program, so its
  streams, the signals it ignores and the way it ends are what they are without it. A second `exec` (`sh -c INSIDE ...`)
  waits up to `inside_wait` for the file and runs `kill -SIGNAL -ID`; that is `signal`, `kill` (`KILL`, then the client
  is collected, so the status is 137) and `pid` (the id in the container). A third `exec`, the keeper, is started first
  with its input open and kept by the host: a line `end` says the program ended, and a pipe that closes without it, which
  is the host dying or its guardian ending the client, ends the group with `KILL` (`TERM` for `on_host_death = term`,
  nothing for `leave`) within seconds. Either way the keeper removes the file. A kill the second `exec` does not confirm
  within `inside_wait` plus `kill_wait`, and a client that a signal ended, close the pipe without `end` too. A start is
  three `exec`s where it was one, each costing what the engine takes for one; a file operation is one, not guarded.
  In an image with no `sh` a guarded start ends 126 or 127 with the engine's words, and the end of standard error
  adds `agentic-host: sh cannot be run there: set guard = false to run a program without it` (found by one more
  `exec` of `sh -c :`, run only after a 126 or 127).
- **Ending.** `Process::kill` and a drop end the group through the guard (a second kill answers the same), then the
  engine's client; `signal` takes `interrupt terminate hangup quit user1 user2 kill`; `kill_tree` is offered because
  the group is. With `guard = false` the client alone is ended, `signal` is `UNSUPPORTED` and `pid` is `None`.
- **Files.** `agentic_host::emulate::ShellFiles` over the programs, by absolute POSIX path: one `exec` per operation,
  bounded by `files_deadline` and `files_max_output`.
- **Refused.** A `listed` program, a shell that is not `sh`, `bash` or `zsh`, a variable name that is not one, a NUL byte,
  an empty request and a program whose name starts with `-` or holds `=` when `env` is used are `BAD_VALUE`. An engine
  that is missing is `unavailable` ("docker was not found").

## `ContainerSettings`

A guatiao model; build it with `..ContainerSettings::default()`. Every bound has a default and no floor but the value
that cannot work (zero where it could never succeed is refused, naming the key).

| Key | Default | Meaning |
| --- | --- | --- |
| `container` | required | the running container's name or ID; never starts with `-` |
| `engine` | `docker` | the engine's client (`podman` takes the same words) |
| `user` | the container's own | `-u`: `NAME`, `UID` or `UID:GID` |
| `probe_timeout` | `20s` | how long `inspect` may take in a description; not zero |
| `probe_ttl` | `2s` | how long a start believes the last description found the container unreachable; `0s` never refuses |
| `queue_chunks` | `16` | chunks of output held ahead of the reader; at least 1 |
| `chunk` | `65536` | bytes one read of the client's output takes; at least 1 |
| `kill_wait` | `5s` | how long a kill waits for the client to be collected |
| `kill_scans` | `3` | re-reads of the process table while the client's tree is ended (Unix) |
| `guard` | `true` | start a program behind the guard (needs `sh` in the container); `false` runs it as it is |
| `state_dir` | `/tmp` | an absolute directory in the container that the program's user may write, holding the group's id while it runs |
| `inside_wait` | `5s` | how long a signal, `pid` and the keeper wait for the group's id to have been written; `0s` never waits |
| `files_deadline` | `60s` | how long one file operation may take; not zero |
| `files_max_output` | `67108864` | the most bytes one file operation may print |

## Tests

`tests/conformance.rs` runs the exec and files suites over a stand-in engine (a shell script that runs `exec` with the
local programs; Unix) and, when `AGENTIC_HOST_TEST_CONTAINER` names a throwaway running container, over it
(`AGENTIC_HOST_TEST_ENGINE` names the engine, `AGENTIC_HOST_TEST_REQUIRE_CONTAINER=1` makes a missing container a
failure). `AGENTIC_HOST_TEST_READONLY_CONTAINER` names a second one, read-only with no writable `/tmp` and a writable
`/state` (`podman run --read-only --read-only-tmpfs=false -v /state IMAGE sleep 100000`). Over the real container the guard's suite also runs: a cancel, a signal by `pid`, a program that ignores
`TERM`, a time limit, 0, 3 and a signal as exit statuses, 10 MiB of output, a program that closes its input and runs
on quiet, no terminal, interrupt and quit, no file of the guard left, and a host process killed with SIGKILL after it started a program
(the test program runs itself as that host). The container needs `sh`, `tr`, `head`, `yes` and `/proc` for it.

## Gotchas

- A rootless Podman client run as another user than the container's owner cannot see the container.
- `-i` keeps the client's input open: a program that reads input does not end until `close_input`.
- A container whose image has no `sh` runs programs with `guard = false`; a state directory the program's user cannot write
  ends a start with 126 and a line on standard error (`cannot write …: set state_dir to …`) before the program runs;
  `start` itself succeeds. A read-only container needs `state_dir` on a writable mount.
- A host killed before this version left no guard behind; what it left running in a container is not looked for.
