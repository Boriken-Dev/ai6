// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Ending, on the machine a client reaches, what the client started there.
//!
//! Ending a client (`docker exec`, `adb shell`) never ends the program it started: the machine's own process goes on.
//! A client that can run one more command on its machine is given a guard: the program starts behind a small `sh`
//! script that writes the id of its group in a file and then becomes it; a signal, a kill and the program's
//! id go through a second command that reads the file; and a third command, the keeper, holds the host's side of the
//! pipe and ends the group when that pipe closes without being released, which is what the host's death does.
//!
//! The machine needs `sh`; where it does not start a command as the leader of a group, `setsid` too (without it only
//! the program itself is signalled, not what it started).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use agentic_host::guatiao::library::{Object, ProviderError};
use agentic_host::model::{Delivery, ExecStart, TerminalExit};
use agentic_host::{Process, unavailable};
use agentic_host_process::{OnHostDeath, Signal};

use crate::{Child, Client, Pump, capture, start_failure};

/// What runs before the program, and becomes it: the id of its group in a file, then `exec`.
///
/// Arguments: the state directory, the token, then the program's words. Nothing of this script stays behind, so the
/// program's streams, its signals' dispositions and the way it ends are what they are without it. An engine starts
/// each command as the leader of its own group; where one does not, `setsid` makes it one without a new process
/// (a `setsid` that already leads a group would fork and lose the status, hence the test).
const WRAPPER: &str = r#"f="$1/ah-$2"; shift 2
( echo "$$" > "$f" ) 2>/dev/null || { echo "agentic-host: cannot write $f: set state_dir to a directory the program's user may write" >&2; exit 126; }
if kill -0 -"$$" 2>/dev/null || ! command -v setsid >/dev/null 2>&1; then exec "$@"; fi
exec setsid "$@"
"#;

/// What reads the id: `pid` prints it, any other word is the name of a signal sent to the group.
///
/// Arguments: the state directory, the token, the operation, tenths of a second to wait for the file.
const INSIDE: &str = r#"f="$1/ah-$2"; op=$3; n=$4
i=0
while [ ! -s "$f" ] && [ "$i" -lt "$n" ]; do sleep 0.1 2>/dev/null || sleep 1; i=$((i+1)); done
read -r p 2>/dev/null < "$f" || exit 3
[ -n "$p" ] || exit 3
if [ "$op" = pid ]; then echo "$p"; exit 0; fi
kill -"$op" -"$p" 2>/dev/null && exit 0
kill -"$op" "$p" 2>/dev/null && exit 0
exit 1
"#;

/// What holds the host's pipe: a line `end` says the program has ended, anything else that closes the pipe ends its
/// group. Either way it removes the file of the id.
///
/// Arguments: the state directory, the token, the signal's name (`0` signals nothing), tenths of a second to wait
/// for the file.
const KEEPER: &str = r#"f="$1/ah-$2"; sig=$3; n=$4
if read -r line && [ "$line" = end ]; then rm -f "$f"; exit 0; fi
i=0
while [ ! -s "$f" ] && [ "$i" -lt "$n" ]; do sleep 0.1 2>/dev/null || sleep 1; i=$((i+1)); done
read -r p 2>/dev/null < "$f" || exit 0
[ -n "$p" ] || exit 0
[ "$sig" = 0 ] || kill -"$sig" -"$p" 2>/dev/null || kill -"$sig" "$p" 2>/dev/null
rm -f "$f"
exit 0
"#;

/// Exit status of the inside script when the file never held an id.
const NO_ID: i32 = 3;

/// Where a client keeps a running program's group id on its machine, and how long to wait for it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Guard {
    /// An absolute directory on the machine that the program's user may write.
    pub state_dir: String,
    /// How long a signal, an id or the keeper waits for the wrapper to have written the group's id.
    pub wait: Duration,
}

impl Guard {
    /// A guard keeping its files in `state_dir`.
    #[must_use]
    pub fn new(state_dir: &str, wait: Duration) -> Self {
        Self {
            state_dir: state_dir.to_owned(),
            wait,
        }
    }

    fn tenths(&self) -> String {
        (self.wait.as_millis() / 100).to_string()
    }

    /// The words that run a program behind the wrapper: `sh -c SCRIPT NAME DIR TOKEN`; the program's own words
    /// follow them.
    #[must_use]
    pub fn wrapper_words(&self, token: &str) -> Vec<String> {
        vec![
            "sh".to_owned(),
            "-c".to_owned(),
            WRAPPER.to_owned(),
            "ah-guard".to_owned(),
            self.state_dir.clone(),
            token.to_owned(),
        ]
    }

    /// The words that run one operation of the inside script: `pid`, or the name of a signal (`TERM`).
    #[must_use]
    pub fn inside_words(&self, token: &str, op: &str) -> Vec<String> {
        vec![
            "sh".to_owned(),
            "-c".to_owned(),
            INSIDE.to_owned(),
            "ah-inside".to_owned(),
            self.state_dir.clone(),
            token.to_owned(),
            op.to_owned(),
            self.tenths(),
        ]
    }

    /// The words that run the keeper: it ends the program's group with `signal` (`KILL`, `TERM`) when its standard
    /// input closes without the line `end`, and signals nothing when `signal` is `0`.
    #[must_use]
    pub fn keeper_words(&self, token: &str, signal: &str) -> Vec<String> {
        vec![
            "sh".to_owned(),
            "-c".to_owned(),
            KEEPER.to_owned(),
            "ah-keeper".to_owned(),
            self.state_dir.clone(),
            token.to_owned(),
            signal.to_owned(),
            self.tenths(),
        ]
    }
}

/// A name no other start has: only hexadecimal digits and dashes, so it is safe in a file name.
fn token() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    format!(
        "{:x}-{nanos:x}-{:x}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    )
}

/// The word `sh`'s `kill` knows a [`Signal`] by.
const fn word_of(signal: Signal) -> &'static str {
    match signal {
        Signal::Interrupt => "INT",
        Signal::Terminate => "TERM",
        Signal::Hangup => "HUP",
        Signal::Quit => "QUIT",
        Signal::User1 => "USR1",
        Signal::User2 => "USR2",
        Signal::Kill => "KILL",
    }
}

/// Whether the client's end says the program ended: a client reports the program's status as its own exit code,
/// so one that was itself ended by a signal says nothing about the program.
const fn by_the_program(exit: &TerminalExit) -> bool {
    exit.code.is_some()
}

/// A program started behind the wrapper, with its keeper.
struct Guarded<C: Client> {
    client: Arc<C>,
    guard: Guard,
    token: String,
    pump: Pump,
    main: Child,
    keeper: Mutex<Option<Child>>,
    /// The first end's answer; later ones answer the same.
    ended: Mutex<Option<TerminalExit>>,
}

impl<C: Client> std::fmt::Debug for Guarded<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Guarded")
            .field("token", &self.token)
            .finish()
    }
}

impl<C: Client> Guarded<C> {
    /// Runs one operation of the inside script and answers its exit status (and what it printed).
    fn inside(&self, op: &str) -> Result<(i32, String), ProviderError> {
        let words = self.guard.inside_words(&self.token, op);
        let command = self.client.inside_command(&words, false)?;
        let program = command.get_program().to_string_lossy().into_owned();
        let child = Child::spawn(command, false, false, self.pump)
            .map_err(|error| start_failure(&program, &error))?;
        let answer = capture(&child, Some(self.guard.wait + self.pump.kill_wait), 4096)?;
        let Some(exit) = answer.exit.clone() else {
            return Err(unavailable(&format!(
                "{program} did not answer within {:?}",
                self.guard.wait + self.pump.kill_wait
            )));
        };
        let Some(code) = exit.code.and_then(|code| i32::try_from(code).ok()) else {
            return Err(unavailable(&format!(
                "{program} was ended by a signal: {}",
                answer.err_text()
            )));
        };
        if code != 0 && code != 1 && code != NO_ID {
            return Err(unavailable(&format!(
                "the machine could not run the guard's script (status {code}): {}",
                answer.err_text()
            )));
        }
        Ok((code, answer.out_text()))
    }

    /// Ends the keeper: released (`gone`, the program's group is known to have ended) it signals nothing, otherwise
    /// its pipe closes without the line `end` and it ends the group itself.
    fn end_keeper(&self, gone: bool) {
        let Some(keeper) = self
            .keeper
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return;
        };
        if gone {
            let _ = Process::write(&keeper, b"end\n");
        }
        let _ = Process::close_input(&keeper);
        if keeper.wait_for(self.pump.kill_wait).is_none() {
            let _ = keeper.end();
        }
    }

    /// Ends the program's group, then its client, and answers how the program ended.
    fn finish(&self) -> Result<TerminalExit, ProviderError> {
        if let Some(exit) = self
            .ended
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            return Ok(exit);
        }
        let mut waited = self.main.wait_for(Duration::ZERO);
        let mut gone = waited.as_ref().is_some_and(by_the_program);
        if waited.is_none() {
            // The group goes first, so the program's own status reaches the client; the client is ended only when
            // the machine did not answer.
            let answer = self.inside("KILL");
            gone = matches!(answer, Ok((0 | 1, _)));
            if matches!(answer, Ok((0, _))) {
                waited = self.main.wait_for(self.pump.kill_wait);
            }
        }
        let exit = match waited {
            Some(exit) => exit,
            None => self.main.end()?,
        };
        self.end_keeper(gone);
        *self.ended.lock().unwrap_or_else(PoisonError::into_inner) = Some(exit.clone());
        Ok(exit)
    }
}

impl<C: Client> Drop for Guarded<C> {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

impl<C: Client> Process for Guarded<C> {
    fn read(&self, stream: u8, dst: &mut [u8], wait_ms: u64) -> Result<i64, ProviderError> {
        Process::read(&self.main, stream, dst, wait_ms)
    }

    fn write(&self, data: &[u8]) -> Result<u64, ProviderError> {
        Process::write(&self.main, data)
    }

    fn close_input(&self) -> Result<(), ProviderError> {
        Process::close_input(&self.main)
    }

    fn wait(&self, wait_ms: u64) -> Result<Option<TerminalExit>, ProviderError> {
        let exit = Process::wait(&self.main, wait_ms)?;
        if let Some(exit) = &exit {
            self.end_keeper(by_the_program(exit));
        }
        Ok(exit)
    }

    fn kill(&self) -> Result<TerminalExit, ProviderError> {
        self.finish()
    }

    /// The program's id on its machine: the leader of the group `signal` and `kill` reach.
    fn pid(&self) -> Result<Option<u64>, ProviderError> {
        if self.main.wait_for(Duration::ZERO).is_some() {
            return Ok(None);
        }
        let (code, out) = self.inside("pid")?;
        Ok(if code == 0 { out.parse().ok() } else { None })
    }

    fn signal(&self, name: &str) -> Result<Delivery, ProviderError> {
        let Some(signal) = Signal::parse(name) else {
            return Ok(Delivery::new(
                false,
                false,
                Some(&format!("no signal is named {name:?}")),
            ));
        };
        if self.main.wait_for(Duration::ZERO).is_some() {
            return Ok(Delivery::new(false, false, Some("the program has ended")));
        }
        let (code, _) = self.inside(word_of(signal))?;
        Ok(match code {
            0 => Delivery::new(true, signal == Signal::Kill, None),
            NO_ID => Delivery::new(
                false,
                false,
                Some("the program's id was not written within the wait"),
            ),
            _ => Delivery::new(false, false, Some("no process of the program is left")),
        })
    }
}

/// Starts `request` behind the guard of `client`: the keeper first (so a host that dies between the two leaves
/// nothing running), then the program.
pub(crate) fn start<C: Client>(
    client: &Arc<C>,
    guard: &Guard,
    request: &ExecStart,
    pump: Pump,
) -> Result<Object<dyn Process>, ProviderError> {
    let token = token();
    let command = client.exec_command_behind(request, &guard.wrapper_words(&token))?;
    // A program that is left to run when the host dies still has a keeper: it removes the id's file.
    let signal = if pump.on_host_death == OnHostDeath::Leave {
        "0"
    } else if pump.on_host_death == OnHostDeath::Term {
        "TERM"
    } else {
        "KILL"
    };
    let keeping = client.inside_command(&guard.keeper_words(&token, signal), true)?;
    let program = keeping.get_program().to_string_lossy().into_owned();
    let keeper = Child::spawn(keeping, true, false, pump)
        .map_err(|error| start_failure(&program, &error))?;
    let program = command.get_program().to_string_lossy().into_owned();
    let main = match Child::spawn(command, request.stdin, false, pump) {
        Ok(main) => main,
        Err(error) => {
            let _ = Process::write(&keeper, b"end\n");
            let _ = keeper.end();
            return Err(start_failure(&program, &error));
        }
    };
    Ok(Process::into_object(Guarded {
        client: Arc::clone(client),
        guard: guard.clone(),
        token,
        pump,
        main,
        keeper: Mutex::new(Some(keeper)),
        ended: Mutex::new(None),
    }))
}
