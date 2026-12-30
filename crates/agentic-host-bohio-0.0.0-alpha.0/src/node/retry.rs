// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A stream the link or the node had no room for. Two refusals say so and nothing else does: the link's own limit on
//! the streams it holds (`Failure::NoProgress` from the open) and the node's refusal "over a limit" (`[link]
//! max_pending_opens`, `max_streams`, `max_per_protocol` or `max_opens_per_minute`), which the stream reports as a
//! refusal of its grant but whose cause says otherwise. Those are tried again for `open_retry`; every other error,
//! a refusal for a grant included, is final at once.
//!
//! A program may already run once the stream is open, so a retry must never follow an open that worked: `NoProgress`
//! after one means the node did not answer, not that there was no room, and is told so and not tried again. Only the
//! node's "over a limit" refusal, which comes before anything runs, is asked for again after an open that worked.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use agentic_host::files::{failure, word};
use agentic_host::guatiao::Status;
use agentic_host::guatiao::library::ProviderError;
use bohio_client::connect::Cause;
use bohio_client::{Error, Open, OpenOptions};
use cabuya::mux::LinkStream;
use coqui_transport::Failure;

use crate::node::error::provider_error;

/// An `Open` that keeps why the last stream it opened ended, beside the stream the caller holds.
pub(crate) struct Watching<'a> {
    link: &'a dyn Open,
    cause: Mutex<Cause>,
    /// Whether the link opened a stream in this attempt.
    opened: AtomicBool,
}

impl Watching<'_> {
    /// Whether `error` is a refusal for want of room, which the same call may not meet a moment later.
    fn no_room(&self, error: &Error) -> bool {
        match error {
            Error::Transport(Failure::NoProgress) => !self.opened.load(Ordering::SeqCst),
            Error::Transport(Failure::Permission) => self
                .cause
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .over_a_limit(),
            _ => false,
        }
    }
}

impl Open for Watching<'_> {
    fn open(&self, protocol: &str, metadata: &[u8]) -> Result<Box<dyn LinkStream>, Error> {
        let (stream, cause) = self.link.open_cause(protocol, metadata)?;
        *self.cause.lock().unwrap_or_else(PoisonError::into_inner) = cause;
        self.opened.store(true, Ordering::SeqCst);
        Ok(stream)
    }

    fn open_with(
        &self,
        protocol: &str,
        metadata: &[u8],
        options: &OpenOptions,
    ) -> Result<Box<dyn LinkStream>, Error> {
        let stream = self.link.open_with(protocol, metadata, options)?;
        self.opened.store(true, Ordering::SeqCst);
        Ok(stream)
    }

    fn bulk_window(&self) -> Option<u32> {
        self.link.bulk_window()
    }

    fn is_up(&self) -> bool {
        self.link.is_up()
    }

    fn open_cause(
        &self,
        protocol: &str,
        metadata: &[u8],
    ) -> Result<(Box<dyn LinkStream>, Cause), Error> {
        let (stream, cause) = self.link.open_cause(protocol, metadata)?;
        *self.cause.lock().unwrap_or_else(PoisonError::into_inner) = cause.clone();
        self.opened.store(true, Ordering::SeqCst);
        Ok((stream, cause))
    }

    fn relink_wait(&self) -> Option<Duration> {
        self.link.relink_wait()
    }

    fn files_source(&self) -> Option<&str> {
        self.link.files_source()
    }
}

/// The error of a call that found no room for its stream for as long as it was tried.
pub(crate) fn no_room(tried: Duration) -> ProviderError {
    ProviderError::new(
        Status::GUATIAO_ERR_BUSY,
        &format!(
            "{}: the node has no room for another stream: the link holds as many as it allows, or the node is over a limit \
             on streams opened at once or in a minute; tried again for {tried:?}",
            word::IO
        ),
    )
}

/// The error of a call whose stream was open when the link stopped making progress: nothing says whether the node ran it.
pub(crate) fn no_answer() -> ProviderError {
    failure(
        word::IO,
        "the node did not answer: the link made no progress after the stream was open",
    )
}

/// Runs `attempt` on `link`, again while the refusal is for want of room and `wait` has not passed, with a pause that
/// doubles from 50 ms to 1 s and is moved by up to half of itself. `make_room` runs before each pause. Zero `wait` tries
/// once.
pub(crate) fn retried<T>(
    link: &dyn Open,
    wait: Duration,
    make_room: impl Fn(),
    mut attempt: impl FnMut(&Watching<'_>) -> Result<T, Error>,
) -> Result<T, ProviderError> {
    let began = Instant::now();
    let mut pause = Duration::from_millis(50);
    loop {
        let watching = Watching {
            link,
            cause: Mutex::new(Cause::unknown()),
            opened: AtomicBool::new(false),
        };
        match attempt(&watching) {
            Ok(done) => return Ok(done),
            Err(error) if watching.no_room(&error) => {
                let moved = pause + pause.mul_f64(jitter() / 2.0);
                if began.elapsed() + moved > wait {
                    return Err(no_room(began.elapsed()));
                }
                make_room();
                thread::sleep(moved);
                pause = (pause * 2).min(Duration::from_secs(1));
            }
            Err(error) => return Err(provider_error(&error)),
        }
    }
}

/// A number in `0..1` that differs between callers that ask at the same moment.
fn jitter() -> f64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.subsec_nanos());
    let mixed = (nanos ^ (nanos >> 7)).wrapping_mul(2_654_435_761);
    f64::from(mixed % 1000) / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A link that opens nothing: the attempts below only say what they would have been refused with.
    struct Nothing;

    impl Open for Nothing {
        fn open(&self, _: &str, _: &[u8]) -> Result<Box<dyn LinkStream>, Error> {
            Err(Error::Closed)
        }
    }

    #[test]
    fn a_link_with_no_room_is_asked_again_and_any_other_refusal_is_final() {
        let tries = Cell::new(0);
        let done = retried(
            &Nothing,
            Duration::from_secs(5),
            || {},
            |_| {
                tries.set(tries.get() + 1);
                if tries.get() < 4 {
                    Err(Error::Transport(Failure::NoProgress))
                } else {
                    Ok(tries.get())
                }
            },
        );
        assert_eq!(done.expect("room at last"), 4);

        // A refusal for a grant carries no cause that says "over a limit": it is told at once, as denied.
        let tries = Cell::new(0);
        let denied = retried(
            &Nothing,
            Duration::from_secs(5),
            || {},
            |_| -> Result<(), Error> {
                tries.set(tries.get() + 1);
                Err(Error::Transport(Failure::Permission))
            },
        )
        .expect_err("a refusal");
        assert_eq!(tries.get(), 1);
        assert!(denied.message().contains("grant"), "{}", denied.message());

        // A lost link is not a lack of room.
        let tries = Cell::new(0);
        let lost = retried(
            &Nothing,
            Duration::from_secs(5),
            || {},
            |_| -> Result<(), Error> {
                tries.set(tries.get() + 1);
                Err(Error::Closed)
            },
        )
        .expect_err("a lost link");
        assert_eq!(tries.get(), 1);
        assert!(lost.message().contains("down"), "{}", lost.message());
    }

    #[test]
    fn no_progress_after_an_open_that_worked_is_not_tried_again_and_says_the_node_did_not_answer() {
        let tries = Cell::new(0);
        let error = retried(
            &Nothing,
            Duration::from_secs(5),
            || {},
            |link| -> Result<(), Error> {
                tries.set(tries.get() + 1);
                // The stream was open: the program may be running.
                link.opened.store(true, Ordering::SeqCst);
                Err(Error::Transport(Failure::NoProgress))
            },
        )
        .expect_err("no answer");
        assert_eq!(tries.get(), 1);
        // Nobody knows whether the program ran, so it is not the BUSY that says nothing did.
        assert_ne!(error.status, Status::GUATIAO_ERR_BUSY);
        assert!(
            error.message().contains("did not answer"),
            "{}",
            error.message()
        );
        assert!(!error.message().contains("no room"), "{}", error.message());
    }

    #[test]
    fn a_wait_that_passes_ends_in_a_busy_that_says_why_and_zero_tries_once() {
        let tries = Cell::new(0);
        let started = Instant::now();
        let busy = retried(
            &Nothing,
            Duration::from_millis(300),
            || {},
            |_| -> Result<(), Error> {
                tries.set(tries.get() + 1);
                Err(Error::Transport(Failure::NoProgress))
            },
        )
        .expect_err("no room");
        assert!(tries.get() > 1, "tried again");
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(busy.status, Status::GUATIAO_ERR_BUSY);
        assert!(busy.message().contains("no room"), "{}", busy.message());

        let tries = Cell::new(0);
        let _ = retried(
            &Nothing,
            Duration::ZERO,
            || {},
            |_| -> Result<(), Error> {
                tries.set(tries.get() + 1);
                Err(Error::Transport(Failure::NoProgress))
            },
        );
        assert_eq!(tries.get(), 1);
    }
}
