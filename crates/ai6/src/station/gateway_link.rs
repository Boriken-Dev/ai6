//! The Station's link to Universal Exports.
//!
//! The Station enrols the key of its link with the gateway over HTTP, proved as every Station
//! request is, and the gateway names itself: its link key, which the Station pins, and where to
//! dial. The link proves that key both ways, names the Station in its first sealed message and
//! is served only if the gateway holds that key enrolled for this Station.
//!
//! The link is dialled over the transports the gateway's link document offers (WebTransport
//! where the gateway listens for it, else WebSocket), by availability. Over it the Station opens
//! one `diptel/1` stream and publishes Runs on it, numbered as the HTTP routes number them, and
//! the gateway opens `orders/1` streams to give the Station its controls and its Runs' terminal
//! input. While the link is up the Station's HTTP polls for those rest, and a publish that finds
//! the link down, or loses it on the way, goes over HTTP: a repeat of an event the gateway
//! already holds answers `409`, which the publisher already reads as "have it". Every message is
//! a guatiao value, typed in [`crate::wire::link`].
//!
//! Another Station's node that keeps a link to the same gateway is reached over this one: the
//! Station opens a `bohio-node/1` stream naming it and the gateway joins the two
//! ([`crate::station::node::gateway`]).

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use bohio_client::link::Settings as BohioSettings;
use bohio_client::relay::{Relay, relay_with};
use cabuya::auth::{self, Identity, Method, Proof, Sealed, Trust};
use cabuya::link::{self, Host, Options, Services};
use cabuya::mux::{CloseReason, Heartbeat, LinkState, LinkStream, Mux, Side};
use cabuya::peers::{NoEvents, PeerRecord, PeerStore};
use coqui_peer::PeerId;
use coqui_transport_web::websocket::{self, Frames};
use coqui_transport_web::webtransport::{self, ClientTrust};
use coqui_transport_web::{
    Channel, Dialer as DialerKind, Endpoints, Failure, Kind, Limits as TransportLimits,
    NoPreflight, connect,
};
use guatiao::FromWalk;
use url::Url;

use crate::directorates::registry::accounts::AccountRef;
use crate::private_file::open_link_key;
use crate::station::limits::{GatewayLink, PublisherLimits};
use crate::station::node::gateway::ThroughGateway;
use crate::station::publisher::{
    GatewayTrust, LiveLimits, Retry, gateway_agent, sleep_while_running,
};
use crate::wire::link::{
    BOHIO_NODE, DIPTEL, DOCUMENT_PATH, Done, ENROLMENT_PATH, Enrolment, GUATIAO_MEDIA_TYPE, Handed,
    Hello, LinkDocument, ORDERS, Offer, Order, Publish, Reach, Reply, Transport, Welcome, decode,
    encode,
};
use crate::wire::sign_in::SIGN_IN;

/// What carries out an order the gateway gave on the link: the Station's own handling of a control
/// or of terminal input, the same code the HTTP polls reach. It blocks until the order is done.
pub(crate) type Carry = Arc<dyn Fn(Order, Vec<u8>) -> Done + Send + Sync>;

/// What the Station does for its accounts when the gateway asks on the link.
pub(crate) trait AccountDesk: Send + Sync {
    /// Takes a newer revision of `account`'s login, which another Station sealed, to the homes that hold it.
    fn login_moved(&self, account: &AccountRef);

    /// Runs the sign-in of a person the gateway opened `stream` for, until it is over or the stream is.
    fn sign_in(&self, stream: &dyn LinkStream);
}

/// Where a Station keeps its link key and what it calls itself.
#[derive(Debug, Clone)]
pub(crate) struct LinkConfig {
    pub(crate) station: String,
    pub(crate) identity: PathBuf,
}

/// One request waiting for the driver of the `diptel/1` stream, and where its answer goes.
struct Call {
    message: Vec<u8>,
    answer: SyncSender<Option<Vec<u8>>>,
}

/// A stream asked for to another Station's node, and where it goes once open.
struct Opening {
    metadata: Vec<u8>,
    answer: SyncSender<Result<Arc<Relay>, String>>,
}

/// What the Station's other workers see of the link. Cheap to clone.
#[derive(Clone)]
pub(crate) struct LinkHandle(Arc<Shared>);

struct Shared {
    /// The link is up: the gateway gives orders on it, so the Station's HTTP polls rest.
    serving: AtomicBool,
    /// The Station takes orders now; the link is not dialed before.
    ready: AtomicBool,
    /// No link of this process has yet been welcomed.
    fresh: AtomicBool,
    driver: Mutex<Option<SyncSender<Call>>>,
    /// Who opens streams to other Stations' nodes, while the link is up.
    openings: Mutex<Option<SyncSender<Opening>>>,
    status: Mutex<Status>,
    /// The Station's own ID, once it takes its controls: the HTTP input poll names it.
    station: Mutex<Option<String>>,
    /// Who keeps the Station's accounts, once it serves.
    accounts: Mutex<Option<Arc<dyn AccountDesk>>>,
    /// Since when the link has not been up: the start, or the end of the last one.
    down_since: Mutex<Instant>,
}

#[derive(Default)]
struct Status {
    /// Why the link is not up, as the Station last found.
    why: Option<String>,
    /// What was last said on standard error, so each reason is said once.
    said: Option<String>,
}

/// What the Station's health says of the link.
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct LinkHealth {
    /// `[publisher] gateway_link`: `auto`, `on` or `off`.
    pub(crate) mode: &'static str,
    pub(crate) up: bool,
    /// Why there is no link, when the setting asks for one.
    pub(crate) error: Option<String>,
}

impl LinkHealth {
    /// The link of a Station that publishes nowhere.
    pub(crate) fn off() -> Self {
        Self {
            mode: GatewayLink::Off.name(),
            up: false,
            error: None,
        }
    }
}

impl LinkHandle {
    pub(crate) fn new() -> Self {
        Self(Arc::new(Shared {
            serving: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            fresh: AtomicBool::new(true),
            driver: Mutex::new(None),
            openings: Mutex::new(None),
            status: Mutex::new(Status::default()),
            station: Mutex::new(None),
            accounts: Mutex::new(None),
            down_since: Mutex::new(Instant::now()),
        }))
    }

    /// Names the Station, so its HTTP input poll asks for the input of its own Runs.
    pub(crate) fn name_station(&self, station: &str) {
        *self
            .0
            .station
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(station.to_owned());
    }

    /// The Station's ID, once named.
    pub(crate) fn station(&self) -> Option<String> {
        self.0
            .station
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Whether the gateway gives this Station its controls and input on the link now.
    pub(crate) fn is_up(&self) -> bool {
        self.0.serving.load(Ordering::Acquire)
    }

    /// Lets the link be dialed: the Station takes its orders from here on.
    pub(crate) fn ready(&self) {
        self.0.ready.store(true, Ordering::Release);
    }

    /// Whether this is the first ask of this process for what the gateway handed it and never
    /// heard of: true once, to whichever of the HTTP poll and the link asks first.
    pub(crate) fn take_fresh(&self) -> bool {
        self.0.fresh.swap(false, Ordering::AcqRel)
    }

    fn restore_fresh(&self, fresh: bool) {
        if fresh {
            self.0.fresh.store(true, Ordering::Release);
        }
    }

    /// Publishes `request` on the link and returns what the gateway answered; `None` when the
    /// link is down or was lost on the way, which says nothing of whether the gateway took it.
    pub(crate) fn publish(&self, request: &Publish, wait: Duration) -> Option<Reply> {
        let driver = self
            .0
            .driver
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()?;
        let message = encode(request).ok()?;
        let (answer, answered) = mpsc::sync_channel(1);
        driver.send(Call { message, answer }).ok()?;
        let bytes = answered.recv_timeout(wait.saturating_mul(2)).ok()??;
        decode(&bytes)
    }

    /// Names who keeps the Station's accounts, or nobody.
    pub(crate) fn set_accounts(&self, desk: Option<Arc<dyn AccountDesk>>) {
        *self
            .0
            .accounts
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = desk;
    }

    /// Who keeps the Station's accounts, once named.
    pub(crate) fn accounts(&self) -> Option<Arc<dyn AccountDesk>> {
        self.0
            .accounts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Tells the gateway that this Station sealed newer revisions of the logins of `accounts`, on a thread of its own:
    /// whoever sealed them is never held up. Without a link nothing is said, and the other Stations' polls find them.
    pub(crate) fn tell_logins_moved(&self, accounts: Vec<AccountRef>, wait: Duration) {
        if accounts.is_empty() || !self.is_up() {
            return;
        }
        let link = self.clone();
        let told = thread::Builder::new()
            .name("ai6-login-moved".to_owned())
            .spawn(move || {
                for account in accounts {
                    if link.publish(&Publish::LoginMoved(account), wait).is_none() {
                        break;
                    }
                }
            });
        if let Err(error) = told {
            tracing::debug!(%error, "the gateway was not told of a login that moved");
        }
    }

    /// The link as the Station's health reports it.
    pub(crate) fn health(&self, mode: GatewayLink) -> LinkHealth {
        let up = self.is_up();
        let error = if up || !mode.dials() {
            None
        } else {
            Some(
                self.status()
                    .why
                    .clone()
                    .unwrap_or_else(|| "the link has not come up yet".to_owned()),
            )
        };
        LinkHealth {
            mode: mode.name(),
            up,
            error,
        }
    }

    /// What keeps a link the setting insists on from being up, for the Station's check-in: `None`
    /// when the link is up, or when the setting leaves it optional (`auto`) or off, which show
    /// only in [`health`](Self::health). A link that has been down no longer than `grace` is no
    /// fault (the Station has just started, or is dialling again after one ended) unless a dial
    /// has failed since.
    pub(crate) fn fault(&self, mode: GatewayLink, grace: Duration) -> Option<String> {
        if mode != GatewayLink::On || self.is_up() {
            return None;
        }
        let why = self.status().why.clone();
        let down = self
            .0
            .down_since
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .elapsed();
        if why.is_none() && down <= grace {
            return None;
        }
        Some(why.unwrap_or_else(|| "the link has not come up yet".to_owned()))
    }

    /// Notes that the link just ended.
    fn mark_down(&self) {
        *self
            .0
            .down_since
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }

    fn status(&self) -> std::sync::MutexGuard<'_, Status> {
        self.0.status.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Says why the link is not up. With `on` that is a warning, said once for each reason.
    pub(crate) fn failed(&self, mode: GatewayLink, why: &str) {
        let mut status = self.status();
        status.why = Some(why.to_owned());
        if mode == GatewayLink::On && status.said.as_deref() != Some(why) {
            tracing::warn!(
                "[publisher] gateway_link is on and this Station has no link to \
                 Universal Exports ({why}); it publishes over HTTP meanwhile"
            );
            status.said = Some(why.to_owned());
        }
    }

    fn connected(&self) {
        let mut status = self.status();
        status.why = None;
        status.said = None;
    }

    fn attach(&self, driver: SyncSender<Call>) {
        *self.0.driver.lock().unwrap_or_else(PoisonError::into_inner) = Some(driver);
    }

    fn detach(&self) {
        *self.0.driver.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn openings(&self) -> std::sync::MutexGuard<'_, Option<SyncSender<Opening>>> {
        self.0
            .openings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl ThroughGateway for LinkHandle {
    fn open(&self, station: &str, wait: Duration) -> Result<Arc<Relay>, String> {
        let down = || {
            let why = self.status().why.clone();
            format!(
                "this Station has no link to Universal Exports{}",
                why.map(|why| format!(" ({why})")).unwrap_or_default()
            )
        };
        let opener = self.openings().clone().ok_or_else(down)?;
        let metadata = encode(&Reach {
            station: station.to_owned(),
        })
        .map_err(|error| error.to_string())?;
        let (answer, opened) = mpsc::sync_channel(1);
        opener
            .send(Opening { metadata, answer })
            .map_err(|_| down())?;
        opened.recv_timeout(wait).map_err(|_| down())?
    }
}

/// What the dialing thread has: the Station's own and the gateway's coordinates.
pub(crate) struct Dialing {
    pub(crate) config: LinkConfig,
    pub(crate) handle: LinkHandle,
    pub(crate) origin: Url,
    pub(crate) token: String,
    pub(crate) tls: GatewayTrust,
    pub(crate) limits: LiveLimits,
    pub(crate) running: Arc<AtomicBool>,
    pub(crate) carry: Carry,
}

impl Dialing {
    /// Starts the thread that dials the gateway while the setting says to and the Station is
    /// ready, and dials again when the link ends, until `running` goes false.
    pub(crate) fn spawn(self) -> io::Result<JoinHandle<()>> {
        thread::Builder::new()
            .name("ai6-gateway-link".to_owned())
            .spawn(move || self.run())
    }

    fn run(&self) {
        let mut retry = Retry::new(&self.limits.get());
        while self.running.load(Ordering::Acquire) {
            let limits = self.limits.get();
            retry.tune(&limits);
            if !limits.gateway_link.dials() || !self.handle.0.ready.load(Ordering::Acquire) {
                sleep_while_running(limits.input_retry_delay.0, &self.running);
                continue;
            }
            match self.session(&limits) {
                // A link that held and ended is dialled again at once: no reason is kept for it.
                Ok(()) => retry.reset(),
                Err(why) => self.handle.failed(limits.gateway_link, &why),
            }
            retry.pause(&self.running);
        }
    }

    /// One link, from enrolment to its end. `Err` says why there was none.
    fn session(&self, limits: &PublisherLimits) -> Result<(), String> {
        if let Some(parent) = self
            .config
            .identity
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent).map_err(|error| format!("the link key: {error}"))?;
        }
        let identity = open_link_key(&self.config.identity, Method::DEFAULT)
            .map_err(|error| format!("the link key: {error}"))?;
        let offer = self.enrol(limits, &identity)?;
        let gateway: PeerId = offer
            .peer
            .parse()
            .map_err(|_| "the gateway named a link key that is not a peer ID".to_owned())?;
        let document = link_document(&self.origin, &self.tls, limits.request_timeout.0)?;
        let endpoints = endpoints(&self.origin, &offer.path, &document)?;
        let proof = Proof::builder(identity)
            .responders(Trust::pinned([gateway]))
            .build()
            .map_err(|error| format!("the link key: {error}"))?;
        let wait = limits.link_proof_wait.0;
        let mut dialer = Dialers::new(&endpoints)?;
        let link = connect(&endpoints, &mut dialer, &mut NoPreflight, wait)
            .map_err(|failure| format!("could not connect to the gateway's link: {failure}"))?;
        let result = self.serve(link.channel(), &proof, &gateway, &offer, limits);
        link.channel().close();
        result
    }

    /// Enrols the link key and learns whom to dial.
    fn enrol(&self, limits: &PublisherLimits, identity: &Identity) -> Result<Offer, String> {
        let agent = gateway_agent(&self.tls, limits.request_timeout.0);
        let url = self
            .origin
            .join(ENROLMENT_PATH)
            .map_err(|error| error.to_string())?;
        let mut response = agent
            .post(url.as_str())
            .header("Authorization", &format!("Bearer {}", self.token))
            .send_json(Enrolment {
                station: self.config.station.clone(),
                peer: identity.peer_id().to_string(),
            })
            .map_err(|error| match error {
                ureq::Error::StatusCode(503) => "this gateway serves no Station links".to_owned(),
                ureq::Error::StatusCode(404 | 405) => {
                    "this gateway does not know Station links".to_owned()
                }
                ureq::Error::StatusCode(401 | 403) => {
                    "the gateway did not accept this Station's credential".to_owned()
                }
                other => format!("the link key could not be enrolled: {other}"),
            })?;
        response
            .body_mut()
            .read_json()
            .map_err(|_| "the gateway's answer to the enrolment was not understood".to_owned())
    }

    /// Proves, introduces the Station and serves the link until it ends.
    fn serve<C: Channel>(
        &self,
        channel: &C,
        proof: &Proof,
        gateway: &PeerId,
        offer: &Offer,
        limits: &PublisherLimits,
    ) -> Result<(), String> {
        let wait = limits.link_proof_wait.0;
        let established = auth::prove_out(
            proof,
            channel,
            wait,
            proof.method().record_length(offer.max_message),
        )
        .map_err(|error| format!("the gateway did not prove itself: {error}"))?;
        let running = Arc::clone(&self.running);
        let sealed = Sealed::new(channel, established.session)
            .with_check(move || running.load(Ordering::Acquire));
        let fresh = self.handle.take_fresh();
        let hello = encode(&Hello {
            station: self.config.station.clone(),
            fresh,
        })
        .map_err(|error| error.to_string())?;
        let welcomed = sealed.send(&hello).is_ok()
            && matches!(
                sealed.receive(Some(wait)),
                Ok(Some(bytes)) if decode::<Welcome>(&bytes).is_some()
            );
        if !welcomed {
            self.handle.restore_fresh(fresh);
            sealed.close();
            return Err("the gateway did not accept the key this Station enrolled".to_owned());
        }
        self.handle.connected();
        let id = gateway.to_string();
        let store = GatewayOnly(id.clone());
        let carry = Arc::clone(&self.carry);
        let accounts = self.handle.clone();
        let services = Services::default()
            .with(ORDERS, Box::new(move |stream, _| carrying(stream, &carry)))
            .with(
                SIGN_IN,
                Box::new(move |stream, _| match accounts.accounts() {
                    Some(desk) => desk.sign_in(stream),
                    None => stream.close_with(
                        CloseReason::Refused,
                        "this Station takes no sign-in yet: it is starting or stopping",
                    ),
                }),
            );
        let host = Host {
            store: &store,
            services: &services,
            events: &NoEvents,
        };
        let mut options = Options::default();
        options.limits.max_message = offer.max_message;
        options.limits.heartbeat = Some(Heartbeat::new(
            limits.link_heartbeat.0,
            limits.link_heartbeat_misses,
        ));
        let (handle, running) = (self.handle.clone(), Arc::clone(&self.running));
        let request_wait = limits.request_timeout.0;
        handle.0.serving.store(true, Ordering::Release);
        link::serve_with(&sealed, Side::Dialed, options, None, &id, &host, |mux| {
            thread::scope(|scope| {
                scope.spawn(|| open_nodes(mux, &handle));
                drive(mux, &handle, &running, request_wait);
                // Without its publishing stream this is not the link the Station set out to hold:
                // end it, and dial again.
                *handle.openings() = None;
                sealed.close();
            });
        });
        handle.0.serving.store(false, Ordering::Release);
        handle.mark_down();
        handle.detach();
        sealed.close();
        Ok(())
    }
}

/// The peers the Station lets open streams: the gateway it pinned, for its orders and the sign-ins of people.
struct GatewayOnly(String);

impl PeerStore for GatewayOnly {
    fn get(&self, peer: &str) -> Result<Option<PeerRecord>, cabuya::Error> {
        Ok((peer == self.0).then(|| PeerRecord::new(peer).granting(ORDERS).granting(SIGN_IN)))
    }

    fn put(&self, _: &PeerRecord) -> Result<(), cabuya::Error> {
        Err(cabuya::Error::Identity(
            "the Station's link trusts only the gateway it enrolled with".into(),
        ))
    }

    fn remove(&self, _: &str) -> Result<(), cabuya::Error> {
        Err(cabuya::Error::Identity(
            "the Station's link trusts only the gateway it enrolled with".into(),
        ))
    }
}

/// Opens the `diptel/1` stream and answers the requests the Station's workers hand it, one at a
/// time, until the link ends. A request the link failed on is answered `None`, and the driver
/// stops: the link is lost, and the worker publishes that request over HTTP.
fn drive<C: Channel>(mux: &Mux<'_, C>, handle: &LinkHandle, running: &AtomicBool, wait: Duration) {
    let Ok(stream) = mux.open(DIPTEL) else {
        return;
    };
    let (driver, calls) = mpsc::sync_channel::<Call>(1);
    handle.attach(driver);
    while running.load(Ordering::Acquire) && matches!(mux.link_state(), LinkState::Up) {
        match calls.recv_timeout(Duration::from_millis(100)) {
            Ok(call) => {
                let answer = stream
                    .send(&call.message)
                    .ok()
                    .and_then(|()| stream.receive(Some(wait)).ok().flatten());
                let failed = answer.is_none();
                let _ = call.answer.send(answer);
                if failed {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    handle.detach();
    stream.close();
}

/// Opens the streams to other Stations' nodes this Station asks for, until the link ends or the
/// handle takes the way to ask away. Each stream is carried by threads of its own, which end with
/// the stream or the link.
fn open_nodes<C: Channel>(mux: &Mux<'_, C>, handle: &LinkHandle) {
    let (opener, openings) = mpsc::sync_channel::<Opening>(1);
    *handle.openings() = Some(opener);
    let settings = BohioSettings::default();
    thread::scope(|scope| {
        let mut carried: Vec<Weak<Relay>> = Vec::new();
        while matches!(mux.link_state(), LinkState::Up) {
            match openings.recv_timeout(Duration::from_millis(100)) {
                Ok(Opening { metadata, answer }) => {
                    let opened = mux
                        .open_with(BOHIO_NODE, &metadata)
                        .map(|stream| {
                            relay_with(scope, Arc::new(stream), &settings, |stream| {
                                cabuya::mux::Stream::end(stream)
                            })
                        })
                        .map_err(|failure| {
                            format!("the link to Universal Exports opened no stream: {failure}")
                        });
                    carried.retain(|held| held.strong_count() > 0);
                    if let Ok(relay) = &opened {
                        carried.push(Arc::downgrade(relay));
                    }
                    if let Err(mpsc::SendError(Ok(relay))) = answer.send(opened) {
                        relay.close();
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        for relay in carried.iter().filter_map(Weak::upgrade) {
            relay.close();
        }
    });
}

/// Answers each order the gateway sends on an `orders/1` stream, one at a time, until the
/// stream ends: the order is carried out, and what the Station did is the answer.
fn carrying(stream: &dyn cabuya::mux::LinkStream, carry: &Carry) {
    while let Ok(Some(message)) = stream.receive(None) {
        let Some(answer) = carried(carry, &message) else {
            break;
        };
        if stream.send(&answer).is_err() {
            break;
        }
    }
    stream.close();
}

/// What the Station answers one `orders/1` message: the [`Done`] of the order it holds, as wire
/// bytes; `None` for a message that is no order, which ends the stream.
fn carried(carry: &Carry, message: &[u8]) -> Option<Vec<u8>> {
    let Handed { order, frame } = decode(message)?;
    encode(&carry(order, frame.0)).ok()
}

/// The guatiao value the gateway at `origin` answers at `path`.
pub(crate) fn fetch<T: FromWalk>(
    origin: &Url,
    trust: &GatewayTrust,
    path: &str,
    wait: Duration,
) -> Result<T, String> {
    let url = origin.join(path).map_err(|error| error.to_string())?;
    let mut response = gateway_agent(trust, wait)
        .get(url.as_str())
        .header("Accept", GUATIAO_MEDIA_TYPE)
        .call()
        .map_err(|error| error.to_string())?;
    let bytes = response
        .body_mut()
        .read_to_vec()
        .map_err(|error| error.to_string())?;
    decode(&bytes).ok_or_else(|| "its answer was not understood".to_owned())
}

/// How the links of the gateway at `origin` can be dialled.
pub(crate) fn link_document(
    origin: &Url,
    trust: &GatewayTrust,
    wait: Duration,
) -> Result<LinkDocument, String> {
    fetch(origin, trust, DOCUMENT_PATH, wait)
        .map_err(|why| format!("the gateway's link document could not be read: {why}"))
}

/// The endpoints the link document offers, for the origin the Station enrols at: the origin's
/// own address for a WebSocket, and its host with the UDP port the document names for WebTransport.
pub(crate) fn endpoints(
    origin: &Url,
    path: &str,
    document: &LinkDocument,
) -> Result<Endpoints, String> {
    let mut builder = Endpoints::builder();
    for transport in &document.transports {
        match transport {
            Transport::WebSocket => {
                let url = link_url(origin, path)?;
                builder = builder
                    .allow_plain_websocket(url.scheme() == "ws")
                    .websocket(url.as_str());
            }
            Transport::WebTransport { port } => {
                let mut url = origin.join(path).map_err(|error| error.to_string())?;
                url.set_scheme("https")
                    .map_err(|()| "the gateway's origin has no WebTransport scheme".to_owned())?;
                url.set_port(Some(*port))
                    .map_err(|()| "the gateway's origin names no host".to_owned())?;
                builder = builder.webtransport(url.as_str());
            }
        }
    }
    builder
        .build()
        .map_err(|error| format!("the gateway's link document offers no usable transport: {error}"))
}

/// The two drivers a link may open on, each built only when the endpoints use it.
pub(crate) struct Dialers {
    websocket: Option<websocket::Dialer>,
    webtransport: Option<webtransport::Dialer>,
}

impl Dialers {
    pub(crate) fn new(endpoints: &Endpoints) -> Result<Self, String> {
        let mut transport = TransportLimits::default();
        transport.max_message = auth::MAX_PROOF_MESSAGE;
        let websocket = match endpoints.websocket() {
            Some(url) => {
                let mut dialer = websocket::Dialer::builder()
                    .limits(transport)
                    .frames(Frames::Binary);
                if url.scheme() == "wss" {
                    dialer = dialer.tls(tls_client()?);
                }
                Some(dialer.build().map_err(|error| error.to_string())?)
            }
            None => None,
        };
        let webtransport = match endpoints.webtransport() {
            Some(_) => Some(
                webtransport::Dialer::builder(ClientTrust::Config(tls_client()?))
                    .limits(transport)
                    .build()
                    .map_err(|error| format!("WebTransport could not be set up: {error:?}"))?,
            ),
            None => None,
        };
        Ok(Self {
            websocket,
            webtransport,
        })
    }
}

impl DialerKind for Dialers {
    type Connection = Box<dyn Channel>;

    fn dial(
        &mut self,
        kind: Kind,
        endpoint: &Url,
        timeout: Duration,
    ) -> Result<Self::Connection, Failure> {
        match kind {
            Kind::WebTransport => {
                let dialer = self.webtransport.as_mut().ok_or(Failure::Unsupported)?;
                Ok(Box::new(dialer.dial(kind, endpoint, timeout)?))
            }
            // The WebSocket driver refuses any kind but its own.
            other => {
                let dialer = self.websocket.as_mut().ok_or(Failure::Unsupported)?;
                Ok(Box::new(dialer.dial(other, endpoint, timeout)?))
            }
        }
    }
}

/// The WebSocket address of the link the gateway offered: the origin's with its scheme, and `path`.
fn link_url(origin: &Url, path: &str) -> Result<Url, String> {
    let mut url = origin.join(path).map_err(|error| error.to_string())?;
    let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
    url.set_scheme(scheme)
        .map_err(|()| "the gateway's origin has no WebSocket scheme".to_owned())?;
    Ok(url)
}

/// The TLS settings of a `wss://` link: the proof of the gateway's key, pinned from the HTTPS
/// enrolment, decides who answers, so the certificate is not what is trusted.
fn tls_client() -> Result<Arc<rustls::ClientConfig>, String> {
    let built = coqui_peer_tls::ClientBuilder::new()
        .server(coqui_peer_tls::Trust::AnyWithKeyProof)
        .build()
        .map_err(|error| error.to_string())?;
    Ok(Arc::new(built.config))
}

#[cfg(test)]
mod tests {
    use ai6_diptel::station::ControlReport;

    use super::*;

    #[cfg(unix)]
    #[test]
    fn the_link_key_is_made_for_its_owner_alone_and_opens_again_as_the_same_key() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway-link-identity");
        let made = open_link_key(&path, Method::DEFAULT).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let again = open_link_key(&path, Method::DEFAULT).unwrap();
        assert_eq!(again.peer_id(), made.peer_id());
    }

    #[test]
    fn what_a_station_was_handed_is_asked_for_once_by_whoever_asks_first() {
        let handle = LinkHandle::new();
        assert!(handle.take_fresh());
        assert!(!handle.take_fresh(), "the link finds it asked for already");
        // A link the gateway did not welcome gives it back.
        handle.restore_fresh(true);
        assert!(handle.take_fresh());
        handle.restore_fresh(false);
        assert!(!handle.take_fresh());
    }

    /// What the Station does with `order`, as the test carries it out.
    fn carry() -> Carry {
        Arc::new(|order, frame| match order {
            Order::Control => Done::Control(ControlReport::new(
                "hq",
                "rejected",
                None,
                Some("not now".to_owned()),
            )),
            Order::Input { .. } => Done::Input {
                taken: frame == b"keys",
            },
            Order::LoginMoved(_) => Done::LoginMoved,
        })
    }

    /// The message the gateway sends for `order` and `frame`.
    fn handed(order: Order, frame: &[u8]) -> Vec<u8> {
        encode(&Handed {
            order,
            frame: guatiao::Bytes(frame.to_vec()),
        })
        .unwrap()
    }

    #[test]
    fn an_order_is_answered_with_what_the_station_did() {
        let carry = carry();
        let done_of = |message: Vec<u8>| decode::<Done>(&carried(&carry, &message).unwrap());

        assert_eq!(
            done_of(handed(Order::Control, b"frame")),
            Some(Done::Control(ControlReport::new(
                "hq",
                "rejected",
                None,
                Some("not now".to_owned())
            ))),
            "a control the Station rejected is answered with its reason"
        );
        let input = Order::Input {
            operation_id: "G".to_owned(),
            mission_id: "m".to_owned(),
            run_id: "r".to_owned(),
        };
        assert_eq!(
            done_of(handed(input.clone(), b"keys")),
            Some(Done::Input { taken: true })
        );
        assert_eq!(
            done_of(handed(input, b"other")),
            Some(Done::Input { taken: false })
        );
        // A message that is no order is not carried out, and ends the stream.
        assert!(carried(&carry, b"not an order").is_none());
    }

    #[test]
    fn the_frame_of_an_order_reaches_the_station_as_the_gateway_sent_it() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let carry: Carry = {
            let seen = Arc::clone(&seen);
            Arc::new(move |_, frame| {
                *seen.lock().unwrap() = frame;
                Done::Input { taken: true }
            })
        };
        let frame: Vec<u8> = (0..=255).collect();
        let message = handed(Order::Control, &frame);
        assert!(
            message.windows(frame.len()).any(|window| window == frame),
            "the frame is in the message as it is"
        );
        carried(&carry, &message).unwrap();
        assert_eq!(*seen.lock().unwrap(), frame);
    }

    fn document(transports: Vec<Transport>) -> LinkDocument {
        LinkDocument { transports }
    }

    #[test]
    fn the_link_is_dialled_on_each_transport_the_document_offers() {
        let origin: Url = "https://gateway.example/".parse().unwrap();
        let both = endpoints(
            &origin,
            "v1/links/station",
            &document(vec![
                Transport::WebTransport { port: 4433 },
                Transport::WebSocket,
            ]),
        )
        .unwrap();
        assert_eq!(
            both.webtransport().map(Url::as_str),
            Some("https://gateway.example:4433/v1/links/station")
        );
        assert_eq!(
            both.websocket().map(Url::as_str),
            Some("wss://gateway.example/v1/links/station")
        );
        let socket = endpoints(
            &origin,
            "v1/links/station",
            &document(vec![Transport::WebSocket]),
        )
        .unwrap();
        assert!(socket.webtransport().is_none());
        assert!(
            endpoints(&origin, "v1/links/station", &document(Vec::new())).is_err(),
            "a document that offers nothing is no link"
        );
    }

    #[test]
    fn a_node_is_not_reached_before_the_link_is_up_and_the_reason_is_said() {
        let handle = LinkHandle::new();
        let wait = Duration::from_millis(50);
        let why = handle.open("worker", wait).unwrap_err();
        assert!(why.contains("no link to Universal Exports"), "{why}");
        handle.failed(GatewayLink::Auto, "the gateway refused the key");
        let why = handle.open("worker", wait).unwrap_err();
        assert!(why.contains("the gateway refused the key"), "{why}");
    }

    #[test]
    fn a_request_finds_no_link_before_one_is_up() {
        let handle = LinkHandle::new();
        assert!(!handle.is_up());
        let request = Publish::Terminal {
            run_id: "run".to_owned(),
            sequence: 1,
            frame: guatiao::Bytes(b"x".to_vec()),
        };
        assert!(
            handle
                .publish(&request, Duration::from_millis(10))
                .is_none()
        );
        let health = handle.health(GatewayLink::Off);
        assert_eq!((health.mode, health.up, health.error), ("off", false, None));
        let health = handle.health(GatewayLink::Auto);
        assert!(
            health.error.is_some(),
            "a Station that dials and has no link says so"
        );
    }

    #[test]
    fn only_a_link_the_setting_insists_on_is_a_fault() {
        let handle = LinkHandle::new();
        let grace = Duration::from_secs(3_600);
        assert_eq!(
            handle.fault(GatewayLink::On, grace),
            None,
            "not at start, nor while one dial is young"
        );
        handle.failed(GatewayLink::On, "the gateway refused the key");
        assert_eq!(
            handle.fault(GatewayLink::On, grace).as_deref(),
            Some("the gateway refused the key"),
            "a dial that failed is a fault at once"
        );
        assert_eq!(
            handle.fault(GatewayLink::Auto, grace),
            None,
            "auto stays quiet"
        );
        assert_eq!(handle.fault(GatewayLink::Off, grace), None);
        handle.0.serving.store(true, Ordering::Release);
        assert_eq!(
            handle.fault(GatewayLink::On, grace),
            None,
            "a link that is up is none"
        );
    }

    #[test]
    fn a_link_that_stays_down_past_the_grace_is_a_fault_with_no_reason_kept() {
        let handle = LinkHandle::new();
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(
            handle
                .fault(GatewayLink::On, Duration::from_millis(5))
                .as_deref(),
            Some("the link has not come up yet")
        );
        assert_eq!(handle.fault(GatewayLink::On, Duration::from_secs(60)), None);
        handle.mark_down();
        assert_eq!(
            handle.fault(GatewayLink::On, Duration::from_millis(5)),
            None,
            "a link that just ended is being dialled again"
        );
    }
}
