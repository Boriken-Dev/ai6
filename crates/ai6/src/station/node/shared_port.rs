//! The node on the Station's own ports: a Bohío link told apart by its first byte.
//!
//! A Bohío socket frames every message with a four-byte big-endian length, and its first message
//! (the proof, or the pairing marker) is held to one proof-sized message, so its first byte is
//! `0x00`. A TLS handshake starts with `0x16` and an HTTP request with an ASCII letter. A listener
//! of the Station peeks that one byte inside its handshake wait and acts on it ([`Arrival`]); no
//! port is opened for the node.

use std::collections::BTreeMap;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bohio::node::Node;
use bohio_client::link::Settings;
use coqui_transport::Channel as _;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

/// How long a refusal to serve a Bohío link is logged once.
const NOTE_EVERY: Duration = Duration::from_secs(60);

/// What a connection to a Station's port is, by its first byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    /// A Bohío socket: `0x00`.
    Bohio,
    /// A TLS handshake: `0x16`.
    Tls,
    /// An HTTP request: an ASCII letter.
    Http,
    /// Any other byte, no byte within the wait, or a connection closed before one.
    Other,
}

impl Arrival {
    /// What a connection whose first byte is `byte` is.
    #[must_use]
    pub const fn of(byte: u8) -> Self {
        match byte {
            0x00 => Self::Bohio,
            0x16 => Self::Tls,
            b'A'..=b'Z' | b'a'..=b'z' => Self::Http,
            _ => Self::Other,
        }
    }
}

/// Peeks the first byte of `stream` for at most `wait`, leaving it unread.
pub async fn classify(stream: &TcpStream, wait: Duration) -> Arrival {
    let mut first = [0_u8; 1];
    match timeout(wait, stream.peek(&mut first)).await {
        Ok(Ok(1)) => Arrival::of(first[0]),
        _ => Arrival::Other,
    }
}

struct Serving {
    node: Arc<Node>,
    settings: Settings,
}

struct Inner {
    serving: Option<Serving>,
    noted: Mutex<Option<Instant>>,
}

/// Where a Bohío socket that arrived on a Station's port goes: to the node this process serves, or
/// nowhere (it is closed, and logged at most once a minute).
#[derive(Clone)]
pub struct Handoff(Arc<Inner>);

impl std::fmt::Debug for Handoff {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Handoff")
            .field("serving", &self.serving())
            .finish()
    }
}

impl PartialEq for Handoff {
    /// Two handoffs are equal when they are the same one.
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Handoff {}

impl Default for Handoff {
    fn default() -> Self {
        Self::none()
    }
}

impl Handoff {
    /// No node is served in this process.
    #[must_use]
    pub fn none() -> Self {
        Self(Arc::new(Inner {
            serving: None,
            noted: Mutex::new(None),
        }))
    }

    /// The node this process serves takes the sockets, framed by `settings`.
    #[must_use]
    pub fn to(node: Arc<Node>, settings: Settings) -> Self {
        Self(Arc::new(Inner {
            serving: Some(Serving { node, settings }),
            noted: Mutex::new(None),
        }))
    }

    /// Whether a node of this process takes the sockets.
    #[must_use]
    pub fn serving(&self) -> bool {
        self.0.serving.is_some()
    }

    /// Gives `stream` to the node on a blocking thread, or closes it when there is no node here.
    /// The node's own `[link] max_connections`, `max_unproven_per_source` and `max_links_per_peer`
    /// refuse a socket past them at once.
    pub fn take(&self, stream: TcpStream) {
        let Some(serving) = &self.0.serving else {
            self.refuse();
            return;
        };
        let source = stream.peer_addr().ok();
        let node = Arc::clone(&serving.node);
        let settings = serving.settings;
        let stream = match stream.into_std().and_then(|stream| {
            stream.set_nonblocking(false)?;
            // A link's frames are small and answered: none waits to be joined with the next.
            stream.set_nodelay(true)?;
            Ok(stream)
        }) {
            Ok(stream) => stream,
            Err(error) => {
                tracing::info!(%error, "a Bohío link could not be handed to the node");
                return;
            }
        };
        tokio::task::spawn_blocking(
            move || match bohio_client::link::stream(stream, &settings) {
                Ok(channel) => {
                    node.serve_channel(&channel, source);
                    channel.close();
                }
                Err(error) => tracing::info!(%error, "a Bohío link could not be set up"),
            },
        );
    }

    fn refuse(&self) {
        let mut noted = self.0.noted.lock().unwrap_or_else(PoisonError::into_inner);
        if noted.is_none_or(|at| at.elapsed() >= NOTE_EVERY) {
            *noted = Some(Instant::now());
            tracing::warn!(
                "a Bohío link reached this Station's port and was closed: this process serves no node \
                 (set `[station.node] in_process = true`; a separate `ai6 theater serve` takes no \
                 connection accepted here, so reach it through the gateway)"
            );
        }
    }
}

/// The connections that have not sent a byte yet, by arrival. Dropping one's sender closes it.
struct Silent {
    room: usize,
    waiting: Mutex<BTreeMap<u64, oneshot::Sender<()>>>,
}

impl Silent {
    fn waiting(&self) -> std::sync::MutexGuard<'_, BTreeMap<u64, oneshot::Sender<()>>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts the connection `id` as silent, and closes the oldest past the room: a client that
    /// speaks at once is never kept out by those that do not.
    fn admit(&self, id: u64) -> oneshot::Receiver<()> {
        let (hold, closed) = oneshot::channel();
        let mut waiting = self.waiting();
        while waiting.len() >= self.room.max(1) {
            waiting.pop_first();
        }
        waiting.insert(id, hold);
        closed
    }
}

/// The API listener: connections wait for their first byte off the accept path, at most so many at
/// a time, a Bohío socket goes to the node, a byte that is none of the three is closed, and the
/// rest reach the HTTP server as they always did.
pub struct Shared {
    arrivals: mpsc::Receiver<(TcpStream, SocketAddr)>,
    local: io::Result<SocketAddr>,
}

impl Shared {
    /// Serves `listener`'s connections, telling each by its first byte within `wait`. Past `room`
    /// connections that have sent none, the one that has waited longest is closed.
    #[must_use]
    pub fn new(listener: TcpListener, handoff: Handoff, wait: Duration, room: usize) -> Self {
        let local = listener.local_addr();
        let (send, arrivals) = mpsc::channel(64);
        let silent = Arc::new(Silent {
            room,
            waiting: Mutex::default(),
        });
        tokio::spawn(async move {
            for id in 0_u64.. {
                let (stream, address) = tokio::select! {
                    () = send.closed() => return,
                    accepted = listener.accept() => match accepted {
                        Ok(accepted) => accepted,
                        Err(error) => {
                            tracing::warn!(%error, "the API listener could not accept");
                            tokio::time::sleep(Duration::from_millis(200)).await;
                            continue;
                        }
                    },
                };
                let (send, handoff) = (send.clone(), handoff.clone());
                let (silent, closed) = (Arc::clone(&silent), silent.admit(id));
                tokio::spawn(async move {
                    let arrival = tokio::select! {
                        biased;
                        arrival = classify(&stream, wait) => arrival,
                        _ = closed => Arrival::Other,
                    };
                    silent.waiting().remove(&id);
                    match arrival {
                        Arrival::Bohio => handoff.take(stream),
                        Arrival::Http | Arrival::Tls => {
                            let _ = send.send((stream, address)).await;
                        }
                        Arrival::Other => {}
                    }
                });
            }
        });
        Self { arrivals, local }
    }
}

impl axum::serve::Listener for Shared {
    type Io = TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.arrivals.recv().await {
            Some(arrival) => arrival,
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        match &self.local {
            Ok(address) => Ok(*address),
            Err(error) => Err(io::Error::new(error.kind(), error.to_string())),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
