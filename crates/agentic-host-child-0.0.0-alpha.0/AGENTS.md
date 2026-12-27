# `agentic-host-child` — API header

Header-file-style reference for the `agentic-host-child` crate: every public item with its signature, contract and
gotchas, so the crate can be used without reading its source. It ships inside the package and is self-contained.
Development documentation lives with the source at <https://github.com/Boriken-Dev/agentic-host>.

No Cargo features. MSRV Rust 1.89. `#![forbid(unsafe_code)]`. Depends on `agentic-host` (feature `emulate`, for `quote`)
and `agentic-host-process`. Threads, not an async runtime: one thread per output pipe of a running program. Version
`0.0.0-alpha.0`, not published.

Imports: everything is at the crate root except `posix`.

## Child (`agentic_host_child::{Child, ChildTerminal, Pump}`)

```rust
pub struct Child;   // a Process
impl Child {
    pub fn spawn(command: std::process::Command, stdin: bool, local: bool, pump: Pump) -> io::Result<Child>;
    pub fn into_process(self) -> Object<dyn Process>;
    pub fn into_terminal(self) -> Object<dyn Terminal>;
    pub fn wait_for(&self, wait: Duration) -> Option<TerminalExit>;   // None while it runs
    pub fn end(&self) -> Result<TerminalExit, ProviderError>;         // the tree, then collected; the same answer when repeated
}
pub struct Pump { pub queue_chunks: usize /* 16 */, pub chunk: usize /* 65536 */, pub kill_wait: Duration /* 5 s */,
                  pub kill_scans: usize /* 3 */, pub on_host_death: OnHostDeath /* Kill */ }   // #[non_exhaustive], Default
impl Pump { pub fn from_settings(queue_chunks: u64, chunk: u64, kill_wait: Duration, kill_scans: u64) -> Result<Pump, ProviderError>; }
```

- `spawn` pipes all three streams (standard input is the null device unless `stdin`) and starts the program in a tree
  of its own: a process group with a guardian on Unix (`kill_scans` re-reads of the process table), a Job Object on
  Windows. `end` (also `Process::kill` and `Terminal::kill`, and a drop of a running child) ends the whole tree and
  collects the program within `kill_wait`.
- Each output stream is read by a thread into a queue of at most `queue_chunks` chunks of `chunk` bytes; when it is
  full the pipe is not read, so the program waits. Nothing buffers without bound.
- `local` says the program is the one the caller asked for and not a client of a program elsewhere: only then do
  `Process::pid` answer the id and `Process::signal` (Unix, to the process group) reach it; otherwise `signal` is
  `UNSUPPORTED` and `pid` is `None`.
- `ChildTerminal` (from `into_terminal`) reads both streams as the terminal's output, writes to standard input; `resize`
  and `signal` are `UNSUPPORTED`. `ending` is `closed` once `kill` ended a running program, else nothing: a client's end
  does not say why the far side is over.
- A process's exit is `code`, or `signal` on Unix when a signal ended it.

## Client sources (`agentic_host_child::{Client, CliExec, CliTerminal}`, `forward_kinds!`)

```rust
pub trait Client: Send + Sync + 'static {
    fn provider(&self) -> &'static str;            fn pump(&self) -> Pump;
    fn exec_info(&self) -> SourceInfo;             // offers and lacks, available
    fn probe(&self) -> Result<(), String>;         // can the machine be reached now; Err is why not
    fn probe_ttl(&self) -> Duration;               // how long a start believes the last description found the machine down
    fn exec_command(&self, &ExecStart) -> Result<Command, ProviderError>;
    fn terminal_info(&self) -> Option<SourceInfo> { None }
    fn terminal_command(&self, &TerminalOpen) -> Result<Command, ProviderError> { unsupported }
}
CliExec::new(Arc<C>)      // ExecSource: start = exec_command + Child::spawn (stdin as the request says, local = false)
CliTerminal::new(Arc<C>)  // TerminalSource
pub fn start_failure(program: &str, error: &io::Error) -> ProviderError;  // a client not found is GONE, else INTERNAL `io:`
```

- `describe` runs `probe` and answers `unavailable(reason)` when it fails; `start` and `open` never probe, and refuse with `GONE` while
  the last description (younger than `probe_ttl`) found the machine down, which is what the contract requires of an unavailable source.
- A request's `on_host_death` (`kill`, `term`, `leave`) overrides `Pump::on_host_death`; another word is `BAD_VALUE`.
- `forward_kinds!(Provider)` and `forward_kinds!(Provider, terminal)` implement `ExecSource` and `FilesSource` (and
  `TerminalSource`, its `open_asking` too) on a struct whose fields `exec`, `files` (and `terminal`) are `Arc`s of the
  sources.

## POSIX requests (`agentic_host_child::posix`)

```rust
pub fn is_name(name: &str) -> bool;                      // an environment variable's name
pub fn refuse(text: &str) -> ProviderError;              // BAD_VALUE
pub struct Invocation { pub cwd: Option<String>, pub clear_env: bool, pub set: Vec<(String, String)>,
                        pub unset: Vec<String>, pub argv: Vec<String> }   // #[non_exhaustive], Clone, Debug names only
impl Invocation {
    pub fn of(&ExecStart) -> Result<Invocation, ProviderError>;
    pub fn words(&self, with_sets: bool) -> Result<Vec<String>, ProviderError>;
    pub fn line(&self) -> Result<String, ProviderError>;     // `cd 'DIR' && exec 'env' ... 'prog' 'arg'`, every word quoted
}
```

- `of` keeps the last change of each variable; a script is `shell -c script` for `sh`, `bash` and `zsh` (any other
  shell, a `listed` program, an empty request, both a program and a script, a bad variable name and a NUL byte are
  `BAD_VALUE`).
- `words` puts the program behind `env [-i] [-u NAME]... [NAME=VALUE]...` when the environment must change; with
  `with_sets` false the variables set are left out, for a client that passes them another way (`docker exec -e NAME`
  from its own environment, `WSLENV`). A program whose name starts with `-` or holds `=` is refused when `env` is used.

## Guards (`agentic_host_child::Guard`, `CliExec::guarded`)

```rust
pub struct Guard { pub state_dir: String, pub wait: Duration }   // #[non_exhaustive]
impl Guard {
    pub fn new(state_dir: &str, wait: Duration) -> Guard;
    pub fn wrapper_words(&self, token: &str) -> Vec<String>;        // sh -c SCRIPT ah-guard DIR TOKEN (the program's words follow)
    pub fn inside_words(&self, token: &str, op: &str) -> Vec<String>;   // op: `pid` or a signal's name for `kill` (`TERM`)
    pub fn keeper_words(&self, token: &str, signal: &str) -> Vec<String>;
}
CliExec::guarded(Arc<C>)    // ExecSource: a program behind the client's guard when `Client::guard()` is `Some`
// Client, beside the above:  fn guard(&self) -> Option<Guard> { None }
//   fn exec_command_behind(&self, &ExecStart, behind: &[String]) -> Result<Command, ProviderError>;  // `behind` before the program's words
//   fn inside_command(&self, words: &[String], stdin: bool) -> Result<Command, ProviderError>;       // `words` alone on the machine
```

Ending a client never ends what it started on its machine (`docker exec`, `adb shell`). A client that can run one more
command on the machine gives a guard, and `CliExec::guarded` starts every program behind it: the keeper
(`inside_command`, input open), then the program (`exec_command_behind` with the wrapper's words). The wrapper is an `sh`
script that writes its id to `DIR/ah-TOKEN` and `exec`s the program, so the program keeps the id and nothing of the
guard stays in front of it: streams, signal dispositions and the way it ends are its own. On a machine with no `sh`
nothing starts, and the end of standard error adds one line that names the setting `guard` (after a client that ends
126 or 127, one more command, `sh -c :`, says whether that is why). A guarded program's standard error
therefore ends once the client has, or `kill_wait` after the stream closed for a program that closes it and runs on; a
read waits no longer than it was asked to, but for that one command. The id is its group's where
the machine starts a command as a group's leader (container engines do); elsewhere `setsid` makes it one. The process the
caller holds answers `pid` (the id on the machine, by a command that reads the file), `signal` and `kill` (a command that
runs `kill -SIGNAL -ID`) and ends the group before the client when it is killed or dropped. The keeper reads one line
from the pipe the host holds: `end` says the program ended, and a pipe that closes without it, which is the host's death,
ends the group with `KILL` (`TERM` for `OnHostDeath::Term`, nothing for `Leave`); either way it removes the file. The
host sends `end` only when the program is known to have ended: after a kill the machine did not confirm, or when the
client itself was ended by a signal, the pipe closes without it. `sh`, a writable `DIR`, and, where a command does not
lead a group, `setsid` (without it the program alone is signalled) are what the machine needs.
A file operation is better served by `CliExec::new`, which never guards.

## Capturing (`agentic_host_child::{capture, Captured}`)

`capture(&dyn Process, timeout: Option<Duration>, max_output: usize) -> Result<Captured, ProviderError>` reads both
streams to their ends and the exit; a program still running at the deadline is ended and `exit` is `None`. `Captured {
stdout, stderr, exit, truncated }`, `succeeded()`, `out_text()`, `err_text()`.

## Gotchas

- A client's own failure (`adb: no devices`, `wsl.exe`'s UTF-16 messages) arrives on its standard error or output
  like any program's; the provider decides what to say of it.
- Dropping a `Child` that has not ended ends its tree.
