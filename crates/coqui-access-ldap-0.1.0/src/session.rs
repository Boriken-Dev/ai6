//! One directory connection, and what each step of reaching and asking a directory may take.
//!
//! Every step has its own limit, and a step that runs out of it is an error that names the
//! directory and the step: `directory dc.example.org: bind timed out after 10 s`.

use std::fmt;
use std::io;
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use coqui_access::guatiao::library::ProviderError;
use ldap3::{LdapConn, LdapError, LdapResult, Scope, SearchEntry};

use crate::Entries;
use crate::pool::Link;

/// The steps of using a directory, in order, as an error names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// Resolving the host and opening the TCP connection.
    Connect,
    /// The TLS handshake, and the StartTLS exchange before it.
    Tls,
    /// A bind, whatever its method; a SASL bind's every leg.
    Bind,
    /// A search, or the read that checks a connection.
    Search,
    /// The wait for a free pooled connection.
    Pool,
}

impl Step {
    fn name(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::Tls => "tls",
            Self::Bind => "bind",
            Self::Search => "search",
            Self::Pool => "pool",
        }
    }
}

/// How long each step may take.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub connect: Duration,
    pub tls: Duration,
    pub bind: Duration,
    pub search: Duration,
    pub pool: Duration,
}

impl Limits {
    fn of(self, step: Step) -> Duration {
        match step {
            Step::Connect => self.connect,
            Step::Tls => self.tls,
            Step::Bind => self.bind,
            Step::Search => self.search,
            Step::Pool => self.pool,
        }
    }
}

/// The directory a connection is to, as messages name it, and the limits it is held to.
#[derive(Debug, Clone)]
pub(crate) struct Target {
    pub name: String,
    pub limits: Limits,
}

impl Target {
    /// The error for a step that failed. `timed_out` says it ran out of its limit.
    pub(crate) fn failure(
        &self,
        step: Step,
        timed_out: bool,
        error: &dyn fmt::Display,
    ) -> ProviderError {
        let name = &self.name;
        let message = if timed_out {
            let seconds = self.limits.of(step).as_secs();
            format!(
                "directory {name}: {} timed out after {seconds} s",
                step.name()
            )
        } else {
            format!("directory {name}: {} failed: {error}", step.name())
        };
        coqui_access::error::internal(&message)
    }

    fn ldap_failure(&self, step: Step, fired: bool, error: &LdapError) -> ProviderError {
        let timed_out = fired
            || match error {
                LdapError::Timeout { .. } => true,
                LdapError::Io { source } => source.kind() == io::ErrorKind::TimedOut,
                _ => false,
            };
        self.failure(step, timed_out, error)
    }
}

/// Resolves `host` and opens a TCP connection to it, all within the connect limit.
pub(crate) fn dial(target: &Target, host: &str, port: u16) -> Result<TcpStream, ProviderError> {
    let limit = target.limits.connect;
    let (sender, receiver) = mpsc::channel();
    let name = host.to_owned();
    // Resolution has no timeout of its own, so it runs apart and is given up on at the limit.
    let spawned = std::thread::Builder::new()
        .name("ldap-dial".to_owned())
        .spawn(move || {
            let _ = sender.send(connect(&name, port, limit));
        });
    if let Err(error) = spawned {
        return Err(target.failure(Step::Connect, false, &error));
    }
    match receiver.recv_timeout(limit) {
        Ok(Ok(stream)) => Ok(stream),
        Ok(Err(error)) => Err(target.failure(
            Step::Connect,
            error.kind() == io::ErrorKind::TimedOut,
            &error,
        )),
        Err(RecvTimeoutError::Timeout) => Err(target.failure(Step::Connect, true, &"")),
        Err(RecvTimeoutError::Disconnected) => {
            Err(target.failure(Step::Connect, false, &"the resolver stopped"))
        }
    }
}

fn connect(host: &str, port: u16, limit: Duration) -> io::Result<TcpStream> {
    let started = Instant::now();
    let mut last = io::Error::new(io::ErrorKind::NotFound, "the host has no address");
    for address in (host, port).to_socket_addrs()? {
        let left = limit.saturating_sub(started.elapsed());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match TcpStream::connect_timeout(&address, left) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// Shuts a connection's socket at the limit, so a bind of several legs (each of which waits
/// for the server) ends there and not only its first.
struct Watchdog {
    stop: mpsc::Sender<()>,
    thread: JoinHandle<bool>,
}

impl Watchdog {
    fn arm(stream: TcpStream, limit: Duration) -> Option<Self> {
        let (stop, receiver) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("ldap-bind-limit".to_owned())
            .spawn(move || match receiver.recv_timeout(limit) {
                Err(RecvTimeoutError::Timeout) => {
                    let _ = stream.shutdown(Shutdown::Both);
                    true
                }
                _ => false,
            })
            .ok()?;
        Some(Self { stop, thread })
    }

    /// Stands down; whether the limit had passed.
    fn disarm(self) -> bool {
        let _ = self.stop.send(());
        self.thread.join().unwrap_or(false)
    }
}

/// A connection to a directory that holds itself to the target's limits.
pub(crate) struct Session {
    conn: LdapConn,
    target: Target,
    /// A handle on the socket for the bind's watchdog; none for an `ldapi://` socket.
    tcp: Option<TcpStream>,
    /// Whether the connection is still worth keeping: no failure on the wire, and bound as the
    /// account that opened it.
    fit: bool,
}

impl fmt::Debug for Session {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Session")
            .field("directory", &self.target.name)
            .field("fit", &self.fit)
            .finish()
    }
}

impl Session {
    pub(crate) fn new(conn: LdapConn, target: Target, tcp: Option<TcpStream>) -> Self {
        Self {
            conn,
            target,
            tcp,
            fit: true,
        }
    }

    /// Says the connection is no longer bound as the account that opened it, or is again.
    pub(crate) fn set_fit(&mut self, fit: bool) {
        self.fit = fit;
    }

    /// A bind, by whatever method `bind` calls, within the bind limit.
    pub(crate) fn bind(
        &mut self,
        bind: impl FnOnce(&mut LdapConn) -> ldap3::result::Result<LdapResult>,
    ) -> Result<LdapResult, ProviderError> {
        let limit = self.target.limits.bind;
        let watch = self
            .tcp
            .as_ref()
            .and_then(|stream| stream.try_clone().ok())
            .and_then(|stream| Watchdog::arm(stream, limit));
        self.conn.with_timeout(limit);
        let result = bind(&mut self.conn);
        let fired = watch.is_some_and(Watchdog::disarm);
        match result {
            Ok(_) if fired => {
                self.fit = false;
                Err(self.target.failure(Step::Bind, true, &""))
            }
            Ok(result) => Ok(result),
            Err(error) => {
                self.fit = false;
                Err(self.target.ldap_failure(Step::Bind, fired, &error))
            }
        }
    }

    /// Reads the root entry with no attributes, which any directory answers to anyone: a
    /// connection that does has a live peer.
    fn read_root(&mut self) -> bool {
        self.conn.with_timeout(self.target.limits.search);
        let read = self
            .conn
            .search("", Scope::Base, "(objectClass=*)", vec!["1.1"]);
        let alive = read.is_ok();
        self.fit = self.fit && alive;
        alive
    }

    /// Unbinds and drops the connection.
    pub(crate) fn close(&mut self) {
        self.conn.with_timeout(self.target.limits.search);
        let _ = self.conn.unbind();
        self.fit = false;
    }
}

impl Entries for Session {
    fn search(
        &mut self,
        base: &str,
        scope: Scope,
        filter: &str,
        attributes: &[&str],
    ) -> Result<Vec<SearchEntry>, ProviderError> {
        let single = matches!(scope, Scope::Base);
        self.conn.with_timeout(self.target.limits.search);
        let result = match self.conn.search(base, scope, filter, attributes.to_vec()) {
            Ok(result) => result,
            Err(error) => {
                self.fit = false;
                return Err(self.target.ldap_failure(Step::Search, false, &error));
            }
        };
        match result.success() {
            Ok((entries, _)) => Ok(entries.into_iter().map(SearchEntry::construct).collect()),
            // noSuchObject and invalidDNSyntax on a base read mean "no such account".
            Err(LdapError::LdapResult { result }) if single && matches!(result.rc, 32 | 34) => {
                Ok(Vec::new())
            }
            Err(error) => Err(self.target.ldap_failure(Step::Search, false, &error)),
        }
    }
}

impl Link for Session {
    fn fit(&self) -> bool {
        self.fit
    }

    fn alive(&mut self) -> bool {
        self.read_root()
    }

    fn close(&mut self) {
        Session::close(self);
    }
}
