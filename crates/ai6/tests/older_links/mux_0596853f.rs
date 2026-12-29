// src/mux.rs of cabuya 0596853f416c178d3c600ae243554953e91d9f27, unchanged but for its tests, which are left out.
// What proves that older links go on working is this copy, so it is never edited.

//! Named channels inside one link, so any number of protocols can share one proven connection. Each stream is a
//! [`Channel`] of its own, and a reader that stops holds up only its own stream.
//!
//! The wire is in `docs/link.md`, and `vectors/mux.json` holds it as data for every language to run. Nothing here replays: a stream
//! delivers in order or fails with why, and resuming is the host's, with its own cursor in the metadata of a new stream.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use coqui_transport::{Channel, Failure};

/// One frame's kind, the first byte of a message on the link.
const OPEN: u8 = 0;
const DATA: u8 = 1;
const CREDIT: u8 = 2;
const CLOSE: u8 = 3;
const PING: u8 = 4;
const PONG: u8 = 5;
const MORE: u8 = 6;
const FINISH: u8 = 7;
/// A kind, then a stream id.
const HEADER: usize = 5;
/// How often the reader looks up to see whether the mux has ended. A channel's `receive` cannot be woken from outside, and the
/// mux does not close the channel, so a close waits for the reader up to this long.
const POLL: Duration = Duration::from_millis(100);
/// How long a frame the mux itself owes the peer may wait on a full link. Credit that is never delivered would stall a stream
/// for good, so past this the link is treated as gone.
const CONTROL_WAIT: Duration = Duration::from_secs(30);
/// How long one part of a message already begun may wait on a full link, since the rest of it cannot be taken back.
const PART_WAIT: Duration = Duration::from_secs(30);
/// How long this side keeps credit it owes, while its reader calls `receive`, before giving it back short of half a window. A
/// sender on a long path waits for this credit, so holding it costs that path at most this much a round trip, where half a window
/// can take it longer than the round trip to send; and a peer whose streams start with a smaller window than this side's is never
/// left waiting for the half. A small call far shorter than this seldom costs a credit frame.
const CREDIT_GRACE: Duration = Duration::from_millis(2);
/// What a stream is told when its link's channel reports that the peer's access was taken away.
const REVOKED: &str = "this peer may no longer use this link";
/// The longest protocol token, which an `OPEN` carries.
pub const MAX_PROTOCOL: usize = 64;
/// The longest reason a `CLOSE` carries, in bytes.
pub const MAX_REASON: usize = 256;

/// Whether to notice a link that has gone silent, and how soon. Silence on a stream never ends it: only a link that answers
/// nothing, not even this, is lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Heartbeat {
    /// How often to ask. Set this under a reverse proxy's read timeout, which it also keeps from closing an idle link.
    pub interval: Duration,
    /// Intervals with nothing heard after which the link is lost.
    pub misses: u32,
}

impl Heartbeat {
    /// A heartbeat with these settings.
    #[must_use]
    pub const fn new(interval: Duration, misses: u32) -> Self {
        Self { interval, misses }
    }
}

/// What a mux will hold for its peer, which the peer cannot make it exceed, and how it behaves. Every one is a setting.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Limits {
    /// Streams open at once, in both directions together.
    pub max_streams: usize,
    /// Streams open at once speaking one protocol.
    pub max_per_protocol: usize,
    /// Streams the peer has ended and this side has not let go of yet, held beyond `max_streams` and `max_per_protocol`. The peer
    /// stops counting a stream when it closes it, so without these its next open is refused for work still winding down here;
    /// without a bound a peer opening and closing in a loop would pile that work up. Zero counts an ended stream as an open one.
    pub max_ended: usize,
    /// Bytes a peer may send on a stream ahead of what has been read. A message may overrun by its own size, so a message
    /// larger than this can still pass one at a time. It is the credit both sides assume at a stream's start, so it has to be the
    /// same on both sides; a side that wants more on one stream grants it with [`Stream::grant`], up to `max_window`.
    pub window: u32,
    /// The most a stream's receive window may grow to, by [`Stream::grant`] or `auto_window`. A value below `window` means
    /// `window`, so nothing grows unless this is set.
    pub max_window: u32,
    /// Grow a stream's receive window by itself: the link is probed with a `ping` while data arrives, and a stream that received
    /// more than two thirds of its window before the `pong` comes back has its window doubled, up to `max_window`. Never shrinks.
    /// Costs one `ping` per round trip while data flows, and memory up to `max_window` for each stream whose reader falls behind.
    pub auto_window: bool,
    /// The largest message on a stream.
    pub max_message: usize,
    /// The largest part of a message in one frame, so a long message cannot hold other streams up for as long as it takes. An
    /// interrupt gets through between two parts of someone else's message.
    pub max_frame: usize,
    /// The most metadata an `OPEN` carries.
    pub max_metadata: usize,
    /// Streams the peer may have opened and nobody has accepted yet.
    pub max_pending_opens: usize,
    /// Streams the peer may open in a minute.
    pub max_opens_per_minute: u32,
    /// How long a send waits for credit before answering [`Failure::NoProgress`].
    pub send_wait: Duration,
    /// How long an open waits for a stream to end when this side holds `max_streams`, or `max_per_protocol` of that protocol,
    /// before answering [`Failure::NoProgress`]. A stream closed here leaves the count at once, but a caller that opens one
    /// after another can be ahead of the ends its own threads are still making; zero refuses at once.
    pub open_wait: Duration,
    /// None sends nothing and notices only what the transport notices.
    pub heartbeat: Option<Heartbeat>,
}

impl Limits {
    /// The most any stream's receive window may reach.
    const fn ceiling(&self) -> u32 {
        if self.max_window > self.window {
            self.max_window
        } else {
            self.window
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_streams: 32,
            max_per_protocol: 16,
            max_ended: 32,
            window: 1024 * 1024,
            max_window: 1024 * 1024,
            auto_window: false,
            max_message: 16 * 1024 * 1024,
            max_frame: 64 * 1024,
            max_metadata: 4096,
            max_pending_opens: 8,
            max_opens_per_minute: 600,
            send_wait: Duration::from_millis(250),
            open_wait: Duration::from_millis(250),
            heartbeat: None,
        }
    }
}

/// Which side of the link this is, so the two never pick the same stream id. Either side may open streams, whoever connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The side that connected: odd stream ids.
    Dialed,
    /// The side that was connected to: even stream ids.
    Answered,
}

/// Why a stream was closed, on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CloseReason {
    /// In order, by whoever opened or accepted it.
    Done,
    /// Refused: nobody serves that protocol here, or this peer may not open it.
    Refused,
    /// It broke its bounds, and only it pays for that.
    Broken,
    /// A newer stream took its place.
    Superseded,
    /// The grant it ran under was taken away.
    Revoked,
}

impl CloseReason {
    const fn code(self) -> u8 {
        match self {
            Self::Done => 0,
            Self::Refused => 1,
            Self::Broken => 2,
            Self::Superseded => 3,
            Self::Revoked => 4,
        }
    }

    const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Done),
            1 => Some(Self::Refused),
            2 => Some(Self::Broken),
            3 => Some(Self::Superseded),
            4 => Some(Self::Revoked),
            _ => None,
        }
    }
}

/// One frame on the link, as it goes over the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Frame {
    /// Starts a stream speaking this protocol.
    Open {
        /// The stream.
        stream: u32,
        /// Its protocol token.
        protocol: String,
        /// Opaque to the link, for the side accepting it: a token, a session key or a resume cursor.
        metadata: Vec<u8>,
    },
    /// The last or only part of a message on a stream.
    Data {
        /// The stream.
        stream: u32,
        /// This part, never empty.
        body: Vec<u8>,
    },
    /// A part of a message on a stream, with more to come.
    More {
        /// The stream.
        stream: u32,
        /// This part, never empty.
        body: Vec<u8>,
    },
    /// The receiver has read this many more bytes.
    Credit {
        /// The stream.
        stream: u32,
        /// How many, never zero.
        bytes: u32,
    },
    /// This side will send nothing more on the stream, and still reads.
    Finish {
        /// The stream.
        stream: u32,
    },
    /// Ends a stream.
    Close {
        /// The stream.
        stream: u32,
        /// Why.
        reason: CloseReason,
        /// In words, for a person or a log. Possibly empty.
        text: String,
    },
    /// Is the link there?
    Ping,
    /// It is.
    Pong,
}

impl Frame {
    /// The bytes of this frame.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let (kind, stream, body): (u8, u32, Vec<u8>) = match self {
            Self::Open {
                stream,
                protocol,
                metadata,
            } => {
                let mut body = Vec::with_capacity(1 + protocol.len() + metadata.len());
                body.push(u8::try_from(protocol.len()).unwrap_or(u8::MAX));
                body.extend_from_slice(protocol.as_bytes());
                body.extend_from_slice(metadata);
                (OPEN, *stream, body)
            }
            Self::Data { stream, body } => (DATA, *stream, body.clone()),
            Self::More { stream, body } => (MORE, *stream, body.clone()),
            Self::Credit { stream, bytes } => (CREDIT, *stream, bytes.to_le_bytes().to_vec()),
            Self::Finish { stream } => (FINISH, *stream, Vec::new()),
            Self::Close {
                stream,
                reason,
                text,
            } => {
                let mut body = Vec::with_capacity(1 + text.len());
                body.push(reason.code());
                body.extend_from_slice(text.as_bytes());
                (CLOSE, *stream, body)
            }
            Self::Ping => (PING, 0, Vec::new()),
            Self::Pong => (PONG, 0, Vec::new()),
        };
        let mut out = Vec::with_capacity(HEADER + body.len());
        out.push(kind);
        out.extend_from_slice(&stream.to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    /// Reads a frame. Anything else is `None`, whoever sent it.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (&kind, rest) = bytes.split_first()?;
        let id: [u8; 4] = rest.get(..4)?.try_into().ok()?;
        let stream = u32::from_le_bytes(id);
        let body = rest.get(4..)?;
        match kind {
            OPEN => {
                let (&length, body) = body.split_first()?;
                let token = body.get(..usize::from(length))?;
                let protocol = core::str::from_utf8(token).ok()?;
                valid_protocol(protocol).then(|| Self::Open {
                    stream,
                    protocol: protocol.to_owned(),
                    metadata: body[usize::from(length)..].to_vec(),
                })
            }
            DATA => (!body.is_empty()).then(|| Self::Data {
                stream,
                body: body.to_vec(),
            }),
            MORE => (!body.is_empty()).then(|| Self::More {
                stream,
                body: body.to_vec(),
            }),
            CREDIT => {
                let bytes = u32::from_le_bytes(body.try_into().ok()?);
                (bytes != 0).then_some(Self::Credit { stream, bytes })
            }
            FINISH => body.is_empty().then_some(Self::Finish { stream }),
            CLOSE => {
                let (&code, text) = body.split_first()?;
                if text.len() > MAX_REASON {
                    return None;
                }
                Some(Self::Close {
                    stream,
                    reason: CloseReason::from_code(code)?,
                    text: core::str::from_utf8(text).ok()?.to_owned(),
                })
            }
            PING => (stream == 0 && body.is_empty()).then_some(Self::Ping),
            PONG => (stream == 0 && body.is_empty()).then_some(Self::Pong),
            _ => None,
        }
    }
}

/// A protocol token: `files/1`, `rpc/1`, `tcp`. Printable ASCII with no spaces, so it can go in a DNS-SD record as it is.
#[must_use]
pub fn valid_protocol(protocol: &str) -> bool {
    !protocol.is_empty()
        && protocol.len() <= MAX_PROTOCOL
        && protocol
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b',' && byte != b'=')
}

/// Whether a link's first message opens a mux, rather than being a plain message, such as JSON, which starts with `{` or whitespace. Lets one
/// listener serve both, with nothing to agree first, and so through any proxy.
#[must_use]
pub fn starts_mux(first_message: &[u8]) -> bool {
    first_message.first() == Some(&OPEN)
}

/// Why a stream ended, each cause its own, so a host can tell what to do next.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StreamEnd {
    /// The peer closed it in order. Everything it sent has been delivered.
    PeerClosed,
    /// The peer refused it, saying why.
    Refused(String),
    /// A side broke its bounds.
    Broken,
    /// A newer stream took its place, so this one must not be reopened automatically.
    Superseded(String),
    /// The grant it ran under was taken away.
    Revoked(String),
    /// The link went. What was on its way may be lost, which the host's own cursor answers.
    LinkLost(Failure),
}

impl StreamEnd {
    /// What [`Channel`] answers for it: nothing for an orderly end, otherwise a failure.
    const fn failure(&self) -> Option<Failure> {
        match self {
            Self::PeerClosed => None,
            Self::Refused(_) | Self::Superseded(_) | Self::Revoked(_) => Some(Failure::Permission),
            Self::Broken => Some(Failure::Protocol),
            // `NoProgress` from a stream means full, try again, and that will never again be true. `end` has the cause.
            Self::LinkLost(Failure::NoProgress) => Some(Failure::PathLost),
            Self::LinkLost(failure) => Some(*failure),
        }
    }
}

struct StreamState {
    protocol: String,
    /// What this side lets the peer have in flight on the stream: `window` at first, raised by grants.
    window: u32,
    /// Bytes that arrived since the current probe began.
    probe_bytes: usize,
    incoming: VecDeque<Vec<u8>>,
    /// The parts so far of a message still arriving.
    partial: Vec<u8>,
    /// What the peer has sent and this side has not read.
    held: usize,
    /// What this side has read and not yet given back as credit.
    unreturned: u32,
    /// When the oldest of `unreturned` was read; `None` while nothing is owed.
    owed_since: Option<Instant>,
    /// What this side may still send.
    credit: i64,
    /// The peer will send nothing more, and may still read.
    peer_finished: bool,
    finished: bool,
    ended: Option<StreamEnd>,
}

impl StreamState {
    fn new(protocol: String, window: u32) -> Self {
        Self {
            protocol,
            window,
            probe_bytes: 0,
            incoming: VecDeque::new(),
            partial: Vec::new(),
            held: 0,
            unreturned: 0,
            owed_since: None,
            credit: i64::from(window),
            peer_finished: false,
            finished: false,
            ended: None,
        }
    }
}

impl StreamState {
    /// Counts `bytes` read, and answers the credit to give back now: all that is owed, once that is half the stream's window or
    /// the oldest of it has been owed for [`CREDIT_GRACE`].
    ///
    /// The peer has at least its window less what is held, in flight and owed, so with less than a window owed a reader that has
    /// taken everything always leaves the peer some credit, which is all a sender needs to start a message of any size.
    fn read(&mut self, bytes: usize) -> Option<u32> {
        if bytes == 0 {
            return None;
        }
        self.unreturned = self
            .unreturned
            .saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX));
        let now = Instant::now();
        let since = *self.owed_since.get_or_insert(now);
        (self.unreturned >= (self.window / 2).max(1) || now >= since + CREDIT_GRACE)
            .then(|| self.give_back())
    }

    /// Takes all the credit owed, for a frame that gives it back.
    fn give_back(&mut self) -> u32 {
        self.owed_since = None;
        core::mem::take(&mut self.unreturned)
    }
}

struct Waiting {
    stream: u32,
    protocol: String,
    metadata: Vec<u8>,
}

struct State {
    streams: HashMap<u32, StreamState>,
    pending: VecDeque<Waiting>,
    next_stream: u32,
    /// The highest id the peer has used: ids only go up, so a stream that has ended cannot be opened again.
    peer_stream: u32,
    link: Option<Failure>,
    ended: bool,
    /// When the link went, for a host deciding what is lost.
    down_at: Option<SystemTime>,
    opens_this_minute: u32,
    minute_began: Instant,
    last_heard: Instant,
    /// A `ping` sent to size the windows is out, and its `pong` has not come.
    probing: bool,
}

struct Shared {
    state: Mutex<State>,
    /// What a stream's sends and receives wait on: data, credit, a finish, an end.
    changed: Condvar,
    /// What `accept`, an open at the limit and the heartbeat wait on: an open, a stream closed here, the link's end, a stop. Apart
    /// from `changed`, so a frame of data does not wake them.
    events: Condvar,
    /// Held from choosing a stream id until its `OPEN` is sent, so opens leave in id order: a lower id after a higher one ends the
    /// peer's link. Only `open_with` takes it, and never while waiting on the state, so the reader is never held up by it.
    opening: Mutex<()>,
    limits: Limits,
    stop: AtomicBool,
    side: Side,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn opened_by_peer(&self, stream: u32) -> bool {
        (stream % 2 == 1) == (self.side == Side::Answered)
    }

    fn lost(&self, failure: Failure) {
        let mut state = self.lock();
        if state.link.is_none() {
            state.link = Some(failure);
            state.down_at = Some(SystemTime::now());
        }
        for stream in state.streams.values_mut() {
            stream.ended.get_or_insert(StreamEnd::LinkLost(failure));
        }
        drop(state);
        self.notify_all();
    }

    /// Wakes every waiter, on either condvar.
    fn notify_all(&self) {
        self.changed.notify_all();
        self.events.notify_all();
    }
}

/// Whether a link is up, as a host deciding what is lost wants to know it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LinkState {
    /// Still up.
    Up,
    /// Closed in order.
    Closed,
    /// Lost, why, and when.
    Lost(Failure, SystemTime),
}

/// How a mux and its streams reach the channel: borrowed for [`Mux::run`], or a share of a link [`Mux::start`] owns.
enum Hold<'c, C: Channel> {
    Borrowed(&'c C),
    Owned(Arc<Owned<C>>),
}

impl<C: Channel> Clone for Hold<'_, C> {
    fn clone(&self) -> Self {
        match self {
            Self::Borrowed(channel) => Self::Borrowed(channel),
            Self::Owned(owned) => Self::Owned(Arc::clone(owned)),
        }
    }
}

impl<C: Channel> Hold<'_, C> {
    fn channel(&self) -> &C {
        match self {
            Self::Borrowed(channel) => channel,
            Self::Owned(owned) => &owned.channel,
        }
    }
}

/// A link [`Mux::start`] owns, shared by its mux and every stream of it. The last of them to go stops the link's threads and
/// closes the channel.
struct Owned<C: Channel> {
    channel: Arc<C>,
    shared: Arc<Shared>,
    threads: Vec<thread::JoinHandle<()>>,
}

impl<C: Channel> Drop for Owned<C> {
    fn drop(&mut self) {
        stop(&self.shared);
        // Closing ends a blocked `receive` on a channel that does not implement `wake`, so the join below does not wait for the
        // reader's poll. No stream is left to send on it: each held a share of this.
        self.channel.wake();
        self.channel.close();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// Channels inside one link.
pub struct Mux<'c, C: Channel> {
    hold: Hold<'c, C>,
    shared: Arc<Shared>,
}

impl<C: Channel> core::fmt::Debug for Mux<'_, C> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Mux")
    }
}

/// A stream the peer opened, which is not served until the host says so. See [`Mux::accept`].
#[non_exhaustive]
pub struct Incoming<'c, C: Channel> {
    /// Its protocol token.
    pub protocol: String,
    /// What the peer sent with it, opaque to the link: a token, a session key, a resume cursor. It is not a credential of the
    /// link's, and nothing here keeps it.
    pub metadata: Vec<u8>,
    /// The stream. Use it to serve, or [`Stream::close_with`] to refuse.
    pub stream: Stream<'c, C>,
}

impl<C: Channel> core::fmt::Debug for Incoming<'_, C> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Incoming({})", self.protocol)
    }
}

fn shared(side: Side, limits: Limits) -> Arc<Shared> {
    Arc::new(Shared {
        state: Mutex::new(State {
            streams: HashMap::new(),
            pending: VecDeque::new(),
            next_stream: if side == Side::Dialed { 1 } else { 2 },
            peer_stream: 0,
            link: None,
            ended: false,
            down_at: None,
            opens_this_minute: 0,
            minute_began: Instant::now(),
            last_heard: Instant::now(),
            probing: false,
        }),
        changed: Condvar::new(),
        events: Condvar::new(),
        opening: Mutex::new(()),
        limits,
        stop: AtomicBool::new(false),
        side,
    })
}

/// Tells the reader, the heartbeat and every waiter that the mux has ended.
fn stop(shared: &Shared) {
    // Under the lock, so a waiter that has just read `stop` as false is already waiting when this notifies.
    let state = shared.lock();
    shared.stop.store(true, Ordering::SeqCst);
    drop(state);
    shared.notify_all();
}

impl<C: Channel + 'static> Mux<'static, C> {
    /// Starts a mux that owns `channel`, reading it on a thread of its own, and answers it at once. The mux and every stream of it
    /// share the link: when the last of them is dropped, the reader (and the heartbeat) stop, are joined, and `channel` is closed,
    /// so nothing is left running. A stream outlives the `Mux` it came from, which only `accept` and `open` need. `first` is as
    /// for [`Mux::run`].
    ///
    /// The streams it gives are `Stream<'static, C>`, for a holder that cannot keep a borrow, such as one that hands a stream to
    /// another thread for as long as it likes. [`Mux::run`] is the same mux over a borrowed channel that it leaves open.
    #[must_use]
    pub fn start(channel: C, side: Side, limits: Limits, first: Option<Vec<u8>>) -> Self {
        let shared = shared(side, limits);
        let channel = Arc::new(channel);
        let mut threads = Vec::with_capacity(2);
        let (reading, sharing) = (Arc::clone(&channel), Arc::clone(&shared));
        threads.push(thread::spawn(move || {
            Reader {
                channel: &*reading,
                shared: &sharing,
            }
            .run(first);
        }));
        if let Some(heartbeat) = limits.heartbeat {
            let (beating, sharing) = (Arc::clone(&channel), Arc::clone(&shared));
            threads.push(thread::spawn(move || beat(&*beating, &sharing, heartbeat)));
        }
        Mux {
            hold: Hold::Owned(Arc::new(Owned {
                channel,
                shared: Arc::clone(&shared),
                threads,
            })),
            shared,
        }
    }
}

impl<'c, C: Channel> Mux<'c, C> {
    /// Runs `body` with a mux over `channel`. The link is read for as long as `body` runs, and streams end when it returns.
    /// `first`, if given, is a message already read from the channel, as when [`starts_mux`] looked at it. The channel is left
    /// open; [`Mux::start`] is the mux that owns its channel.
    pub fn run<R>(
        channel: &'c C,
        side: Side,
        limits: Limits,
        first: Option<Vec<u8>>,
        body: impl FnOnce(&Mux<'c, C>) -> R,
    ) -> R {
        let shared = shared(side, limits);
        let mux = Mux {
            hold: Hold::Borrowed(channel),
            shared: Arc::clone(&shared),
        };
        let result = thread::scope(|scope| {
            let reader = Reader {
                channel,
                shared: &shared,
            };
            scope.spawn(move || reader.run(first));
            if let Some(heartbeat) = limits.heartbeat {
                let shared = &shared;
                scope.spawn(move || beat(channel, shared, heartbeat));
            }
            // Also when `body` panics: otherwise the reader goes on for ever, and the scope never ends.
            let _stop = StopOnDrop {
                shared: &shared,
                channel,
            };
            body(&mux)
        });
        // The reader is gone. `wake` leaves a mark that the caller's next `receive` would answer with one early `Failure::Timeout`
        // unless the reader's own `receive` took it, which it does not when it was between two reads: cancel it, so that
        // `receive` waits as its timeout says.
        channel.unwake();
        result
    }

    /// Opens a stream. See [`Mux::open_with`].
    ///
    /// # Errors
    ///
    /// As [`Mux::open_with`].
    pub fn open(&self, protocol: &str) -> Result<Stream<'c, C>, Failure> {
        self.open_with(protocol, &[])
    }

    /// Opens a stream, carrying `metadata` for the side accepting it. The peer may still refuse: the stream's first receive then
    /// answers [`Failure::Permission`], and [`Stream::end`] why.
    ///
    /// # Errors
    ///
    /// [`Failure::Protocol`] for a malformed token or too much metadata, [`Failure::NoProgress`] when no stream ended within
    /// `open_wait` of this side holding as many as it allows, and the link's own failure.
    pub fn open_with(&self, protocol: &str, metadata: &[u8]) -> Result<Stream<'c, C>, Failure> {
        let limits = &self.shared.limits;
        if !valid_protocol(protocol) || metadata.len() > limits.max_metadata {
            return Err(Failure::Protocol);
        }
        // The id and its `OPEN` go out together: two threads opening at once must not send the higher id first.
        let _opening = self
            .shared
            .opening
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let until = Instant::now() + limits.open_wait;
        let stream = {
            let mut state = self.shared.lock();
            loop {
                if let Some(failure) = state.link {
                    return Err(failure);
                }
                let same = state
                    .streams
                    .values()
                    .filter(|held| held.protocol == protocol)
                    .count();
                if state.streams.len() < limits.max_streams && same < limits.max_per_protocol {
                    break;
                }
                // Holding `opening`, so the opens behind this one keep their order.
                state = wait(&self.shared.events, state, Some(until)).ok_or(Failure::NoProgress)?;
            }
            let stream = state.next_stream;
            state.next_stream = stream.checked_add(2).ok_or(Failure::NoProgress)?;
            state
                .streams
                .insert(stream, StreamState::new(protocol.to_owned(), limits.window));
            stream
        };
        let sent = control(
            self.hold.channel(),
            &Frame::Open {
                stream,
                protocol: protocol.to_owned(),
                metadata: metadata.to_vec(),
            },
        );
        if let Err(failure) = sent {
            // The peer never heard of it, so it must not count against the limits here. Its id is not reused, and ids may skip.
            self.shared.lock().streams.remove(&stream);
            return Err(failure);
        }
        Ok(self.handle(stream))
    }

    /// The next stream the peer opened, or `None` when the link has ended in order. It is the host's to serve or to refuse: a
    /// proof admits a peer to the link and grants it no protocol.
    ///
    /// # Errors
    ///
    /// [`Failure::Timeout`] when none came within `timeout`, after which the mux is still usable, and the link's own failure.
    pub fn accept(&self, timeout: Option<Duration>) -> Result<Option<Incoming<'c, C>>, Failure> {
        let until = timeout.map(|limit| Instant::now() + limit);
        let mut state = self.shared.lock();
        loop {
            if let Some(waiting) = state.pending.pop_front() {
                return Ok(Some(Incoming {
                    protocol: waiting.protocol,
                    metadata: waiting.metadata,
                    stream: self.handle(waiting.stream),
                }));
            }
            if let Some(failure) = state.link {
                return Err(failure);
            }
            if state.ended {
                return Ok(None);
            }
            state = wait(&self.shared.events, state, until).ok_or(Failure::Timeout)?;
        }
    }

    /// Whether the link is up, and if not since when.
    #[must_use]
    pub fn link_state(&self) -> LinkState {
        let state = self.shared.lock();
        match (state.link, state.down_at, state.ended) {
            (Some(failure), Some(at), _) => LinkState::Lost(failure, at),
            (_, _, true) => LinkState::Closed,
            _ => LinkState::Up,
        }
    }

    fn handle(&self, id: u32) -> Stream<'c, C> {
        Stream {
            id,
            hold: self.hold.clone(),
            shared: Arc::clone(&self.shared),
            closed: AtomicBool::new(false),
            closed_with: Mutex::new(None),
        }
    }
}

struct StopOnDrop<'a, C: Channel> {
    shared: &'a Shared,
    channel: &'a C,
}

impl<C: Channel> Drop for StopOnDrop<'_, C> {
    fn drop(&mut self) {
        stop(self.shared);
        // The reader may be blocked in `receive`: end that wait without closing the channel, which the caller reuses.
        self.channel.wake();
    }
}

/// Sends a frame the mux owes the peer, waiting out a full link, since there is no caller to hand that back to.
fn control<C: Channel>(channel: &C, frame: &Frame) -> Result<(), Failure> {
    send_within(channel, &frame.encode(), CONTROL_WAIT)
}

fn send_within<C: Channel>(channel: &C, message: &[u8], limit: Duration) -> Result<(), Failure> {
    let until = Instant::now() + limit;
    loop {
        match channel.send(message) {
            Err(Failure::NoProgress) if Instant::now() < until => {
                thread::sleep(Duration::from_millis(10))
            }
            other => return other,
        }
    }
}

fn wait<'a>(
    changed: &Condvar,
    state: MutexGuard<'a, State>,
    until: Option<Instant>,
) -> Option<MutexGuard<'a, State>> {
    match until {
        None => Some(changed.wait(state).unwrap_or_else(PoisonError::into_inner)),
        Some(until) => {
            let left = until.checked_duration_since(Instant::now())?;
            Some(
                changed
                    .wait_timeout(state, left)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0,
            )
        }
    }
}

/// Asks, and notices silence. Only a link with nothing at all heard for this long is lost: a stream silent for hours is fine, since
/// the other side answers this whatever its streams are doing.
fn beat<C: Channel>(channel: &C, shared: &Shared, heartbeat: Heartbeat) {
    if heartbeat.interval.is_zero() || heartbeat.misses == 0 {
        return;
    }
    let mut next = Instant::now() + heartbeat.interval;
    loop {
        // Waits on the condvar `StopOnDrop` notifies, so a close does not wait out the interval.
        let state = shared.lock();
        if shared.stop.load(Ordering::SeqCst) {
            return;
        }
        if let Some(left) = next
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
        {
            drop(
                shared
                    .events
                    .wait_timeout(state, left)
                    .unwrap_or_else(PoisonError::into_inner),
            );
            continue;
        }
        drop(state);
        next = Instant::now() + heartbeat.interval;
        let (heard, down) = {
            let state = shared.lock();
            (state.last_heard, state.link.is_some() || state.ended)
        };
        if down {
            return;
        }
        if heard.elapsed() >= heartbeat.interval.saturating_mul(heartbeat.misses) {
            return shared.lost(Failure::NoProgress);
        }
        // A full link is not silence, and the next beat asks again.
        let _ = channel.send(&Frame::Ping.encode());
    }
}

struct Reader<'a, 'c, C: Channel> {
    channel: &'c C,
    shared: &'a Shared,
}

impl<C: Channel> Reader<'_, '_, C> {
    fn run(&self, first: Option<Vec<u8>>) {
        if let Some(message) = first
            && !self.take(message)
        {
            return self.shared.lost(Failure::Protocol);
        }
        while !self.shared.stop.load(Ordering::SeqCst) {
            match self.channel.receive(Some(POLL)) {
                Ok(Some(message)) => {
                    if !self.take(message) {
                        return self.shared.lost(Failure::Protocol);
                    }
                }
                Ok(None) => return self.ended(),
                Err(Failure::Timeout) => {}
                Err(failure) => {
                    if failure == Failure::Permission {
                        self.revoke_open();
                    }
                    return self.shared.lost(failure);
                }
            }
        }
    }

    /// A channel that answers [`Failure::Permission`] from `receive` is saying its peer may no longer be here, as a sealed channel
    /// does when its check fails. Each stream still open is closed [`CloseReason::Revoked`] before the link is lost, so the peer
    /// hears why and not only that the link went.
    fn revoke_open(&self) {
        let mut open: Vec<u32> = self
            .shared
            .lock()
            .streams
            .iter()
            .filter(|(_, entry)| entry.ended.is_none())
            .map(|(&id, _)| id)
            .collect();
        open.sort_unstable();
        for stream in open {
            let frame = Frame::Close {
                stream,
                reason: CloseReason::Revoked,
                text: REVOKED.to_owned(),
            };
            if send_within(self.channel, &frame.encode(), self.shared.limits.send_wait).is_err() {
                return;
            }
        }
    }

    fn ended(&self) {
        let mut state = self.shared.lock();
        state.ended = true;
        for stream in state.streams.values_mut() {
            stream.ended.get_or_insert(StreamEnd::PeerClosed);
        }
        drop(state);
        self.shared.notify_all();
    }

    /// One frame. `false` for what breaks the link as a whole: a frame no peer may send. What one stream does wrong ends that
    /// stream only.
    fn take(&self, message: Vec<u8>) -> bool {
        let frame = match message.first() {
            // Data, by far the most frames, keeps the message's own buffer as its body: no copy.
            Some(&kind @ (DATA | MORE)) if message.len() > HEADER => {
                let stream = u32::from_le_bytes([message[1], message[2], message[3], message[4]]);
                let mut body = message;
                body.drain(..HEADER);
                if kind == DATA {
                    Frame::Data { stream, body }
                } else {
                    Frame::More { stream, body }
                }
            }
            _ => match Frame::decode(&message) {
                Some(frame) => frame,
                None => return false,
            },
        };
        let opened = matches!(frame, Frame::Open { .. });
        let mut reply = None;
        let mut owed = Vec::new();
        let fine = {
            let mut state = self.shared.lock();
            state.last_heard = Instant::now();
            let limits = &self.shared.limits;
            // The first data after a probe ended starts the next one, and counts from its own bytes.
            if limits.auto_window
                && !state.probing
                && matches!(frame, Frame::Data { .. } | Frame::More { .. })
            {
                state.probing = true;
                for entry in state.streams.values_mut() {
                    entry.probe_bytes = 0;
                }
                owed.push(Frame::Ping);
            }
            match frame {
                Frame::Open {
                    stream,
                    protocol,
                    metadata,
                } => self.opened(&mut state, stream, protocol, metadata, &mut reply),
                Frame::Data { stream, body } => {
                    Self::part(
                        &self.shared.limits,
                        &mut state,
                        stream,
                        body,
                        true,
                        &mut reply,
                    );
                    true
                }
                Frame::More { stream, body } => {
                    Self::part(
                        &self.shared.limits,
                        &mut state,
                        stream,
                        body,
                        false,
                        &mut reply,
                    );
                    true
                }
                Frame::Credit { stream, bytes } => {
                    if let Some(entry) = state.streams.get_mut(&stream) {
                        entry.credit = entry
                            .credit
                            .saturating_add(i64::from(bytes))
                            .min(i64::from(u32::MAX));
                    }
                    true
                }
                Frame::Finish { stream } => {
                    if let Some(entry) = state.streams.get_mut(&stream) {
                        entry.peer_finished = true;
                    }
                    true
                }
                Frame::Close {
                    stream,
                    reason,
                    text,
                } => {
                    if let Some(entry) = state.streams.get_mut(&stream) {
                        entry.ended.get_or_insert(match reason {
                            CloseReason::Done => StreamEnd::PeerClosed,
                            CloseReason::Refused => StreamEnd::Refused(text),
                            CloseReason::Broken => StreamEnd::Broken,
                            CloseReason::Superseded => StreamEnd::Superseded(text),
                            CloseReason::Revoked => StreamEnd::Revoked(text),
                        });
                    }
                    true
                }
                Frame::Ping => {
                    reply = Some(Frame::Pong);
                    true
                }
                Frame::Pong => {
                    if state.probing {
                        state.probing = false;
                        let ceiling = limits.ceiling();
                        for (&stream, entry) in &mut state.streams {
                            let seen = u64::try_from(entry.probe_bytes).unwrap_or(u64::MAX);
                            entry.probe_bytes = 0;
                            if entry.ended.is_some()
                                || entry.window >= ceiling
                                || seen.saturating_mul(3) <= u64::from(entry.window) * 2
                            {
                                continue;
                            }
                            let wider = entry.window.saturating_mul(2).min(ceiling);
                            owed.push(Frame::Credit {
                                stream,
                                bytes: wider - entry.window,
                            });
                            entry.window = wider;
                        }
                    }
                    true
                }
            }
        };
        self.shared.changed.notify_all();
        if opened {
            self.shared.events.notify_all();
        }
        for frame in reply.into_iter().chain(owed) {
            let _ = control(self.channel, &frame);
        }
        fine
    }

    fn opened(
        &self,
        state: &mut State,
        stream: u32,
        protocol: String,
        metadata: Vec<u8>,
        reply: &mut Option<Frame>,
    ) -> bool {
        // An id from the wrong side's range, or one already used, is a peer not speaking this at all.
        if !self.shared.opened_by_peer(stream) || stream <= state.peer_stream {
            return false;
        }
        state.peer_stream = stream;
        let limits = &self.shared.limits;
        if state.minute_began.elapsed() >= Duration::from_secs(60) {
            state.minute_began = Instant::now();
            state.opens_this_minute = 0;
        }
        state.opens_this_minute = state.opens_this_minute.saturating_add(1);
        let ended = state
            .streams
            .values()
            .filter(|held| held.ended.is_some())
            .count();
        let (mut same, mut same_ended) = (0, 0);
        for held in state.streams.values() {
            if held.protocol == protocol {
                same += 1;
                same_ended += usize::from(held.ended.is_some());
            }
        }
        // Those the peer has ended are not open, up to `max_ended` of them; past that each counts.
        let open = |held: usize, ended: usize| held - ended.min(limits.max_ended);
        if open(state.streams.len(), ended) >= limits.max_streams
            || open(same, same_ended) >= limits.max_per_protocol
            || state.pending.len() >= limits.max_pending_opens
            || state.opens_this_minute > limits.max_opens_per_minute
            || metadata.len() > limits.max_metadata
        {
            *reply = Some(Frame::Close {
                stream,
                reason: CloseReason::Refused,
                text: "over a limit".to_owned(),
            });
            return true;
        }
        state
            .streams
            .insert(stream, StreamState::new(protocol.clone(), limits.window));
        state.pending.push_back(Waiting {
            stream,
            protocol,
            metadata,
        });
        true
    }

    fn part(
        limits: &Limits,
        state: &mut State,
        stream: u32,
        body: Vec<u8>,
        last: bool,
        reply: &mut Option<Frame>,
    ) {
        // Data for a stream already over is what was on its way when it ended.
        let Some(entry) = state.streams.get_mut(&stream) else {
            return;
        };
        if entry.ended.is_some() {
            return;
        }
        // A sender may start a message only while it has credit, so what is held before a new message is under the window. More
        // than that is a peer ignoring credit, and it costs that stream only. So at most a window and one message are ever held.
        let window = usize::try_from(entry.window).unwrap_or(usize::MAX);
        let starting = entry.partial.is_empty();
        let whole = entry.partial.len().saturating_add(body.len());
        if whole > limits.max_message || (starting && entry.held >= window) || entry.peer_finished {
            entry.ended = Some(StreamEnd::Broken);
            entry.incoming.clear();
            entry.partial = Vec::new();
            entry.held = 0;
            *reply = Some(Frame::Close {
                stream,
                reason: CloseReason::Broken,
                text: String::new(),
            });
            return;
        }
        entry.held += body.len();
        entry.probe_bytes = entry.probe_bytes.saturating_add(body.len());
        if last && entry.partial.is_empty() {
            entry.incoming.push_back(body);
        } else {
            entry.partial.extend_from_slice(&body);
            if last {
                let message = core::mem::take(&mut entry.partial);
                entry.incoming.push_back(message);
            }
        }
    }
}

/// One stream inside a link, as a [`Channel`] of its own.
pub struct Stream<'c, C: Channel> {
    id: u32,
    hold: Hold<'c, C>,
    shared: Arc<Shared>,
    closed: AtomicBool,
    /// What this side closed it with, kept after the stream has left the table.
    closed_with: Mutex<Option<(CloseReason, String)>>,
}

impl<C: Channel> core::fmt::Debug for Stream<'_, C> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Stream({})", self.id)
    }
}

/// How much of a stream is left, for a service that has to notice while it waits on something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamLife {
    /// Running.
    Open,
    /// The other side closed it in order. What it sent can still be read.
    Draining,
    /// Ended any other way, here or there, or its link went. Stop at once.
    Gone,
}

/// A stream as a service sees it, whatever carries the link: it can stop sending and go on reading, and say why it ended.
pub trait LinkStream: Channel {
    /// How much of it is left.
    fn life(&self) -> StreamLife;
    /// See [`Stream::finish`].
    ///
    /// # Errors
    ///
    /// The link's own failure.
    fn finish(&self) -> Result<(), Failure>;

    /// See [`Stream::finished_by_peer`]. A carrier that cannot tell answers `false`, which is what this says unless it is
    /// overridden.
    fn finished_by_peer(&self) -> bool {
        false
    }

    /// See [`Stream::grant`]. A carrier with no window to widen answers [`Failure::Unsupported`], which is what this says unless
    /// it is overridden.
    ///
    /// # Errors
    ///
    /// As [`Stream::grant`].
    fn grant(&self, _bytes: u32) -> Result<u32, Failure> {
        Err(Failure::Unsupported)
    }

    /// See [`Stream::close_with`].
    fn close_with(&self, reason: CloseReason, text: &str);

    /// See [`Stream::end`]. A carrier that cannot say answers `None`, which is what this says unless it is overridden.
    fn end(&self) -> Option<StreamEnd> {
        None
    }

    /// What this side closed the stream with, once it has: the reason and the text as the peer reads them. A carrier that does not
    /// keep it answers `None`, which is what this says unless it is overridden.
    fn closed_here(&self) -> Option<(CloseReason, String)> {
        None
    }

    /// As [`Channel::send`], waiting at most `wait` for room: [`Failure::NoProgress`] means the message was not taken and may be
    /// sent again. A carrier with no shorter wait than its own answers as `send` does, which is what this says unless it is
    /// overridden.
    ///
    /// # Errors
    ///
    /// As [`Channel::send`].
    fn send_within(&self, message: &[u8], _wait: Duration) -> Result<(), Failure> {
        self.send(message)
    }
}

impl<C: Channel> LinkStream for Stream<'_, C> {
    fn life(&self) -> StreamLife {
        let state = self.shared.lock();
        if state.link.is_some() {
            return StreamLife::Gone;
        }
        match state
            .streams
            .get(&self.id)
            .map(|entry| entry.ended.as_ref())
        {
            Some(None) => StreamLife::Open,
            Some(Some(StreamEnd::PeerClosed)) => StreamLife::Draining,
            _ => StreamLife::Gone,
        }
    }
    fn finish(&self) -> Result<(), Failure> {
        Stream::finish(self)
    }

    fn finished_by_peer(&self) -> bool {
        Stream::finished_by_peer(self)
    }

    fn grant(&self, bytes: u32) -> Result<u32, Failure> {
        Stream::grant(self, bytes)
    }

    fn close_with(&self, reason: CloseReason, text: &str) {
        Stream::close_with(self, reason, text);
    }

    fn end(&self) -> Option<StreamEnd> {
        Stream::end(self)
    }

    fn closed_here(&self) -> Option<(CloseReason, String)> {
        self.closed_with
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn send_within(&self, message: &[u8], wait: Duration) -> Result<(), Failure> {
        self.send_by(
            message,
            Wait::Until(Instant::now() + wait),
            Failure::NoProgress,
            false,
        )
    }
}

impl<C: Channel> Stream<'_, C> {
    /// Why it ended, once it has.
    #[must_use]
    pub fn end(&self) -> Option<StreamEnd> {
        self.shared
            .lock()
            .streams
            .get(&self.id)
            .and_then(|entry| entry.ended.clone())
    }

    /// Whether the peer said it was done sending with [`Stream::finish`]. A receive answers `None` both for that and for a stream
    /// or link closed in order, and this tells them apart: `false` after `None` means what the peer sent may be a part of what it
    /// meant to. It stays `true` once the peer's `finish` has arrived, however the stream ends after.
    #[must_use]
    pub fn finished_by_peer(&self) -> bool {
        self.shared
            .lock()
            .streams
            .get(&self.id)
            .is_some_and(|entry| entry.peer_finished)
    }

    /// What this side lets the peer have in flight on the stream: [`Limits::window`] at first, and more after [`Stream::grant`] or
    /// `auto_window`. A stream that is gone answers `Limits::window`.
    #[must_use]
    pub fn window(&self) -> u32 {
        self.shared
            .lock()
            .streams
            .get(&self.id)
            .map_or(self.shared.limits.window, |entry| entry.window)
    }

    /// Widens what the peer may have in flight on this stream by `bytes`, up to [`Limits::max_window`], with one credit frame for
    /// the increase, and answers the new window. The peer need not know anything: it counts the credit as it counts what is read,
    /// and it only widens this stream, so a receiver that pays the memory chooses. A grant that can add nothing sends nothing.
    ///
    /// # Errors
    ///
    /// The stream's own end as a failure for one that has ended, and the link's own failure.
    pub fn grant(&self, bytes: u32) -> Result<u32, Failure> {
        let ceiling = self.shared.limits.ceiling();
        let (window, more) = {
            let mut state = self.shared.lock();
            let entry = state.streams.get_mut(&self.id).ok_or(Failure::Protocol)?;
            if let Some(end) = &entry.ended {
                return Err(end.failure().unwrap_or(Failure::PathLost));
            }
            let more = bytes.min(ceiling.saturating_sub(entry.window));
            entry.window += more;
            (entry.window, more)
        };
        if more > 0 {
            control(
                self.hold.channel(),
                &Frame::Credit {
                    stream: self.id,
                    bytes: more,
                },
            )?;
        }
        Ok(window)
    }

    /// Sends now or says it cannot: [`Failure::NoProgress`] means full, for a host that would rather drop a slow reader than wait.
    /// Nothing is charged.
    ///
    /// # Errors
    ///
    /// [`Failure::NoProgress`] when full, and otherwise as [`Channel::send`].
    pub fn try_send(&self, message: &[u8]) -> Result<(), Failure> {
        self.send_by(message, Wait::Now, Failure::NoProgress, false)
    }

    /// Says this side will send nothing more, and goes on reading: a request answered on the same stream. The peer's receive
    /// answers `None` after what was sent, which tells a finished message from a truncated one.
    ///
    /// # Errors
    ///
    /// The link's own failure.
    pub fn finish(&self) -> Result<(), Failure> {
        {
            let mut state = self.shared.lock();
            let entry = state.streams.get_mut(&self.id).ok_or(Failure::Protocol)?;
            if let Some(end) = &entry.ended {
                return Err(end.failure().unwrap_or(Failure::PathLost));
            }
            entry.finished = true;
        }
        control(self.hold.channel(), &Frame::Finish { stream: self.id })
    }

    /// Ends it from this side, saying why: refused, superseded or revoked, so the other side knows not to simply try again.
    pub fn close_with(&self, reason: CloseReason, text: &str) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut end = text.len().min(MAX_REASON);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        // Before the stream leaves the table, so whoever sees it gone finds why.
        *self
            .closed_with
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some((reason, text[..end].to_owned()));
        let tell_peer = {
            let mut state = self.shared.lock();
            let told = state
                .streams
                .get(&self.id)
                .is_some_and(|entry| entry.ended.is_none());
            state.streams.remove(&self.id);
            told
        };
        // Before telling the other side, which on a full link can take as long as the link allows.
        self.shared.notify_all();
        if tell_peer {
            let _ = control(
                self.hold.channel(),
                &Frame::Close {
                    stream: self.id,
                    reason,
                    text: text[..end].to_owned(),
                },
            );
        }
    }

    /// Sends one message. `until` bounds the wait for credit, and `late` is what a wait past it answers. A patient send also waits
    /// out a full link until then for the message's first part, answering [`Failure::Timeout`] past it, where an impatient one
    /// gives the message back at once.
    fn send_by(
        &self,
        message: &[u8],
        until: Wait,
        late: Failure,
        patient: bool,
    ) -> Result<(), Failure> {
        if message.is_empty() || message.len() > self.shared.limits.max_message {
            return Err(Failure::Protocol);
        }
        let mut state = self.shared.lock();
        loop {
            let entry = state.streams.get_mut(&self.id).ok_or(Failure::Protocol)?;
            if let Some(end) = &entry.ended {
                return Err(end.failure().unwrap_or(Failure::PathLost));
            }
            if entry.finished {
                return Err(Failure::Protocol);
            }
            if entry.credit > 0 {
                entry.credit -= i64::try_from(message.len()).unwrap_or(i64::MAX);
                break;
            }
            // A mux that has stopped reads nothing more, so no credit can come.
            if self.shared.stop.load(Ordering::SeqCst) {
                return Err(late);
            }
            state = match until {
                Wait::Now => return Err(late),
                Wait::Until(until) => wait(&self.shared.changed, state, Some(until)).ok_or(late)?,
                Wait::Ever => wait(&self.shared.changed, state, None).ok_or(late)?,
            };
        }
        drop(state);
        let channel = self.hold.channel();
        let max_frame = self.shared.limits.max_frame.max(1);
        let mut parts = message.chunks(max_frame).peekable();
        let mut first = true;
        while let Some(part) = parts.next() {
            let kind = if parts.peek().is_some() { MORE } else { DATA };
            let frame = part_frame(kind, self.id, part);
            // Only the first part can be taken back. Once a message has begun, the link has to take the rest or be lost.
            let sent = match (first, patient) {
                (true, false) => channel.send(&frame),
                (true, true) => self.offer(&frame, until),
                (false, _) => send_within(channel, &frame, PART_WAIT),
            };
            if let Err(failure) = sent {
                if first && let Some(entry) = self.shared.lock().streams.get_mut(&self.id) {
                    // Not sent, so a caller who tries again is not charged twice.
                    entry.credit = entry
                        .credit
                        .saturating_add(i64::try_from(message.len()).unwrap_or(i64::MAX));
                }
                if !first {
                    self.shared.lost(failure);
                }
                return Err(failure);
            }
            first = false;
        }
        Ok(())
    }

    /// Sends a message's first frame with the channel's own wait for room, and offers it again until `until`:
    /// [`Failure::Timeout`] past it, the frame not sent. The stream's end or the mux's ends the wait too.
    fn offer(&self, frame: &[u8], until: Wait) -> Result<(), Failure> {
        let channel = self.hold.channel();
        loop {
            let left = match until {
                Wait::Now => Duration::ZERO,
                Wait::Until(until) => until.saturating_duration_since(Instant::now()),
                Wait::Ever => POLL,
            };
            match channel.send_timeout(frame, Some(left.min(POLL))) {
                Err(Failure::NoProgress | Failure::Timeout) if !left.is_zero() => {}
                Err(Failure::NoProgress) => return Err(Failure::Timeout),
                other => return other,
            }
            {
                let state = self.shared.lock();
                let entry = state.streams.get(&self.id).ok_or(Failure::Protocol)?;
                if let Some(end) = &entry.ended {
                    return Err(end.failure().unwrap_or(Failure::PathLost));
                }
                if self.shared.stop.load(Ordering::SeqCst) {
                    return Err(Failure::Timeout);
                }
            }
            // A channel without a wait of its own answers at once; this is its wait.
            thread::sleep(Duration::from_millis(1));
        }
    }
}

/// How long a send waits for credit.
#[derive(Clone, Copy)]
enum Wait {
    Now,
    Until(Instant),
    Ever,
}

/// A `data` or `more` frame carrying `part`, built in one copy.
fn part_frame(kind: u8, stream: u32, part: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(HEADER + part.len());
    frame.push(kind);
    frame.extend_from_slice(&stream.to_le_bytes());
    frame.extend_from_slice(part);
    frame
}

impl<C: Channel> Channel for Stream<'_, C> {
    fn send(&self, message: &[u8]) -> Result<(), Failure> {
        let until = Instant::now() + self.shared.limits.send_wait;
        self.send_by(message, Wait::Until(until), Failure::NoProgress, false)
    }

    /// Waits up to `timeout` for credit, and for room on the link for the message's first part, rather than answering
    /// [`Failure::NoProgress`] after [`Limits::send_wait`]; `None` waits for as long as the stream lives.
    ///
    /// # Errors
    ///
    /// [`Failure::Timeout`] when there was no room in time, the message not sent and nothing charged; otherwise as `send`.
    fn send_timeout(&self, message: &[u8], timeout: Option<Duration>) -> Result<(), Failure> {
        let until = timeout.map_or(Wait::Ever, |limit| Wait::Until(Instant::now() + limit));
        self.send_by(message, until, Failure::Timeout, true)
    }

    fn receive(&self, timeout: Option<Duration>) -> Result<Option<Vec<u8>>, Failure> {
        let until = timeout.map(|limit| Instant::now() + limit);
        let mut state = self.shared.lock();
        loop {
            let entry = state.streams.get_mut(&self.id).ok_or(Failure::Protocol)?;
            if let Some(message) = entry.incoming.pop_front() {
                entry.held = entry.held.saturating_sub(message.len());
                let owed = entry.read(message.len());
                drop(state);
                // A link that has gone reports that on the next call.
                if let Some(bytes) = owed {
                    let _ = control(
                        self.hold.channel(),
                        &Frame::Credit {
                            stream: self.id,
                            bytes,
                        },
                    );
                }
                return Ok(Some(message));
            }
            if let Some(end) = &entry.ended {
                return end.failure().map_or(Ok(None), Err);
            }
            if entry.peer_finished {
                return Ok(None);
            }
            let Some(since) = entry.owed_since else {
                state = wait(&self.shared.changed, state, until).ok_or(Failure::Timeout)?;
                continue;
            };
            let now = Instant::now();
            let due = since + CREDIT_GRACE;
            if now >= due {
                let bytes = entry.give_back();
                drop(state);
                let _ = control(
                    self.hold.channel(),
                    &Frame::Credit {
                        stream: self.id,
                        bytes,
                    },
                );
                state = self.shared.lock();
                continue;
            }
            if until.is_some_and(|until| until <= now) {
                return Err(Failure::Timeout);
            }
            let next = until.map_or(due, |until| until.min(due));
            // Past `next` already: look again, and the checks above decide.
            state =
                wait(&self.shared.changed, state, Some(next)).unwrap_or_else(|| self.shared.lock());
        }
    }

    fn close(&self) {
        self.close_with(CloseReason::Done, "");
    }
}

impl<C: Channel> Drop for Stream<'_, C> {
    fn drop(&mut self) {
        Channel::close(self);
    }
}
