//! The older side of a link: what a Station, a node, an `ai6ctl`, a browser tab or a gateway that
//! has not been replaced yet does with what the cabuya AI6 is built with sends, and the other way
//! round: its proof and the records after it ([`Proven`]), and its mux ([`older`]).

#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use cabuya::auth::{self as today, Proof};
use cabuya::mux::Side;
use coqui_peer::PeerId;
use coqui_transport::frame::LengthPrefix;
use coqui_transport::{
    Capabilities, Channel, Failure, StreamChannel, StreamChannelBuilder, memory,
};

#[rustfmt::skip]
#[allow(warnings, clippy::all, clippy::pedantic)]
mod mux_0596853f;

#[rustfmt::skip]
#[allow(warnings, clippy::all, clippy::pedantic)]
mod auth_0596853f;

use auth_0596853f as old_auth;
use mux_0596853f as old;
use old::{CloseReason, Limits, LinkState, Mux, Stream, StreamEnd};

/// How often a stream or a link that carries nothing looks whether the other half has ended.
const LOOK: Duration = Duration::from_millis(20);
/// How long a message waits for room on the other half.
const ROOM: Duration = Duration::from_secs(10);

/// Why the older proof failed, as its cabuya says it.
#[derive(Debug)]
pub enum Error {
    Channel(Failure),
    Proof(String),
    Identity(String),
    OtherMethod {
        peer: old_auth::Method,
        ours: old_auth::Method,
    },
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        Self::Channel(failure)
    }
}

/// A link whose peer proved its key: by the cabuya AI6 is built with, or by the older one, which then
/// also seals and opens every record.
pub enum Proven<'a, C: Channel> {
    Today(today::Sealed<'a, C>),
    Older(old_auth::Sealed<'a, C>),
}

/// `proof` as the older cabuya runs it.
fn older_proof(proof: &Proof) -> old_auth::Proof {
    match proof.clone() {
        Proof::WebCrypto(method) => method.into(),
        Proof::Noise(method) => method.into(),
        other => panic!("the older side has no {} proof", other.method()),
    }
}

impl<'a, C: Channel> Proven<'a, C> {
    /// Proves on `channel` as `side`, `older` or not, and answers the peer's id with the sealed link.
    pub fn prove(
        older: bool,
        side: Side,
        proof: &Proof,
        channel: &'a C,
        limit: Duration,
        record: usize,
    ) -> Result<(PeerId, Self), String> {
        if older {
            let (peer, session) = older_session(side, proof, channel, limit, record)?;
            let sealed = old_auth::Sealed::new(channel, session);
            return Ok((peer, Self::Older(sealed)));
        }
        let proven = match side {
            Side::Dialed => today::prove_out(proof, channel, limit, record),
            Side::Answered => today::prove(proof, channel, limit, record),
        }
        .map_err(|error| error.to_string())?;
        let sealed = today::Sealed::new(channel, proven.session);
        Ok((proven.peer, Self::Today(sealed)))
    }

    /// Ends the link once `allowed` answers `false`, asked `every` so often.
    pub fn with_check(
        self,
        allowed: impl Fn() -> bool + Send + Sync + 'a,
        every: Duration,
    ) -> Self {
        match self {
            Self::Today(sealed) => Self::Today(sealed.with_check(allowed).with_check_every(every)),
            Self::Older(sealed) => Self::Older(sealed.with_check(allowed).with_check_every(every)),
        }
    }
}

impl<C: Channel + 'static> Proven<'static, C> {
    /// As [`prove`](Proven::prove) for the side that dials, keeping `channel` with the link.
    pub fn dial_owning(
        older: bool,
        proof: &Proof,
        channel: C,
        limit: Duration,
        record: usize,
    ) -> Result<Self, String> {
        if older {
            let (_, session) = older_session(Side::Dialed, proof, &channel, limit, record)?;
            return Ok(Self::Older(old_auth::Sealed::owning(channel, session)));
        }
        let proven =
            today::prove_out(proof, &channel, limit, record).map_err(|error| error.to_string())?;
        Ok(Self::Today(today::Sealed::owning(channel, proven.session)))
    }
}

fn older_session<C: Channel>(
    side: Side,
    proof: &Proof,
    channel: &C,
    limit: Duration,
    record: usize,
) -> Result<(PeerId, old_auth::Session), String> {
    let proof = older_proof(proof);
    match side {
        Side::Dialed => old_auth::prove_out(&proof, channel, limit, record),
        Side::Answered => old_auth::prove(&proof, channel, limit, record),
    }
    .map(|proven| (proven.peer, proven.session))
    .map_err(|error| format!("{error:?}"))
}

/// The one of the two that is there, as a channel.
macro_rules! either {
    ($link:expr, $sealed:ident => $call:expr) => {
        match $link {
            Proven::Today($sealed) => $call,
            Proven::Older($sealed) => $call,
        }
    };
}

impl<C: Channel> Channel for Proven<'_, C> {
    fn send(&self, message: &[u8]) -> Result<(), Failure> {
        either!(self, sealed => sealed.send(message))
    }

    fn send_timeout(&self, message: &[u8], timeout: Option<Duration>) -> Result<(), Failure> {
        either!(self, sealed => sealed.send_timeout(message, timeout))
    }

    fn receive(&self, timeout: Option<Duration>) -> Result<Option<Vec<u8>>, Failure> {
        either!(self, sealed => sealed.receive(timeout))
    }

    fn close(&self) {
        either!(self, sealed => sealed.close());
    }

    fn wake(&self) {
        either!(self, sealed => sealed.wake());
    }

    fn unwake(&self) {
        either!(self, sealed => sealed.unwake());
    }

    fn can_wake(&self) -> bool {
        either!(self, sealed => sealed.can_wake())
    }

    fn set_max_message(&self, bytes: usize) {
        either!(self, sealed => sealed.set_max_message(bytes));
    }

    fn capabilities(&self) -> Capabilities {
        either!(self, sealed => sealed.capabilities())
    }
}

/// Runs `body` as the older side of `link`, whose other end AI6 holds: every stream passes through
/// the older mux, on `link` as `side` and on the channel `body` gets as the opposite, so `body` may
/// use any mux.
///
/// Answers what `body` does, and how many streams went through.
pub fn older<C: Channel, R>(
    link: &C,
    side: Side,
    body: impl FnOnce(&StreamChannel) -> R,
) -> (R, usize) {
    let (near, far) = pipe();
    let (toward_link, toward_body) = match side {
        Side::Dialed => (old::Side::Dialed, old::Side::Answered),
        Side::Answered => (old::Side::Answered, old::Side::Dialed),
    };
    let carried = AtomicUsize::new(0);
    let result = thread::scope(|scope| {
        let (far, count) = (&far, &carried);
        scope.spawn(move || {
            // Also when a carrier panics, so that `body` is not left waiting.
            let _far = CloseOnDrop(far);
            Mux::run(link, toward_link, Limits::default(), None, |outer| {
                Mux::run(far, toward_body, Limits::default(), None, |inner| {
                    thread::scope(|scope| {
                        scope.spawn(|| carry(inner, outer, count));
                        carry(outer, inner, count);
                    });
                });
            });
        });
        let _near = CloseOnDrop(&near);
        body(&near)
    });
    (result, carried.into_inner())
}

/// Whether the older mux still holds its link `within` after the other side sent `frame` on it.
pub fn survives(frame: &[u8], within: Duration) -> bool {
    let (near, far) = pipe();
    Mux::run(&near, old::Side::Answered, Limits::default(), None, |mux| {
        far.send(frame).unwrap();
        let until = Instant::now() + within;
        while Instant::now() < until && matches!(mux.link_state(), LinkState::Up) {
            thread::sleep(LOOK);
        }
        matches!(mux.link_state(), LinkState::Up)
    })
}

struct CloseOnDrop<'a>(&'a StreamChannel);

impl Drop for CloseOnDrop<'_> {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Two ends of a channel in memory.
pub fn pipe() -> (StreamChannel, StreamChannel) {
    let (one, other) = memory::pipe(1 << 20);
    let build = |stream| {
        StreamChannelBuilder::new()
            .codec(LengthPrefix::u32_le())
            .max_message(1 << 20)
            .stream(stream)
            .build()
            .unwrap()
    };
    (build(one), build(other))
}

/// Opens on `to` each stream the peer opens on `from`, until either link ends.
fn carry<A: Channel, B: Channel>(from: &Mux<'_, A>, to: &Mux<'_, B>, carried: &AtomicUsize) {
    thread::scope(|scope| {
        while matches!(to.link_state(), LinkState::Up) {
            let incoming = match from.accept(Some(LOOK)) {
                Ok(Some(incoming)) => incoming,
                Err(Failure::Timeout) => continue,
                Ok(None) | Err(_) => break,
            };
            let Ok(opened) = to.open_with(&incoming.protocol, &incoming.metadata) else {
                continue;
            };
            carried.fetch_add(1, Ordering::SeqCst);
            scope.spawn(move || {
                let accepted = incoming.stream;
                thread::scope(|scope| {
                    scope.spawn(|| pump(&accepted, &opened));
                    pump(&opened, &accepted);
                });
            });
        }
    });
}

/// Passes on what arrives on `from`, and then how it ended. The end of `to` is the other
/// direction's to pass on.
fn pump<A: Channel, B: Channel>(from: &Stream<'_, A>, to: &Stream<'_, B>) {
    loop {
        match from.receive(Some(LOOK)) {
            Ok(Some(message)) => {
                if let Err(failure) = to.send_timeout(&message, Some(ROOM)) {
                    assert!(to.end().is_some(), "a message was not taken: {failure}");
                    return;
                }
            }
            Err(Failure::Timeout) if to.end().is_none() => {}
            Err(Failure::Timeout) => return,
            Ok(None) | Err(_) => break,
        }
    }
    if from.end().is_none() {
        let _ = to.finish();
    }
    let end = loop {
        if let Some(end) = from.end() {
            break end;
        }
        // A stream closed on this side knows no end, and `to` is why it was closed.
        if to.end().is_some() {
            return;
        }
        thread::sleep(LOOK);
    };
    match end {
        StreamEnd::PeerClosed => to.close_with(CloseReason::Done, ""),
        StreamEnd::Refused(why) => to.close_with(CloseReason::Refused, &why),
        StreamEnd::Superseded(why) => to.close_with(CloseReason::Superseded, &why),
        StreamEnd::Revoked(why) => to.close_with(CloseReason::Revoked, &why),
        StreamEnd::Broken => to.close_with(CloseReason::Broken, ""),
        // The link that is left ends too, and says so to the other side.
        StreamEnd::LinkLost(_) => {}
    }
}
