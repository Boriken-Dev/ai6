// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A node reached through Universal Exports: the link the node keeps up to the gateway, and the
//! way another Station takes over its own link there.
//!
//! The node dials `GET /v1/links/node` and proves `node.key`; the gateway holds the link while the
//! Station's signed node record names that key. A Station that wants the node opens a stream on its
//! own link and the gateway joins the two. What passes is a Bohío link proved from end to end, so
//! the node still decides by its own keys and grants, and the gateway reads nothing.

use std::ops::Deref;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bohio_client::Open;
use bohio_client::connect::Connection;
use bohio_client::control::Control;
use bohio_client::link::Settings as LinkSettings;
use bohio_client::relay::Relay;
use cabuya::auth::{Identity, Proof, Trust};
use cabuya::mux::StreamEnd;
use coqui_peer::PeerId;
use coqui_transport::{Capabilities, Channel, Failure};

/// The word in `[node] dial` that means Universal Exports, as this Station publishes to it.
pub const GATEWAY: &str = "gateway";

/// What this side calls itself in Bohío's hello.
const CLIENT: &str = "ai6";

/// A way to the nodes of other Stations through Universal Exports.
pub trait ThroughGateway: Send + Sync {
    /// Opens a stream to `station`'s node. A gateway that refuses it says why on the stream.
    ///
    /// # Errors
    ///
    /// Why no stream could be opened: this Station holds no link to the gateway now.
    fn open(&self, station: &str, wait: Duration) -> Result<Arc<Relay>, String>;
}

/// Why a node could not be linked through the gateway.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unlinked {
    /// There is no way to the node now, and why.
    NoWay(String),
    /// The node answered and does not accept this Station's key.
    NotAccepted,
}

/// A stream of a link as the channel a Bohío link runs over.
pub(crate) struct Carried<S>(pub(crate) S);

impl<S> Channel for Carried<S>
where
    S: Deref + Send + Sync,
    S::Target: Channel,
{
    fn send(&self, message: &[u8]) -> Result<(), Failure> {
        self.0.send(message)
    }

    fn send_timeout(&self, message: &[u8], timeout: Option<Duration>) -> Result<(), Failure> {
        self.0.send_timeout(message, timeout)
    }

    fn receive(&self, timeout: Option<Duration>) -> Result<Option<Vec<u8>>, Failure> {
        self.0.receive(timeout)
    }

    fn close(&self) {
        self.0.close();
    }

    fn wake(&self) {
        self.0.wake();
    }

    fn unwake(&self) {
        self.0.unwake();
    }

    fn capabilities(&self) -> Capabilities {
        self.0.capabilities()
    }

    fn is_closed(&self) -> bool {
        self.0.is_closed()
    }
}

/// A Bohío link to `station`'s node over a stream of `gateway`, proven as `identity` against the
/// node id `node`.
///
/// # Errors
///
/// There is no way to the node, or it does not accept `identity`.
pub fn connect(
    gateway: &dyn ThroughGateway,
    station: &str,
    identity: Identity,
    node: PeerId,
    timeout: Duration,
) -> Result<Arc<Connection>, Unlinked> {
    let proof = proof_of(identity, node)?;
    let stream = gateway.open(station, timeout).map_err(Unlinked::NoWay)?;
    let mut settings = LinkSettings::default();
    settings.proof_timeout = timeout;
    // A refusal by the gateway ends the stream with its words; one by the node ends the link inside.
    let ended = |other: String| match stream.end() {
        Some(StreamEnd::Refused(why) | StreamEnd::Revoked(why)) => Unlinked::NoWay(format!(
            "Universal Exports did not open the way to Station {station:?}: {why}"
        )),
        _ => Unlinked::NoWay(other),
    };
    let connection =
        Connection::over(Carried(Arc::clone(&stream)), &proof, &settings).map_err(|error| {
            stream.close();
            ended(format!(
                "the node of Station {station:?} did not answer through Universal Exports: {error}"
            ))
        })?;
    if accepts(&connection, timeout) {
        return Ok(Arc::new(connection));
    }
    Err(match ended(String::new()) {
        Unlinked::NoWay(why) if !why.is_empty() => Unlinked::NoWay(why),
        _ => Unlinked::NotAccepted,
    })
}

/// The proof of a link as `identity` to the node `node` and to no other.
pub(super) fn proof_of(identity: Identity, node: PeerId) -> Result<Proof, Unlinked> {
    Proof::builder(identity)
        .responders(Trust::pinned([node]))
        .build()
        .map_err(|error| Unlinked::NoWay(format!("the proof cannot be built: {error}")))
}

/// Whether the node at the far end of `link` keeps it. A node that does not know this side's key
/// lets the proof finish and then ends the link: one call tells that from a link that is up. A
/// refusal for want of a permission is the answer of a node that knows the key.
pub(super) fn accepts(link: &dyn Open, timeout: Duration) -> bool {
    let hello = Control::open(link).and_then(|control| control.hello(CLIENT, Some(timeout)));
    match hello {
        Err(bohio_client::Error::Transport(failure)) => failure == Failure::Permission,
        Err(bohio_client::Error::Closed | bohio_client::Error::Link(_)) => false,
        _ => true,
    }
}

/// Whether the node's link to Universal Exports is up, and why not.
#[derive(Clone, Default)]
pub struct GatewayStatus(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    up: bool,
    why: Option<String>,
}

impl std::fmt::Debug for GatewayStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("GatewayStatus")
            .field(&self.to_string())
            .finish()
    }
}

impl std::fmt::Display for GatewayStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.state();
        match (&state.why, state.up) {
            (_, true) => formatter.write_str("linked to Universal Exports"),
            (Some(why), false) => write!(formatter, "no link to Universal Exports: {why}"),
            (None, false) => formatter.write_str("dialling Universal Exports"),
        }
    }
}

impl GatewayStatus {
    /// A node that keeps no link, for the reason `why`.
    #[must_use]
    pub fn none(why: impl Into<String>) -> Self {
        Self(Arc::new(Mutex::new(State {
            up: false,
            why: Some(why.into()),
        })))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the link is up now.
    #[must_use]
    pub fn is_up(&self) -> bool {
        self.state().up
    }
}

#[cfg(feature = "publisher")]
impl GatewayStatus {
    fn linked(&self) {
        let mut state = self.state();
        state.up = true;
        state.why = None;
        tracing::info!("the node is linked to Universal Exports");
    }

    fn ended(&self) {
        self.state().up = false;
    }

    /// Keeps why there is no link, said in the log once for each reason.
    fn failed(&self, why: String) {
        let mut state = self.state();
        state.up = false;
        if state.why.as_ref() != Some(&why) {
            tracing::warn!("the node has no link to Universal Exports ({why}); it dials again");
            state.why = Some(why);
        }
    }
}

#[cfg(feature = "publisher")]
pub use dialing::NodeGateway;
#[cfg(feature = "publisher")]
pub(crate) use dialing::keep_linked;

#[cfg(feature = "publisher")]
mod dialing {
    use std::net::SocketAddr;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use bohio::node::Node;
    use cabuya::auth::{self, Proof, Sealed, Trust};
    use cabuya::link::{self, Host, Options, Services};
    use cabuya::mux::{Heartbeat, LinkState, Side};
    use cabuya::peers::{NoEvents, PeerRecord, PeerStore};
    use coqui_peer::PeerId;
    use coqui_transport_web::{Channel, NoPreflight, connect};
    use url::Url;

    use super::super::serve::Running;
    use super::{Carried, GatewayStatus};
    use crate::station::gateway_link::{Dialers, endpoints, fetch, link_document};
    use crate::station::limits::PublisherLimits;
    use crate::station::publisher::{GatewayTrust, PublisherError, Retry, origin_of};
    use crate::wire::link::{
        BOHIO_NODE, NODE_OFFER_PATH, NodeHello, Offer, Relayed, Welcome, decode, encode,
    };

    /// The Universal Exports a node keeps its link to: where it is, whom its TLS trusts, and the
    /// pauses and waits of the `station` record's `[publisher]` table, which the link shares.
    #[derive(Clone)]
    pub struct NodeGateway {
        origin: Url,
        trust: GatewayTrust,
        limits: PublisherLimits,
    }

    impl NodeGateway {
        /// The gateway at `origin`, trusting `certificates` (DER) besides the system's roots.
        ///
        /// # Errors
        ///
        /// The origin is neither HTTPS nor loopback HTTP, or is not a bare origin.
        pub fn try_new(origin: &str, certificates: &[Vec<u8>]) -> Result<Self, PublisherError> {
            let network = if certificates.is_empty() {
                crate::http::Network::system()
            } else {
                crate::http::Network::trusting(certificates)
            };
            Ok(Self {
                origin: origin_of(origin)?,
                trust: network.into(),
                limits: PublisherLimits::default(),
            })
        }

        /// Dials and waits by `limits`.
        #[must_use]
        pub fn limits(mut self, limits: PublisherLimits) -> Self {
            self.limits = limits;
            self
        }
    }

    /// Keeps `node` linked to `gateway` as `station`'s node, on a thread that ends with the node.
    pub(crate) fn keep_linked(
        running: &mut Running,
        gateway: NodeGateway,
        station: String,
        state_dir: PathBuf,
    ) -> GatewayStatus {
        let status = GatewayStatus::default();
        let keeper = Keeper {
            node: Arc::clone(running.node()),
            gateway,
            station,
            state_dir,
            status: status.clone(),
        };
        running.spawn(move |stop| keeper.run(stop));
        status
    }

    struct Keeper {
        node: Arc<Node>,
        gateway: NodeGateway,
        station: String,
        state_dir: PathBuf,
        status: GatewayStatus,
    }

    impl Keeper {
        fn run(&self, stop: &AtomicBool) {
            let limits = &self.gateway.limits;
            let mut retry = Retry::new(limits);
            while !stop.load(Ordering::SeqCst) {
                match self.hold(stop) {
                    Ok(()) => {
                        self.status.ended();
                        retry.reset();
                    }
                    Err(why) => self.status.failed(why),
                }
                retry.pause_unless(stop);
            }
        }

        /// One link, from asking whom to expect to its end. `Err` says why there was none.
        fn hold(&self, stop: &AtomicBool) -> Result<(), String> {
            let limits = &self.gateway.limits;
            let (origin, trust) = (&self.gateway.origin, &self.gateway.trust);
            let identity =
                super::super::key::open(&self.state_dir).map_err(|error| error.to_string())?;
            let offer: Offer = fetch(origin, trust, NODE_OFFER_PATH, limits.request_timeout.0)
                .map_err(|why| format!("the gateway did not say whom to expect: {why}"))?;
            let gateway: PeerId = offer
                .peer
                .parse()
                .map_err(|_| "the gateway named a link key that is not a peer ID".to_owned())?;
            let document = link_document(origin, trust, limits.request_timeout.0)?;
            let endpoints = endpoints(origin, &offer.path, &document)?;
            let proof = Proof::builder(identity)
                .responders(Trust::pinned([gateway]))
                .build()
                .map_err(|error| format!("the node key: {error}"))?;
            let mut dialer = Dialers::new(&endpoints)?;
            let link = connect(
                &endpoints,
                &mut dialer,
                &mut NoPreflight,
                limits.link_proof_wait.0,
            )
            .map_err(|failure| format!("could not connect to the gateway's link: {failure}"))?;
            let result = self.serve(link.channel(), &proof, &gateway, &offer, stop);
            link.channel().close();
            result
        }

        fn serve<C: Channel>(
            &self,
            channel: &C,
            proof: &Proof,
            gateway: &PeerId,
            offer: &Offer,
            stop: &AtomicBool,
        ) -> Result<(), String> {
            let limits = &self.gateway.limits;
            let wait = limits.link_proof_wait.0;
            let established = auth::prove_out(
                proof,
                channel,
                wait,
                proof.method().record_length(offer.max_message),
            )
            .map_err(|error| format!("the gateway did not prove itself: {error}"))?;
            let sealed = Sealed::new(channel, established.session)
                .with_check(|| !stop.load(Ordering::SeqCst));
            let hello = encode(&NodeHello {
                station: self.station.clone(),
            })
            .map_err(|error| error.to_string())?;
            let welcomed = sealed.send(&hello).is_ok()
                && matches!(
                    sealed.receive(Some(wait)),
                    Ok(Some(bytes)) if decode::<Welcome>(&bytes).is_some()
                );
            if !welcomed {
                sealed.close();
                return Err(format!(
                    "the gateway did not accept this node's key: it holds a link only for the key \
                     the signed node record of Station {:?} names, from a Station its roots certify",
                    self.station
                ));
            }
            let id = gateway.to_string();
            let store = Only(id.clone());
            let node = Arc::clone(&self.node);
            let services = Services::default().with(
                BOHIO_NODE,
                Box::new(move |stream, open| {
                    let Some(relayed) = decode::<Relayed>(&open.metadata) else {
                        return;
                    };
                    tracing::info!(opener = %relayed.opener, "a peer reaches this node through Universal Exports");
                    let address = relayed
                        .address
                        .and_then(|text| text.parse::<SocketAddr>().ok());
                    node.serve_channel(&Carried(stream), address);
                    stream.close();
                }),
            );
            let host = Host {
                store: &store,
                services: &services,
                events: &NoEvents,
            };
            let mut options = Options::default();
            options.limits.max_message = offer.max_message;
            options.limits.max_per_protocol = options.limits.max_streams;
            options.limits.heartbeat = Some(Heartbeat::new(
                limits.link_heartbeat.0,
                limits.link_heartbeat_misses,
            ));
            self.status.linked();
            link::serve_with(&sealed, Side::Dialed, options, None, &id, &host, |mux| {
                while matches!(mux.link_state(), LinkState::Up) {
                    if stop.load(Ordering::SeqCst) {
                        sealed.close();
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            });
            sealed.close();
            Ok(())
        }
    }

    /// The one peer that opens streams on the node's link: the gateway it proved, for
    /// `bohio-node/1` alone.
    struct Only(String);

    impl PeerStore for Only {
        fn get(&self, peer: &str) -> Result<Option<PeerRecord>, cabuya::Error> {
            Ok((peer == self.0).then(|| PeerRecord::new(peer).granting(BOHIO_NODE)))
        }

        fn put(&self, _: &PeerRecord) -> Result<(), cabuya::Error> {
            Err(cabuya::Error::Identity(
                "a node's link trusts only the gateway it dialled".into(),
            ))
        }

        fn remove(&self, _: &str) -> Result<(), cabuya::Error> {
            Err(cabuya::Error::Identity(
                "a node's link trusts only the gateway it dialled".into(),
            ))
        }
    }
}

#[cfg(all(test, feature = "publisher"))]
mod tests {
    use super::*;

    #[test]
    fn a_status_says_why_there_is_no_link() {
        let status = GatewayStatus::none("this Station does not publish");
        assert!(!status.is_up());
        assert_eq!(
            status.to_string(),
            "no link to Universal Exports: this Station does not publish"
        );
        let status = GatewayStatus::default();
        assert_eq!(status.to_string(), "dialling Universal Exports");
        status.failed("refused".to_owned());
        assert_eq!(status.to_string(), "no link to Universal Exports: refused");
        status.linked();
        assert!(status.is_up());
        assert_eq!(status.to_string(), "linked to Universal Exports");
    }
}
