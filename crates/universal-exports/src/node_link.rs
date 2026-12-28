//! The links Stations' nodes hold open to this gateway, and what is joined to them.
//!
//! A node dials `GET /v1/links/node`, proves `node.key` and names its Station; the link is held
//! while that Station's signed node record, checked against the roots this gateway pins, names the
//! key. It does not depend on the Station's own link, so a node of a stopped Station stays
//! reachable.
//!
//! A Station on its link, or a person who holds `station.host` on the Station asked for, opens a
//! `bohio-node/1` stream naming that Station, and the gateway joins it to one it opens on the
//! node's link. The Bohío proof runs from end to end over the joined streams: the gateway decides
//! who may ask and carries sealed records, and the node decides by its own keys and grants what the
//! asker may do. Each join is audited (`station.host.relayed`) before it is made and again with the
//! bytes it moved, and none is made that cannot be recorded.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ai6::directorates::registry::node_grants::{NodeGrantStore as _, Role, StationNode, check};
use ai6::directorates::registry::node_seal::TrustChecker;
use ai6::wire::link::{
    BOHIO_NODE, GUATIAO_MEDIA_TYPE, NODE_LINK_PATH, NodeHello, Offer, Reach, Relayed, Welcome,
    decode, encode,
};
use axum::extract::State;
use axum::extract::ws::WebSocketUpgrade;
use cabuya::link::{JoinEnd, JoinOptions, Joined, join_with};
use cabuya::mux::{CloseReason, Heartbeat, Limits, LinkStream, Mux, Side};
use coqui_transport_web::{Channel as _, Failure};

use super::*;
use crate::browser_link::message_bytes;
use crate::moneypenny::mcp::shown_name;
use crate::station_link::{Opened, Unproven, accept_link};

/// The audit action of a join: one record when it is made and one when it ends.
pub(crate) const RELAYED_ACTION: &str = "station.host.relayed";

/// How often a node's link looks at whether it should end.
const LOOK: Duration = Duration::from_millis(250);

/// The nodes linked to this gateway, the joins it carries, and its copy of the node records.
#[derive(Default)]
pub(crate) struct NodeLinks {
    held: Mutex<HashMap<String, Arc<NodeLink>>>,
    joins: Mutex<HashMap<String, usize>>,
    records: Mutex<Records>,
    /// Told when a read of the Registry ends.
    read: Condvar,
    /// What passed through the joins, as this process held it.
    #[cfg(test)]
    pub(crate) tapped: Arc<Mutex<Vec<u8>>>,
}

/// One node's link.
struct NodeLink {
    mux: Mux<'static, Opened>,
    ended: Arc<AtomicBool>,
}

/// The Registry's node records as last read, one read for every link.
#[derive(Default)]
struct Records {
    nodes: HashMap<String, StationNode>,
    /// The newest signing time seen of each Station's record: an older one is a copy put back.
    floors: HashMap<String, f64>,
    /// When the last read that ended began.
    tried_at: Option<Instant>,
    /// When the read `nodes` is of began.
    read_at: Option<Instant>,
    /// Whether a link reads the Registry now. The lock is not held meanwhile.
    reading: bool,
    /// Why the last read failed; `None` when it did not.
    failed: Option<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether a node's key is the one its Station's record names.
enum Standing {
    /// It is, by a record read at this moment.
    Stands(Instant),
    /// It is not, and why.
    Refused(String),
    /// The Registry could not be read.
    Unread(String),
}

/// How a link takes the copy of the node records while another link reads the Registry.
#[derive(Clone, Copy)]
enum Patience {
    /// A new one waits this long for the read to end.
    Wait(Duration),
    /// One that is held goes by the copy as it is.
    AsItIs,
}

/// The one read of the Registry, ended when dropped, however the read went.
struct Reading<'a>(&'a NodeLinks);

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        lock(&self.0.records).reading = false;
        self.0.read.notify_all();
    }
}

impl NodeLinks {
    /// Has the copy of the node records be one that `read` answered no longer than `life` ago.
    /// One link at a time reads, and none waits for a lock meanwhile. Whether the copy is that
    /// new.
    fn refresh(
        &self,
        life: Duration,
        patience: Patience,
        read: impl FnOnce() -> io::Result<Vec<StationNode>>,
    ) -> bool {
        let asked = Instant::now();
        let mut records = lock(&self.records);
        loop {
            if records.tried_at.is_some_and(|at| at.elapsed() < life) {
                return true;
            }
            if !records.reading {
                break;
            }
            let left = match patience {
                Patience::Wait(wait) => wait.saturating_sub(asked.elapsed()),
                Patience::AsItIs => Duration::ZERO,
            };
            if left.is_zero() {
                return false;
            }
            records = self
                .read
                .wait_timeout(records, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        records.reading = true;
        drop(records);
        let reading = Reading(self);
        let began = Instant::now();
        let answered = read();
        let mut records = lock(&self.records);
        records.tried_at = Some(began);
        match answered {
            Ok(nodes) => {
                records.nodes = nodes
                    .into_iter()
                    .map(|node| (node.station.clone(), node))
                    .collect();
                records.read_at = Some(began);
                records.failed = None;
            }
            Err(error) => records.failed = Some(error.to_string()),
        }
        drop(records);
        drop(reading);
        true
    }

    /// Whether `peer` is the node of `station`, by a read of the Registry no older than `life`,
    /// or for a link that is held by the last one while another is under way.
    fn standing(
        &self,
        gateway: &Gateway,
        station: &str,
        peer: &str,
        life: Duration,
        patience: Patience,
    ) -> Standing {
        let Some(registry) = &gateway.registry else {
            return Standing::Refused("this gateway has no Registry".to_owned());
        };
        let Ok(now) = unix_timestamp() else {
            return Standing::Unread("the clock is unreadable".to_owned());
        };
        let fresh = self.refresh(life, patience, || registry.station_nodes());
        if !fresh && matches!(patience, Patience::Wait(_)) {
            return Standing::Unread("the Registry has not answered yet".to_owned());
        }
        let shown = shown_name(station);
        let (node, read_at) = {
            let records = lock(&self.records);
            if let Some(why) = &records.failed {
                return Standing::Unread(why.clone());
            }
            let Some(read_at) = records.read_at else {
                return Standing::Unread("the Registry has not answered yet".to_owned());
            };
            let Some(node) = records.nodes.get(station).cloned() else {
                return Standing::Refused(format!("Station {shown} has published no node"));
            };
            (node, read_at)
        };
        let checker = TrustChecker(gateway.secret_trust.clone());
        let role = Role::Station(station.to_owned());
        if let Err(why) = check(&node, station, &role, &checker, now) {
            return Standing::Refused(format!(
                "the node record of Station {shown} is not believed ({why})"
            ));
        }
        let at = node.seal.as_ref().map_or(0.0, |seal| seal.at);
        let mut records = lock(&self.records);
        // A read that ended meanwhile brought a newer one, which another link may have looked at.
        let newest = records
            .nodes
            .get(station)
            .and_then(|node| node.seal.as_ref());
        if newest.is_some_and(|seal| seal.at > at) {
            return Standing::Unread("its record was replaced as it was looked at".to_owned());
        }
        let floor = records.floors.entry(station.to_owned()).or_insert(f64::MIN);
        if at < *floor {
            return Standing::Refused(format!(
                "the node record of Station {shown} is older than one already seen"
            ));
        }
        *floor = at;
        if node.node_id == peer {
            Standing::Stands(read_at)
        } else {
            Standing::Refused(format!(
                "{peer} is not the key the node record of Station {shown} names"
            ))
        }
    }

    /// Holds `link` as `station`'s, ending the one held before it; `false` when `limit` nodes of
    /// other Stations hold the places.
    fn hold(&self, station: &str, link: &Arc<NodeLink>, limit: ai6::Limit) -> bool {
        let mut held = lock(&self.held);
        if !held.contains_key(station) && !limit.allows(held.len() + 1) {
            return false;
        }
        if let Some(old) = held.insert(station.to_owned(), Arc::clone(link)) {
            old.ended.store(true, Ordering::SeqCst);
        }
        true
    }

    /// Lets `link` go, unless a newer one took its place.
    fn release(&self, station: &str, link: &Arc<NodeLink>) {
        let mut held = lock(&self.held);
        if held
            .get(station)
            .is_some_and(|held| Arc::ptr_eq(held, link))
        {
            held.remove(station);
        }
    }

    fn of(&self, station: &str) -> Option<Arc<NodeLink>> {
        lock(&self.held)
            .get(station)
            .filter(|link| !link.ended.load(Ordering::SeqCst))
            .cloned()
    }

    /// Whether `station`'s node is linked here.
    #[cfg(test)]
    pub(crate) fn linked(&self, station: &str) -> bool {
        self.of(station).is_some()
    }

    /// A place among the joins for `opener`; the refusal's words when there is none.
    fn join(
        self: &Arc<Self>,
        opener: &str,
        all: ai6::Limit,
        each: ai6::Limit,
    ) -> Result<Joining, &'static str> {
        let mut joins = lock(&self.joins);
        if !all.allows(joins.values().sum::<usize>() + 1) {
            return Err("this gateway carries as many streams to nodes as it may");
        }
        let mine = joins.entry(opener.to_owned()).or_default();
        if !each.allows(*mine + 1) {
            return Err("you hold as many streams to nodes as one may");
        }
        *mine += 1;
        Ok(Joining {
            links: Arc::clone(self),
            opener: opener.to_owned(),
        })
    }
}

/// The place of one join, held while it runs.
struct Joining {
    links: Arc<NodeLinks>,
    opener: String,
}

impl Drop for Joining {
    fn drop(&mut self) {
        let mut joins = lock(&self.links.joins);
        if let Some(count) = joins.get_mut(&self.opener) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                joins.remove(&self.opener);
            }
        }
    }
}

/// `GET /v1/links/node/offer`: whom a node is to expect on its link and where to dial it, as a
/// guatiao value in its wire form. It names this gateway's public link key and asks for no proof:
/// the link itself does.
pub(crate) async fn offer(State(gateway): State<Gateway>) -> Result<Response, ApiError> {
    let browser = gateway
        .browser_links
        .as_ref()
        .ok_or_else(ApiError::unavailable)?;
    let body = encode(&Offer {
        peer: browser.proof().peer_id().to_string(),
        path: NODE_LINK_PATH.to_owned(),
        max_message: message_bytes(&gateway),
    })
    .map_err(|_| ApiError::internal())?;
    Ok((
        [(
            axum::http::header::CONTENT_TYPE,
            HeaderValue::from_static(GUATIAO_MEDIA_TYPE),
        )],
        body,
    )
        .into_response())
}

/// `GET /v1/links/node`: a node's link, which carries its own proof.
pub(crate) async fn socket(
    State(gateway): State<Gateway>,
    upgrade: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    accept_link(
        gateway,
        upgrade,
        |sealed, peer, first, gateway, _, place| match decode::<NodeHello>(&first) {
            Some(hello) => serve(sealed, &peer, &hello, gateway, place),
            None => sealed.close(),
        },
    )
}

/// Holds the link that proved `peer` as the node of the Station `hello` names, until it ends or
/// that Station's record names another key.
pub(crate) fn serve(
    sealed: Opened,
    peer: &str,
    hello: &NodeHello,
    gateway: &Gateway,
    unproven: Unproven,
) {
    let station = hello.station.as_str();
    let limits = gateway.config.unex().gateway.clone();
    let recheck = limits.station_recheck.0;
    let links = Arc::clone(&gateway.node_links);
    // The copy of the enrolments also has the gateway's trust read the revocations.
    let _ = gateway.station_links.cache(gateway);
    let mut read_at = match links.standing(
        gateway,
        station,
        peer,
        recheck,
        Patience::Wait(unproven.left()),
    ) {
        Standing::Stands(read_at) => read_at,
        Standing::Refused(why) | Standing::Unread(why) => {
            tracing::info!("a node's link was refused: {why}");
            sealed.close();
            return;
        }
    };
    let ended = Arc::new(AtomicBool::new(false));
    let max_message = message_bytes(gateway);
    let sealed = {
        let ended = Arc::clone(&ended);
        sealed
            .with_check(move || !ended.load(Ordering::SeqCst))
            .with_check_every(recheck)
    };
    let welcomed =
        encode(&Welcome { max_message }).is_ok_and(|welcome| sealed.send(&welcome).is_ok());
    if !welcomed {
        sealed.close();
        return;
    }
    let mut bounds = Limits::default();
    bounds.max_message = max_message;
    bounds.max_per_protocol = bounds.max_streams;
    bounds.heartbeat = Some(Heartbeat::new(
        limits.station_link_heartbeat.0,
        limits.station_link_heartbeat_misses,
    ));
    let link = Arc::new(NodeLink {
        mux: Mux::start(sealed, Side::Answered, bounds, None),
        ended,
    });
    if !links.hold(station, &link, limits.node_links) {
        tracing::warn!(
            "the node of Station {station} was not linked: [unex.gateway] node_links nodes are"
        );
        return;
    }
    drop(unproven);
    tracing::info!("the node of Station {station} is linked ({peer})");
    let mut looked_at = Instant::now();
    while !link.ended.load(Ordering::SeqCst) {
        match link.mux.accept(Some(LOOK)) {
            Ok(Some(opened)) => opened
                .stream
                .close_with(CloseReason::Refused, "a node opens nothing on its link"),
            Err(Failure::Timeout) => {}
            Ok(None) | Err(_) => break,
        }
        if looked_at.elapsed() < recheck {
            continue;
        }
        looked_at = Instant::now();
        let unread = match links.standing(gateway, station, peer, recheck, Patience::AsItIs) {
            Standing::Stands(at) => {
                read_at = at;
                "it has not answered".to_owned()
            }
            Standing::Refused(why) => {
                tracing::info!("the link of Station {station}'s node ends: {why}");
                break;
            }
            Standing::Unread(why) => why,
        };
        if read_at.elapsed() > limits.station_link_staleness.0 {
            tracing::warn!(
                "the link of Station {station}'s node ends: the Registry cannot be read ({unread})"
            );
            break;
        }
    }
    link.ended.store(true, Ordering::SeqCst);
    links.release(station, &link);
}

/// Who asks for a node.
pub(crate) struct Opener {
    /// `station:<id>` or the person, as the audit log names them.
    pub(crate) name: String,
    /// Where their link came from.
    pub(crate) address: Option<SocketAddr>,
}

impl Opener {
    /// The address to tell a node: the client's, with the connection's port when no proxy stands
    /// between.
    pub(crate) fn address(source: IpAddr, connection: Option<SocketAddr>) -> Option<SocketAddr> {
        if source.is_unspecified() {
            return None;
        }
        let port = connection
            .filter(|address| crate::forwarded::unmapped(address.ip()) == source)
            .map_or(0, |address| address.port());
        Some(SocketAddr::new(source, port))
    }
}

/// Whether the opener may reach the node of the Station named, asked when a stream opens and every
/// so often while it runs.
pub(crate) struct Allowed<'a> {
    pub(crate) ask: &'a (dyn Fn(&str) -> bool + Sync),
    pub(crate) every: Duration,
}

/// Joins `stream`, opened by `opener` with `metadata`, to the node of the Station it names, until
/// either side ends. A stream that is not joined is closed with the reason in words.
pub(crate) fn relay(
    gateway: &Gateway,
    stream: &dyn LinkStream,
    metadata: &[u8],
    opener: &Opener,
    allowed: Option<&Allowed<'_>>,
) {
    let refuse = |why: &str| stream.close_with(CloseReason::Refused, why);
    let Some(Reach { station }) = decode::<Reach>(metadata) else {
        return refuse("the stream names no Station");
    };
    if allowed.is_some_and(|allowed| !(allowed.ask)(&station)) {
        return refuse("this needs `station.host` on that Station");
    }
    let links = &gateway.node_links;
    let Some(link) = links.of(&station) else {
        return refuse("that Station's node has no link to this gateway");
    };
    let limits = gateway.config.unex().gateway.clone();
    let _place = match links.join(
        &opener.name,
        limits.node_joins,
        limits.node_joins_per_opener,
    ) {
        Ok(place) => place,
        Err(why) => return refuse(why),
    };
    let id = Uuid::new_v4();
    if let Err(error) = record(gateway, opener, &station, format!("join={id} state=opened")) {
        tracing::warn!(
            "a stream to the node of Station {station} was refused: its audit record could not be written ({error})"
        );
        return refuse("the stream could not be recorded in the audit log");
    }
    let relayed = Relayed {
        opener: opener.name.clone(),
        address: opener.address.map(|address| address.to_string()),
    };
    let far = encode(&relayed)
        .map_err(|error| error.to_string())
        .and_then(|metadata| {
            link.mux
                .open_with(BOHIO_NODE, &metadata)
                .map_err(|failure| failure.to_string())
        });
    let ended = match far {
        Ok(far) => {
            let joined = joined(gateway, stream, &far, &station, allowed);
            format!(
                "join={id} state=ended to_node={} from_node={} end={}",
                joined.a_to_b,
                joined.b_to_a,
                end_of(&joined.end)
            )
        }
        Err(why) => {
            refuse("that Station's node took no stream");
            format!("join={id} state=failed reason={why}")
        }
    };
    if let Err(error) = record(gateway, opener, &station, ended.clone()) {
        tracing::warn!("the end of a join could not be recorded ({error}): {ended}");
    }
}

/// Carries the two streams, asking `allowed` again while it does.
fn joined(
    gateway: &Gateway,
    near: &dyn LinkStream,
    far: &dyn LinkStream,
    station: &str,
    allowed: Option<&Allowed<'_>>,
) -> Joined {
    std::thread::scope(|scope| {
        let (over, waiting) = mpsc::channel::<()>();
        if let Some(allowed) = allowed {
            scope.spawn(move || {
                while waiting.recv_timeout(allowed.every) == Err(RecvTimeoutError::Timeout) {
                    if !(allowed.ask)(station) {
                        near.close_with(
                            CloseReason::Revoked,
                            "`station.host` on that Station was taken away",
                        );
                        return;
                    }
                }
            });
        }
        let joined = carry(gateway, near, far);
        drop(over);
        joined
    })
}

#[cfg(not(test))]
fn carry(_: &Gateway, near: &dyn LinkStream, far: &dyn LinkStream) -> Joined {
    join_with(near, far, &JoinOptions::default())
}

#[cfg(test)]
fn carry(gateway: &Gateway, near: &dyn LinkStream, far: &dyn LinkStream) -> Joined {
    let tap = |stream| tests::Tap {
        stream,
        seen: Arc::clone(&gateway.node_links.tapped),
    };
    join_with(&tap(near), &tap(far), &JoinOptions::default())
}

/// How a join ended, in a word.
fn end_of(end: &JoinEnd) -> &'static str {
    match end {
        JoinEnd::Finished => "finished",
        JoinEnd::A(_) => "opener",
        JoinEnd::B(_) => "node",
        _ => "gateway",
    }
}

/// Writes what became of a join to the audit log.
fn record(gateway: &Gateway, opener: &Opener, station: &str, target: String) -> io::Result<()> {
    let registry = gateway
        .registry
        .as_ref()
        .ok_or_else(|| io::Error::other("this gateway has no Registry"))?;
    registry.record_audit(&ai6::AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: opener.name.clone(),
        action: RELAYED_ACTION.to_owned(),
        operation: String::new(),
        resource: Some(format!("station:{station}")),
        target,
        at: unix_timestamp().map_err(|_| io::Error::other("the clock is unreadable"))?,
    })
}

#[cfg(test)]
#[path = "node_link_tests.rs"]
pub(crate) mod tests;
