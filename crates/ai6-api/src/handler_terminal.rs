//! The terminal an Agent handler starts its harness through: Claude Code and Codex both write
//! one JSON value per line to a program the Station's terminal provider runs.
//!
//! The terminal may be a pseudo-terminal, whose output carries controls, breaks long lines and
//! echoes what is written to it, so the output is read through [`JsonLines`] and the echo of each
//! request is dropped before the driver reads it. A handler passes a [`TerminalSpawn`] to its
//! harness driver as the [`Spawn`] it starts the program with, and keeps the [`Link`] to end the
//! program and to ask how the last line was read.

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::terminal::{
    AgentTerminal, ExitInfo, JsonLines, READ_TIMED_OUT, STREAM_COLS, Spec, StreamLine,
    TerminalOutputLimits, TerminalRun,
};
use coqui_acp_harness::process::{Exit, Launch, Process, Spawn, Spawned};
use guatiao::FromValue;
use guatiao::ToValue;
use guatiao::library::Object;
use serde::de::IgnoredAny;

/// How long one read of the terminal waits before it looks at whether the Run was ended.
const POLL_MS: i64 = 200;

/// How many written lines are remembered to drop their echo.
const ECHOES: usize = 64;

/// What the reader thread and the Run share about the terminal.
#[derive(Default)]
pub struct Link {
    /// Whether the line read last was rebuilt from the terminal's rendering rather than read as
    /// written ([`StreamLine::Json::rebuilt`]); an approval acts on the exact text only.
    pub rebuilt: AtomicBool,
    /// The text of the JSON line read last, as the terminal wrote it, controls removed.
    pub last: Mutex<Vec<u8>>,
    /// Set once the Run ended the program on purpose.
    killed: AtomicBool,
    /// The program's terminal, once started.
    run: OnceLock<Arc<Object<dyn TerminalRun>>>,
}

impl Link {
    /// Ends the program and everything it started.
    pub fn kill(&self) {
        self.killed.store(true, Ordering::Release);
        if let Some(run) = self.run.get() {
            let _ = run.kill();
        }
    }
}

/// Starts the harness on the Station's terminal provider.
pub struct TerminalSpawn {
    /// The Station's terminal provider.
    pub terminal: Object<dyn AgentTerminal>,
    /// The Run's environment.
    pub environment: BTreeMap<String, String>,
    /// How much of a line of the harness's output is held while the rest arrives, and how long a
    /// terminal control may be.
    pub limits: TerminalOutputLimits,
    /// What the Run keeps of the terminal.
    pub link: Arc<Link>,
    /// Whether [`TerminalSpawn::environment`] is changed by what the launch asks of it (see
    /// [`child_environment`]), or is the program's whole environment as it stands.
    pub launch_environment: bool,
}

/// The environment a harness starts with: the Run's own, then what the launch asks of it (Claude
/// Code's hook plugin puts its token there): `clear_env` starts from nothing, `remove_env` drops
/// variables, and `env` sets over both.
pub fn child_environment(
    run: &BTreeMap<String, String>,
    launch: &Launch,
) -> BTreeMap<String, String> {
    let mut environment = if launch.clear_env {
        BTreeMap::new()
    } else {
        run.clone()
    };
    for name in &launch.remove_env {
        environment.remove(&name.to_string_lossy().into_owned());
    }
    for (name, value) in &launch.env {
        environment.insert(
            name.to_string_lossy().into_owned(),
            value.to_string_lossy().into_owned(),
        );
    }
    environment
}

impl Spawn for TerminalSpawn {
    fn spawn(&self, launch: &Launch) -> io::Result<Spawned> {
        let mut argv = vec![launch.program.to_string_lossy().into_owned()];
        argv.extend(
            launch
                .args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned()),
        );
        let spec = Spec {
            argv,
            cwd: launch
                .cwd
                .as_ref()
                .map(|cwd| cwd.to_string_lossy().into_owned()),
            env: Some(if self.launch_environment {
                child_environment(&self.environment, launch)
            } else {
                self.environment.clone()
            }),
            rows: 24,
            cols: STREAM_COLS,
        };
        let value = spec.to_value().map_err(io::Error::other)?;
        let run = Arc::new(
            self.terminal
                .spawn(&value)
                .map_err(|error| io::Error::other(error.to_string()))?,
        );
        let _ = self.link.run.set(Arc::clone(&run));
        let echoes = Arc::new(Mutex::new(EchoLines::default()));
        Ok(Spawned::new(
            Box::new(Input {
                run: Arc::clone(&run),
                echoes: Arc::clone(&echoes),
            }),
            Box::new(Output {
                run: Arc::clone(&run),
                lines: JsonLines::new(&self.limits),
                chunk: vec![0; 8192],
                pending: Vec::new(),
                at: 0,
                ended: false,
                link: Arc::clone(&self.link),
                echoes,
            }),
            None,
            Box::new(Program {
                run,
                link: Arc::clone(&self.link),
            }),
        ))
    }
}

/// The lines written to the harness that its terminal may echo back, as the text written.
#[derive(Default)]
struct EchoLines(VecDeque<Vec<u8>>);

impl EchoLines {
    /// Remembers a written line when it is JSON.
    fn remember(&mut self, data: &[u8]) {
        let line = data.trim_ascii_end();
        if serde_json::from_slice::<IgnoredAny>(line).is_err() {
            return;
        }
        if self.0.len() >= ECHOES {
            self.0.pop_front();
        }
        self.0.push_back(line.to_vec());
    }

    /// Whether `text` is the echo of a written line, which is then forgotten. The terminal echoes
    /// the bytes it was given, so the text is the one written.
    fn take(&mut self, text: &[u8]) -> bool {
        let text = text.trim_ascii_end();
        match self.0.iter().position(|echo| echo == text) {
            Some(at) => {
                self.0.remove(at);
                true
            }
            None => false,
        }
    }
}

type Echoes = Arc<Mutex<EchoLines>>;

/// The harness's standard input: what is written is also remembered, for the terminal's echo.
struct Input {
    run: Arc<Object<dyn TerminalRun>>,
    echoes: Echoes,
}

impl Write for Input {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if let Ok(mut echoes) = self.echoes.lock() {
            echoes.remember(data);
        }
        self.run
            .write(data)
            .map_err(|error| io::Error::other(error.to_string()))?;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The harness's output as the lines it wrote: controls removed, a line the terminal broke
/// joined, the echo of what was written dropped.
struct Output {
    run: Arc<Object<dyn TerminalRun>>,
    lines: JsonLines,
    chunk: Vec<u8>,
    pending: Vec<u8>,
    at: usize,
    ended: bool,
    link: Arc<Link>,
    echoes: Echoes,
}

impl Output {
    /// Takes one line as the bytes the driver reads next; `false` for an echo, which is dropped.
    fn take(&mut self, line: StreamLine) -> bool {
        match line {
            StreamLine::Json { text, rebuilt, .. } => {
                if let Ok(mut echoes) = self.echoes.lock()
                    && echoes.take(&text)
                {
                    return false;
                }
                self.link.rebuilt.store(rebuilt, Ordering::Release);
                if let Ok(mut last) = self.link.last.lock() {
                    last.clone_from(&text);
                }
                self.pending = text;
            }
            StreamLine::Text(text) => self.pending = text.into_bytes(),
        }
        self.pending.push(b'\n');
        self.at = 0;
        true
    }
}

impl Read for Output {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.at < self.pending.len() {
                let count = buffer.len().min(self.pending.len() - self.at);
                buffer[..count].copy_from_slice(&self.pending[self.at..self.at + count]);
                self.at += count;
                return Ok(count);
            }
            if let Some(line) = self.lines.next_line() {
                self.take(line);
                continue;
            }
            if self.ended {
                match self.lines.finish() {
                    Some(line) => {
                        self.take(line);
                        continue;
                    }
                    None => return Ok(0),
                }
            }
            let count = self
                .run
                .read(&mut self.chunk, POLL_MS)
                .map_err(|error| io::Error::other(error.to_string()))?;
            if count == READ_TIMED_OUT {
                // A terminal may keep its output open for good once the program is ended.
                if self.link.killed.load(Ordering::Acquire) {
                    self.ended = true;
                }
                continue;
            }
            match usize::try_from(count) {
                Ok(0) => self.ended = true,
                Ok(count) => self.lines.push(&self.chunk[..count]),
                Err(_) => {
                    return Err(io::Error::other(
                        "the terminal returned an invalid read count",
                    ));
                }
            }
        }
    }
}

/// The program, as far as the driver needs it.
struct Program {
    run: Arc<Object<dyn TerminalRun>>,
    link: Arc<Link>,
}

impl Process for Program {
    fn kill(&self) -> io::Result<()> {
        self.link.killed.store(true, Ordering::Release);
        self.run
            .kill()
            .map_err(|error| io::Error::other(error.to_string()))
    }

    fn try_wait(&self) -> io::Result<Option<Exit>> {
        // A terminal that cannot say makes the driver stop asking.
        let status = self
            .run
            .exit_status(0)
            .map_err(|error| io::Error::other(error.to_string()))?;
        Ok(ExitInfo::from_value(&status)
            .ok()
            .filter(|exit| !exit.running)
            .map(|exit| {
                Exit::new(
                    exit.code.map(|code| code as i32),
                    exit.signal.map(|signal| signal as i32),
                )
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use guatiao::library::ProviderError;
    use guatiao::{Status, Value};
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn the_launch_sets_over_the_runs_environment_and_clears_and_removes_what_it_asks() {
        let run = BTreeMap::from([
            ("KEPT".to_owned(), "1".to_owned()),
            ("DROPPED".to_owned(), "2".to_owned()),
            ("SET".to_owned(), "old".to_owned()),
        ]);
        let mut launch = Launch::new("harness").env("SET", "new").env("ADDED", "3");
        launch.remove_env = vec!["DROPPED".into()];
        let merged = child_environment(&run, &launch);
        assert_eq!(merged["SET"], "new");
        assert_eq!(merged["ADDED"], "3");
        assert_eq!(merged["KEPT"], "1");
        assert!(!merged.contains_key("DROPPED"));
        let cleared = child_environment(
            &run,
            &Launch::new("harness").clear_env(true).env("ONLY", "4"),
        );
        assert_eq!(cleared.len(), 1, "{cleared:?}");
    }

    #[test]
    fn a_written_line_is_dropped_once_when_the_terminal_echoes_it() {
        let mut echoes = EchoLines::default();
        echoes.remember(b"{\"type\":\"user\",\"message\":\"hi\"}\n");
        assert!(
            !echoes.take(b"{\"type\":\"system\"}"),
            "another line is no echo"
        );
        assert!(echoes.take(b"{\"type\":\"user\",\"message\":\"hi\"}"));
        assert!(
            !echoes.take(b"{\"type\":\"user\",\"message\":\"hi\"}"),
            "an echo is dropped once: the same line read again is the harness's own"
        );
    }

    #[test]
    fn only_json_is_remembered_and_only_so_many_lines() {
        let mut echoes = EchoLines::default();
        echoes.remember(b"not json\n");
        assert!(!echoes.take(b"not json"));
        for number in 0..=ECHOES {
            echoes.remember(format!("{{\"n\":{number}}}\n").as_bytes());
        }
        assert!(!echoes.take(b"{\"n\":0}"), "the oldest line was forgotten");
        assert!(echoes.take(format!("{{\"n\":{ECHOES}}}").as_bytes()));
    }

    /// A terminal whose program echoes each line written to it, ended `\r\n` as a terminal that
    /// renders its input does, and then writes a line of its own.
    #[derive(Default)]
    struct EchoingRun {
        output: Mutex<VecDeque<u8>>,
        written: AtomicUsize,
        killed: AtomicUsize,
    }

    impl TerminalRun for EchoingRun {
        fn pid(&self) -> i64 {
            1
        }

        fn read(&self, dst: &mut [u8], timeout_ms: i64) -> Result<i64, ProviderError> {
            let mut output = self.output.lock().unwrap();
            if output.is_empty() {
                drop(output);
                std::thread::sleep(std::time::Duration::from_millis(timeout_ms.max(1) as u64));
                return Ok(READ_TIMED_OUT);
            }
            let count = dst.len().min(output.len());
            for slot in &mut dst[..count] {
                *slot = output.pop_front().unwrap();
            }
            Ok(count as i64)
        }

        fn write(&self, data: &[u8]) -> Result<(), ProviderError> {
            let number = self.written.fetch_add(1, Ordering::AcqRel) + 1;
            let mut output = self.output.lock().unwrap();
            output.extend(data.trim_ascii_end());
            output.extend(b"\r\n");
            output.extend(format!("{{\"own\":{number}}}\r\n").bytes());
            Ok(())
        }

        fn resize(&self, _rows: i64, _cols: i64) -> Result<(), ProviderError> {
            Ok(())
        }

        fn kill(&self) -> Result<(), ProviderError> {
            self.killed.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }

        fn exit_status(&self, _timeout_ms: i64) -> Result<Value, ProviderError> {
            ExitInfo {
                running: self.killed.load(Ordering::Acquire) == 0,
                code: None,
                signal: None,
            }
            .to_value()
            .map_err(|error| ProviderError::new(Status::GUATIAO_ERR_INTERNAL, &error.to_string()))
        }
    }

    /// Hands out one [`EchoingRun`] and remembers the environment it was started with.
    struct EchoingTerminal {
        run: Arc<EchoingRun>,
        spec: Mutex<Option<Spec>>,
    }

    struct SharedRun(Arc<EchoingRun>);

    impl TerminalRun for SharedRun {
        fn pid(&self) -> i64 {
            self.0.pid()
        }

        fn read(&self, dst: &mut [u8], timeout_ms: i64) -> Result<i64, ProviderError> {
            self.0.read(dst, timeout_ms)
        }

        fn write(&self, data: &[u8]) -> Result<(), ProviderError> {
            self.0.write(data)
        }

        fn resize(&self, rows: i64, cols: i64) -> Result<(), ProviderError> {
            self.0.resize(rows, cols)
        }

        fn kill(&self) -> Result<(), ProviderError> {
            self.0.kill()
        }

        fn exit_status(&self, timeout_ms: i64) -> Result<Value, ProviderError> {
            self.0.exit_status(timeout_ms)
        }
    }

    impl AgentTerminal for Arc<EchoingTerminal> {
        fn spawn(&self, spec: &Value) -> Result<Object<dyn TerminalRun>, ProviderError> {
            *self.spec.lock().unwrap() = Some(Spec::from_value(spec).unwrap());
            Ok(SharedRun(Arc::clone(&self.run)).into_object())
        }

        fn spawn_private(&self, spec: &Value) -> Result<Object<dyn TerminalRun>, ProviderError> {
            self.spawn(spec)
        }
    }

    fn started(
        launch_environment: bool,
        launch: &Launch,
    ) -> (Spawned, Arc<Link>, Arc<EchoingTerminal>) {
        let terminal = Arc::new(EchoingTerminal {
            run: Arc::new(EchoingRun::default()),
            spec: Mutex::new(None),
        });
        let link = Arc::new(Link::default());
        let spawn = TerminalSpawn {
            terminal: Arc::clone(&terminal).into_object(),
            environment: BTreeMap::from([("RUN".to_owned(), "1".to_owned())]),
            limits: TerminalOutputLimits::default(),
            link: Arc::clone(&link),
            launch_environment,
        };
        (spawn.spawn(launch).unwrap(), link, terminal)
    }

    #[test]
    fn the_echo_of_a_written_line_is_dropped_and_only_the_programs_own_line_is_read() {
        let (spawned, link, _) = started(true, &Launch::new("harness"));
        let Spawned {
            mut stdin, stdout, ..
        } = spawned;
        let mut stdout = io::BufReader::new(stdout);
        let written = [
            r#"{"type":"user","message":{"role":"user","content":"first"}}"#,
            r#"{"type":"user","message":{"role":"user","content":"second"}}"#,
        ];
        for (number, line) in written.iter().enumerate() {
            stdin.write_all(format!("{line}\n").as_bytes()).unwrap();
            let mut read = String::new();
            io::BufRead::read_line(&mut stdout, &mut read).unwrap();
            assert_eq!(
                read.trim_end(),
                format!("{{\"own\":{}}}", number + 1),
                "the echo of {line} was dropped"
            );
        }
        assert_eq!(*link.last.lock().unwrap(), b"{\"own\":2}");
        assert!(!link.rebuilt.load(Ordering::Acquire));
    }

    #[test]
    fn killing_the_link_ends_the_program_and_the_output_then_ends() {
        let (spawned, link, terminal) = started(true, &Launch::new("harness"));
        let Spawned {
            stdout, process, ..
        } = spawned;
        link.kill();
        assert_eq!(terminal.run.killed.load(Ordering::Acquire), 1);
        let mut stdout = io::BufReader::new(stdout);
        let mut rest = String::new();
        assert_eq!(
            io::Read::read_to_string(&mut stdout, &mut rest).unwrap(),
            0,
            "the output of a killed program ends instead of waiting for more"
        );
        assert!(
            process.try_wait().unwrap().is_some(),
            "the program reports that it ended"
        );
    }

    #[test]
    fn the_program_kills_through_its_process_handle_too() {
        let (spawned, link, terminal) = started(true, &Launch::new("harness"));
        spawned.process.kill().unwrap();
        assert_eq!(terminal.run.killed.load(Ordering::Acquire), 1);
        assert!(link.killed.load(Ordering::Acquire));
    }

    #[test]
    fn the_launch_environment_is_applied_only_when_the_handler_asks() {
        let launch = Launch::new("harness").env("SET", "launch");
        let (_, _, applied) = started(true, &launch);
        let env = applied.spec.lock().unwrap().clone().unwrap().env.unwrap();
        assert_eq!(env["RUN"], "1");
        assert_eq!(env["SET"], "launch");
        let (_, _, untouched) = started(false, &launch);
        let env = untouched.spec.lock().unwrap().clone().unwrap().env.unwrap();
        assert_eq!(env, BTreeMap::from([("RUN".to_owned(), "1".to_owned())]));
    }
}
