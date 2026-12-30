//! The person's side of a sign-in: `GET /v1/socket/sign-in`, or a `sign-in/1` stream of their link.
//!
//! The first message, within `[unex.attach] hello_timeout`, is a [`SignInHello`]. Every message after it is a
//! [`SignInWord`], and every message back a [`SignInTold`]: the sign-in whole, at each change. A connection that ends
//! leaves the sign-in running, and a [`SignInAsk::Resume`] comes back to it.

use std::time::Duration;

use ai6::Person;
use ai6::wire::link::{decode, encode};
use ai6::wire::sign_in::{SignInAsk, SignInHello, SignInTold, SignInWord};
use axum::extract::State;
use axum::extract::ws::{CloseFrame, Message, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::Response;
use futures_util::{SinkExt as _, StreamExt as _};
use tokio::time::Instant;

use super::held::{Held, Shelf, stream};
use super::rights::judge;
use super::{Refusal, here_every, post, start};
use crate::browser_link::{AppSender, AppSocket, Binding};
use crate::relay::{MailBody, Sealed};
use crate::{ApiError, Gateway, resolve_user};

/// The most one message of a person's connection may hold.
pub(crate) fn message_limit(gateway: &Gateway) -> usize {
    gateway
        .config
        .unex()
        .account_sign_ins
        .message_bytes
        .or_max()
}

/// `GET /v1/socket/sign-in`: a WebSocket of binary messages, as this module says.
pub(crate) async fn socket(State(gateway): State<Gateway>, upgrade: WebSocketUpgrade) -> Response {
    upgrade
        .max_message_size(message_limit(&gateway))
        .on_upgrade(move |socket| converse(AppSocket::websocket(socket), gateway, None))
}

fn close(code: u16, reason: &'static str) -> Message {
    Message::Close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }))
}

async fn tell(sender: &mut AppSender, told: &SignInTold) -> Result<(), ()> {
    let bytes = encode(told).map_err(|_| ())?;
    sender.send(Message::Binary(bytes.into())).await
}

async fn refuse(sender: &mut AppSender, refusal: Refusal) {
    let told = SignInTold::Refused {
        code: refusal.code.to_owned(),
        message: refusal.message,
    };
    let _ = tell(sender, &told).await;
    let _ = sender.send(close(1008, "refused")).await;
}

/// Whoever is at the other end of a connection.
struct Caller<'a> {
    gateway: &'a Gateway,
    binding: Option<&'a Binding>,
    token: String,
}

impl Caller<'_> {
    /// Who the token is now.
    async fn person(&self) -> Result<Person, ApiError> {
        match self.binding {
            Some(binding) => binding.resolve(self.gateway, &self.token).await,
            None => resolve_user(self.gateway, &self.token).await,
        }
    }

    /// Whether they are still the person who started `held` and hold what it takes. An answer the Registry could not
    /// give is no refusal.
    async fn stands(&self, held: &Held) -> Result<(), Refusal> {
        let ended = || {
            Refusal::new(
                "unauthorized",
                "Your sign-in has ended. Sign in again to come back to this one.",
            )
        };
        let person = match self.person().await {
            Ok(person) => person,
            Err(error) if error.status == StatusCode::UNAUTHORIZED => return Err(ended()),
            Err(_) => return Ok(()),
        };
        if person.id != held.by {
            return Err(ended());
        }
        let rights = held.rights.clone();
        match judge(self.gateway, &person, move |judge| judge.holds(&rights)).await {
            Ok(false) => Err(Refusal::new(
                "forbidden",
                "You may no longer add accounts to that pool, so the sign-in was ended.",
            )),
            _ => Ok(()),
        }
    }
}

async fn shelved<T: Send + 'static>(
    shelf: &Shelf,
    look: impl FnOnce(&Shelf) -> Result<T, crate::relay::RelayError> + Send + 'static,
) -> Result<T, Refusal> {
    let shelf = shelf.clone();
    tokio::task::spawn_blocking(move || look(&shelf))
        .await
        .map_err(|_| Refusal::unavailable())?
        .map_err(|_| Refusal::unavailable())
}

/// One connection of a person, from its hello to its end or the sign-in's.
pub(crate) async fn converse(socket: AppSocket, gateway: Gateway, binding: Option<&Binding>) {
    let AppSocket {
        mut sender,
        mut receiver,
    } = socket;
    let hello_timeout = gateway.config.unex().attach.hello_timeout.0;
    let hello = tokio::time::timeout(hello_timeout, receiver.next()).await;
    let hello = match hello {
        Ok(Some(Ok(Message::Binary(bytes)))) => decode::<SignInHello>(&bytes),
        _ => None,
    };
    let Some(hello) = hello else {
        let _ = sender.send(close(1008, "say hello first")).await;
        return;
    };
    let caller = Caller {
        gateway: &gateway,
        binding,
        token: hello.token,
    };
    // Listening starts before the sign-in is looked at, so no change of it is missed.
    let mut moved = gateway.account_sign_ins.0.subscribe();
    let found = match caller.person().await {
        Ok(person) => find(&gateway, &person, hello.ask).await,
        Err(error) => Err(error.into()),
    };
    let (id, shelf) = match found {
        Ok(found) => found,
        Err(refusal) => return refuse(&mut sender, refusal).await,
    };
    let Some(relay) = gateway.relay.clone() else {
        return refuse(&mut sender, Refusal::unavailable()).await;
    };
    let mut watch = relay.watch(&stream(&id));
    let limits = gateway.config.unex();
    let here = here_every(limits.account_sign_ins.away.get());
    let every = limits.attach.recheck_every.0;
    let far = || Instant::now() + Duration::from_secs(24 * 60 * 60);
    let mut say_here = here.map_or_else(far, |_| Instant::now());
    let mut check = Instant::now() + every;
    // A Station that does not take the sign-in up writes nothing, so the time it has is looked at.
    let mut look = Instant::now() + limits.account_sign_ins.take_wait.0;
    let mut told = None;
    loop {
        let read = id.clone();
        let held = match shelved(&shelf, move |shelf| shelf.get(&read)).await {
            Ok(Some((held, state))) => {
                let ended = state.ended();
                if told != Some(state.revision) {
                    told = Some(state.revision);
                    if tell(&mut sender, &SignInTold::State(state)).await.is_err() {
                        return;
                    }
                }
                if ended {
                    let _ = sender.send(close(1000, "over")).await;
                    return;
                }
                held
            }
            Ok(None) => {
                let gone = Refusal::new("not_found", "That sign-in is over and was cleared.");
                return refuse(&mut sender, gone).await;
            }
            Err(refusal) => return refuse(&mut sender, refusal).await,
        };
        // Until there is something new to read.
        loop {
            tokio::select! {
                incoming = receiver.next() => match incoming {
                    Some(Ok(Message::Binary(bytes))) => {
                        if let Err(refusal) = take(&caller, &id, &held, bytes.to_vec()).await {
                            return refuse(&mut sender, refusal).await;
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if sender.send(Message::Pong(payload)).await.is_err() {
                            return;
                        }
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Text(_))) => {
                        let _ = sender.send(close(1003, "binary messages only")).await;
                        return;
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                },
                changed = moved.recv() => match changed {
                    Ok(changed) if changed != id => {}
                    _ => break,
                },
                changed = watch.next() => match changed {
                    Some(_) => break,
                    None => return refuse(&mut sender, Refusal::unavailable()).await,
                },
                () = tokio::time::sleep_until(look) => {
                    look = Instant::now() + every;
                    break;
                },
                () = tokio::time::sleep_until(say_here) => {
                    say_here = here.map_or_else(far, |every| Instant::now() + every);
                    if let Err(refusal) = mail(&gateway, &id, &held, &SignInWord::Here).await {
                        tracing::debug!("a sign-in was not told its person is there: {}", refusal.message);
                    }
                },
                () = tokio::time::sleep_until(check) => {
                    check = Instant::now() + every;
                    if let Err(refusal) = caller.stands(&held).await {
                        if refusal.code == "forbidden" {
                            let _ = mail(&gateway, &id, &held, &SignInWord::Cancel).await;
                        }
                        return refuse(&mut sender, refusal).await;
                    }
                },
            }
        }
    }
}

/// The sign-in `person` asks for: a new one, or one of their own.
async fn find(
    gateway: &Gateway,
    person: &Person,
    ask: SignInAsk,
) -> Result<(String, Shelf), Refusal> {
    let shelf = Shelf::of(gateway).ok_or_else(Refusal::unavailable)?;
    let id = match ask {
        SignInAsk::Start(asked) => start::begin(gateway, &shelf, person, asked).await?,
        SignInAsk::Resume { id } => {
            let read = id.clone();
            // Somebody else's is told apart from none by nothing.
            shelved(&shelf, move |shelf| shelf.get(&read))
                .await?
                .filter(|(held, _)| held.by == person.id)
                .ok_or_else(|| {
                    Refusal::new("not_found", "That sign-in is over and was cleared.")
                })?;
            id
        }
    };
    Ok((id, shelf))
}

/// Passes on what the person said, as who they are now.
async fn take(caller: &Caller<'_>, id: &str, held: &Held, bytes: Vec<u8>) -> Result<(), Refusal> {
    let word: SignInWord = decode(&bytes)
        .filter(|word| matches!(word, SignInWord::Answer { .. } | SignInWord::Cancel))
        .ok_or_else(|| Refusal::new("bad_request", "That is nothing a sign-in is told."))?;
    if let Err(refusal) = caller.stands(held).await {
        if refusal.code == "forbidden" {
            let _ = mail(caller.gateway, id, held, &SignInWord::Cancel).await;
        }
        return Err(refusal);
    }
    mail(caller.gateway, id, held, &word).await
}

async fn mail(gateway: &Gateway, id: &str, held: &Held, word: &SignInWord) -> Result<(), Refusal> {
    let relay = gateway.relay.clone().ok_or_else(Refusal::unavailable)?;
    let body = MailBody::SignInWord {
        id: id.to_owned(),
        word: Sealed::new(encode(word).map_err(|_| Refusal::unavailable())?),
    };
    relay
        .send(&post(&held.station), &body)
        .await
        .map(|_| ())
        .map_err(|_| Refusal::unavailable())
}
