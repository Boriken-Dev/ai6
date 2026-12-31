//! `host_exec`, `host_read`, `host_write`, `host_list` and `host_terminal`: what the Station charge
//! does on its own host and on the Theaters its Station manages, to keep them working.
//!
//! Every act goes through the transport the Station reaches the Theater by (`agentic-host`'s
//! sources: this machine, ssh, adb, a container, a QEMU guest, WSL, or another Station's node), the
//! path a Mission's Run takes; AI6 holds no exec, file or terminal code of its own. A target is
//! `local` (the Station's own host) or the ID of a Theater this Station manages; any other answers
//! as unknown, and a Theater of another Station is not one.
//!
//! Each act is judged by the profile in force (`facts.host.unattended`, `facts.host.permitted`):
//! taken, held for a person (a request is filed, as a repair's is, and the charge is woken when it
//! is decided), or refused naming the rule. An act that runs is written to the audit log first as
//! `station.host.act` with actor `charge:station:<id>`, and does not run when its record cannot be
//! written.
//!
//! A terminal is the nearest thing to a terminal a charge's Run can drive from tool calls: one open
//! terminal per target, started with a program, written to and read from by later calls, and closed.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use guatiao::FromValue;
use guatiao::library::Object;
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::super::DaemonState;
use crate::directorates::q::terminal::{
    ExitInfo, READ_TIMED_OUT, Spec, TerminalOutputLimits, TerminalRun, strip_controls,
};
use crate::directorates::q::transport::{ReadSpec, RunSpec, TransportClient, WriteSpec, describe};
use crate::station::node::act::{self, Act};
use crate::station::node::host::{HostReply, HostService, Outcome, RegistrySink};

/// What the charge asks of a terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::station::server) enum TerminalAsk {
    /// Starts `argv` on a terminal of the target, closing the one it had open.
    Open {
        /// The program and its arguments.
        argv: Vec<String>,
        /// The working directory.
        cwd: Option<String>,
    },
    /// Types `input` at the open terminal.
    Send {
        /// What is typed, line break included.
        input: String,
    },
    /// Reads what the open terminal printed since the last call.
    Read,
    /// Ends the open terminal.
    Close,
}

impl TerminalAsk {
    /// What a tool call's `action` and arguments ask of a terminal.
    ///
    /// # Errors
    ///
    /// An action that is not `open`, `send`, `read` or `close`, or one missing its argument.
    pub(in crate::station::server) fn parse(
        action: &str,
        argv: Option<Vec<String>>,
        cwd: Option<String>,
        input: Option<String>,
    ) -> Result<Self, String> {
        Ok(match action {
            "open" => Self::Open {
                argv: argv
                    .filter(|argv| !argv.is_empty())
                    .ok_or("open needs argv")?,
                cwd,
            },
            "send" => Self::Send {
                input: input.ok_or("send needs input")?,
            },
            "read" => Self::Read,
            "close" => Self::Close,
            other => {
                return Err(format!(
                    "{other:?} is not a terminal action: open, send, read or close"
                ));
            }
        })
    }
}

/// What the charge asks to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::station::server) enum HostAct {
    /// Runs one command to completion.
    Exec {
        /// The program and its arguments.
        argv: Vec<String>,
        /// The working directory.
        cwd: Option<String>,
        /// Milliseconds before it is killed; `[node] host_wait` when none.
        timeout_ms: Option<u64>,
    },
    /// Reads part of a file.
    Read {
        /// The file.
        path: String,
        /// The first byte.
        offset: Option<u64>,
        /// The most bytes.
        limit: Option<u64>,
    },
    /// Writes a file.
    Write {
        /// The file.
        path: String,
        /// Its text.
        text: String,
        /// Adds to the end instead of replacing the file.
        append: bool,
        /// Makes missing parent directories.
        create_dirs: bool,
    },
    /// Lists a directory.
    List {
        /// The directory.
        path: String,
    },
    /// Drives a terminal; `wait_ms` is how long to wait for output.
    Terminal {
        /// What to do.
        ask: TerminalAsk,
        /// Milliseconds of silence that end a read; `[node] host_wait` at most.
        wait_ms: Option<u64>,
    },
}

impl HostAct {
    /// The verb a profile judges.
    pub(in crate::station::server) fn verb(&self) -> &'static str {
        match self {
            Self::Exec { .. } => "exec",
            Self::Read { .. } => "read",
            Self::Write { .. } => "write",
            Self::List { .. } => "list",
            Self::Terminal { .. } => "terminal",
        }
    }

    /// What the audit record names and a decision covers: the command, the path, or the terminal
    /// action; a file's new text by its size and SHA-256.
    fn words(&self) -> Vec<String> {
        match self {
            Self::Exec { argv, cwd, .. } => {
                let mut words = argv.clone();
                words.extend(cwd.iter().map(|cwd| format!("cwd={cwd}")));
                words
            }
            Self::Read {
                path,
                offset,
                limit,
            } => {
                let mut words = vec![path.clone()];
                words.extend(offset.map(|offset| format!("offset={offset}")));
                words.extend(limit.map(|limit| format!("limit={limit}")));
                words
            }
            Self::Write {
                path,
                text,
                append,
                create_dirs,
            } => vec![
                path.clone(),
                format!("bytes={}", text.len()),
                format!("sha256={}", digest(text.as_bytes())),
                format!("append={append}"),
                format!("create_dirs={create_dirs}"),
            ],
            Self::List { path } => vec![path.clone()],
            Self::Terminal { ask, .. } => match ask {
                TerminalAsk::Open { argv, cwd } => {
                    let mut words = vec!["open".to_owned()];
                    words.extend(argv.iter().cloned());
                    words.extend(cwd.iter().map(|cwd| format!("cwd={cwd}")));
                    words
                }
                TerminalAsk::Send { input } => vec!["send".to_owned(), input.clone()],
                TerminalAsk::Read => vec!["read".to_owned()],
                TerminalAsk::Close => vec!["close".to_owned()],
            },
        }
    }

    fn cwd(&self) -> Option<&str> {
        match self {
            Self::Exec { cwd, .. }
            | Self::Terminal {
                ask: TerminalAsk::Open { cwd, .. },
                ..
            } => cwd.as_deref(),
            _ => None,
        }
    }

    fn check(&self) -> Result<(), String> {
        let empty = |text: &str| text.trim().is_empty() || text.chars().any(|c| c == '\0');
        match self {
            Self::Exec { argv, .. }
            | Self::Terminal {
                ask: TerminalAsk::Open { argv, .. },
                ..
            } if argv.first().is_none_or(|program| program.is_empty()) => {
                Err("a command needs a program".to_owned())
            }
            Self::Read { path, .. } | Self::Write { path, .. } | Self::List { path }
                if empty(path) =>
            {
                Err("a path is not empty and has no NUL".to_owned())
            }
            _ => Ok(()),
        }
    }
}

/// SHA-256 of `bytes`, as lowercase hex.
fn digest(bytes: &[u8]) -> String {
    data_encoding::HEXLOWER.encode(&Sha256::digest(bytes))
}

/// Part of a file.
#[derive(Debug, Clone, Serialize)]
pub(in crate::station::server) struct FileRead {
    path: String,
    /// The file's whole size in bytes.
    size: u64,
    /// The first byte read.
    offset: u64,
    /// What was read, as text (bytes that are not UTF-8 are replaced).
    text: String,
    /// There is more of the file after what was read.
    truncated: bool,
}

/// A file that was written.
#[derive(Debug, Clone, Serialize)]
pub(in crate::station::server) struct FileWritten {
    path: String,
    bytes: usize,
    appended: bool,
}

/// One entry of a directory.
#[derive(Debug, Clone, Serialize)]
pub(in crate::station::server) struct Entry {
    name: String,
    /// `file`, `dir`, `link` or `other`.
    kind: String,
    size: u64,
}

/// What a terminal printed, and whether its program still runs.
#[derive(Debug, Clone, Serialize)]
pub(in crate::station::server) struct TerminalState {
    /// What the call did: `open`, `send`, `read` or `close`.
    action: String,
    /// What the terminal printed, without control sequences.
    output: String,
    /// The program is still running.
    running: bool,
    /// How it ended, once it did.
    #[serde(skip_serializing_if = "Option::is_none")]
    exit_code: Option<i64>,
}

/// What an act that ran came to.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub(in crate::station::server) enum HostDone {
    /// A command ran.
    Ran(HostReply),
    /// A file was read.
    Read(FileRead),
    /// A file was written.
    Wrote(FileWritten),
    /// A directory was listed.
    Listed {
        /// The directory.
        path: String,
        /// Its entries, by name.
        entries: Vec<Entry>,
    },
    /// A terminal was driven.
    Terminal(TerminalState),
}

/// What asking came to: the act ran, or the profile held or refused it.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub(in crate::station::server) enum Acted {
    /// It ran.
    Done(HostDone),
    /// A person's decision is awaited (a request is filed), or the profile refused it.
    Held(Outcome),
}

/// The terminals open, by target.
type Open = BTreeMap<String, Arc<Object<dyn TerminalRun>>>;

/// The terminals this Station's charge has open, by target.
#[derive(Clone, Default)]
pub(in crate::station::server) struct Terminals(Arc<Mutex<Open>>);

impl Terminals {
    fn take(&self, target: &str) -> Option<Arc<Object<dyn TerminalRun>>> {
        self.0.lock().ok()?.remove(target)
    }

    fn get(&self, target: &str) -> Option<Arc<Object<dyn TerminalRun>>> {
        self.0.lock().ok()?.get(target).cloned()
    }

    fn put(&self, target: &str, run: Arc<Object<dyn TerminalRun>>) {
        if let Ok(mut held) = self.0.lock() {
            held.insert(target.to_owned(), run);
        }
    }
}

/// Which profile facts judge an act: the Station charge's on its own host and Theaters
/// (`facts.host`), or M's on any Station's host or Theater (`facts.repair`).
#[derive(Debug, Clone, Copy)]
pub(in crate::station::server) enum Judged {
    /// `facts.host.unattended` and `facts.host.permitted`.
    Host,
    /// `facts.repair.unattended` and `facts.repair.permitted`.
    Repair,
}

/// Where an act lands: a Station's host or one of its Theaters, and the way there.
pub(in crate::station::server) struct Place<'a> {
    /// The Station whose host it is, or that manages the Theater: the audit record's `station=`.
    pub station: &'a str,
    /// The Theater, when the act is not on the Station's own host: the record's `theater=`.
    pub theater: Option<&'a str>,
    /// The transport to it.
    pub client: Arc<TransportClient>,
}

/// Acts for `actor` (the charge, as `charge:station:<id>`) on `target` of `state`'s Station. Blocks.
///
/// # Errors
///
/// A target this Station does not manage, an act not well formed, a request that cannot be filed,
/// an audit record that cannot be written (nothing runs then), or why the act failed.
pub(super) fn act_on(
    state: &DaemonState,
    terminals: &Terminals,
    (actor, target): (&str, &str),
    act: &HostAct,
    reason: &str,
    approved: Option<&str>,
) -> Result<Acted, String> {
    if target.is_empty() || target.chars().any(char::is_control) {
        return Err("a target is `local` or a Theater of this Station".to_owned());
    }
    act.check()?;
    if state.transports.theater(target).is_none() {
        return Err(format!(
            "unknown target {target:?}: use `local` or a Theater of this Station that station_report lists"
        ));
    }
    let place = Place {
        station: &state.station_id,
        theater: (target != crate::directorates::m::theaters::LOCAL_THEATER).then_some(target),
        client: state.transports.client(target)?,
    };
    perform(
        state,
        terminals,
        (actor, &place),
        Judged::Host,
        (act, reason, approved),
    )
}

/// Judges `act` by the profile in force, writes its record, then does it at `place`, as `actor`.
///
/// # Errors
///
/// A request that cannot be filed, an audit record that cannot be written (nothing runs then), or
/// why the act failed.
pub(in crate::station::server) fn perform(
    state: &DaemonState,
    terminals: &Terminals,
    (actor, place): (&str, &Place<'_>),
    judged: Judged,
    (act, reason, approved): (&HostAct, &str, Option<&str>),
) -> Result<Acted, String> {
    act.check()?;
    let verb = act.verb();
    let policy = state.config.effective_policy();
    let way = match judged {
        Judged::Host => policy.judge_station_host(verb)?,
        Judged::Repair => policy.judge_station_repair(verb)?,
    };
    let limits = state.station.limits().node.clone();
    let service = HostService::new(
        state.plugins.host_run(),
        Arc::clone(&state.intake),
        policy,
        limits.repair_request_life.0,
    )
    .limited(&limits)
    .masking(super::super::charges::masker(state, actor));
    let local = crate::directorates::m::theaters::LOCAL_THEATER;
    let mut args = vec![format!("target={}", place.theater.unwrap_or(local))];
    args.extend(act.words());
    if let Some(held) = service.gate(
        way,
        (actor, place.station),
        (verb, &args),
        reason,
        approved,
        None,
    )? {
        return Ok(Acted::Held(held));
    }
    let words = service.masked_words(&act.words());
    let sink = RegistrySink(Arc::clone(&state.intake));
    let record = Act::new(actor, place.station, verb, &words)
        .cwd(act.cwd())
        .target(place.theater)
        .limit(limits.command_audit_bytes as usize);
    let wait = limits.host_wait.0;
    let output = limits.host_output.get().unwrap_or(u64::MAX);
    let key = format!("{}/{}", place.station, place.theater.unwrap_or(local));
    act::audited(&sink, &record, || {
        run(&place.client, terminals, &key, act, (wait, output))
    })
    .map(Acted::Done)
    .map_err(|error| error.to_string())
}

/// Does `act` through `client`.
fn run(
    client: &TransportClient,
    terminals: &Terminals,
    target: &str,
    act: &HostAct,
    (wait, output): (std::time::Duration, u64),
) -> Result<HostDone, String> {
    let wait_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
    match act {
        HostAct::Exec {
            argv,
            cwd,
            timeout_ms,
        } => {
            let spec = RunSpec {
                argv: argv.clone(),
                cwd: cwd.clone(),
                timeout_ms: timeout_ms.filter(|ms| *ms > 0).unwrap_or(wait_ms),
                max_output: output,
                ..RunSpec::default()
            };
            let done = client.run(&spec).map_err(|error| describe(&error))?;
            Ok(HostDone::Ran(HostReply::of("exec", &done)))
        }
        HostAct::Read {
            path,
            offset,
            limit,
        } => {
            let spec = ReadSpec {
                path: path.clone(),
                offset: offset.unwrap_or(0),
                limit: limit.unwrap_or(output).min(output),
            };
            let read = client.read_file(&spec).map_err(|error| describe(&error))?;
            let text = String::from_utf8_lossy(&read.data.0).into_owned();
            Ok(HostDone::Read(FileRead {
                path: path.clone(),
                size: read.size,
                offset: spec.offset,
                truncated: spec.offset + (read.data.0.len() as u64) < read.size,
                text,
            }))
        }
        HostAct::Write {
            path,
            text,
            append,
            create_dirs,
        } => {
            let spec = WriteSpec {
                path: path.clone(),
                data: guatiao::Bytes(text.as_bytes().to_vec()),
                append: *append,
                create_dirs: *create_dirs,
            };
            client.write_file(&spec).map_err(|error| describe(&error))?;
            Ok(HostDone::Wrote(FileWritten {
                path: path.clone(),
                bytes: text.len(),
                appended: *append,
            }))
        }
        HostAct::List { path } => {
            let listing = client.list_dir(path).map_err(|error| describe(&error))?;
            Ok(HostDone::Listed {
                path: path.clone(),
                entries: listing
                    .entries
                    .into_iter()
                    .map(|entry| Entry {
                        name: entry.name,
                        kind: entry.kind,
                        size: entry.size,
                    })
                    .collect(),
            })
        }
        HostAct::Terminal {
            ask,
            wait_ms: asked,
        } => {
            let poll = asked.unwrap_or(wait_ms).min(wait_ms);
            terminal(client, terminals, target, ask, (poll, output))
        }
    }
}

/// Drives the terminal of `target`.
fn terminal(
    client: &TransportClient,
    terminals: &Terminals,
    target: &str,
    ask: &TerminalAsk,
    (poll_ms, cap): (u64, u64),
) -> Result<HostDone, String> {
    let (action, run) = match ask {
        TerminalAsk::Open { argv, cwd } => {
            if let Some(before) = terminals.take(target) {
                let _ = before.kill();
            }
            let spec = Spec {
                argv: argv.clone(),
                cwd: cwd.clone(),
                env: None,
                rows: 24,
                cols: 200,
            };
            let run = Arc::new(
                client
                    .open_terminal(&spec)
                    .map_err(|error| describe(&error))?,
            );
            terminals.put(target, Arc::clone(&run));
            ("open", run)
        }
        TerminalAsk::Send { input } => {
            let run = terminals
                .get(target)
                .ok_or_else(|| format!("no terminal is open on {target:?}: open one first"))?;
            run.write(input.as_bytes())
                .map_err(|error| describe(&error))?;
            ("send", run)
        }
        TerminalAsk::Read => (
            "read",
            terminals
                .get(target)
                .ok_or_else(|| format!("no terminal is open on {target:?}: open one first"))?,
        ),
        TerminalAsk::Close => {
            let run = terminals
                .take(target)
                .ok_or_else(|| format!("no terminal is open on {target:?}"))?;
            let _ = run.kill();
            return Ok(HostDone::Terminal(TerminalState {
                action: "close".to_owned(),
                output: String::new(),
                running: false,
                exit_code: None,
            }));
        }
    };
    let printed = drain(&run, i64::try_from(poll_ms).unwrap_or(i64::MAX), cap)?;
    let ended = run
        .exit_status(0)
        .ok()
        .and_then(|value| ExitInfo::from_value(&value).ok());
    let running = ended.is_none_or(|info| info.running);
    if !running {
        terminals.take(target);
    }
    Ok(HostDone::Terminal(TerminalState {
        action: action.to_owned(),
        output: String::from_utf8_lossy(&strip_controls(
            &printed,
            TerminalOutputLimits::default().csi_bytes,
        ))
        .into_owned(),
        running,
        exit_code: ended.and_then(|info| info.code),
    }))
}

/// What `run` prints until it is silent for `poll_ms`, or `cap` bytes.
fn drain(run: &Object<dyn TerminalRun>, poll_ms: i64, cap: u64) -> Result<Vec<u8>, String> {
    let mut printed = Vec::new();
    let mut chunk = [0_u8; 4096];
    while (printed.len() as u64) < cap {
        match run
            .read(&mut chunk, poll_ms)
            .map_err(|error| describe(&error))?
        {
            READ_TIMED_OUT | 0 => break,
            count => {
                let count = usize::try_from(count).unwrap_or(0).min(chunk.len());
                printed.extend_from_slice(&chunk[..count]);
            }
        }
    }
    Ok(printed)
}
