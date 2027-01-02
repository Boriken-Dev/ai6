//! Stations share a project's source over the links they have.
//!
//! `repository = "station:A"` clones from Station A's own checkout of the Operation, its commits
//! no remote has included; `checkpoint_remote = "station:A"` saves a Mission's work to a bare
//! repository A keeps for the Operation, which the first save makes. A's node lends the folders
//! ([`Shares`]); the asking Station opens the stream itself over the link it holds ([`Sharing`])
//! and hands it to one Git through a pipe made for that call and that repository ([`Pipe`]).
//! Bohío's own control endpoint is never served, so what a Run can reach is never what every
//! peer grants this Station's node.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bohio::policy::{Grant, Permission};
use bohio_client::Open;
use bohio_client::exec::Event;
use bohio_client::git;
use bohio_proto::git::{GitRequest, Service};

use super::made_address::{ext_address, kept_name};
use super::node::theater::{StationHost, StationNodes};
use crate::directorates::q::host::bohio::BohioReach;

/// One Operation whose checkout this Station lends to the others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
    /// The Operation's ID.
    pub operation: String,
    /// Its checkout on this host.
    pub path: PathBuf,
    /// The Stations that may have it; every one when empty.
    pub stations: Vec<String>,
}

/// The folders a Station may use on this node through the permission `git`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folders {
    /// Below these it fetches.
    pub read: Vec<PathBuf>,
    /// Below these it fetches and pushes.
    pub write: Vec<PathBuf>,
}

#[derive(Default)]
struct Held {
    kept: Option<PathBuf>,
    operations: Vec<Share>,
}

/// What this Station's node lends to the others: the checkouts of its Operations, to read, and
/// the folder of the bare repositories it keeps, to read and write. Held by the node and the
/// Station together; the Station says which Operations it has, the node answers by it.
#[derive(Clone, Default)]
pub struct Shares(Arc<RwLock<Held>>);

impl std::fmt::Debug for Shares {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Shares")
    }
}

impl PartialEq for Shares {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Shares {}

impl Shares {
    /// Shares that keep bare repositories in `kept`.
    #[must_use]
    pub fn new(kept: impl Into<PathBuf>) -> Self {
        Self(Arc::new(RwLock::new(Held {
            kept: Some(kept.into()),
            operations: Vec::new(),
        })))
    }

    /// The folder of the repositories this Station keeps, when it keeps any.
    #[must_use]
    pub fn kept(&self) -> Option<PathBuf> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .kept
            .clone()
    }

    /// Makes the folder of kept repositories when it is not there: the node lends it to write in.
    pub fn make_kept(&self) {
        if let Some(kept) = self.kept() {
            let _ = std::fs::create_dir_all(kept);
        }
    }

    /// The Operations whose checkouts are lent are `operations`.
    pub fn set(&self, operations: Vec<Share>) {
        self.0
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .operations = operations;
    }

    /// What Station `asker` may use: the checkouts of the Operations that let it have them, and
    /// the kept repositories.
    #[must_use]
    pub fn folders(&self, asker: &str) -> Folders {
        let held = self.0.read().unwrap_or_else(PoisonError::into_inner);
        Folders {
            read: held
                .operations
                .iter()
                .filter(|share| {
                    share.stations.is_empty() || share.stations.iter().any(|s| s == asker)
                })
                .map(|share| share.path.clone())
                .collect(),
            write: held.kept.iter().cloned().collect(),
        }
    }

    /// The grant Station `asker` holds for this: the permission `git`, read on the checkouts and
    /// write on the kept repositories, and nothing else. `None` when there is no folder.
    #[must_use]
    pub fn grant(&self, asker: &str) -> Option<Grant> {
        let folders = self.folders(asker);
        if folders.read.is_empty() && folders.write.is_empty() {
            return None;
        }
        Some(
            Grant::allowing([Permission::Git])
                .with_git_read(folders.read)
                .with_git_write(folders.write),
        )
    }
}

/// What one Git call asks of another Station.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// A clone or fetch of that Station's own checkout of an Operation.
    Checkout {
        /// Where the repository is on that Station's host, as its check-in says
        /// ([`crate::wire::CheckIn::lent_checkouts`]).
        path: String,
    },
    /// The bare repository that Station keeps for an Operation.
    Kept {
        /// The Operation's ID.
        operation: String,
        /// Whether the call pushes; the repository is then made when there is none.
        push: bool,
    },
}

/// An address for one Git call and what it holds open: dropped, the pipe is closed.
pub struct Lend {
    address: String,
    word: String,
    protocols: &'static str,
    _pipe: Option<Pipe>,
}

impl Lend {
    /// The address Git is given.
    #[must_use]
    pub fn address(&self) -> &str {
        &self.address
    }

    /// The protocols Git may speak for it (`GIT_ALLOW_PROTOCOL`).
    #[must_use]
    pub fn protocols(&self) -> &'static str {
        self.protocols
    }

    /// `text`, what was said of the call, with the address it used turned back into the word the
    /// record keeps, and what a Git that refuses another account's folder means for the Stations.
    #[must_use]
    pub fn said(&self, text: &str) -> String {
        let told = text.replace(&self.address, &self.word);
        if told.contains("dubious ownership") {
            return format!(
                "{told} (a Station's Git refuses a repository that belongs to another account: \
                 the folder must belong to the account of that Station's node, or be listed in \
                 that account's `safe.directory`)"
            );
        }
        told
    }
}

/// Makes the addresses of calls to other Stations, over the links this one can make.
pub struct Sharing {
    nodes: Arc<dyn StationNodes>,
    program: String,
    shares: Shares,
    wait: Duration,
}

impl Sharing {
    /// A maker that reaches Stations by `nodes`, has Git start `program` (the running `ai6`) and
    /// keeps its own repositories as `shares` says.
    #[must_use]
    pub fn new(nodes: Arc<dyn StationNodes>, program: impl Into<String>, shares: Shares) -> Self {
        let wait = nodes.timeout();
        Self {
            nodes,
            program: program.into(),
            shares,
            wait,
        }
    }

    /// The address of `asked` on Station `station`, for one Git call.
    ///
    /// # Errors
    ///
    /// A reason, naming the Station, why the call cannot be made now: its node is dark or off,
    /// does not know this Station, or this one keeps nowhere to put a repository.
    pub fn lend(&self, station: &str, asked: &Asked) -> Result<Lend, String> {
        let word = format!("{}{station}", super::made_address::WORD);
        if station == self.nodes.own() {
            return self.here(word, asked);
        }
        let (service, path) = match asked {
            Asked::Checkout { path } => (Service::UploadPack, path.clone()),
            Asked::Kept { operation, push } => (
                if *push {
                    Service::ReceivePack
                } else {
                    Service::UploadPack
                },
                kept_name(operation)?,
            ),
        };
        let link = self.link(station)?;
        let pipe = Pipe::open(link, station, service, path, self.wait).map_err(|error| {
            format!("Station {station}: the pipe to it could not be made: {error}")
        })?;
        Ok(Lend {
            address: ext_address(&self.program, pipe.endpoint()),
            word,
            protocols: "ext",
            _pipe: Some(pipe),
        })
    }

    /// The call on this Station's own folder, which has no link to make.
    fn here(&self, word: String, asked: &Asked) -> Result<Lend, String> {
        let Asked::Kept { operation, push } = asked else {
            return Err(format!(
                "{word} is this Station: its checkout is where the Operation's path is"
            ));
        };
        let kept = self
            .shares
            .kept()
            .ok_or("this Station keeps no repositories")?;
        let path = kept.join(kept_name(operation)?);
        if *push && !path.exists() {
            make_bare(&path)?;
        }
        Ok(Lend {
            address: file_url(&path),
            word,
            protocols: "file",
            _pipe: None,
        })
    }

    fn link(&self, station: &str) -> Result<Arc<dyn Open>, String> {
        let host = StationHost::new(station, Arc::clone(&self.nodes), self.nodes.life());
        let reach = BohioReach::new(Box::new(move || host.way()));
        reach
            .link()
            .map_err(|error| format!("Station {station} is not reached: {}", error.message()))
    }
}

/// `path` as a `file://` address, with what is not a plain character of a path written as `%XX`,
/// since an address has no space in it.
fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut url = String::from("file://");
    if !text.starts_with('/') {
        url.push('/');
    }
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => url.push(char::from(byte)),
            b'-' | b'.' | b'_' | b'~' | b'/' | b':' => url.push(char::from(byte)),
            other => url.push_str(&format!("%{other:02X}")),
        }
    }
    url
}

/// The repository of the checkout at `path`, as another Station asks for it; `None` when there is
/// none of its own there (no checkout, or a linked worktree, whose repository is elsewhere).
#[must_use]
pub fn repository_of(path: &Path) -> Option<String> {
    let repository = path.join(".git");
    repository
        .is_dir()
        .then(|| repository.to_string_lossy().into_owned())
}

/// An empty bare repository at `path`.
fn make_bare(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let made = Command::new("git")
        .args(["init", "--bare", "--quiet", "--initial-branch=main", "--"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("git could not start: {error}"))?;
    if made.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git init --bare {}: {}",
            path.display(),
            String::from_utf8_lossy(&made.stderr).trim()
        ))
    }
}

/// How long a pipe waits for the Git it was made for to come to it.
const PIPE_LIFE: Duration = Duration::from_secs(120);

/// How long a connection has to say what it is.
const GREETING_WAIT: Duration = Duration::from_secs(5);

/// A pipe for one Git call: a listener on this host's loopback that answers the first connection
/// that knows its token, joins it to a `bohio-git/1` stream of one repository over `link`, and
/// closes. The token is part of the address Git is given, so only that Git is answered.
pub struct Pipe {
    endpoint: String,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

struct Call {
    link: Arc<dyn Open>,
    station: String,
    service: Service,
    path: String,
    token: String,
    wait: Duration,
}

impl Pipe {
    /// A pipe that serves `service` of the repository at `path` of Station `station`'s node
    /// over `link`, once. `wait` bounds how long the node takes to start its Git.
    ///
    /// # Errors
    ///
    /// The loopback cannot be listened on.
    pub fn open(
        link: Arc<dyn Open>,
        station: &str,
        service: Service,
        path: String,
        wait: Duration,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let endpoint = format!("{}.{token}", listener.local_addr()?.port());
        let call = Call {
            link,
            station: station.to_owned(),
            service,
            path,
            token,
            wait,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let thread = std::thread::spawn(move || call.serve(&listener, &stopping));
        Ok(Self {
            endpoint,
            stop,
            thread: Some(thread),
        })
    }

    /// The endpoint Git's program is given: the port and the token.
    #[must_use]
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Call {
    fn serve(&self, listener: &TcpListener, stop: &AtomicBool) {
        let until = Instant::now() + PIPE_LIFE;
        while !stop.load(Ordering::SeqCst) && Instant::now() < until {
            match listener.accept() {
                Ok((socket, _)) => {
                    if self.greeted(socket) {
                        return;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => return,
            }
        }
    }

    /// Reads who a connection is; answers it when it holds the token, and then the pipe is done.
    fn greeted(&self, socket: TcpStream) -> bool {
        if socket.set_nonblocking(false).is_err()
            || socket.set_read_timeout(Some(GREETING_WAIT)).is_err()
        {
            return false;
        }
        let Ok(reader) = socket.try_clone() else {
            return false;
        };
        let mut reader = BufReader::new(reader.take(256));
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return false;
        }
        let Some((token, service)) = line.trim_end().split_once(' ') else {
            return false;
        };
        if !same(token, &self.token) {
            return false;
        }
        let _ = socket.set_read_timeout(None);
        let reader = BufReader::new(reader.into_inner().into_inner());
        self.answer(socket, reader, service);
        true
    }

    fn answer(&self, mut socket: TcpStream, mut stdin: BufReader<TcpStream>, service: &str) {
        let named = self.station.as_str();
        if Service::from_name(service) != Some(self.service) {
            let _ = writeln!(
                socket,
                "error Station {named}: this pipe is for git-{}, not {service}",
                self.service.name()
            );
            return;
        }
        let request = GitRequest::new(self.service, self.path.clone());
        let exec = match git::open(&*self.link, &request, Some(self.wait)) {
            Ok(exec) => Arc::new(exec),
            Err(error) => {
                let _ = writeln!(
                    socket,
                    "error Station {named}: {}",
                    one_line(&error.to_string())
                );
                return;
            }
        };
        if writeln!(socket, "ok").is_err() {
            return;
        }
        let input = Arc::clone(&exec);
        std::thread::spawn(move || {
            let mut buffer = vec![0u8; 64 * 1024];
            loop {
                match stdin.read(&mut buffer) {
                    Ok(0) | Err(_) => {
                        let _ = input.finish_stdin();
                        return;
                    }
                    Ok(count) => {
                        if input.write_stdin(&buffer[..count]).is_err() {
                            return;
                        }
                    }
                }
            }
        });
        loop {
            let sent = match exec.next(None) {
                Ok(Some(Event::Stdout(bytes))) => frame(&mut socket, OUT, &bytes),
                Ok(Some(Event::Stderr(bytes))) => frame(&mut socket, ERR, &bytes),
                Ok(Some(Event::Exit(exit))) => {
                    let code = exit.code.unwrap_or(255);
                    let _ = frame(&mut socket, EXIT, &code.to_be_bytes());
                    break;
                }
                Ok(Some(_)) => Ok(()),
                Ok(None) | Err(_) => {
                    let _ = frame(
                        &mut socket,
                        ERR,
                        format!("Station {named}: the link ended before its git did\n").as_bytes(),
                    );
                    let _ = frame(&mut socket, EXIT, &1i32.to_be_bytes());
                    break;
                }
            };
            if sent.is_err() {
                break;
            }
        }
        exec.close();
        let _ = socket.shutdown(Shutdown::Both);
    }
}

/// Whether two tokens are equal, taking as long whichever byte differs.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

const EXIT: u8 = 0;
const OUT: u8 = 1;
const ERR: u8 = 2;

fn frame(socket: &mut TcpStream, kind: u8, bytes: &[u8]) -> io::Result<()> {
    let mut whole = Vec::with_capacity(bytes.len() + 5);
    whole.push(kind);
    whole.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes());
    whole.extend_from_slice(bytes);
    socket.write_all(&whole)
}

/// What `ai6 theater git-stream` does for the Git that started it: joins its standard input and
/// output to the pipe at `endpoint` (`PORT.TOKEN`) for `service` (`git-upload-pack` or
/// `git-receive-pack`), and answers with the exit status of the git at the far end. What that git
/// says to a person goes to `stderr`.
///
/// # Errors
///
/// The pipe cannot be reached or the endpoint is not one.
pub fn stream(
    endpoint: &str,
    service: &str,
    stdin: impl Read + Send + 'static,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> io::Result<i32> {
    let bad = || io::Error::new(io::ErrorKind::InvalidInput, "the endpoint is not a pipe's");
    let (port, token) = endpoint.split_once('.').ok_or_else(bad)?;
    let port: u16 = port.parse().map_err(|_| bad())?;
    let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    writeln!(socket, "{token} {service}")?;
    let mut reader = BufReader::new(socket.try_clone()?);
    let mut status = String::new();
    reader.read_line(&mut status)?;
    let status = status.trim_end();
    if let Some(why) = status.strip_prefix("error ") {
        writeln!(stderr, "{why}")?;
        return Ok(1);
    }
    if status != "ok" {
        writeln!(stderr, "the pipe did not answer")?;
        return Ok(1);
    }
    let mut sending = socket.try_clone()?;
    let mut stdin = stdin;
    std::thread::spawn(move || {
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            match stdin.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    if sending.write_all(&buffer[..count]).is_err() {
                        return;
                    }
                }
            }
        }
        let _ = sending.shutdown(Shutdown::Write);
    });
    loop {
        let mut head = [0u8; 5];
        if reader.read_exact(&mut head).is_err() {
            writeln!(stderr, "the pipe ended before the git at its far end did")?;
            return Ok(1);
        }
        let mut bytes =
            vec![0u8; u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize];
        reader.read_exact(&mut bytes)?;
        match head[0] {
            OUT => {
                stdout.write_all(&bytes)?;
                stdout.flush()?;
            }
            ERR => {
                stderr.write_all(&bytes)?;
                stderr.flush()?;
            }
            _ => {
                let code: [u8; 4] = bytes.try_into().unwrap_or([0, 0, 0, 1]);
                return Ok(i32::from_be_bytes(code));
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod harness;
#[cfg(test)]
mod tests;
