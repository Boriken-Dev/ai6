//! A directory stand-in on a loopback socket, for other crates' tests.
//!
//! [`LdapStandIn`] speaks just enough LDAP to answer a simple bind and a search over a list of
//! people, to stay silent, or to close its connections, and it counts what it sees. It is for
//! tests only and checks nothing a directory would: no TLS, no SASL, no access rules, no schema,
//! no paging, no size or time limits, no controls. Names and values compare without regard to
//! case. A search is answered from the entries held, not from any real directory's rules.
//!
//! The feature `test-support` that builds this module belongs in a `dev-dependencies` entry
//! only; it must not be among the features of a normal dependency, or a stand-in that accepts
//! what a directory would refuse ships in the product.
//!
//! Each connection is served on its own thread. A request that is not well-formed BER of the
//! kinds below ends that connection; nothing a client sends panics a thread. Operations other
//! than bind, search and unbind are ignored, and a search filter other than equality, presence,
//! and, or and not (or nested deeper than 256 levels) is answered with a protocol error and no
//! entries.

use std::collections::HashMap;
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const BIND_REQUEST: u8 = 0x60;
const BIND_RESPONSE: u8 = 0x61;
const UNBIND_REQUEST: u8 = 0x42;
const SEARCH_REQUEST: u8 = 0x63;
const SEARCH_ENTRY: u8 = 0x64;
const SEARCH_DONE: u8 = 0x65;

const SUCCESS: u8 = 0;
const PROTOCOL_ERROR: u8 = 2;
const AUTH_METHOD_NOT_SUPPORTED: u8 = 7;
const INVALID_CREDENTIALS: u8 = 49;

/// How deeply a filter may nest before the stand-in answers it with a protocol error.
const DEEPEST_FILTER: usize = 256;

/// How long a serving thread waits on its socket before looking at whether it is to end.
const POLL: Duration = Duration::from_millis(25);

/// A person in the directory.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Entry {
    /// The entry's distinguished name; a bind names it, and a search's base and scope are
    /// matched against it.
    pub dn: String,
    /// The password a simple bind as `dn` must carry.
    pub password: String,
    /// The attributes a search can match and return, each with its values.
    pub attributes: Vec<(String, Vec<String>)>,
    /// Binary attributes a search can return (for example AD's `objectGUID`).
    pub binary: Vec<(String, Vec<Vec<u8>>)>,
    /// Attributes (from `attributes` or `binary`) that are operational (for example
    /// `entryUUID`), returned only when named explicitly in a search's attribute list.
    pub operational: Vec<String>,
}

impl Entry {
    fn is_operational(&self, name: &str) -> bool {
        self.operational
            .iter()
            .any(|operational| operational.eq_ignore_ascii_case(name))
    }
}

impl fmt::Debug for Entry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Entry")
            .field("dn", &self.dn)
            .field("password", &"***")
            .field("attributes", &self.attributes)
            .field("binary", &self.binary.len())
            .field("operational", &self.operational)
            .finish()
    }
}

/// What the stand-in answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Behaviour {
    /// Answers every request; a search only after `delay`.
    Answers {
        /// How long a search waits before it is answered.
        delay: Duration,
    },
    /// Accepts the connection and reads whatever comes, LDAP or not; answers nothing.
    Silent,
    /// Answers a bind and nothing after it.
    BindThenSilent,
}

#[derive(Default)]
struct Counts {
    accepted: AtomicUsize,
    live: AtomicUsize,
    peak: AtomicUsize,
    binds: AtomicUsize,
    searches: AtomicUsize,
}

struct People {
    /// Whether every bind succeeds and no search finds anybody, until people are set.
    anyone: bool,
    entries: Vec<Entry>,
}

struct Shared {
    behaviour: Mutex<Behaviour>,
    people: Mutex<People>,
    /// The distinguished name of every bind, in order.
    binds_seen: Mutex<Vec<String>>,
    counts: Counts,
    /// A handle on each live connection, to close it from outside its serving thread.
    open: Mutex<HashMap<u64, TcpStream>>,
    next_connection: AtomicU64,
    /// Counts the calls to `drop_connections`: a connection older than the count ends.
    generation: AtomicUsize,
    stop: AtomicBool,
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// Whether a connection born at `born` is to end.
    fn ended(&self, born: usize) -> bool {
        self.stop.load(Ordering::SeqCst) || self.generation.load(Ordering::SeqCst) != born
    }
}

/// A directory stand-in on a loopback port the system picked.
///
/// For tests only; see the [module documentation](self). Dropped, it closes every connection,
/// stops listening (the port is refused again) and joins its threads.
pub struct LdapStandIn {
    port: u16,
    shared: Arc<Shared>,
    accepting: Option<JoinHandle<()>>,
    serving: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl fmt::Debug for LdapStandIn {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LdapStandIn")
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl LdapStandIn {
    /// Starts a stand-in that accepts any simple bind and finds nobody, until
    /// [`set_people`](Self::set_people) gives it people to check binds against.
    ///
    /// # Panics
    ///
    /// When no loopback socket or thread can be had.
    pub fn start() -> Self {
        Self::run(true, Vec::new())
    }

    /// Starts a stand-in that checks a bind against the password of the entry named, answering
    /// invalid credentials for a wrong password and for a name it does not hold alike, and
    /// answers a search from `people`: equality and presence filters joined by and, or and
    /// not, under the base and scope asked, with only the attributes asked for.
    ///
    /// An anonymous bind (no name, no password) succeeds; a name with an empty password does
    /// not. A search whose base holds no entry finds nothing.
    ///
    /// # Panics
    ///
    /// When no loopback socket or thread can be had.
    pub fn with_people(people: Vec<Entry>) -> Self {
        Self::run(false, people)
    }

    fn run(anyone: bool, entries: Vec<Entry>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let port = listener.local_addr().expect("the socket's address").port();
        listener
            .set_nonblocking(true)
            .expect("a listener that does not block");
        let shared = Arc::new(Shared {
            behaviour: Mutex::new(Behaviour::Answers {
                delay: Duration::ZERO,
            }),
            people: Mutex::new(People { anyone, entries }),
            binds_seen: Mutex::new(Vec::new()),
            counts: Counts::default(),
            open: Mutex::new(HashMap::new()),
            next_connection: AtomicU64::new(0),
            generation: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
        });
        let serving = Arc::new(Mutex::new(Vec::new()));
        let accepting = {
            let shared = Arc::clone(&shared);
            let serving = Arc::clone(&serving);
            thread::Builder::new()
                .name("ldap-stand-in-accept".to_owned())
                .spawn(move || accept(&listener, &shared, &serving))
                .expect("a thread")
        };
        Self {
            port,
            shared,
            accepting: Some(accepting),
            serving,
        }
    }

    /// The address to give a client: `ldap://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("ldap://127.0.0.1:{}", self.port)
    }

    /// Replaces the people the stand-in holds, for the binds and searches that come after, on
    /// connections already open too. A stand-in made by [`start`](Self::start) checks binds
    /// from here on.
    pub fn set_people(&self, people: Vec<Entry>) {
        *held(&self.shared.people) = People {
            anyone: false,
            entries: people,
        };
    }

    /// Changes what the stand-in answers, from the next request on.
    pub fn set_behaviour(&self, behaviour: Behaviour) {
        *held(&self.shared.behaviour) = behaviour;
    }

    /// Closes every connection open now from the server's side, as a firewall or a restart
    /// would; the stand-in keeps listening. When it returns, each serving thread is ending.
    pub fn drop_connections(&self) {
        // A read blocked in another thread stays blocked after `shutdown` on Windows, so each
        // serving thread polls this count and ends its own connection.
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        for (_, stream) in held(&self.shared.open).drain() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    /// How many binds were made, whatever their answer.
    pub fn binds(&self) -> usize {
        self.shared.counts.binds.load(Ordering::SeqCst)
    }

    /// How many binds named `dn` (without regard to case), whatever their answer: what a real
    /// directory counts toward a lockout. The anonymous bind is `""`.
    pub fn binds_as(&self, dn: &str) -> usize {
        held(&self.shared.binds_seen)
            .iter()
            .filter(|seen| seen.eq_ignore_ascii_case(dn))
            .count()
    }

    /// The name each bind gave, in the order they came and whatever their answer; empty for an
    /// anonymous one. The last is who a connection was left as.
    pub fn bind_dns(&self) -> Vec<String> {
        held(&self.shared.binds_seen).clone()
    }

    /// How many searches were received, whatever their answer.
    pub fn searches(&self) -> usize {
        self.shared.counts.searches.load(Ordering::SeqCst)
    }

    /// How many connections were accepted so far.
    pub fn accepted(&self) -> usize {
        self.shared.counts.accepted.load(Ordering::SeqCst)
    }

    /// How many connections are open now.
    pub fn live(&self) -> usize {
        self.shared.counts.live.load(Ordering::SeqCst)
    }

    /// The most connections open at once.
    pub fn peak(&self) -> usize {
        self.shared.counts.peak.load(Ordering::SeqCst)
    }
}

impl Drop for LdapStandIn {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.drop_connections();
        if let Some(accepting) = self.accepting.take() {
            let _ = accepting.join();
        }
        let threads = std::mem::take(&mut *held(&self.serving));
        for thread in threads {
            let _ = thread.join();
        }
    }
}

fn accept(listener: &TcpListener, shared: &Arc<Shared>, serving: &Mutex<Vec<JoinHandle<()>>>) {
    while !shared.stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                // A socket accepted from a non-blocking listener may be non-blocking itself.
                if stream.set_nonblocking(false).is_err() {
                    continue;
                }
                let connection = Arc::clone(shared);
                let spawned = thread::Builder::new()
                    .name("ldap-stand-in-serve".to_owned())
                    .spawn(move || serve(&connection, stream));
                if let Ok(thread) = spawned {
                    let mut threads = held(serving);
                    threads.retain(|thread| !thread.is_finished());
                    threads.push(thread);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(2));
            }
            Err(_) => thread::sleep(Duration::from_millis(10)),
        }
    }
}

/// Counts a connection while its thread runs, whatever way the thread ends.
struct Registered<'a> {
    shared: &'a Shared,
    id: u64,
}

impl Drop for Registered<'_> {
    fn drop(&mut self) {
        held(&self.shared.open).remove(&self.id);
        self.shared.counts.live.fetch_sub(1, Ordering::SeqCst);
    }
}

fn serve(shared: &Shared, mut stream: TcpStream) {
    let counts = &shared.counts;
    let born = shared.generation.load(Ordering::SeqCst);
    counts.accepted.fetch_add(1, Ordering::SeqCst);
    let live = counts.live.fetch_add(1, Ordering::SeqCst) + 1;
    counts.peak.fetch_max(live, Ordering::SeqCst);
    let id = shared.next_connection.fetch_add(1, Ordering::SeqCst);
    let _registered = Registered { shared, id };
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(POLL));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    match stream.try_clone() {
        Ok(handle) => {
            held(&shared.open).insert(id, handle);
        }
        Err(_) => return,
    }
    // A drop that came before the handle was kept would have missed it.
    if shared.ended(born) {
        return;
    }
    let mut wire = Wire {
        stream: &mut stream,
        shared,
        born,
    };
    while let Some(request) = wire.request() {
        if !wire.answer(&request) {
            return;
        }
    }
    // A silent stand-in does not close on what it cannot read, so a client that speaks
    // something else (a TLS handshake) waits for an answer that never comes.
    if matches!(*held(&shared.behaviour), Behaviour::Silent) {
        wire.discard();
    }
}

/// A connection being read and written, and what ends it.
struct Wire<'a> {
    stream: &'a mut TcpStream,
    shared: &'a Shared,
    born: usize,
}

impl Wire<'_> {
    /// Reads what is there into `buffer`, waiting at most one poll interval: the count read
    /// (zero when nothing came yet), or `None` when the peer closed, the stand-in is ending the
    /// connection, or the read failed.
    fn pull(&mut self, buffer: &mut [u8]) -> Option<usize> {
        if self.shared.ended(self.born) {
            return None;
        }
        match self.stream.read(buffer) {
            Ok(0) => None,
            Ok(read) => Some(read),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                Some(0)
            }
            Err(_) => None,
        }
    }

    /// Reads exactly `count` bytes; `None` as [`pull`](Self::pull) is. The buffer grows as bytes
    /// arrive, so a length that promises more than is sent costs nothing.
    fn exact(&mut self, count: usize) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        let mut chunk = [0_u8; 4096];
        while bytes.len() < count {
            let want = (count - bytes.len()).min(chunk.len());
            let read = self.pull(&mut chunk[..want])?;
            bytes.extend_from_slice(&chunk[..read]);
        }
        Some(bytes)
    }

    /// Reads and ignores everything that comes, until the connection ends.
    fn discard(&mut self) {
        let mut chunk = [0_u8; 4096];
        while self.pull(&mut chunk).is_some() {}
    }

    /// Reads one LDAPMessage; `None` when the peer closed, the connection is to end, or what
    /// arrived is not a message of the form `SEQUENCE { INTEGER, operation }`.
    fn request(&mut self) -> Option<Request> {
        let head = self.exact(2)?;
        if head[0] != 0x30 {
            return None;
        }
        let length = if head[1] < 0x80 {
            usize::from(head[1])
        } else {
            let size = usize::from(head[1] & 0x7f);
            if size == 0 || size > std::mem::size_of::<usize>() {
                return None;
            }
            let long = self.exact(size)?;
            long.iter().try_fold(0_usize, |all, byte| {
                all.checked_mul(256)?.checked_add(usize::from(*byte))
            })?
        };
        let body = self.exact(length)?;
        let (tag, id, rest) = element(&body)?;
        if tag != 0x02 {
            return None;
        }
        let (operation, content, _) = element(rest)?;
        Some(Request {
            id: id.to_vec(),
            operation,
            content: content.to_vec(),
        })
    }

    /// Counts and answers `request` as the behaviour says; `false` ends the connection.
    fn answer(&mut self, request: &Request) -> bool {
        let behaviour = *held(&self.shared.behaviour);
        match request.operation {
            BIND_REQUEST => {
                let Some(bind) = Bind::parse(&request.content) else {
                    return false;
                };
                self.shared.counts.binds.fetch_add(1, Ordering::SeqCst);
                held(&self.shared.binds_seen).push(bind.dn.clone());
                if matches!(behaviour, Behaviour::Silent) {
                    return true;
                }
                let code = self.judge(&bind);
                self.send(&result(&request.id, BIND_RESPONSE, code))
            }
            SEARCH_REQUEST => {
                let Some(search) = Search::parse(&request.content) else {
                    return false;
                };
                self.shared.counts.searches.fetch_add(1, Ordering::SeqCst);
                let Behaviour::Answers { delay } = behaviour else {
                    return true;
                };
                if !self.wait(delay) {
                    return false;
                }
                let reply = self.find(&request.id, &search);
                self.send(&reply)
            }
            UNBIND_REQUEST => false,
            _ => true,
        }
    }

    /// The result code for a bind.
    fn judge(&self, bind: &Bind) -> u8 {
        let people = held(&self.shared.people);
        let Some(password) = &bind.password else {
            return AUTH_METHOD_NOT_SUPPORTED;
        };
        if people.anyone {
            return SUCCESS;
        }
        if bind.dn.is_empty() && password.is_empty() {
            return SUCCESS;
        }
        let right = !password.is_empty()
            && people.entries.iter().any(|entry| {
                entry.dn.eq_ignore_ascii_case(&bind.dn) && entry.password == *password
            });
        if right { SUCCESS } else { INVALID_CREDENTIALS }
    }

    /// The messages that answer a search: its entries, then its result.
    fn find(&self, id: &[u8], search: &Search) -> Vec<u8> {
        let Some(filter) = &search.filter else {
            return result(id, SEARCH_DONE, PROTOCOL_ERROR);
        };
        let people = held(&self.shared.people);
        let mut out = Vec::new();
        for entry in &people.entries {
            if in_scope(&entry.dn, &search.base, search.scope) && satisfies(filter, entry) {
                out.extend(entry_message(id, entry, search));
            }
        }
        out.extend(result(id, SEARCH_DONE, SUCCESS));
        out
    }

    /// Waits `delay`, ending early (and answering `false`) when the connection is to end.
    fn wait(&self, delay: Duration) -> bool {
        let until = Instant::now() + delay;
        loop {
            if self.shared.ended(self.born) {
                return false;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            thread::sleep(left.min(POLL));
        }
    }

    fn send(&mut self, bytes: &[u8]) -> bool {
        self.stream.write_all(bytes).is_ok()
    }
}

/// One request: the message id (the INTEGER's content bytes), the operation's tag and content.
struct Request {
    id: Vec<u8>,
    operation: u8,
    content: Vec<u8>,
}

/// The element at the start of `bytes`: its tag, its content and what follows it. `None` for a
/// tag of several bytes, a length that does not fit, or content that is not all there.
fn element(bytes: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = bytes.split_first()?;
    if tag & 0x1f == 0x1f {
        return None;
    }
    let (&first, rest) = rest.split_first()?;
    let (length, rest) = if first < 0x80 {
        (usize::from(first), rest)
    } else {
        let size = usize::from(first & 0x7f);
        if size == 0 || size > std::mem::size_of::<usize>() {
            return None;
        }
        let (long, rest) = rest.split_at_checked(size)?;
        let length = long.iter().try_fold(0_usize, |all, byte| {
            all.checked_mul(256)?.checked_add(usize::from(*byte))
        })?;
        (length, rest)
    };
    let (content, rest) = rest.split_at_checked(length)?;
    Some((tag, content, rest))
}

/// A BER element with the shortest length form that holds `content`.
fn encode(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let length = content.len();
    if length < 0x80 {
        out.push(u8::try_from(length).unwrap_or(0x7f));
    } else {
        let bytes = length.to_be_bytes();
        let skip = bytes.iter().take_while(|byte| **byte == 0).count();
        out.push(0x80 | u8::try_from(bytes.len() - skip).unwrap_or(8));
        out.extend_from_slice(&bytes[skip..]);
    }
    out.extend_from_slice(content);
    out
}

/// An LDAPMessage with the operation `tag` and its `content`.
fn message(id: &[u8], tag: u8, content: &[u8]) -> Vec<u8> {
    let mut body = encode(0x02, id);
    body.extend(encode(tag, content));
    encode(0x30, &body)
}

/// A response whose result is `code` with no matched name and no diagnostic.
fn result(id: &[u8], tag: u8, code: u8) -> Vec<u8> {
    message(id, tag, &[0x0a, 0x01, code, 0x04, 0x00, 0x04, 0x00])
}

/// A simple bind request's name and password; the password is `None` for any other method.
struct Bind {
    dn: String,
    password: Option<String>,
}

impl Bind {
    /// `INTEGER version, OCTET STRING name, authentication`.
    fn parse(content: &[u8]) -> Option<Self> {
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        let (_, _, rest) = element(content)?;
        let (_, dn, rest) = element(rest)?;
        let (method, password, _) = element(rest)?;
        Some(Self {
            dn: text(dn),
            password: (method == 0x80).then(|| text(password)),
        })
    }
}

#[derive(Clone, Copy)]
enum Scope {
    Base,
    OneLevel,
    Subtree,
}

/// A search request, read as far as the stand-in answers it.
struct Search {
    base: String,
    scope: Scope,
    types_only: bool,
    /// `None` for a filter the stand-in does not know.
    filter: Option<Filter>,
    attributes: Vec<String>,
}

impl Search {
    /// `baseObject, scope, derefAliases, sizeLimit, timeLimit, typesOnly, filter, attributes`.
    fn parse(content: &[u8]) -> Option<Self> {
        let (_, base, rest) = element(content)?;
        let (_, scope, rest) = element(rest)?;
        let (_, _, rest) = element(rest)?;
        let (_, _, rest) = element(rest)?;
        let (_, _, rest) = element(rest)?;
        let (_, types_only, rest) = element(rest)?;
        let scope = match scope {
            [0] => Scope::Base,
            [1] => Scope::OneLevel,
            [2] => Scope::Subtree,
            _ => return None,
        };
        let filter_end = {
            let (_, _, after) = element(rest)?;
            rest.len() - after.len()
        };
        let (filter, rest) = rest.split_at(filter_end);
        let (_, mut listed, _) = element(rest)?;
        let mut attributes = Vec::new();
        while !listed.is_empty() {
            let (_, name, after) = element(listed)?;
            attributes.push(String::from_utf8_lossy(name).into_owned());
            listed = after;
        }
        Some(Self {
            base: String::from_utf8_lossy(base).into_owned(),
            scope,
            types_only: types_only.iter().any(|byte| *byte != 0),
            filter: Filter::parse(filter, 0),
            attributes,
        })
    }

    /// Whether the attribute `name` is to be returned. Operational attributes are omitted
    /// unless named explicitly (never by an empty attribute list or `*`).
    fn wants(&self, name: &str, operational: bool) -> bool {
        if operational {
            return self
                .attributes
                .iter()
                .any(|asked| asked.eq_ignore_ascii_case(name));
        }
        if self.attributes.is_empty() {
            return true;
        }
        self.attributes
            .iter()
            .any(|asked| asked == "*" || asked.eq_ignore_ascii_case(name))
    }
}

/// A search filter of the forms the stand-in knows.
enum Filter {
    And(Vec<Filter>),
    Or(Vec<Filter>),
    Not(Box<Filter>),
    Equals(String, String),
    Present(String),
}

impl Filter {
    /// The filter that is all of `bytes`; `None` for a form not known, one that is not whole,
    /// or one nested more than [`DEEPEST_FILTER`] levels.
    fn parse(bytes: &[u8], depth: usize) -> Option<Self> {
        if depth > DEEPEST_FILTER {
            return None;
        }
        let (tag, content, rest) = element(bytes)?;
        if !rest.is_empty() {
            return None;
        }
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        match tag {
            0xa0 | 0xa1 => {
                let mut parts = Vec::new();
                let mut left = content;
                while !left.is_empty() {
                    let (_, _, after) = element(left)?;
                    parts.push(Self::parse(&left[..left.len() - after.len()], depth + 1)?);
                    left = after;
                }
                Some(if tag == 0xa0 {
                    Self::And(parts)
                } else {
                    Self::Or(parts)
                })
            }
            0xa2 => Some(Self::Not(Box::new(Self::parse(content, depth + 1)?))),
            0xa3 => {
                let (_, attribute, rest) = element(content)?;
                let (_, value, _) = element(rest)?;
                Some(Self::Equals(text(attribute), text(value)))
            }
            0x87 => Some(Self::Present(text(content))),
            _ => None,
        }
    }
}

/// Whether `entry` satisfies `filter`.
fn satisfies(filter: &Filter, entry: &Entry) -> bool {
    let values = |name: &str| {
        entry
            .attributes
            .iter()
            .filter(|(attribute, _)| attribute.eq_ignore_ascii_case(name))
            .flat_map(|(_, values)| values.iter())
            .collect::<Vec<_>>()
    };
    let has_binary = |name: &str| {
        entry
            .binary
            .iter()
            .any(|(attribute, values)| attribute.eq_ignore_ascii_case(name) && !values.is_empty())
    };
    match filter {
        Filter::And(parts) => parts.iter().all(|part| satisfies(part, entry)),
        Filter::Or(parts) => parts.iter().any(|part| satisfies(part, entry)),
        Filter::Not(part) => !satisfies(part, entry),
        Filter::Equals(name, wanted) => values(name)
            .iter()
            .any(|value| value.eq_ignore_ascii_case(wanted)),
        Filter::Present(name) => !values(name).is_empty() || has_binary(name),
    }
}

/// Whether the entry named `dn` is `base` or below it, as far as `scope` reaches.
fn in_scope(dn: &str, base: &str, scope: Scope) -> bool {
    let dn = dn.trim();
    let base = base.trim();
    let below = |parent: &str| {
        if parent.is_empty() {
            return true;
        }
        dn.len() > parent.len()
            && dn.is_char_boundary(dn.len() - parent.len())
            && dn[dn.len() - parent.len()..].eq_ignore_ascii_case(parent)
            && dn[..dn.len() - parent.len()].trim_end().ends_with(',')
    };
    match scope {
        Scope::Base => dn.eq_ignore_ascii_case(base),
        Scope::Subtree => dn.eq_ignore_ascii_case(base) || below(base),
        Scope::OneLevel => {
            if !below(base) {
                return false;
            }
            let own = dn[..dn.len() - base.len()].trim_end().trim_end_matches(',');
            !own.contains(',')
        }
    }
}

/// A search result entry for `entry`, carrying the attributes `search` asks for.
fn entry_message(id: &[u8], entry: &Entry, search: &Search) -> Vec<u8> {
    let mut attributes = Vec::new();
    for (name, values) in &entry.attributes {
        if values.is_empty() || !search.wants(name, entry.is_operational(name)) {
            continue;
        }
        let mut one = encode(0x04, name.as_bytes());
        let listed: Vec<u8> = if search.types_only {
            Vec::new()
        } else {
            values
                .iter()
                .flat_map(|value| encode(0x04, value.as_bytes()))
                .collect()
        };
        one.extend(encode(0x31, &listed));
        attributes.extend(encode(0x30, &one));
    }
    for (name, values) in &entry.binary {
        if values.is_empty() || !search.wants(name, entry.is_operational(name)) {
            continue;
        }
        let mut one = encode(0x04, name.as_bytes());
        let listed: Vec<u8> = if search.types_only {
            Vec::new()
        } else {
            values
                .iter()
                .flat_map(|value| encode(0x04, value))
                .collect()
        };
        one.extend(encode(0x31, &listed));
        attributes.extend(encode(0x30, &one));
    }
    let mut content = encode(0x04, entry.dn.as_bytes());
    content.extend(encode(0x30, &attributes));
    message(id, SEARCH_ENTRY, &content)
}
