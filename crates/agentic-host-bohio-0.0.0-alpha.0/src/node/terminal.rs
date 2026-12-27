// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Terminals over the node's shell operation: a pty with a program or a shell, resized and signalled.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use agentic_host::files::{failure, word};
use agentic_host::guatiao::library::{Object, ProviderError};
use agentic_host::model::{Delivery, Ending, LineModel, Notice, TerminalExit, TerminalOpen};
use agentic_host::{Terminal, TerminalOffers, unavailable};
use bohio_client::Error;
use bohio_client::shell::{Event, Shell};
use bohio_proto::line::{self, Done, LineSettings};
use bohio_proto::shell::{Program, Request};

use crate::node::error::{invalid, provider_error};
use crate::node::exec::{environment, refuse_unsendable, shell_kind, signal};
use crate::node::link::Core;
use crate::node::pump::{Frame, Pump, Source};
use crate::node::retry::retried;

fn request_of(open: &TerminalOpen, core: &Core) -> Result<Request, ProviderError> {
    let program = match &open.program {
        Some(program) => {
            refuse_unsendable(program.listed, open.on_host_death.as_deref())?;
            match (&program.kind, program.argv.is_empty()) {
                (Some(kind), true) => Program::Kind {
                    kind: shell_kind(kind).ok_or_else(|| {
                        crate::node::error::unsupported("the node has no shell of that kind")
                    })?,
                },
                (None, false) => Program::Argv {
                    argv: program.argv.clone(),
                },
                _ => {
                    return Err(invalid(
                        "a terminal's program is a shell kind or an argument vector, not both and not neither",
                    ));
                }
            }
        }
        None => {
            refuse_unsendable(false, open.on_host_death.as_deref())?;
            // The account's own shell: the first the node found.
            let first = core.info()?.shells.first().map(|shell| shell.kind);
            Program::Kind {
                kind: first.unwrap_or(bohio_proto::shell::ShellKind::Sh),
            }
        }
    };
    let mut request = Request {
        program,
        cwd: None,
        env: bohio_proto::exec::Env::default(),
        cols: open.cols,
        rows: open.rows,
        timeout_ms: None,
        session: None,
        // The node's terminals take no asker here, so the host is not to send a question.
        asks: None,
    };
    request.cwd = open.cwd.clone().or_else(|| core.settings.cwd.clone());
    request.env = environment(open.clear_env, &open.env);
    Ok(request)
}

/// The frames of a shell stream.
struct Frames(Arc<Shell>);

impl Source for Frames {
    fn next(&mut self, wait: Duration) -> Result<Option<Frame>, Option<Error>> {
        loop {
            return match self.0.next(Some(wait)) {
                Ok(Some(Event::Data(bytes))) => Ok(Some(Frame::Output(0, bytes))),
                Ok(Some(Event::Signalled(signalled))) => Ok(Some(Frame::Signalled(signalled))),
                Ok(Some(Event::Notice(notice))) => Ok(Some(Frame::Notice(Notice::new(
                    &notice.severity,
                    &notice.code,
                    &notice.text,
                )))),
                Ok(Some(Event::Done(done))) => Ok(Some(Frame::Done(done))),
                Ok(Some(Event::Exit(exit))) => Ok(Some(Frame::Exit(
                    TerminalExit::new(exit.code.map(i64::from), exit.signal.map(i64::from)),
                    exit.ended.map(|ended| match ended.text {
                        Some(text) => Ending::new(&ended.why).text(&text),
                        None => Ending::new(&ended.why),
                    }),
                ))),
                Ok(Some(_)) => continue,
                Ok(None) => Err(None),
                Err(Error::Timeout) => Ok(None),
                Err(error) => Err(Some(error)),
            };
        }
    }
}

/// A terminal session on the node.
pub(crate) struct Session {
    shell: Arc<Shell>,
    pump: Arc<Pump>,
    thread: std::sync::Mutex<Option<JoinHandle<()>>>,
    kill_wait: Duration,
}

impl core::fmt::Debug for Session {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.debug_struct("Session").finish_non_exhaustive()
    }
}

/// Opens a terminal and waits until the node says it started or refuses.
pub(crate) fn open(
    core: &Arc<Core>,
    open: &TerminalOpen,
) -> Result<Object<dyn Terminal>, ProviderError> {
    let request = request_of(open, core)?;
    let link = core.open()?;
    let started = Some(core.settings.start_timeout.get());
    let shell = retried(&*link, core.settings.open_retry.get(), |link| {
        Shell::start(link, &request, started)
    })?;
    let shell = Arc::new(shell);
    let capacity = usize::try_from(core.settings.queue_chunks).unwrap_or(usize::MAX);
    let (pump, thread) = Pump::start(Frames(Arc::clone(&shell)), capacity)
        .map_err(|_| unavailable("the thread that reads the terminal's output did not start"))?;
    Ok(Session {
        shell,
        pump,
        thread: std::sync::Mutex::new(Some(thread)),
        kill_wait: core.settings.kill_wait.get(),
    }
    .into_object())
}

impl TerminalOffers for Session {}

impl Terminal for Session {
    fn read(&self, dst: &mut [u8], wait_ms: u64) -> Result<i64, ProviderError> {
        self.pump.read(0, dst, Duration::from_millis(wait_ms))
    }

    fn write(&self, data: &[u8]) -> Result<u64, ProviderError> {
        if data.is_empty() {
            return Ok(0);
        }
        self.shell
            .write(data)
            .map_err(|error| provider_error(&error))?;
        Ok(data.len() as u64)
    }

    fn kill(&self) -> Result<TerminalExit, ProviderError> {
        if let Some(exit) = self.pump.wait(Duration::ZERO)? {
            return Ok(exit);
        }
        self.pump.closing();
        let _ = self.shell.kill();
        Ok(match self.pump.wait(self.kill_wait) {
            Ok(Some(exit)) => exit,
            _ => self.pump.settle(TerminalExit::new(None, Some(9))),
        })
    }

    fn exit(&self) -> Result<Option<TerminalExit>, ProviderError> {
        self.pump.wait(Duration::ZERO)
    }

    fn pid(&self) -> Result<Option<u64>, ProviderError> {
        Ok(Some(u64::from(self.shell.pid())).filter(|pid| *pid != 0))
    }

    fn resize(&self, cols: u16, rows: u16) -> Result<(), ProviderError> {
        self.shell
            .resize(cols, rows)
            .map_err(|error| provider_error(&error))
    }

    fn signal(&self, name: &str) -> Result<Delivery, ProviderError> {
        let signal = signal(name)?;
        self.shell
            .signal(signal)
            .map_err(|error| provider_error(&error))?;
        Ok(self.pump.delivery(self.kill_wait))
    }

    fn notices(&self) -> Result<Vec<Notice>, ProviderError> {
        Ok(self.pump.notices())
    }

    fn send_break(&self, millis: u64) -> Result<(), ProviderError> {
        if !self.shell.serves(line::BREAK) {
            return Err(ProviderError::unsupported(
                "the node's terminal has no Break",
            ));
        }
        let held = Duration::from_millis(millis);
        let id = self
            .shell
            .send_break(held)
            .map_err(|error| provider_error(&error))?;
        self.answer(id, held).map(drop)
    }

    fn line(&self) -> Result<LineModel, ProviderError> {
        // A request that names nothing only asks.
        self.set_line(LineModel::default())
    }

    fn set_line(&self, line: LineModel) -> Result<LineModel, ProviderError> {
        if !self.shell.serves(line::LINE) {
            return Err(ProviderError::unsupported(
                "the node's terminal is no serial line",
            ));
        }
        let id = self
            .shell
            .set_line(settings_of(line)?)
            .map_err(|error| provider_error(&error))?;
        let now = self
            .answer(id, Duration::ZERO)?
            .line
            .ok_or_else(|| failure(word::IO, "the node's answer could not be used"))?;
        Ok(model_of(now))
    }

    fn ending(&self) -> Result<Option<Ending>, ProviderError> {
        Ok(self.pump.ending())
    }
}

impl Session {
    /// The node's answer to request `id`, waiting `kill_wait` past the `held` it takes.
    fn answer(&self, id: u64, held: Duration) -> Result<Done, ProviderError> {
        let done = self.pump.done(id, self.kill_wait.saturating_add(held))?;
        match done.error {
            Some(body) => Err(provider_error(&Error::Remote(body))),
            None => Ok(done),
        }
    }
}

/// The settings as the wire carries them; a number past its field is a setting no line has.
fn settings_of(line: LineModel) -> Result<LineSettings, ProviderError> {
    let no_line = |_| invalid("no serial line has such a setting");
    Ok(LineSettings {
        baud_rate: line
            .baud_rate
            .map(u32::try_from)
            .transpose()
            .map_err(no_line)?,
        data_bits: line
            .data_bits
            .map(u8::try_from)
            .transpose()
            .map_err(no_line)?,
        parity: line.parity,
        stop_bits: line
            .stop_bits
            .map(u8::try_from)
            .transpose()
            .map_err(no_line)?,
        flow_control: line.flow_control,
        dtr: line.dtr,
        rts: line.rts,
    })
}

fn model_of(settings: LineSettings) -> LineModel {
    let mut line = LineModel::default();
    line.baud_rate = settings.baud_rate.map(u64::from);
    line.data_bits = settings.data_bits.map(u64::from);
    line.parity = settings.parity;
    line.stop_bits = settings.stop_bits.map(u64::from);
    line.flow_control = settings.flow_control;
    line.dtr = settings.dtr;
    line.rts = settings.rts;
    line
}

impl Drop for Session {
    fn drop(&mut self) {
        // The node ends the program's tree when the stream closes.
        self.pump.stop();
        self.shell.close();
        let thread = self
            .thread
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}
