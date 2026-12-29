//! The older side of a link: what a Station, a node, an `ai6ctl`, a browser tab or a gateway that
//! has not been replaced yet does with what the cabuya AI6 is built with sends, and the other way
//! round.

#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use cabuya::mux::Side;
use coqui_transport::frame::LengthPrefix;
use coqui_transport::{Channel, Failure, StreamChannel, StreamChannelBuilder, memory};

#[rustfmt::skip]
#[allow(warnings, clippy::all, clippy::pedantic)]
mod mux_0596853f;

use mux_0596853f as old;
use old::{CloseReason, Limits, LinkState, Mux, Stream, StreamEnd};

/// How often a stream or a link that carries nothing looks whether the other half has ended.
const LOOK: Duration = Duration::from_millis(20);
/// How long a message waits for room on the other half.
const ROOM: Duration = Duration::from_secs(10);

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
