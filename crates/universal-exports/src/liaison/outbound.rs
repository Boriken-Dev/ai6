//! Cables to a Liaison peer (`a2a:<peer>`, `a2a:<peer>/<addressee>`): Liaison reads them from the
//! Registry as the peer's principal, sends each as an A2A message, and answers its sender with the
//! peer's reply as a Cable. A peer is reached on the link it holds open to the gateway, else by
//! dialing its `url`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ai6::directorates::registry::cables::{CableDelivery, CableEndpoint, liaison_peer};
use ai6::directorates::registry::factors::FactorChange;
use cabuya::auth::{Identity, Proof, Sealed, Trust, prove_out};
use cabuya::mux::{Limits, LinkState, Mux, Side};
use coqui_a2a::model::{GetTaskRequest, Message, Role, SendMessageRequest, SendMessageResponse};
use coqui_a2a::{Client, ClientError, ClientTimeouts};
use coqui_transport_web::websocket::{Dialer, Frames};
use coqui_transport_web::{Channel, Dialer as _, Kind};

use super::metadata::Members;
use super::{Liaison, LiaisonPeer, now};
use crate::relay::{Relay, RelayError};
use crate::run_share::digest;

/// How many times the answer to a Cable is tried again, a poll apart, when it could not be written.
const ANSWER_RETRIES: u32 = 30;

/// The family of the claims on Cables being carried: one document per Cable and peer, so the
/// gateways of one Registry carry each once.
pub(crate) const CARRY_FAMILY: &str = "liaison-carry";

/// The family of the notes a gateway leaves while a peer holds a link open to it.
pub(crate) const LINK_FAMILY: &str = "liaison-link";

/// How many times a claim on a Cable asks the Registry about the gateway that holds it, when the
/// holder changes between the asking and the claim.
const CLAIM_TRIES: usize = 3;

/// What a claim step learned of the gateway that holds a claim: the answer the Registry gave for
/// one, and the one it could not judge from the copy of presence.
#[derive(Default)]
struct Asked {
    looked: Option<(String, bool)>,
    unknown: Mutex<Option<String>>,
}

impl Asked {
    /// Whether `gateway` is up as the Registry said, when it was asked about; otherwise it is noted
    /// as one to ask about and counted up for now.
    fn says_up(&self, gateway: &str) -> bool {
        if let Some((asked, up)) = &self.looked
            && asked == gateway
        {
            return *up;
        }
        *self.unknown.lock().unwrap_or_else(PoisonError::into_inner) = Some(gateway.to_owned());
        true
    }

    fn take_unknown(&self) -> Option<String> {
        self.unknown
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

/// A gateway's claim on carrying one Cable, kept until `expires`.
#[derive(serde::Serialize, serde::Deserialize)]
struct CarryDoc {
    gateway: String,
    expires: f64,
}

/// A gateway's note that a peer's link is up there and that it listed the peer's Cables at
/// `listed_at`, fresh until `expires`. Both are on the Registry's clock.
#[derive(serde::Serialize, serde::Deserialize)]
struct LinkDoc {
    gateway: String,
    listed_at: f64,
    expires: f64,
}

/// What was last said of each kind of failure, so a Registry that stays down is said once and not
/// at every poll.
#[derive(Default)]
struct Said(Mutex<BTreeMap<&'static str, String>>);

impl Said {
    /// Says `what` unless it is what was last said of `kind`; true when it was said.
    fn failed(&self, kind: &'static str, what: &str) -> bool {
        let mut said = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if said.get(kind).is_none_or(|last| last != what) {
            tracing::warn!("{what}");
            said.insert(kind, what.to_owned());
            return true;
        }
        false
    }

    fn well(&self, kind: &'static str) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(kind);
    }
}

/// What the outbound side shares between the links peers hold and the dialer.
pub(super) struct Outbound {
    liaison: Liaison,
    identity: Identity,
    /// Cables being carried now, so a link and the dialer never carry one twice.
    carrying: Mutex<BTreeSet<String>>,
    /// Peers holding a link open to the gateway, by name: the dialer leaves them to it.
    linked: Mutex<BTreeMap<String, usize>>,
    said: Said,
}

impl Outbound {
    pub(super) fn new(liaison: Liaison, identity: Identity) -> Arc<Self> {
        Arc::new(Self {
            liaison,
            identity,
            carrying: Mutex::new(BTreeSet::new()),
            linked: Mutex::new(BTreeMap::new()),
            said: Said::default(),
        })
    }

    /// Carries what waits for the peer the link proved, over that link, for as long as it is up.
    pub(super) fn on_link<C: Channel>(&self, peer_id: &str, mux: &Mux<'_, C>, stop: &AtomicBool) {
        let Some(peer) = self.liaison.peer_by_id(peer_id).cloned() else {
            return;
        };
        *self.linked().entry(peer.name.clone()).or_default() += 1;
        let mut noted: Option<Instant> = None;
        while matches!(mux.link_state(), LinkState::Up) && !stop.load(Ordering::SeqCst) {
            // The note says the link is up and that its Cables were read, so it is written only
            // after a listing that worked.
            if let Ok(deliveries) = self.waiting_checked(&peer) {
                self.note_link(&peer, &mut noted);
                for delivery in deliveries {
                    self.carry(&peer, mux, delivery);
                }
            }
            std::thread::sleep(self.liaison.inner.config.poll);
        }
        let mut linked = self.linked();
        if let Some(count) = linked.get_mut(&peer.name) {
            *count -= 1;
            if *count == 0 {
                linked.remove(&peer.name);
                drop(linked);
                self.forget_link(&peer);
            }
        }
    }

    /// Dials each peer with a `url` that has something waiting and no link of its own up, until
    /// `stop`.
    pub(super) fn dial_loop(&self, stop: &AtomicBool) {
        while !stop.load(Ordering::SeqCst) {
            for peer in self.liaison.inner.config.peers.values() {
                if peer.url.is_none() || self.linked().contains_key(&peer.name) {
                    continue;
                }
                let waiting = self.waiting(peer);
                if waiting.is_empty()
                    || (self.linked_elsewhere(peer) && !self.overdue_unclaimed(peer, &waiting))
                {
                    continue;
                }
                if let Err(error) = self.dial(peer, waiting) {
                    tracing::warn!("Liaison could not reach peer {}: {error}", peer.name);
                }
            }
            std::thread::sleep(self.liaison.inner.config.poll);
        }
    }

    fn linked(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, usize>> {
        self.linked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Seconds the other end of a link has to prove itself (`[liaison] proof_wait`).
    pub(super) fn proof_wait(&self) -> Duration {
        self.liaison
            .inner
            .gateway
            .config
            .unex()
            .liaison
            .proof_wait
            .0
    }

    /// The relay of the Registry other gateways share, when this gateway holds the key that
    /// seals what it keeps there; a gateway without one carries for itself alone.
    fn site(&self) -> Option<Arc<Relay>> {
        self.liaison
            .inner
            .gateway
            .relay()
            .filter(|relay| relay.shares())
            .cloned()
    }

    /// The gateway's name for a document of the peer's: an HMAC under the relay key, so the
    /// Registry does not hold the peer's name in a guessable form.
    fn peer_doc(&self, relay: &Relay, family: &str, peer: &LiaisonPeer) -> Option<String> {
        relay.doc_name(family, &[&peer.name]).ok()
    }

    /// Whether another gateway's claim, or this gateway's, stands at `at` (the Registry's time): it
    /// has not lapsed and its gateway is up. A claimer that died holds nothing. A gateway the
    /// copy of presence does not say is up stands unless `asked` says it is not: this runs under the
    /// Registry's lock, so the Registry is not read here, and the gateway is noted in `asked` for
    /// the caller to ask about and try again.
    fn claim_stands(relay: &Relay, text: &str, at: f64, asked: &Asked) -> bool {
        serde_json::from_str::<CarryDoc>(text).is_ok_and(|doc| {
            doc.expires > at && (relay.is_up(&doc.gateway) || asked.says_up(&doc.gateway))
        })
    }

    /// Whether a claim on the Cable under `key` stands now: a claim of a gateway the copy of
    /// presence does not say is up is asked about in the Registry.
    fn held_claim(relay: &Relay, key: &str) -> Result<bool, RelayError> {
        let Some(held) = relay.doc_get(CARRY_FAMILY, key)? else {
            return Ok(false);
        };
        let at = relay.store_now()?;
        let Ok(doc) = serde_json::from_str::<CarryDoc>(&held) else {
            return Ok(false);
        };
        Ok(
            doc.expires > at
                && (relay.is_up(&doc.gateway) || relay.up_in_registry(&doc.gateway)?),
        )
    }

    /// Takes the claim on carrying `delivery` to `peer`, so that of the gateways sharing a
    /// Registry only one carries it. The claim stands until the dial, the send and the wait for
    /// the answer could have ended, as long as its gateway is up: the gateway that took it retries
    /// only the answer, and one that died leaves its Cables to the others, which send the Cable
    /// again under the same message ID (its `cable_id`) for the peer to drop a repeat. A claim is
    /// not given back when the Cable is answered: a gateway that listed it a moment before finds
    /// the claim there. False when a claim stands, or when the Registry cannot say (the next look
    /// tries again).
    fn claim(&self, peer: &LiaisonPeer, delivery: &CableDelivery) -> bool {
        let Some(relay) = self.site() else {
            return true;
        };
        let key = digest(&format!("{}|{}", delivery.cable_id, peer.name));
        match Self::held_claim(&relay, &key) {
            Ok(true) => return false,
            Ok(false) => {}
            Err(error) => {
                self.said.failed(
                    "claim",
                    &format!("Liaison cannot read its claims on Cables: {error}"),
                );
                return false;
            }
        }
        let left = (delivery.expires_at - now()).max(0.0);
        let own = relay.instance().to_owned();
        let dial_wait = self.liaison.inner.gateway.config.unex().liaison.dial_wait.0;
        let mut asked = Asked::default();
        for _ in 0..CLAIM_TRIES {
            let mut won = false;
            let result = relay.doc_update_timed(CARRY_FAMILY, &key, &mut |held, at| {
                won = !held.is_some_and(|text| Self::claim_stands(&relay, text, at, &asked));
                if !won {
                    return Ok(FactorChange::Keep);
                }
                serde_json::to_string(&CarryDoc {
                    gateway: own.clone(),
                    expires: at + dial_wait.as_secs_f64() + left,
                })
                .map(FactorChange::Put)
                .map_err(std::io::Error::other)
            });
            let outcome = result.and_then(|()| match (won, asked.take_unknown()) {
                (false, Some(gateway)) => {
                    let up = relay.up_in_registry(&gateway)?;
                    asked.looked = Some((gateway, up));
                    Ok(None)
                }
                _ => Ok(Some(won)),
            });
            match outcome {
                Ok(Some(won)) => {
                    self.said.well("claim");
                    return won;
                }
                // A claim of a gateway that was asked about: try again with the answer.
                Ok(None) => {}
                Err(error) => {
                    self.said.failed(
                        "claim",
                        &format!("Liaison cannot claim a Cable to carry: {error}"),
                    );
                    return false;
                }
            }
        }
        false
    }

    /// Says in the Registry that `peer`'s link is up here and that its Cables were just listed,
    /// again once the last note is a presence interval old, so a dialer at another gateway leaves
    /// the peer to this link.
    fn note_link(&self, peer: &LiaisonPeer, noted: &mut Option<Instant>) {
        let Some(relay) = self.site() else {
            return;
        };
        let limits = relay.limits().relay.clone();
        if noted.is_some_and(|at| at.elapsed() < limits.presence_every.0) {
            return;
        }
        let Some(name) = self.peer_doc(&relay, LINK_FAMILY, peer) else {
            return;
        };
        let own = relay.instance().to_owned();
        let written = relay.doc_update_timed(LINK_FAMILY, &name, &mut |_, at| {
            serde_json::to_string(&LinkDoc {
                gateway: own.clone(),
                listed_at: at,
                expires: at + limits.presence_ttl.0.as_secs_f64(),
            })
            .map(FactorChange::Put)
            .map_err(std::io::Error::other)
        });
        match written {
            Ok(()) => {
                self.said.well("note");
                *noted = Some(Instant::now());
            }
            Err(error) => {
                self.said.failed(
                    "note",
                    &format!("Liaison cannot note a peer's link: {error}"),
                );
            }
        }
    }

    /// Takes this gateway's note of `peer`'s link away when the last link ends.
    fn forget_link(&self, peer: &LiaisonPeer) {
        let Some(relay) = self.site() else {
            return;
        };
        let Some(name) = self.peer_doc(&relay, LINK_FAMILY, peer) else {
            return;
        };
        let own = relay.instance().to_owned();
        let removed = relay.doc_update(LINK_FAMILY, &name, &mut |held| {
            let ours = held
                .and_then(|text| serde_json::from_str::<LinkDoc>(text).ok())
                .is_some_and(|note| note.gateway == own);
            Ok(if ours {
                FactorChange::Remove
            } else {
                FactorChange::Keep
            })
        });
        if let Err(error) = removed {
            self.said.failed(
                "forget",
                &format!("Liaison cannot take away its note of a peer's link: {error}"),
            );
        }
    }

    /// Whether another gateway, one that is up, listed `peer`'s Cables over its link within
    /// `presence_ttl` (on the Registry's clock): the dialer leaves the peer to that link. A
    /// Registry that does not answer says no, and the claim on each Cable still holds a double
    /// send off.
    fn linked_elsewhere(&self, peer: &LiaisonPeer) -> bool {
        let Some(relay) = self.site() else {
            return false;
        };
        let Some(name) = self.peer_doc(&relay, LINK_FAMILY, peer) else {
            return false;
        };
        let (Ok(Some(held)), Ok(at)) = (relay.doc_get(LINK_FAMILY, &name), relay.store_now())
        else {
            return false;
        };
        serde_json::from_str::<LinkDoc>(&held).is_ok_and(|note| {
            note.gateway != relay.instance() && note.expires > at && relay.is_up(&note.gateway)
        })
    }

    /// Whether any of `waiting` has waited longer than twice `presence_ttl` with no claim on it:
    /// the gateway that holds the peer's link is not carrying it, so this one dials anyway.
    fn overdue_unclaimed(&self, peer: &LiaisonPeer, waiting: &[CableDelivery]) -> bool {
        let Some(relay) = self.site() else {
            return false;
        };
        let bound = 2.0 * relay.limits().relay.presence_ttl.0.as_secs_f64();
        waiting.iter().any(|delivery| {
            now() - delivery.created_at > bound
                && !Self::held_claim(
                    &relay,
                    &digest(&format!("{}|{}", delivery.cable_id, peer.name)),
                )
                .unwrap_or(true)
        })
    }

    fn dial(&self, peer: &LiaisonPeer, waiting: Vec<CableDelivery>) -> Result<(), String> {
        let dial_wait = self.liaison.inner.gateway.config.unex().liaison.dial_wait.0;
        let url = peer.url.as_ref().ok_or("no url")?;
        let server = peer
            .id
            .as_deref()
            .ok_or("no peer id")?
            .parse()
            .map_err(|_| "not a peer id")?;
        let proof = Proof::builder(self.identity.clone())
            .responders(Trust::pinned([server]))
            .build()
            .map_err(|error| error.to_string())?;
        let mut dialer = Dialer::builder().frames(Frames::Binary);
        if url.scheme() == "wss" {
            dialer = dialer.tls(system_trust()?);
        } else if self.liaison.inner.config.plain_beyond_loopback {
            dialer = dialer.plain_beyond_loopback(true);
        }
        let mut dialer = dialer.build().map_err(|error| error.to_string())?;
        let channel = dialer
            .dial(Kind::WebSocket, url, dial_wait)
            .map_err(|error| error.to_string())?;
        let limits = Limits::default();
        let established = prove_out(
            &proof,
            &channel,
            dial_wait,
            proof.method().record_length(limits.max_message),
        )
        .map_err(|error| error.to_string())?;
        let sealed = Sealed::new(&channel, established.session);
        Mux::run(&sealed, Side::Dialed, limits, None, |mux| {
            for delivery in waiting {
                self.carry(peer, mux, delivery);
            }
        });
        sealed.close();
        channel.close();
        Ok(())
    }

    /// The Cables waiting for `peer`, from each Operation where its principal may read them.
    fn waiting(&self, peer: &LiaisonPeer) -> Vec<CableDelivery> {
        self.waiting_checked(peer).unwrap_or_default()
    }

    /// The Cables waiting for `peer`, or `Err` when they could not be listed (a Registry, a
    /// configuration or a grant that did not read), which is not the same as none waiting.
    fn waiting_checked(&self, peer: &LiaisonPeer) -> Result<Vec<CableDelivery>, ()> {
        let liaison = &self.liaison;
        #[cfg(test)]
        if liaison.inner.listing_fails.load(Ordering::SeqCst) {
            return Err(());
        }
        #[cfg(test)]
        if liaison.inner.listing_empty.load(Ordering::SeqCst) {
            return Ok(Vec::new());
        }
        let (Ok(registry), Ok(snapshot)) = (liaison.registry(), liaison.snapshot()) else {
            return Err(());
        };
        let Ok(relay) = liaison.relay(&snapshot, Vec::new()) else {
            return Err(());
        };
        let page = registry.limits().cables.page.or_max();
        let carrying = self
            .carrying
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut waiting = Vec::new();
        for operation in liaison.operations() {
            if !liaison.allowed(peer, "cable.read", &operation) {
                continue;
            }
            let Ok(principal) = Liaison::principal_for(peer, &proof_of(peer), &operation, None)
            else {
                continue;
            };
            let Ok(deliveries) = relay.inbox_from(&principal, &operation, page) else {
                return Err(());
            };
            waiting.extend(deliveries.into_iter().filter(|delivery| {
                !carrying.contains(&delivery.cable_id)
                    && delivery.peer.is_none()
                    && delivery
                        .target
                        .name()
                        .and_then(liaison_peer)
                        .is_some_and(|(name, _)| name == peer.name)
            }));
        }
        Ok(waiting)
    }

    /// Sends one Cable to the peer as an A2A message and answers its sender with what came back.
    fn carry<C: Channel>(&self, peer: &LiaisonPeer, mux: &Mux<'_, C>, delivery: CableDelivery) {
        if !self
            .carrying
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(delivery.cable_id.clone())
        {
            return;
        }
        if !self.claim(peer, &delivery) {
            self.carrying
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&delivery.cable_id);
            return;
        }
        let outcome = self.exchange(peer, mux, &delivery);
        let (text, outcome) = match outcome {
            Ok(text) => (text, "answered"),
            Err(text) => (text, "failed"),
        };
        // Only the answer is retried, never the send: the Cable was sent once, and what came back
        // is kept until it is written or the Cable ends.
        let (mut answered, mut acknowledged) = self.answer(peer, &delivery, text.clone());
        for _ in 0..ANSWER_RETRIES {
            if (answered && acknowledged) || now() >= delivery.expires_at {
                break;
            }
            std::thread::sleep(self.liaison.inner.config.poll);
            (answered, acknowledged) = self.answer(peer, &delivery, text.clone());
        }
        self.liaison.audit(
            peer,
            "outbound",
            &delivery.from_operation,
            &format!(
                "cable {} from agent:{} {outcome}{}",
                delivery.cable_id,
                delivery.from_agent,
                if answered { "" } else { ", no reply Cable" }
            ),
        );
        self.carrying
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&delivery.cable_id);
    }

    /// The peer's answer to one Cable as text, or why there is none.
    fn exchange<C: Channel>(
        &self,
        peer: &LiaisonPeer,
        mux: &Mux<'_, C>,
        delivery: &CableDelivery,
    ) -> Result<String, String> {
        let left = Duration::try_from_secs_f64(delivery.expires_at - now()).unwrap_or_default();
        if left.is_zero() {
            return Err("[Liaison] the Cable expired before the peer was reached".to_owned());
        }
        let mut timeouts = ClientTimeouts::default();
        timeouts.answer = left;
        let client = Client::new(mux).with_timeouts(timeouts);
        let mut message =
            Message::text(Role::User, delivery.cable_id.clone(), delivery.body.clone());
        message.metadata = Members {
            addressee: delivery
                .target
                .name()
                .and_then(liaison_peer)
                .and_then(|(_, addressee)| addressee)
                .map(str::to_owned),
            from: Some(format!(
                "agent:{}/{}",
                delivery.from_operation, delivery.from_agent
            )),
        }
        .into_object();
        let failed = |error: ClientError| match error {
            ClientError::NotGranted(_) | ClientError::Revoked(_) => {
                format!(
                    "[Liaison] peer {} does not take A2A from this gateway",
                    peer.name
                )
            }
            ClientError::Remote(error) => format!("[A2A error {}] {}", error.code, error.message),
            other => format!(
                "[Liaison] the exchange with peer {} failed: {other}",
                peer.name
            ),
        };
        let mut task = match client.send_message(&SendMessageRequest::new(message)) {
            Ok(SendMessageResponse::Message(reply)) => return Ok(reply.joined_text()),
            Ok(SendMessageResponse::Task(task)) => task,
            Ok(_) => return Err("[Liaison] the peer answered with nothing".to_owned()),
            Err(error) => return Err(failed(error)),
        };
        // A task still running is followed until it ends, or the Cable does.
        while !task.status.state.is_terminal() && delivery.expires_at > now() {
            std::thread::sleep(self.liaison.inner.config.poll);
            task = client
                .get_task(&GetTaskRequest {
                    id: task.id.clone(),
                    ..GetTaskRequest::default()
                })
                .map_err(failed)?;
        }
        let text = task
            .status
            .message
            .as_ref()
            .map(Message::joined_text)
            .filter(|text| !text.is_empty())
            .or_else(|| {
                task.artifacts.as_ref().map(|artifacts| {
                    artifacts
                        .iter()
                        .flat_map(|artifact| artifact.parts.iter())
                        .filter_map(|part| part.text.as_deref())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
            })
            .unwrap_or_default();
        if task.status.state == coqui_a2a::model::TaskState::Completed {
            Ok(text)
        } else {
            Err(format!("[A2A task {}] {text}", task.status.state))
        }
    }

    /// Replies to the Cable's sender as the peer, and takes the Cable off the peer's inbox.
    fn answer(&self, peer: &LiaisonPeer, delivery: &CableDelivery, text: String) -> (bool, bool) {
        let liaison = &self.liaison;
        #[cfg(test)]
        loop {
            let left = liaison.inner.answer_fails.load(Ordering::SeqCst);
            if left == 0 {
                break;
            }
            let taken = liaison.inner.answer_fails.compare_exchange(
                left,
                left - 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
            if taken.is_ok() {
                return (false, false);
            }
        }
        let Ok(snapshot) = liaison.snapshot() else {
            return (false, false);
        };
        let Ok(sender) = CableEndpoint::try_new(
            delivery.from_agent.clone(),
            delivery.from_operation.clone(),
            delivery.from_theater.clone(),
            delivery.from_station.clone(),
            delivery.run_id.clone(),
            delivery.mission_id.clone(),
        ) else {
            return (false, false);
        };
        let (Ok(relay), Ok(principal)) = (
            liaison.relay(&snapshot, vec![sender]),
            Liaison::principal_for(peer, &proof_of(peer), &delivery.from_operation, None),
        ) else {
            return (false, false);
        };
        let text = if text.trim().is_empty() {
            "[Liaison] the peer's answer held no text".to_owned()
        } else {
            text
        };
        let body_bytes = relay.body_bytes();
        let text = if body_bytes.allows(text.len()) {
            text
        } else {
            let mut cut = text;
            super::cut(&mut cut, body_bytes.or_max());
            cut
        };
        let replied = relay
            .reply(
                &principal,
                &delivery.cable_id,
                text,
                format!("a2a-reply-{}", delivery.cable_id),
            )
            .is_ok();
        let acknowledged = relay.acknowledge(&principal, &delivery.cable_id).is_ok();
        (replied, acknowledged)
    }
}

/// The system's trust, for a `wss://` peer: its proof names it, and TLS hides the link from the
/// network. No client certificate is offered.
fn system_trust() -> Result<Arc<rustls::ClientConfig>, String> {
    coqui_sslcontext::Tls::builder()
        .client_certificates(coqui_sslcontext::ClientCertificates::None)
        .build()
        .and_then(|tls| tls.client_config(""))
        .map_err(|error| error.to_string())
}

/// What a peer's Cables are stamped with when Liaison carries them: its key, else its principal.
fn proof_of(peer: &LiaisonPeer) -> String {
    peer.id.clone().unwrap_or_else(|| peer.principal.clone())
}

#[cfg(test)]
mod said_tests {
    use super::Said;

    #[test]
    fn a_failure_is_said_once_until_it_changes_or_clears() {
        let said = Said::default();
        assert!(said.failed("claim", "the Registry is down"));
        assert!(
            !said.failed("claim", "the Registry is down"),
            "not at every poll"
        );
        assert!(said.failed("note", "the Registry is down"), "another kind");
        assert!(said.failed("claim", "the Registry says no"), "a change");
        said.well("claim");
        assert!(
            said.failed("claim", "the Registry says no"),
            "after it was well"
        );
    }
}
