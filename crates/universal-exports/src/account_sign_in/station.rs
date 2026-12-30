//! The Station's side of a sign-in: the gateway its link is at hands it over and carries both ways.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use ai6::wire::link::{decode, encode};
use ai6::wire::sign_in::{SIGN_IN, SignInState, SignInWord};
use cabuya::mux::Mux;
use coqui_transport_web::Channel;
use tokio::runtime::Handle;

use super::held::{Held, LOST, Shelf};
use super::rights::judge;
use crate::relay::Sealed;
use crate::{ApiError, Gateway};

/// The kinds of mail in the post [`post`] names.
pub(crate) const KINDS: &[&str] = &["login_moved", "sign_in_start", "sign_in_word"];

/// Where what concerns the accounts of `station` is mailed, for the gateway its link is at.
pub(crate) fn post(station: &str) -> String {
    format!("accounts:{station}")
}

/// What reaches a sign-in under way from this side of the link.
pub(crate) enum Said {
    /// The person said it.
    Word(SignInWord),
    /// The Station's end of the stream is over.
    Ended,
    /// The link is.
    Stop,
}

/// Hands the sign-in `id` to the Station on `mux` and carries it to its end.
pub(crate) fn hold<C: Channel>(
    mux: &Mux<'_, C>,
    gateway: &Gateway,
    runtime: &Handle,
    id: &str,
    order: &Sealed,
    (tell, said): (Sender<Said>, Receiver<Said>),
) {
    let Some(shelf) = Shelf::of(gateway) else {
        return;
    };
    let held = match shelf.take_up(id) {
        Ok(Some(held)) => held,
        Ok(None) => return,
        Err(error) => {
            tracing::warn!("an account sign-in was not taken up: {error}");
            return;
        }
    };
    let opened = mux
        .open(SIGN_IN)
        .ok()
        .filter(|stream| stream.send(order.bytes()).is_ok());
    if let Some(stream) = opened {
        std::thread::scope(|scope| {
            scope.spawn(|| {
                shown(&shelf, id, || stream.receive(None).ok().flatten());
                let _ = tell.send(Said::Ended);
            });
            words(gateway, runtime, &held, &said, |word| {
                encode(word).is_ok_and(|bytes| stream.send(&bytes).is_ok())
            });
            // The Station ends what it runs when the stream does.
            stream.close();
        });
    }
    // Nothing when the Station said how it ended.
    if let Err(error) = shelf.fail(id, LOST) {
        tracing::warn!("the end of an account sign-in was not written: {error}");
    }
    let kept = gateway.config.unex().account_sign_ins.kept.0;
    let id = id.to_owned();
    runtime.spawn(async move {
        tokio::time::sleep(kept).await;
        // One that is left is cleared by whoever lists them next.
        let _ = tokio::task::spawn_blocking(move || shelf.remove(&id)).await;
    });
}

/// Writes down what the Station shows of `id`, until it ends or there is no more.
fn shown(shelf: &Shelf, id: &str, mut next: impl FnMut() -> Option<Vec<u8>>) {
    while let Some(bytes) = next() {
        let Some(state) = decode::<SignInState>(&bytes).filter(|state| state.id == id) else {
            continue;
        };
        if let Err(error) = shelf.show(&state) {
            // The next change is written whole; the last one's reader says it was lost.
            tracing::warn!("how an account sign-in stands was not written: {error}");
        }
        if state.ended() {
            return;
        }
    }
}

/// Passes on what the person says, ends the sign-in when they have been away too long or no longer hold what it takes,
/// and returns when it is over.
fn words(
    gateway: &Gateway,
    runtime: &Handle,
    held: &Held,
    said: &Receiver<Said>,
    send: impl Fn(&SignInWord) -> bool,
) {
    let limits = gateway.config.unex();
    let (away, recheck) = (
        limits.account_sign_ins.away.get(),
        limits.attach.recheck_every.0.max(Duration::from_millis(50)),
    );
    let mut there = Instant::now();
    let mut checked = Instant::now();
    let mut ended_by_us = false;
    loop {
        let look = recheck.saturating_sub(checked.elapsed());
        let left = away
            .filter(|_| !ended_by_us)
            .map_or(look, |away| look.min(away.saturating_sub(there.elapsed())));
        match said.recv_timeout(left) {
            Ok(Said::Word(SignInWord::Here)) => there = Instant::now(),
            Ok(Said::Word(word)) => {
                there = Instant::now();
                if !send(&word) {
                    return;
                }
            }
            Ok(Said::Ended | Said::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                if ended_by_us {
                    checked = Instant::now();
                    continue;
                }
                let word = if away.is_some_and(|away| there.elapsed() >= away) {
                    Some(SignInWord::Away {
                        seconds: there.elapsed().as_secs(),
                    })
                } else {
                    checked = Instant::now();
                    lost_right(gateway, runtime, held).then_some(SignInWord::Cancel)
                };
                if let Some(word) = word {
                    ended_by_us = true;
                    if !send(&word) {
                        return;
                    }
                }
            }
        }
    }
}

/// Whether its person no longer holds what the sign-in takes. What cannot be asked now is asked again.
fn lost_right(gateway: &Gateway, runtime: &Handle, held: &Held) -> bool {
    let (gateway, by, rights) = (gateway.clone(), held.by.clone(), held.rights.clone());
    let holds = crate::station_link::on_runtime(runtime, async move {
        let person = crate::identity::person_by_id(&gateway, by).await?;
        judge(&gateway, &person, move |judge| judge.holds(&rights)).await
    });
    match holds {
        Some(Ok(holds)) => !holds,
        Some(Err(ApiError { status, .. })) => status == axum::http::StatusCode::UNAUTHORIZED,
        None => false,
    }
}
