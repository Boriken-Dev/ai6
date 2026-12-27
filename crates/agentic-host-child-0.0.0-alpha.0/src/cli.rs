// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A command-line client as the exec and terminal sources of the machine it reaches.
//!
//! A provider says what its client is ([`Client`]): how one request becomes one command line and what the source
//! offers and lacks. [`CliExec`] and [`CliTerminal`] start the programs, and the provider's files are
//! [`agentic_host::emulate::ShellFiles`] over [`CliExec`].

use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use agentic_host::guatiao::Status;
use agentic_host::guatiao::library::{Object, ProviderError};
use agentic_host::model::{ExecStart, SourceInfo, TerminalOpen};
use agentic_host::{ExecSource, Process, Terminal, TerminalSource, unavailable};
use agentic_host_process::OnHostDeath;

use crate::guard::Guard;
use crate::{Child, Pump};

/// One client program and the machine it reaches.
pub trait Client: Send + Sync + 'static {
    /// The provider's id, as `describe` names it.
    fn provider(&self) -> &'static str;

    /// How output is held and a tree ended.
    fn pump(&self) -> Pump;

    /// What the exec source offers and lacks, available.
    fn exec_info(&self) -> SourceInfo;

    /// Whether the machine can be reached now; the refusal is why not, in words a person reads.
    ///
    /// # Errors
    ///
    /// The reason.
    fn probe(&self) -> Result<(), String>;

    /// How long a start believes that the last description found the machine unreachable (a description always asks
    /// again, and a start never probes). Zero never refuses a start.
    fn probe_ttl(&self) -> Duration;

    /// The command line that runs `request` on the machine.
    ///
    /// # Errors
    ///
    /// `BAD_VALUE` for a request the machine cannot run.
    fn exec_command(&self, request: &ExecStart) -> Result<Command, ProviderError>;

    /// How what the client started is ended on its machine; `None` (the default) when the machine can only be
    /// asked to run programs and never to end one, which leaves a client's program running when the client ends.
    fn guard(&self) -> Option<Guard> {
        None
    }

    /// The command line that runs `request` with `behind` (the words of a guard's script) between the machine and
    /// the program's own words. Asked only of a client that has a [`Client::guard`].
    ///
    /// # Errors
    ///
    /// `BAD_VALUE` for a request the machine cannot run; `UNSUPPORTED` by default.
    fn exec_command_behind(
        &self,
        request: &ExecStart,
        behind: &[String],
    ) -> Result<Command, ProviderError> {
        let _ = (request, behind);
        Err(ProviderError::unsupported(
            "this client cannot run a program behind a guard",
        ))
    }

    /// The command line that runs `words` alone on the machine, with its standard input open when `stdin`. Asked
    /// only of a client that has a [`Client::guard`].
    ///
    /// # Errors
    ///
    /// `UNSUPPORTED` by default.
    fn inside_command(&self, words: &[String], stdin: bool) -> Result<Command, ProviderError> {
        let _ = (words, stdin);
        Err(ProviderError::unsupported(
            "this client cannot run a command beside a program",
        ))
    }

    /// What the terminal source offers and lacks, available; `None` when the client cannot give a terminal.
    fn terminal_info(&self) -> Option<SourceInfo> {
        None
    }

    /// The command line that opens `open` on a terminal at the far end.
    ///
    /// # Errors
    ///
    /// `UNSUPPORTED` by default.
    fn terminal_command(&self, open: &TerminalOpen) -> Result<Command, ProviderError> {
        let _ = open;
        Err(ProviderError::unsupported(
            "this client cannot allocate a terminal",
        ))
    }
}

/// Why a client program could not be started, as a refusal.
#[must_use]
pub fn start_failure(program: &str, error: &std::io::Error) -> ProviderError {
    if error.kind() == std::io::ErrorKind::NotFound {
        unavailable(&format!(
            "{program} was not found: install it or name it in the settings"
        ))
    } else {
        ProviderError::new(
            Status::GUATIAO_ERR_INTERNAL,
            &format!("io: {program} could not be started: {error}"),
        )
    }
}

fn pump_for(base: Pump, on_host_death: Option<&str>) -> Result<Pump, ProviderError> {
    let mut pump = base;
    if let Some(word) = on_host_death {
        pump.on_host_death = OnHostDeath::parse(word).ok_or_else(|| {
            ProviderError::new(
                Status::GUATIAO_ERR_BAD_VALUE,
                "on_host_death is `kill`, `term` or `leave`",
            )
        })?;
    }
    Ok(pump)
}

/// A client and what was last learned of whether its machine can be reached.
struct Reach<C: Client> {
    client: Arc<C>,
    probed: Mutex<Option<(Instant, Result<(), String>)>>,
}

impl<C: Client> Reach<C> {
    fn new(client: Arc<C>) -> Self {
        Self {
            client,
            probed: Mutex::new(None),
        }
    }

    /// Asks the machine now and remembers the answer.
    fn fresh(&self) -> Result<(), String> {
        let answer = self.client.probe();
        *self.probed.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((Instant::now(), answer.clone()));
        answer
    }

    /// Refuses a start while the last description, if younger than the client's `probe_ttl`, found the machine
    /// unreachable. A start never asks the machine itself: the client's own failure says it when it is down.
    fn refuse_unreachable(&self) -> Result<(), ProviderError> {
        let ttl = self.client.probe_ttl();
        match self
            .probed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            Some((at, Err(why))) if at.elapsed() < ttl => Err(unavailable(why)),
            _ => Ok(()),
        }
    }
}

/// A client's programs as a `host_exec` source.
pub struct CliExec<C: Client> {
    reach: Reach<C>,
    guarded: bool,
}

impl<C: Client> CliExec<C> {
    /// The exec source of `client`: every program is the client's own, ended with the client.
    #[must_use]
    pub fn new(client: Arc<C>) -> Self {
        Self {
            reach: Reach::new(client),
            guarded: false,
        }
    }

    /// The exec source of `client` that starts a program behind the client's [`Client::guard`] when it has one, so
    /// that a signal, a kill and the host's death reach the program on its machine (the files of a provider
    /// are better served by [`CliExec::new`]: one short program each needs none of this).
    #[must_use]
    pub fn guarded(client: Arc<C>) -> Self {
        Self {
            reach: Reach::new(client),
            guarded: true,
        }
    }
}

impl<C: Client> std::fmt::Debug for CliExec<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CliExec")
    }
}

impl<C: Client> ExecSource for CliExec<C> {
    fn describe(&self) -> Result<SourceInfo, ProviderError> {
        let info = self.reach.client.exec_info();
        Ok(match self.reach.fresh() {
            Ok(()) => info,
            Err(why) => info.unavailable(&why),
        })
    }

    fn start(&self, request: ExecStart) -> Result<Object<dyn Process>, ProviderError> {
        let client = &self.reach.client;
        let pump = pump_for(client.pump(), request.on_host_death.as_deref())?;
        if self.guarded
            && let Some(guard) = client.guard()
        {
            self.reach.refuse_unreachable()?;
            return crate::guard::start(client, &guard, &request, pump);
        }
        let command = client.exec_command(&request)?;
        self.reach.refuse_unreachable()?;
        let program = command.get_program().to_string_lossy().into_owned();
        let child = Child::spawn(command, request.stdin, false, pump)
            .map_err(|error| start_failure(&program, &error))?;
        Ok(child.into_process())
    }
}

/// A client's terminals as a `host_terminal` source.
pub struct CliTerminal<C: Client>(Reach<C>);

impl<C: Client> CliTerminal<C> {
    /// The terminal source of `client`.
    #[must_use]
    pub fn new(client: Arc<C>) -> Self {
        Self(Reach::new(client))
    }
}

impl<C: Client> std::fmt::Debug for CliTerminal<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CliTerminal")
    }
}

impl<C: Client> TerminalSource for CliTerminal<C> {
    fn describe(&self) -> Result<SourceInfo, ProviderError> {
        let client = &self.0.client;
        let Some(info) = client.terminal_info() else {
            return Ok(SourceInfo::new(client.provider(), &[], &[]).unavailable("no terminal"));
        };
        Ok(match self.0.fresh() {
            Ok(()) => info,
            Err(why) => info.unavailable(&why),
        })
    }

    fn open(&self, request: TerminalOpen) -> Result<Object<dyn Terminal>, ProviderError> {
        let client = &self.0.client;
        let pump = pump_for(client.pump(), request.on_host_death.as_deref())?;
        let command = client.terminal_command(&request)?;
        self.0.refuse_unreachable()?;
        let program = command.get_program().to_string_lossy().into_owned();
        let child = Child::spawn(command, true, false, pump)
            .map_err(|error| start_failure(&program, &error))?;
        Ok(child.into_terminal())
    }
}

/// Implements the three kinds on a provider struct that holds `exec`, `files` and (with the second form) `terminal`
/// fields, each the source the kind forwards to.
#[macro_export]
macro_rules! forward_kinds {
    ($provider:ty) => {
        $crate::forward_kinds!(@exec_files $provider);
    };
    ($provider:ty, terminal) => {
        $crate::forward_kinds!(@exec_files $provider);

        impl ::agentic_host::TerminalSource for $provider {
            fn describe(
                &self,
            ) -> Result<
                ::agentic_host::model::SourceInfo,
                ::agentic_host::guatiao::library::ProviderError,
            > {
                ::agentic_host::TerminalSource::describe(&*self.terminal)
            }

            fn open(
                &self,
                request: ::agentic_host::model::TerminalOpen,
            ) -> Result<
                ::agentic_host::guatiao::library::Object<dyn ::agentic_host::Terminal>,
                ::agentic_host::guatiao::library::ProviderError,
            > {
                ::agentic_host::TerminalSource::open(&*self.terminal, request)
            }

            fn open_asking(
                &self,
                request: ::agentic_host::model::TerminalOpen,
                asker: ::agentic_host::guatiao::library::Object<dyn ::agentic_host::Asker>,
            ) -> Result<
                ::agentic_host::guatiao::library::Object<dyn ::agentic_host::Terminal>,
                ::agentic_host::guatiao::library::ProviderError,
            > {
                ::agentic_host::TerminalSource::open_asking(&*self.terminal, request, asker)
            }
        }
    };
    (@exec_files $provider:ty) => {
        impl ::agentic_host::ExecSource for $provider {
            fn describe(
                &self,
            ) -> Result<
                ::agentic_host::model::SourceInfo,
                ::agentic_host::guatiao::library::ProviderError,
            > {
                ::agentic_host::ExecSource::describe(&*self.exec)
            }

            fn start(
                &self,
                request: ::agentic_host::model::ExecStart,
            ) -> Result<
                ::agentic_host::guatiao::library::Object<dyn ::agentic_host::Process>,
                ::agentic_host::guatiao::library::ProviderError,
            > {
                ::agentic_host::ExecSource::start(&*self.exec, request)
            }
        }

        impl ::agentic_host::FilesSource for $provider {
            fn describe(
                &self,
            ) -> Result<
                ::agentic_host::model::SourceInfo,
                ::agentic_host::guatiao::library::ProviderError,
            > {
                ::agentic_host::FilesSource::describe(&*self.files)
            }

            fn open_dir(
                &self,
                path: &str,
            ) -> Result<
                ::agentic_host::guatiao::library::Object<dyn ::agentic_host::Directory>,
                ::agentic_host::guatiao::library::ProviderError,
            > {
                ::agentic_host::FilesSource::open_dir(&*self.files, path)
            }

            fn rename_across(
                &self,
                from_root: &str,
                from: &str,
                to_root: &str,
                to: &str,
                overwrite: bool,
            ) -> Result<(), ::agentic_host::guatiao::library::ProviderError> {
                ::agentic_host::FilesSource::rename_across(
                    &*self.files,
                    from_root,
                    from,
                    to_root,
                    to,
                    overwrite,
                )
            }
        }
    };
}
