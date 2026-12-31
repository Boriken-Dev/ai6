//! The link a Station holds open to this gateway.
//!
//! A Station enrols the key of its link over HTTP, proved as every Station request is
//! (`POST /v1/station/link`), and then dials `GET /v1/links/station`. The link proves that key,
//! names the Station in its first sealed message and is served only when the key is the one
//! enrolled for that Station: a key enrolled for another, or for none, is refused. The Station
//! link may be enrolled at one gateway and dialled at another: the enrolment lives in the Registry
//! (`ai6::StationLinkStore`), with the certificate serial (or the shared token) that made it.
//!
//! Each gateway keeps one in-process copy of the enrolments, refreshed by one poller every
//! `station_recheck`; a link reads the copy, never the Registry, and ends when the copy is older
//! than `station_link_staleness`. A link holds while the copy names its key, its enrolment
//! revision and its epoch (raised by each newer link, on any gateway), while no root has revoked
//! the certificate that enrolled it and while the shared token, if that enrolled it, is accepted.
//! What is still per process: Run registrations and viewer connections. Input typed at a Run goes
//! to the Station through the relay (`station:<id>` mail), so it is taken at whichever gateway the
//! Station is linked or polling at.
//!
//! The link is served on a WebSocket, and on WebTransport when `[unex.link] webtransport` names a
//! UDP address; `GET /v1/links` is the document that tells a Station which. Every message on it is
//! a guatiao value in guatiao's wire form (`ai6::wire::link`).
//!
//! `diptel/1`, opened by the Station, carries what its Runs publish, answered as the HTTP routes
//! answer it (same helpers, same statuses). `orders/1`, opened here, carries what this gateway
//! asks of the Station: each control and each terminal input is a `Handed` order whose frame is
//! carried as it is, and its answer is what the Station did. While a Station's link is up its
//! controls and inputs go this way; when it is not, the Station polls the HTTP routes as before.
//!
//! `bohio-node/1`, opened by the Station, is joined to the link another Station's node holds here
//! ([`crate::node_link`]). A node's own link is accepted on the same listeners, told apart by its
//! path on a WebSocket and by its first sealed message on WebTransport.

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use ai6::directorates::registry::factors::FactorStore;
use ai6::directorates::registry::station_links::{StationLinkRecord, StationLinkStore};
use ai6::wire::link::{
    BOHIO_NODE, DIPTEL, Done, Enrolment, GUATIAO_MEDIA_TYPE, Handed, Hello, LINK_PATH,
    LinkDocument, NodeHello, ORDERS, Offer, Order, Publish, Reply, Transport, Welcome, decode,
    encode,
};
use ai6_diptel::control_frames;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Extension, Path as RoutePath, State};
use cabuya::auth::{self, Proof, Sealed};
use cabuya::link::{self, Host, Options, Services};
use cabuya::mux::{Heartbeat, LinkState, Mux, Side};
use cabuya::peers::{NoEvents, PeerRecord, PeerStore};
use coqui_peer::PeerId;
use coqui_transport_web::Channel;
use tokio::runtime::Handle;

use super::*;
use crate::account_sign_in::{self, Said};
use crate::browser_link::{message_bytes, mux_record_bytes, record_bytes, spawn_link};
use crate::moneypenny::links::socket::SocketChannel;
use crate::moneypenny::mcp::shown_name;
use crate::node_link::{self, Opener};
use crate::relay::MailBody;
use crate::station_auth::StationCaller;

/// The least a pump waits for work, so a setting of zero cannot make it spin.
const LEAST_WAIT: Duration = Duration::from_millis(50);

/// This process's copy of the Station enrolments: one poller refreshes it, and every link reads
/// it, so the Registry is asked once per interval however many links there are.
pub(crate) struct LinkCache {
    source: Arc<dyn FactorStore + Send + Sync>,
    state: Mutex<CacheState>,
}

#[derive(Default)]
struct CacheState {
    records: HashMap<String, StationLinkRecord>,
    /// What the Registry's changes were last read up to.
    cursor: u64,
    /// When the Registry last answered.
    fresh_at: Option<Instant>,
    /// When a failure of the Registry was last said.
    said_at: Option<Instant>,
}

/// Whether `a` is a later state of an enrolment than `b`.
fn later(a: &StationLinkRecord, b: &StationLinkRecord) -> bool {
    (a.revision, a.epoch, a.removed_at.is_some()) > (b.revision, b.epoch, b.removed_at.is_some())
}

impl LinkCache {
    pub(crate) fn new(source: Arc<dyn FactorStore + Send + Sync>) -> Self {
        Self {
            source,
            state: Mutex::default(),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, CacheState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads what the Registry says moved since the last read.
    pub(crate) fn poll(&self) -> io::Result<()> {
        let after = self.state().cursor;
        let changes = self.source.station_link_changes(after)?;
        let mut state = self.state();
        let mut next: HashMap<String, StationLinkRecord> = if changes.complete {
            HashMap::new()
        } else {
            std::mem::take(&mut state.records)
        };
        for record in changes.records {
            match next.get(&record.station) {
                Some(held) if later(held, &record) => {}
                _ => {
                    next.insert(record.station.clone(), record);
                }
            }
        }
        if changes.complete {
            // What this process was told of since it asked stays if it is later than the answer.
            for (station, held) in std::mem::take(&mut state.records) {
                if next.get(&station).is_some_and(|read| later(&held, read)) {
                    next.insert(station, held);
                }
            }
        }
        state.records = next;
        state.cursor = changes.cursor;
        state.fresh_at = Some(Instant::now());
        Ok(())
    }

    /// The enrolment of `station` as the Registry last said, unless it was said longer ago than
    /// `staleness`: with nothing recent to go by, nothing is served.
    pub(crate) fn current(&self, station: &str, staleness: Duration) -> Option<StationLinkRecord> {
        let state = self.state();
        if state.fresh_at?.elapsed() > staleness {
            return None;
        }
        state
            .records
            .get(station)
            .filter(|record| record.standing())
            .cloned()
    }

    /// Takes what this process itself wrote, so its own links see it at once.
    pub(crate) fn note(&self, record: StationLinkRecord) {
        let mut state = self.state();
        match state.records.get(&record.station) {
            Some(held) if later(held, &record) => {}
            _ => {
                state.records.insert(record.station.clone(), record);
            }
        }
    }

    /// Says that the Registry could not be read, once in `every`.
    fn failed(&self, error: &io::Error, every: Duration) {
        let mut state = self.state();
        if state.said_at.is_some_and(|at| at.elapsed() < every) {
            return;
        }
        state.said_at = Some(Instant::now());
        tracing::warn!(
            %error,
            "the Station enrolments cannot be read from the Registry; Station links end once \
             what was last read is older than [unex.gateway] station_link_staleness"
        );
    }
}

/// What this gateway holds of its Stations' links: which Station has a link up here, and how many
/// have not proved a key yet. The keys are enrolled in the Registry; the copy of them is the cache.
#[derive(Default)]
pub(crate) struct StationLinks {
    held: Mutex<Held>,
    cache: OnceLock<Arc<LinkCache>>,
    /// The UDP port the Station links are served on over WebTransport; 0 while none is.
    webtransport: AtomicU16,
}

#[derive(Default)]
struct Held {
    /// The live link of each Station, by the flag that ends it.
    proven: HashMap<String, Arc<AtomicBool>>,
    unproven: usize,
}

impl StationLinks {
    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The copy of the enrolments, made (and its poller started) the first time it is asked for;
    /// `None` for a gateway with no Registry.
    pub(crate) fn cache(&self, gateway: &Gateway) -> Option<Arc<LinkCache>> {
        let registry = gateway.registry.clone()?;
        Some(Arc::clone(self.cache.get_or_init(|| {
            let cache = Arc::new(LinkCache::new(registry));
            spawn_poller(Arc::downgrade(&cache), gateway);
            cache
        })))
    }

    /// A place among the links that proved nothing yet, or `None` when `limit` is used up.
    fn admit(self: &Arc<Self>, limit: ai6::Limit, wait: Duration) -> Option<Unproven> {
        let mut held = self.held();
        if !limit.allows(held.unproven + 1) {
            return None;
        }
        held.unproven += 1;
        Some(Unproven {
            links: Arc::clone(self),
            deadline: Instant::now() + wait,
        })
    }

    /// The place of `station`'s link once it proved the key enrolled for it. A link the Station
    /// already holds is ended: the new one is the Station's, and the old may be half open.
    /// `None` when `limit` links of other Stations hold the places.
    fn take_place(self: &Arc<Self>, station: &str, limit: ai6::Limit) -> Option<Place> {
        let mut held = self.held();
        if !held.proven.contains_key(station) && !limit.allows(held.proven.len() + 1) {
            return None;
        }
        let ended = Arc::new(AtomicBool::new(false));
        if let Some(old) = held.proven.insert(station.to_owned(), Arc::clone(&ended)) {
            old.store(true, Ordering::SeqCst);
        }
        Some(Place {
            links: Arc::clone(self),
            station: station.to_owned(),
            ended,
        })
    }
}

/// Reads the Registry into `cache` every `station_recheck` for as long as the cache is held, and
/// has the gateway's trust read the revocations in it.
fn spawn_poller(cache: Weak<LinkCache>, gateway: &Gateway) {
    let config = Arc::clone(&gateway.config);
    #[cfg(feature = "cli")]
    let (trust, registry) = (gateway.secret_trust.clone(), gateway.registry.clone());
    let _ = std::thread::Builder::new()
        .name("station-link-cache".to_owned())
        .spawn(move || {
            loop {
                let Some(cache) = cache.upgrade() else {
                    return;
                };
                let limits = config.unex().gateway.clone();
                if let Err(error) = cache.poll() {
                    cache.failed(&error, limits.station_link_staleness.0);
                }
                #[cfg(feature = "cli")]
                if let (Some(registry), Ok(now)) = (&registry, unix_timestamp()) {
                    let _ = trust.refresh_revocations(registry.as_ref(), now);
                }
                drop(cache);
                std::thread::sleep(limits.station_recheck.0.max(LEAST_WAIT));
            }
        });
}

/// The place of a link that has not proved a key, with the one deadline that covers the proof
/// and the Station's naming itself.
pub(crate) struct Unproven {
    links: Arc<StationLinks>,
    deadline: Instant,
}

impl Unproven {
    pub(crate) fn left(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
}

impl Drop for Unproven {
    fn drop(&mut self) {
        let mut held = self.links.held();
        held.unproven = held.unproven.saturating_sub(1);
    }
}

/// The place of a Station's proven link, held while it serves.
struct Place {
    links: Arc<StationLinks>,
    station: String,
    ended: Arc<AtomicBool>,
}

impl Place {
    fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut held = self.links.held();
        if held
            .proven
            .get(&self.station)
            .is_some_and(|flag| Arc::ptr_eq(flag, &self.ended))
        {
            held.proven.remove(&self.station);
        }
        self.ended.store(true, Ordering::SeqCst);
    }
}

/// Why a link was not served.
enum Refusal {
    /// The Registry holds another key, another credential's enrolment or none.
    NotEnrolled,
    /// The credential that enrolled the key no longer stands.
    Credential,
    /// The Registry could not be read.
    Registry(io::Error),
}

/// What a link may do: exactly what the Station's enrolled key is granted, while the enrolment
/// stands. It pins the enrolment's revision and the link's own epoch: a key enrolled again, or a
/// newer link of the Station anywhere, is a different one, and this link ends.
struct Binding {
    gateway: Gateway,
    cache: Arc<LinkCache>,
    station: String,
    caller: StationCaller,
    peer: String,
    revision: u64,
    epoch: u64,
}

impl Binding {
    /// Binds the link that proved `peer` for `station` to the Registry's enrolment, raising the
    /// epoch so any older link of the Station ends.
    fn of(
        gateway: &Gateway,
        cache: Arc<LinkCache>,
        station: &str,
        peer: &str,
    ) -> Result<Self, Refusal> {
        let limits = gateway.config.unex().gateway.clone();
        cache.poll().map_err(Refusal::Registry)?;
        let held = cache
            .current(station, limits.station_link_staleness.0)
            .filter(|held| held.peer == peer)
            .ok_or(Refusal::NotEnrolled)?;
        if !gateway.station_credential_stands(station, held.serial) {
            return Err(Refusal::Credential);
        }
        let registry = gateway.registry.clone().ok_or(Refusal::NotEnrolled)?;
        let claimed = registry
            .claim_station_link(station, peer, held.revision)
            .map_err(Refusal::Registry)?
            .ok_or(Refusal::NotEnrolled)?;
        cache.note(claimed.clone());
        Ok(Self {
            gateway: gateway.clone(),
            cache,
            station: station.to_owned(),
            caller: match claimed.serial {
                Some(serial) => StationCaller::Station {
                    id: station.to_owned(),
                    serial,
                },
                None => StationCaller::Shared,
            },
            peer: peer.to_owned(),
            revision: claimed.revision,
            epoch: claimed.epoch,
        })
    }

    /// Whether the enrolment this link proved still stands, by the copy of the Registry: the same
    /// key, revision and epoch, from a credential that holds. A copy that is too old holds none.
    fn enrolled(&self) -> bool {
        let staleness = self.gateway.config.unex().gateway.station_link_staleness.0;
        self.cache
            .current(&self.station, staleness)
            .is_some_and(|held| {
                held.peer == self.peer
                    && held.revision == self.revision
                    && held.epoch == self.epoch
                    && self
                        .gateway
                        .station_credential_stands(&self.station, held.serial)
            })
    }
}

impl PeerStore for Binding {
    fn get(&self, peer: &str) -> Result<Option<PeerRecord>, cabuya::Error> {
        Ok((peer == self.peer && self.enrolled()).then(|| {
            PeerRecord::new(peer)
                .granting(DIPTEL)
                .granting(BOHIO_NODE)
                .claiming("station", &self.station)
        }))
    }

    fn put(&self, _: &PeerRecord) -> Result<(), cabuya::Error> {
        Err(cabuya::Error::Identity(
            "a Station enrols its link key over HTTP".into(),
        ))
    }

    fn remove(&self, _: &str) -> Result<(), cabuya::Error> {
        Err(cabuya::Error::Identity(
            "a Station's link key is replaced by enrolling another".into(),
        ))
    }
}

/// `POST /v1/station/link`: enrols the key a Station links with and says where to dial and whom
/// to expect. A certified Station enrols its own key only, and a re-enrolment replaces the key;
/// the shared token may not replace what a certificate enrolled (`403`). The enrolment is kept in
/// the Registry, with the serial of the certificate that made it, so the link may be dialled at
/// any gateway sharing it. A key that changes is audited before it is written.
pub(crate) async fn enrol(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Json(request): Json<Enrolment>,
) -> Result<Json<Offer>, ApiError> {
    gateway.authenticate_station(bearer(&headers)?)?;
    caller.admits(&request.station)?;
    ai6::StationSettings::try_new(request.station.clone(), 1)
        .map_err(|_| ApiError::bad_request())?;
    let peer: PeerId = request.peer.parse().map_err(|_| ApiError::bad_request())?;
    let browser = gateway
        .browser_links
        .clone()
        .ok_or_else(ApiError::unavailable)?;
    let peer = peer.to_string();
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let cache = gateway
        .station_links
        .cache(&gateway)
        .ok_or_else(ApiError::unavailable)?;
    let (serial, actor) = match &caller {
        StationCaller::Station { id, serial } => {
            (Some(*serial), format!("station:{id} serial {serial}"))
        }
        StationCaller::Shared => (None, "shared-token".to_owned()),
    };
    let (station, at) = (request.station.clone(), unix_timestamp()?);
    let record = tokio::task::spawn_blocking(move || -> io::Result<StationLinkRecord> {
        // What is held already is read first: the same key is no write and no audit.
        if let Some(held) = registry.station_link(&station)? {
            if held.serial.is_some() && serial.is_none() {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "certified"));
            }
            if held.peer == peer && held.serial == serial {
                return Ok(held);
            }
        }
        registry.record_audit(&ai6::AuditRecord {
            id: Uuid::new_v4().to_string(),
            actor,
            action: "station.link.enrol".to_owned(),
            operation: String::new(),
            resource: Some(format!("station:{station}")),
            target: peer.clone(),
            at,
        })?;
        registry
            .enrol_station_link(&station, &peer, serial, at)
            .map(|enrolled| enrolled.record)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|error| match error.kind() {
        io::ErrorKind::PermissionDenied => ApiError::forbidden(),
        _ => ApiError::internal(),
    })?;
    cache.note(record);
    Ok(Json(Offer {
        peer: browser.proof().peer_id().to_string(),
        path: LINK_PATH.to_owned(),
        max_message: message_bytes(&gateway),
    }))
}

/// `DELETE /v1/user/stations/{station_id}/link`: removes the enrolment of a Station, which ends
/// its links on every gateway within `station_recheck`; the Station enrols again by its next
/// request. Needs `config.manage` on the Station; audited as `station.link.remove`.
pub(crate) async fn unlink(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    RoutePath(station_id): RoutePath<String>,
) -> Result<StatusCode, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    authorize_resource_action(
        &gateway,
        person.clone(),
        format!("station:{station_id}"),
        "config.manage",
    )
    .await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let cache = gateway.station_links.cache(&gateway);
    let (station, at) = (station_id.clone(), unix_timestamp()?);
    let audit = ai6::AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: "station.link.remove".to_owned(),
        operation: String::new(),
        resource: Some(format!("station:{station_id}")),
        target: "link".to_owned(),
        at,
    };
    let removed = tokio::task::spawn_blocking(move || -> io::Result<bool> {
        registry.record_audit(&audit)?;
        let removed = registry.remove_station_link(&station, at)?;
        // This gateway's links end at once, not at the next poll.
        if let Some(cache) = cache {
            cache.poll()?;
        }
        Ok(removed)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    if removed {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

/// `POST /v1/user/stations/{station_id}/certificate`: asks the Station that holds M's key to renew
/// this Station's certificate, which it does at its next check-in. Needs `station.enroll` on the
/// Station; audited as `station.certificate.renew`. 409, saying why, for a Station that has none
/// to renew.
pub(crate) async fn renew_certificate(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    RoutePath(station_id): RoutePath<String>,
) -> Result<StatusCode, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    authorize_resource_action(
        &gateway,
        person.clone(),
        format!("station:{station_id}"),
        "station.enroll",
    )
    .await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let at = unix_timestamp()?;
    let actor = crate::actor_of(&person);
    let audit = ai6::AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: actor.clone(),
        action: "station.certificate.renew".to_owned(),
        operation: String::new(),
        resource: Some(format!("station:{station_id}")),
        target: station_id.clone(),
        at,
    };
    tokio::task::spawn_blocking(move || {
        use ai6::directorates::q::sealing::{VaultError, ask_station_renewal};
        registry
            .record_audit(&audit)
            .map_err(|_| ApiError::internal())?;
        ask_station_renewal(registry.as_ref(), &station_id, &actor, at).map_err(|error| match error
        {
            VaultError::Uncertified(..) => {
                ApiError::refused(StatusCode::CONFLICT, error.to_string())
            }
            _ => ApiError::internal(),
        })
    })
    .await
    .map_err(|_| ApiError::internal())??;
    Ok(StatusCode::ACCEPTED)
}

/// `GET /v1/links`: how the Station link can be dialled, as a guatiao value in its wire form: the
/// transports this gateway offers, WebTransport first when it listens for it, and the WebSocket
/// always. It says nothing a Station could not learn by dialling, so it asks for no proof.
pub(crate) async fn document(State(gateway): State<Gateway>) -> Result<Response, ApiError> {
    gateway
        .browser_links
        .as_ref()
        .ok_or_else(ApiError::unavailable)?;
    let mut transports = Vec::new();
    let port = gateway.station_links.webtransport.load(Ordering::SeqCst);
    if port != 0 {
        transports.push(Transport::WebTransport { port });
    }
    transports.push(Transport::WebSocket);
    let body = encode(&LinkDocument { transports }).map_err(|_| ApiError::internal())?;
    Ok((
        [(
            axum::http::header::CONTENT_TYPE,
            HeaderValue::from_static(GUATIAO_MEDIA_TYPE),
        )],
        body,
    )
        .into_response())
}

impl Gateway {
    /// Starts the opt-in UDP listener Station links may also be dialled on, and has
    /// `GET /v1/links` offer it. Drop the returned guard to stop accepting links.
    ///
    /// # Errors
    ///
    /// Station links are off, TLS or the UDP listener could not start, or no Tokio runtime is
    /// active.
    pub fn start_station_webtransport(
        &self,
        address: SocketAddr,
        tls: Arc<rustls::ServerConfig>,
    ) -> io::Result<StationWebTransport> {
        let browser = self
            .browser_links
            .clone()
            .ok_or_else(|| io::Error::other("Station links are off"))?;
        let runtime = Handle::try_current().map_err(io::Error::other)?;
        let gateway = self.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let (ready, waiting) = std::sync::mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("station-webtransport".into())
            .spawn(move || {
                let limits = gateway.config.unex().gateway.clone();
                let mut transport = coqui_transport_web::Limits::default();
                transport.max_message = record_bytes();
                transport.handshake = limits.station_proof_wait.0;
                let listener = coqui_transport_web::webtransport::Listener::builder(address, tls)
                    .limits(transport)
                    .build();
                let listener = match listener {
                    Ok(listener) => listener,
                    Err(error) => {
                        let _ = ready.send(Err(io::Error::other(error)));
                        return;
                    }
                };
                let _ = ready.send(Ok(listener.local_addr()));
                while !stopping.load(Ordering::Relaxed) {
                    let next = listener.next(Some(Duration::from_millis(250)));
                    let pending = match crate::browser_link::accepted(next) {
                        ControlFlow::Continue(Some(pending)) => pending,
                        ControlFlow::Continue(None) => continue,
                        ControlFlow::Break(()) => break,
                    };
                    let Some(place) = gateway
                        .station_links
                        .admit(limits.station_unproven_links, limits.station_proof_wait.0)
                    else {
                        continue;
                    };
                    let (gateway, browser, runtime) =
                        (gateway.clone(), Arc::clone(&browser), runtime.clone());
                    spawn_link(move || {
                        let address = pending.peer_addr();
                        let Ok(channel) = pending.handshake() else {
                            return;
                        };
                        let Some((sealed, peer, first)) =
                            opened(Box::new(channel), browser.proof(), &place)
                        else {
                            return;
                        };
                        if let Some(hello) = decode::<Hello>(&first) {
                            run(
                                sealed,
                                peer,
                                hello,
                                Some(address),
                                &gateway,
                                &runtime,
                                place,
                            );
                        } else if let Some(hello) = decode::<NodeHello>(&first) {
                            node_link::serve(sealed, &peer, &hello, &gateway, place);
                        } else {
                            sealed.close();
                        }
                    });
                }
            })?;
        let address = waiting.recv().map_err(io::Error::other)??;
        self.station_links
            .webtransport
            .store(address.port(), Ordering::SeqCst);
        Ok(StationWebTransport {
            address,
            stop,
            links: Arc::clone(&self.station_links),
            thread: Some(thread),
        })
    }
}

/// The Station links' WebTransport listener, while its gateway serves.
pub struct StationWebTransport {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    links: Arc<StationLinks>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for StationWebTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StationWebTransport")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl StationWebTransport {
    /// The UDP address the listener bound.
    #[must_use]
    pub fn local_addr(&self) -> SocketAddr {
        self.address
    }
}

impl Drop for StationWebTransport {
    fn drop(&mut self) {
        self.links.webtransport.store(0, Ordering::SeqCst);
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// `GET /v1/links/station`: the link itself. It carries its own proof, so it sits outside
/// `/v1/station/`, where every request is proved by its own header.
pub(crate) async fn socket(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    let connection = connection.map(|Extension(ConnectInfo(address))| address);
    let source = gateway.resume_guard().source(&headers, connection);
    let address = Opener::address(source, connection);
    accept_link(
        gateway,
        upgrade,
        move |sealed, peer, first, gateway, runtime, place| match decode::<Hello>(&first) {
            Some(hello) => run(sealed, peer, hello, address, gateway, runtime, place),
            None => sealed.close(),
        },
    )
}

/// A proven link and the channel it owns.
pub(crate) type Opened = Sealed<'static, Box<dyn Channel>>;

/// Upgrades to a WebSocket that must prove a key and send its first sealed message within the
/// time an unproven link has, and hands `serve` the link, its peer ID and that message.
pub(crate) fn accept_link(
    gateway: Gateway,
    upgrade: WebSocketUpgrade,
    serve: impl FnOnce(Opened, String, Vec<u8>, &Gateway, &Handle, Unproven) + Send + 'static,
) -> Result<Response, ApiError> {
    let browser = gateway
        .browser_links
        .clone()
        .ok_or_else(ApiError::unavailable)?;
    let limits = gateway.config.unex().gateway.clone();
    let place = gateway
        .station_links
        .admit(limits.station_unproven_links, limits.station_proof_wait.0)
        .ok_or_else(ApiError::unavailable)?;
    let bound = record_bytes();
    let buffer = limits.socket_buffer_bytes.or_max();
    Ok(upgrade
        .max_message_size(bound)
        .max_frame_size(bound)
        .max_write_buffer_size(bound.saturating_mul(2).max(buffer))
        .on_upgrade(move |socket| async move {
            let channel = SocketChannel::new(socket, bound.max(buffer));
            if !channel.first_message(place.left()).await {
                channel.close();
                return;
            }
            let runtime = Handle::current();
            spawn_link(move || {
                if let Some((sealed, peer, first)) =
                    opened(Box::new(channel), browser.proof(), &place)
                {
                    serve(sealed, peer, first, &gateway, &runtime, place);
                }
            });
        }))
}

/// Proves the peer on `channel` and reads its first sealed message; a channel that does neither in
/// time is closed.
fn opened(
    channel: Box<dyn Channel>,
    proof: &Proof,
    unproven: &Unproven,
) -> Option<(Opened, String, Vec<u8>)> {
    let Ok(proven) = auth::prove(proof, &channel, unproven.left(), mux_record_bytes()) else {
        channel.close();
        return None;
    };
    let peer = proven.peer.to_string();
    let sealed = Sealed::owning(channel, proven.session);
    match sealed.receive(Some(unproven.left())) {
        Ok(Some(first)) => Some((sealed, peer, first)),
        _ => {
            sealed.close();
            None
        }
    }
}

/// Why `peer` is not served as `station`, a name it gave itself and nothing vouches for.
pub(crate) fn not_enrolled(peer: &str, station: &str) -> String {
    format!(
        "{peer} is not the key enrolled for Station {}",
        shown_name(station)
    )
}

/// Binds the link that proved `peer` to the enrolment of `station` and takes the Station's place;
/// `None` when it may not be served, which is said in the log.
fn bind(gateway: &Gateway, station: &str, peer: &str) -> Option<(Binding, Place)> {
    let links = Arc::clone(&gateway.station_links);
    let cache = links.cache(gateway)?;
    let limits = gateway.config.unex().gateway.clone();
    let binding = match Binding::of(gateway, Arc::clone(&cache), station, peer) {
        Ok(binding) => binding,
        Err(Refusal::NotEnrolled) => {
            tracing::info!("a link was refused: {}", not_enrolled(peer, station));
            return None;
        }
        Err(Refusal::Credential) => {
            tracing::info!(
                "a link was refused: the credential that enrolled {peer} for Station {} no longer \
                 stands",
                shown_name(station)
            );
            return None;
        }
        Err(Refusal::Registry(error)) => {
            cache.failed(&error, limits.station_link_staleness.0);
            return None;
        }
    };
    let place = links.take_place(station, limits.station_links)?;
    Some((binding, place))
}

/// One Station's link, from its proof to its end.
fn run(
    sealed: Opened,
    peer: String,
    hello: Hello,
    address: Option<SocketAddr>,
    gateway: &Gateway,
    runtime: &Handle,
    unproven: Unproven,
) {
    let station = hello.station.clone();
    let Some((binding, place)) = bind(gateway, &station, &peer) else {
        sealed.close();
        return;
    };
    drop(unproven);
    let limits = gateway.config.unex().gateway.clone();
    let recheck = limits.station_recheck.0;
    let sealed = sealed
        .with_check(|| !place.ended() && binding.enrolled())
        .with_check_every(recheck);
    let max_message = message_bytes(gateway);
    let welcomed =
        encode(&Welcome { max_message }).is_ok_and(|welcome| sealed.send(&welcome).is_ok());
    if !welcomed {
        sealed.close();
        return;
    }
    let mut options = Options::default();
    options.limits.max_message = max_message;
    options.limits.heartbeat = Some(Heartbeat::new(
        limits.station_link_heartbeat.0,
        limits.station_link_heartbeat_misses,
    ));
    options.recheck = recheck;
    let services = {
        let (gateway, runtime, station) = (gateway.clone(), runtime.clone(), station.clone());
        let caller = binding.caller.clone();
        let (joining, opener) = (
            gateway.clone(),
            Opener {
                name: format!("station:{station}"),
                address,
            },
        );
        Services::default()
            .with(
                DIPTEL,
                Box::new(move |stream, _| {
                    publishing(stream, &gateway, &runtime, &station, &caller);
                }),
            )
            .with(
                BOHIO_NODE,
                Box::new(move |stream, open| {
                    node_link::relay(&joining, stream, &open.metadata, &opener, None);
                }),
            )
    };
    let host = Host {
        store: &binding,
        services: &services,
        events: &NoEvents,
    };
    link::serve_with(
        &sealed,
        Side::Answered,
        options,
        None,
        &peer,
        &host,
        |mux| {
            orders(mux, gateway, runtime, &station, hello.fresh, &place);
        },
    );
    sealed.close();
}

/// Answers what the Station publishes on its `diptel/1` stream, one request at a time.
fn publishing(
    stream: &dyn cabuya::mux::LinkStream,
    gateway: &Gateway,
    runtime: &Handle,
    station: &str,
    caller: &StationCaller,
) {
    while let Ok(Some(message)) = stream.receive(None) {
        let reply = match decode::<Publish>(&message) {
            Some(publish) => publish_one(gateway, runtime, station, caller, publish),
            None => Reply {
                status: StatusCode::BAD_REQUEST.as_u16(),
                registered: None,
            },
        };
        let Ok(reply) = encode(&reply) else {
            break;
        };
        if stream.send(&reply).is_err() {
            break;
        }
    }
    stream.close();
}

/// Runs `future` on the gateway's runtime and waits for it on this thread; `None` once the runtime
/// is gone, which ends whatever loop asked.
pub(crate) fn on_runtime<T: Send + 'static>(
    runtime: &Handle,
    future: impl std::future::Future<Output = T> + Send + 'static,
) -> Option<T> {
    let (done, waiting) = std::sync::mpsc::sync_channel(1);
    runtime.spawn(async move {
        let _ = done.send(future.await);
    });
    waiting.recv().ok()
}

/// What the HTTP route of `publish` would answer.
fn publish_one(
    gateway: &Gateway,
    runtime: &Handle,
    station: &str,
    caller: &StationCaller,
    publish: Publish,
) -> Reply {
    let gateway = gateway.clone();
    let station = station.to_owned();
    let caller = caller.clone();
    let answered = on_runtime(runtime, async move {
        let token = gateway.config.station_token.clone();
        let status = |outcome: Result<(), ApiError>| Reply {
            status: match outcome {
                Ok(()) => StatusCode::ACCEPTED,
                Err(error) => {
                    if error.status == StatusCode::FORBIDDEN {
                        tracing::debug!("{}", error.message);
                    }
                    error.status
                }
            }
            .as_u16(),
            registered: None,
        };
        match publish {
            Publish::Register(mut request) => {
                if matches!(caller, StationCaller::Shared) {
                    request.station = Some(station);
                }
                match register_for_station(&gateway, &caller, &token, request).await {
                    Ok(registered) => Reply {
                        status: StatusCode::CREATED.as_u16(),
                        registered: Some(registered),
                    },
                    Err(error) => Reply {
                        status: error.status.as_u16(),
                        registered: None,
                    },
                }
            }
            Publish::Lifecycle {
                run_id,
                sequence,
                report,
            } => status(
                lifecycle_for_station(&gateway, &caller, &token, run_id, sequence, report).await,
            ),
            Publish::Terminal {
                run_id,
                sequence,
                frame,
            } => status(
                terminal_for_station(&gateway, &caller, &token, run_id, sequence, frame.0).await,
            ),
            Publish::Size {
                run_id,
                columns,
                rows,
            } => status(size_for_station(&gateway, &caller, &token, run_id, (columns, rows)).await),
            Publish::LoginMoved(account) => status(login_moved(&gateway, &station, account).await),
        }
    });
    answered.unwrap_or(Reply {
        status: StatusCode::SERVICE_UNAVAILABLE.as_u16(),
        registered: None,
    })
}

/// Tells the other Stations that hold `account`'s login, and whose link is up, that `station` wrote it anew. One that
/// is not told finds it at its next look at the Registry.
async fn login_moved(
    gateway: &Gateway,
    station: &str,
    account: ai6::AccountRef,
) -> Result<(), ApiError> {
    let (Some(registry), Some(relay)) = (gateway.registry.clone(), gateway.relay.clone()) else {
        return Err(ApiError::unavailable());
    };
    let named = account.clone();
    let holders = tokio::task::spawn_blocking(move || registry.accounts())
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::unavailable())?
        .into_iter()
        .find(|state| state.account == named)
        .and_then(|state| state.login)
        .map(|login| login.stations)
        .unwrap_or_default();
    // A Station speaks for the logins it holds and no others.
    if !holders.iter().any(|holder| holder == station) {
        return Err(ApiError::forbidden());
    }
    for holder in holders.iter().filter(|holder| *holder != station) {
        if !gateway.station_linked(holder) {
            continue;
        }
        let body = MailBody::LoginMoved {
            account: account.clone(),
        };
        if let Err(error) = relay.send(&account_sign_in::post(holder), &body).await {
            tracing::debug!("Station {holder} was not told of a login that moved: {error}");
        }
    }
    Ok(())
}

/// Whether orders may still go to the Station on this link.
fn up<C: Channel>(mux: &Mux<'_, C>, place: &Place) -> bool {
    matches!(mux.link_state(), LinkState::Up) && !place.ended()
}

/// The family that says, for each Station, which gateway holds its link.
pub(crate) const LINK_UP_FAMILY: &str = "station-link-up";

/// The document of a Station whose link ended: no [`LinkUp`], so it is no entry of a gateway's copy.
const NO_LINK: &str = "{}";

/// Which gateway a Station's link is up at.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct LinkUp {
    /// The gateway process: its `instance` in the presence documents.
    pub(crate) gateway: String,
    /// This link alone: a Station that links again, even to the same gateway, has a new one, so the
    /// end of the old link does not take the note of the new.
    pub(crate) link: String,
    /// When the link came up, as Unix seconds.
    pub(crate) since: f64,
}

/// What the gateway last read of the Stations' check-ins, so input to many Stations asks the
/// Registry once in a while and not once a keystroke.
#[derive(Default)]
pub(crate) struct CheckIns {
    read_at: Option<Instant>,
    stations: std::collections::HashSet<String>,
}

impl Gateway {
    /// Whether `station`'s link is up at a gateway that is up.
    pub(crate) fn station_linked(&self, station: &str) -> bool {
        let up = self
            .station_notes
            .as_ref()
            .and_then(|notes| notes.get(station));
        up.is_some_and(|up| {
            self.relay
                .as_ref()
                .is_some_and(|relay| relay.is_up(&up.gateway))
        })
    }

    /// Whether anything could take input typed for `station` now: its link is up at a gateway that
    /// is up, or it has checked in within `[stations] gone_dark_after`.
    pub(crate) async fn station_reachable(&self, station: &str) -> bool {
        let Some(registry) = self.registry.clone() else {
            return true;
        };
        if self.station_linked(station) {
            return true;
        }
        let stale = self.check_ins.lock().is_ok_and(|held| {
            held.read_at
                .is_none_or(|at| at.elapsed() >= self.config.unex().relay.presence_every.0)
        });
        if stale {
            let window = registry.limits().stations.gone_dark_after.0;
            let read = tokio::task::spawn_blocking(move || registry.stations(window)).await;
            if let Ok(Ok(records)) = read
                && let Ok(mut held) = self.check_ins.lock()
            {
                held.stations = records
                    .iter()
                    .map(|record| record.station().to_owned())
                    .collect();
                held.read_at = Some(Instant::now());
            }
        }
        self.check_ins
            .lock()
            .is_ok_and(|held| held.stations.contains(station))
    }

    /// Says the link of `station` is up at this gateway, so another gateway can tell where the
    /// Station is, and returns the id of this link. A gateway that dies leaves its document behind;
    /// its presence says whether it is still up.
    pub(crate) fn note_link_up(&self, station: &str) -> String {
        let link = Uuid::new_v4().to_string();
        let (Some(registry), Some(relay), Ok(since)) =
            (&self.registry, &self.relay, unix_timestamp())
        else {
            return link;
        };
        let Ok(text) = serde_json::to_string(&LinkUp {
            gateway: relay.instance().to_owned(),
            link: link.clone(),
            since,
        }) else {
            return link;
        };
        if let Err(error) = registry.factor_update(LINK_UP_FAMILY, station, &mut |_| {
            Ok(ai6::directorates::registry::factors::FactorChange::Put(
                text.clone(),
            ))
        }) {
            tracing::warn!(
                "the link of Station {station} could not be noted in the Registry: {error}"
            );
        }
        link
    }

    /// Takes the note of `station`'s link away when it is still the note of the link `link`: the
    /// Station may have linked again since, here or at another gateway.
    pub(crate) fn note_link_down(&self, station: &str, link: &str) {
        let Some(registry) = &self.registry else {
            return;
        };
        if let Err(error) = registry.factor_update(LINK_UP_FAMILY, station, &mut |held| {
            let ours = held
                .and_then(|text| serde_json::from_str::<LinkUp>(text).ok())
                .is_some_and(|up| up.link == link);
            // Another gateway sees a changed document at its next poll, and one that is gone only at its next full read.
            Ok(if ours {
                ai6::directorates::registry::factors::FactorChange::Put(NO_LINK.to_owned())
            } else {
                ai6::directorates::registry::factors::FactorChange::Keep
            })
        }) {
            tracing::warn!(
                "the link of Station {station} could not be cleared in the Registry: {error}"
            );
        }
    }
}

/// Carries what the gateway holds for the Station to it on `orders/1` until the link ends: its
/// controls, the input people type at its Runs, and what concerns its accounts.
fn orders<C: Channel>(
    mux: &Mux<'_, C>,
    gateway: &Gateway,
    runtime: &Handle,
    station: &str,
    fresh: bool,
    place: &Place,
) {
    let link = gateway.note_link_up(station);
    std::thread::scope(|scope| {
        scope.spawn(|| controls(mux, gateway, runtime, station, fresh, place));
        scope.spawn(|| inputs(mux, gateway, runtime, station, place));
        scope.spawn(|| accounts(mux, gateway, runtime, station, place));
    });
    gateway.note_link_down(station, &link);
}

/// One `orders/1` stream to the Station: orders go one at a time, each answered. A stream that
/// failed on the way, or whose answer did not come in time, is dropped and a new one opened for
/// the next order, so a late answer is never taken for the next order's.
struct Asker<'m, 'c, C: Channel> {
    mux: &'m Mux<'c, C>,
    answer: Duration,
    stream: Option<cabuya::mux::Stream<'c, C>>,
}

impl<'m, 'c, C: Channel> Asker<'m, 'c, C> {
    fn new(mux: &'m Mux<'c, C>, gateway: &Gateway) -> Self {
        Self {
            mux,
            answer: gateway.config.unex().controls.ttl.0,
            stream: None,
        }
    }

    /// What the Station answered `handed`; `None` when it did not.
    fn ask(&mut self, handed: &Handed) -> Option<Done> {
        let message = encode(handed).ok()?;
        if self.stream.is_none() {
            self.stream = Some(self.mux.open(ORDERS).ok()?);
        }
        let stream = self.stream.as_ref()?;
        let answered = stream
            .send(&message)
            .ok()
            .and_then(|()| stream.receive(Some(self.answer)).ok().flatten())
            .and_then(|bytes| decode::<Done>(&bytes));
        if answered.is_none() {
            self.stream = None;
        }
        answered
    }
}

fn poll_wait(gateway: &Gateway) -> Duration {
    let table = &gateway.config.unex().controls;
    table
        .max_poll_wait
        .get()
        .map_or(table.poll_wait.0, |most| table.poll_wait.0.min(most))
        .max(LEAST_WAIT)
}

fn controls<C: Channel>(
    mux: &Mux<'_, C>,
    gateway: &Gateway,
    runtime: &Handle,
    station: &str,
    mut fresh: bool,
    place: &Place,
) {
    let mut asker = Asker::new(mux, gateway);
    while up(mux, place) {
        let wait = poll_wait(gateway);
        let taken = on_runtime(runtime, {
            let (gateway, station, fresh) = (
                gateway.clone(),
                station.to_owned(),
                std::mem::take(&mut fresh),
            );
            async move { gateway.next_control(&station, wait, fresh).await }
        });
        match taken {
            None => return,
            Some(Ok(Some(control))) => {
                let Ok((_, frame)) = control_frames(&control) else {
                    continue;
                };
                let id = control.control_id().as_str().to_owned();
                // Handed over and never answered is what a Station that stopped mid-control
                // leaves; the control expires, or is handed again to the Station's next start.
                // A Station answers for its own controls only, as a certified one does over HTTP.
                let handed = Handed {
                    order: Order::Control,
                    frame: guatiao::Bytes(frame),
                };
                if let Some(Done::Control(report)) = asker.ask(&handed)
                    && report.station == station
                {
                    let gateway = gateway.clone();
                    let _ = on_runtime(runtime, async move {
                        gateway.finish_station_control(&id, report.into()).await
                    });
                }
            }
            Some(Ok(None)) => {}
            Some(Err(_)) => std::thread::sleep(wait),
        }
    }
}

fn inputs<C: Channel>(
    mux: &Mux<'_, C>,
    gateway: &Gateway,
    runtime: &Handle,
    station: &str,
    place: &Place,
) {
    let mut asker = Asker::new(mux, gateway);
    while up(mux, place) {
        let wait = poll_wait(gateway);
        let taken = on_runtime(runtime, {
            let (gateway, station) = (gateway.clone(), station.to_owned());
            async move { gateway.receive_agent_input_for(&station, wait).await }
        });
        let Some(input) = taken else {
            return;
        };
        let Some(input) = input else {
            continue;
        };
        let _ = asker.ask(&Handed {
            order: Order::Input {
                operation_id: input.operation_id.to_string(),
                mission_id: input.mission_id.to_string(),
                run_id: input.run_id.to_string(),
            },
            frame: guatiao::Bytes(input.frame),
        });
    }
}

/// Carries the sign-ins people run at the Station, each on a stream and a thread of its own, and the word that a login it
/// holds moved.
fn accounts<C: Channel>(
    mux: &Mux<'_, C>,
    gateway: &Gateway,
    runtime: &Handle,
    station: &str,
    place: &Place,
) {
    let Some(relay) = gateway.relay.clone() else {
        return;
    };
    let mut asker = Asker::new(mux, gateway);
    let post = account_sign_in::post(station);
    let mut said: HashMap<String, std::sync::mpsc::Sender<Said>> = HashMap::new();
    std::thread::scope(|scope| {
        while up(mux, place) {
            let wait = poll_wait(gateway);
            let taken = on_runtime(runtime, {
                let (relay, post) = (relay.clone(), post.clone());
                async move { relay.take(&post, account_sign_in::KINDS, wait).await }
            });
            let mail = match taken {
                None => break,
                Some(Ok(Some(mail))) => mail,
                Some(Ok(None)) => continue,
                Some(Err(error)) => {
                    tracing::debug!(
                        "the accounts' mail of Station {station} cannot be taken: {error}"
                    );
                    std::thread::sleep(wait);
                    continue;
                }
            };
            match mail.body {
                MailBody::LoginMoved { account } => {
                    let _ = asker.ask(&Handed {
                        order: Order::LoginMoved(account),
                        frame: guatiao::Bytes(Vec::new()),
                    });
                }
                MailBody::SignInStart { id, order } => {
                    let (tell, words) = std::sync::mpsc::channel();
                    said.insert(id.clone(), tell.clone());
                    scope.spawn(move || {
                        account_sign_in::hold(mux, gateway, runtime, &id, &order, (tell, words));
                    });
                }
                MailBody::SignInWord { id, word } => {
                    let over = match (said.get(&id), decode(word.bytes())) {
                        (Some(tell), Some(word)) => tell.send(Said::Word(word)).is_err(),
                        _ => false,
                    };
                    if over {
                        said.remove(&id);
                    }
                }
                _ => {}
            }
        }
        for tell in said.values() {
            let _ = tell.send(Said::Stop);
        }
    });
}

/// The family each gateway records its link key under, one document per host.
const KEY_FAMILY: &str = "gateway-link-keys";

/// What a gateway records of its link key.
#[derive(Debug, Serialize, Deserialize)]
struct KeyRecord {
    /// The peer ID of the key.
    peer: String,
    /// When the gateway started with it, as Unix seconds.
    at: f64,
}

/// The name of the host this gateway runs on, which keys its record.
fn host_name() -> String {
    ["HOSTNAME", "COMPUTERNAME"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
        .or_else(|| {
            std::fs::read_to_string("/etc/hostname")
                .ok()
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty())
        })
        .unwrap_or_else(|| "gateway".to_owned())
}

impl Gateway {
    /// Records this gateway's link key in the Registry, under the host it runs on, and answers
    /// the other hosts' gateways that recorded a different one, each as `host (peer ID)`: a
    /// Station that enrolled at one of them would find another answering with a key it has not
    /// pinned. Empty when the keys agree, or when there is no Registry or link key.
    ///
    /// # Errors
    ///
    /// The Registry's.
    pub fn record_link_key(&self) -> io::Result<Vec<String>> {
        self.record_link_key_as(&host_name())
    }

    pub(crate) fn record_link_key_as(&self, host: &str) -> io::Result<Vec<String>> {
        let (Some(registry), Some(links)) = (&self.registry, &self.browser_links) else {
            return Ok(Vec::new());
        };
        let mine = links.proof().peer_id().to_string();
        let now = unix_timestamp().map_err(|_| io::Error::other("the clock is unreadable"))?;
        let text = serde_json::to_string(&KeyRecord {
            peer: mine.clone(),
            at: now,
        })
        .map_err(io::Error::other)?;
        registry.factor_update(KEY_FAMILY, host, &mut |_| {
            Ok(ai6::directorates::registry::factors::FactorChange::Put(
                text.clone(),
            ))
        })?;
        let kept = self.config.unex().gateway.link_key_kept.0.as_secs_f64();
        let mut others = Vec::new();
        for (other, text) in registry.factor_documents(KEY_FAMILY)? {
            let Ok(record) = serde_json::from_str::<KeyRecord>(&text) else {
                continue;
            };
            if other != host && record.peer != mine && now - record.at < kept {
                others.push(format!("{other} ({})", record.peer));
            }
        }
        Ok(others)
    }
}
