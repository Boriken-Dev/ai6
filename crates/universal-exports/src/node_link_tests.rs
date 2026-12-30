//! The link a Station's node holds to the gateway, and the streams joined to it: which key is
//! taken as a node, who may ask for one, what is recorded and what the gateway can read.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ai6::directorates::q::sealing::Trust as Roots;
use ai6::directorates::registry::backend::AuditStore as _;
use ai6::directorates::registry::node_grants::{NodeGrantStore as _, StationNode, seal};
use ai6::directorates::registry::node_seal::fixtures::Authority;
use ai6::directorates::registry::store::AccessTokenStore as _;
use ai6::guatiao::library::ProviderError;
use ai6::wire::link::{
    BOHIO_NODE, Hello, NODE_LINK_PATH, NODE_OFFER_PATH, NodeHello, Offer, Reach, Relayed, Welcome,
    decode, encode,
};
use ai6::{AuthorizationDecision, AuthorizationRequest, Authorizer};
use cabuya::auth::{Identity, Method, Proof, Trust};
use cabuya::mux::{self, CloseReason, LinkStream, Mux, Side, StreamEnd, StreamLife};
use coqui_transport_web::websocket::{Channel, Dialer, Frames};
use coqui_transport_web::{
    Capabilities, Channel as _, Dialer as _, Failure, Kind, Limits as TransportLimits,
};
use reqwest::StatusCode;

use super::{Patience, RELAYED_ACTION, Standing};
use crate::Gateway;
#[cfg(all(feature = "cli", unix))]
use crate::controls::tests::STATION_TOKEN;
use crate::controls::tests::{CaseDir, People, Served, served_configured};
use crate::older_links::{self, Proven};

const WAIT: Duration = Duration::from_secs(10);

/// How often the gateway under test asks again whether a link and a join still stand.
const RECHECK: Duration = Duration::from_millis(100);

const ORIGIN_URL: &str = "https://localhost";

/// `operator-007` may repair `worker`'s host and `viewer-007` may only read about it.
pub(crate) const ROLES: &str = r#"
    [role.host]
    actions = ["station.host"]

    [role.reader]
    actions = ["audit.read"]

    [[rule]]
    subject = "person:operator-007"
    scope = "station:worker"
    role = "host"

    [[rule]]
    subject = "person:viewer-007"
    scope = "station:worker"
    role = "reader"
"#;

/// A stream whose messages are also kept, so a test reads what the gateway held.
pub(crate) struct Tap<'a> {
    pub(crate) stream: &'a dyn LinkStream,
    pub(crate) seen: Arc<Mutex<Vec<u8>>>,
}

impl coqui_transport_web::Channel for Tap<'_> {
    fn send(&self, message: &[u8]) -> Result<(), Failure> {
        self.stream.send(message)
    }

    fn send_timeout(&self, message: &[u8], timeout: Option<Duration>) -> Result<(), Failure> {
        self.stream.send_timeout(message, timeout)
    }

    fn receive(&self, timeout: Option<Duration>) -> Result<Option<Vec<u8>>, Failure> {
        let received = self.stream.receive(timeout)?;
        if let Some(message) = &received {
            self.seen.lock().unwrap().extend_from_slice(message);
        }
        Ok(received)
    }

    fn close(&self) {
        self.stream.close();
    }

    fn wake(&self) {
        self.stream.wake();
    }

    fn unwake(&self) {
        self.stream.unwake();
    }

    fn capabilities(&self) -> Capabilities {
        self.stream.capabilities()
    }

    fn is_closed(&self) -> bool {
        self.stream.is_closed()
    }
}

impl LinkStream for Tap<'_> {
    fn life(&self) -> StreamLife {
        self.stream.life()
    }

    fn finish(&self) -> Result<(), Failure> {
        self.stream.finish()
    }

    fn finished_by_peer(&self) -> bool {
        self.stream.finished_by_peer()
    }

    fn grant(&self, bytes: u32) -> Result<u32, Failure> {
        self.stream.grant(bytes)
    }

    fn close_with(&self, reason: CloseReason, text: &str) {
        self.stream.close_with(reason, text);
    }

    fn end(&self) -> Option<StreamEnd> {
        self.stream.end()
    }

    fn closed_here(&self) -> Option<(CloseReason, String)> {
        self.stream.closed_here()
    }

    fn send_within(&self, message: &[u8], wait: Duration) -> Result<(), Failure> {
        self.stream.send_within(message, wait)
    }
}

/// Which of `words` the bytes hold.
pub(crate) fn words_in<'w>(bytes: &[u8], words: &[&'w str]) -> Vec<&'w str> {
    words
        .iter()
        .filter(|word| bytes.windows(word.len()).any(|at| at == word.as_bytes()))
        .copied()
        .collect()
}

/// The roles as they are, until they are taken away.
struct Taken {
    roles: Arc<dyn Authorizer>,
    away: Arc<AtomicBool>,
}

impl Authorizer for Taken {
    fn authorize(
        &self,
        request: AuthorizationRequest,
    ) -> Result<AuthorizationDecision, ProviderError> {
        let mut decision = self.roles.authorize(request)?;
        decision.allowed &= !self.away.load(Ordering::SeqCst);
        Ok(decision)
    }
}

struct Rig {
    served: Served,
    gateway: Gateway,
    authority: Authority,
    /// Set, nobody holds a permission any more.
    away: Arc<AtomicBool>,
    _keys: CaseDir,
}

async fn rig() -> Rig {
    rig_with(|_| {}).await
}

async fn rig_with(tune: impl FnOnce(&mut ai6::UnexLimits)) -> Rig {
    let keys = CaseDir::new();
    let key = keys.path().join("link-key");
    let authority = Authority::new();
    let roots: Roots = authority.trust();
    let mut unex = ai6::UnexLimits::default();
    unex.gateway.station_recheck = ai6::Seconds(RECHECK);
    unex.attach.recheck_every = ai6::Seconds(RECHECK);
    tune(&mut unex);
    let kept: Arc<Mutex<Option<Gateway>>> = Arc::default();
    let keep = Arc::clone(&kept);
    let away = Arc::new(AtomicBool::new(false));
    let taken = Arc::clone(&away);
    let roles = ai6::access_from_text(
        ai6::bootstrap::format::Format::Toml,
        ROLES,
        ai6::Limit::UNBOUNDED,
    )
    .unwrap();
    let served = served_configured(ROLES, None, Some(unex), move |gateway| {
        let gateway = gateway
            .access_providers(crate::AccessProviders::new(
                Arc::new(People),
                Arc::new(People),
                Arc::new(Taken {
                    roles: Arc::new(roles),
                    away: taken,
                }),
            ))
            .secret_trust(roots)
            .browser_links(&key, false)
            .unwrap();
        *keep.lock().unwrap() = Some(gateway.clone());
        gateway
    })
    .await;
    let gateway = kept.lock().unwrap().take().unwrap();
    Rig {
        served,
        gateway,
        authority,
        away,
        _keys: keys,
    }
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn identity() -> Identity {
    Identity::generate(Method::Noise).unwrap()
}

impl Rig {
    /// Publishes the record of `station`'s node as `key`'s, signed by `signer`.
    fn publish(&self, station: &str, key: &Identity, signer: &Authority) {
        let record = record(station, key);
        let sealed = seal(record, &signer.station(station, false), now()).unwrap();
        self.served.registry.publish_station_node(&sealed).unwrap();
    }

    fn joins(&self) -> Vec<ai6::AuditRecord> {
        let mut found = self
            .served
            .registry
            .list_audit_by_action(RELAYED_ACTION, 50)
            .unwrap();
        found.sort_by(|a, b| a.at.total_cmp(&b.at));
        found
    }

    /// Runs `body`, which dials and blocks, away from the runtime that serves it.
    async fn blocking<T: Send + 'static>(
        &self,
        body: impl FnOnce(String) -> T + Send + 'static,
    ) -> T {
        let base = self.served.base.clone();
        tokio::task::spawn_blocking(move || body(base))
            .await
            .unwrap()
    }

    async fn offer(&self) -> Offer {
        let answered = reqwest::get(format!("{}/{NODE_OFFER_PATH}", self.served.base))
            .await
            .unwrap();
        assert_eq!(answered.status(), StatusCode::OK);
        decode(&answered.bytes().await.unwrap()).expect("a guatiao Offer")
    }

    /// Whether the gateway takes `key` as the node of `station`.
    async fn takes(&self, station: &'static str, key: &Identity) -> bool {
        let (offer, key) = (self.offer().await, key.clone());
        self.blocking(move |base| dial_node(&base, &offer, &key, station, false).is_some())
            .await
    }

    /// `person`, signed in with a paired link key: the key and the sign-in.
    fn signed_in(&self, person: &str) -> (Identity, String) {
        let key = identity();
        let sign_in = uuid::Uuid::new_v4().to_string();
        let at = now();
        self.served
            .registry
            .store_access_token(
                &ai6::AccessTokenRecord::try_new(
                    &sign_in,
                    crate::access_token_digest(&crate::new_secret()),
                    person,
                    at,
                    at + 600.0,
                    None,
                )
                .unwrap(),
            )
            .unwrap();
        self.served
            .registry
            .pair_browser_key(&sign_in, &key.peer_id().to_string(), 4)
            .unwrap()
            .expect("the key is paired");
        (key, sign_in)
    }

    /// Holds `station`'s node linked, answering each stream with what it was sent, until dropped.
    async fn echoing(&self, station: &'static str, key: &Identity) -> Echo {
        self.echoing_as(station, key, false).await
    }

    /// As [`echoing`](Self::echoing), as a node that was not replaced yet when `older`.
    async fn echoing_as(&self, station: &'static str, key: &Identity, older: bool) -> Echo {
        let (offer, key) = (self.offer().await, key.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let opened: Arc<Mutex<Vec<Relayed>>> = Arc::default();
        let (stopping, seen, base) = (
            Arc::clone(&stop),
            Arc::clone(&opened),
            self.served.base.clone(),
        );
        let thread = std::thread::spawn(move || {
            let sealed = dial_node(&base, &offer, &key, station, older).expect("the node is taken");
            let limits = mux::Limits::default();
            if older {
                older_links::older(&sealed, Side::Dialed, |near| {
                    Mux::run(near, Side::Dialed, limits, None, |mux| {
                        echo_streams(mux, &stopping, &seen);
                    });
                });
            } else {
                Mux::run(&sealed, Side::Dialed, limits, None, |mux| {
                    echo_streams(mux, &stopping, &seen);
                });
            }
            sealed.close();
        });
        let began = Instant::now();
        while !self.gateway.node_links.linked(station) {
            assert!(began.elapsed() < WAIT, "the node was never linked");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Echo {
            stop,
            opened,
            thread: Some(thread),
        }
    }
}

/// Answers each stream the gateway opens on `mux` with what it is sent, until `stopping`.
fn echo_streams<C: coqui_transport_web::Channel>(
    mux: &Mux<'_, C>,
    stopping: &AtomicBool,
    seen: &Mutex<Vec<Relayed>>,
) {
    std::thread::scope(|scope| {
        while !stopping.load(Ordering::SeqCst) {
            match mux.accept(Some(Duration::from_millis(50))) {
                Ok(Some(incoming)) => {
                    assert_eq!(incoming.protocol, BOHIO_NODE);
                    seen.lock()
                        .unwrap()
                        .push(decode(&incoming.metadata).expect("a Relayed"));
                    scope.spawn(move || {
                        while let Ok(Some(message)) = incoming.stream.receive(Some(WAIT)) {
                            if incoming.stream.send(&message).is_err() {
                                break;
                            }
                        }
                    });
                }
                Err(Failure::Timeout) => {}
                _ => break,
            }
        }
    });
}

struct Echo {
    stop: Arc<AtomicBool>,
    opened: Arc<Mutex<Vec<Relayed>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Echo {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
            && !std::thread::panicking()
        {
            panic!("the node's side failed");
        }
    }
}

fn record(station: &str, key: &Identity) -> StationNode {
    StationNode::unsigned(
        station,
        key.peer_id().to_string(),
        Vec::new(),
        "ai6",
        "1",
        1.0,
    )
}

fn channel(base: &str, path: &str, headers: Vec<(String, String)>) -> Channel {
    let mut transport = TransportLimits::default();
    transport.max_message = crate::browser_link::record_bytes();
    let url = format!("{}/{path}", base.replacen("http", "ws", 1));
    Dialer::builder()
        .limits(transport)
        .frames(Frames::Binary)
        .headers(headers)
        .build()
        .unwrap()
        .dial(Kind::WebSocket, &url.parse().unwrap(), WAIT)
        .unwrap()
}

fn prove(channel: Channel, peer: &str, key: &Identity, older: bool) -> Proven<'static, Channel> {
    let proof = Proof::builder(key.clone())
        .responders(Trust::pinned([peer.parse().unwrap()]))
        .build()
        .unwrap();
    let record = crate::browser_link::mux_record_bytes();
    Proven::dial_owning(older, &proof, channel, WAIT, record).unwrap()
}

/// Dials the node's link with `key` as the node of `station`; `None` when the gateway ends it
/// instead of welcoming it. `older`: the node was not replaced yet.
fn dial_node(
    base: &str,
    offer: &Offer,
    key: &Identity,
    station: &str,
    older: bool,
) -> Option<Proven<'static, Channel>> {
    let sealed = prove(
        channel(base, &offer.path, Vec::new()),
        &offer.peer,
        key,
        older,
    );
    let hello = NodeHello {
        station: station.to_owned(),
    };
    sealed.send(&encode(&hello).unwrap()).unwrap();
    match sealed.receive(Some(WAIT)) {
        Ok(Some(bytes)) if decode::<Welcome>(&bytes).is_some() => Some(sealed),
        _ => None,
    }
}

/// A person's link, signed in as `sign_in` with `key`.
fn dial_person(
    base: &str,
    peer: &str,
    key: &Identity,
    sign_in: &str,
) -> Mux<'static, Proven<'static, Channel>> {
    let headers = vec![
        ("origin".to_owned(), ORIGIN_URL.to_owned()),
        ("x-forwarded-proto".to_owned(), "https".to_owned()),
    ];
    let channel = channel(base, "v1/socket/browser/link", headers);
    let sealed = prove(channel, peer, key, false);
    sealed.send(sign_in.as_bytes()).unwrap();
    assert_eq!(sealed.receive(Some(WAIT)).unwrap().unwrap(), b"ok");
    Mux::start(sealed, Side::Dialed, mux::Limits::default(), None)
}

fn reach(station: &str) -> Vec<u8> {
    encode(&Reach {
        station: station.to_owned(),
    })
    .unwrap()
}

/// How the other side ended `stream`, once it has.
fn ended(stream: &dyn LinkStream) -> StreamEnd {
    let began = Instant::now();
    loop {
        if let Some(end) = stream.end() {
            return end;
        }
        assert!(began.elapsed() < WAIT, "the stream was not ended");
        let _ = stream.receive(Some(Duration::from_millis(50)));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn node_link_a_key_no_verified_record_names_is_refused() {
    let rig = rig().await;
    let key = identity();
    assert_eq!(rig.offer().await.path, NODE_LINK_PATH);
    assert!(
        !rig.takes("worker", &key).await,
        "a node was taken for a Station that published none"
    );
    rig.served
        .registry
        .publish_station_node(&record("worker", &key))
        .unwrap();
    tokio::time::sleep(RECHECK * 2).await;
    assert!(
        !rig.takes("worker", &key).await,
        "an unsigned record was believed"
    );
    rig.publish("worker", &key, &Authority::new());
    tokio::time::sleep(RECHECK * 2).await;
    assert!(
        !rig.takes("worker", &key).await,
        "a record signed under another root was believed"
    );
    rig.publish("worker", &key, &rig.authority);
    tokio::time::sleep(RECHECK * 2).await;
    assert!(
        !rig.takes("worker", &identity()).await,
        "a key the record does not name was taken"
    );
    assert!(
        !rig.takes("hq", &key).await,
        "the node of one Station was taken as another's"
    );
    assert!(
        rig.takes("worker", &key).await,
        "the key the signed record names was refused"
    );
}

/// A name that nothing vouches for is a short line of the log, whatever is in it.
const FORGED: &str = "a\nINFO Station b is linked\u{1b}[2J, and so on for ever and ever and ever";

fn is_one_short_line(said: &str) {
    assert!(!said.chars().any(char::is_control), "{said:?}");
    assert!(said.contains(r"\nINFO") && said.contains("...\""), "{said}");
    assert!(!said.contains("ever and ever"), "{said}");
}

#[test]
fn node_link_a_station_link_s_refusal_shows_the_name_it_gave_on_one_line() {
    is_one_short_line(&crate::station_link::not_enrolled("a-key", FORGED));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn node_link_a_refusal_shows_the_name_the_node_gave_on_one_line() {
    let rig = rig().await;
    let wait = Patience::Wait(WAIT);
    let standing = rig
        .gateway
        .node_links
        .standing(&rig.gateway, FORGED, "a-key", RECHECK, wait);
    let Standing::Refused(said) = standing else {
        panic!("nobody published that node");
    };
    is_one_short_line(&said);
}

/// While one link reads a Registry that does not answer, no other waits for it longer than it may.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn node_link_a_slow_registry_holds_up_only_the_link_that_reads_it() {
    let rig = rig().await;
    let key = identity();
    rig.publish("worker", &key, &rig.authority);
    let peer = key.peer_id().to_string();
    let links = &rig.gateway.node_links;
    let standing = |life, patience| links.standing(&rig.gateway, "worker", &peer, life, patience);
    let Standing::Stands(read_at) = standing(Duration::ZERO, Patience::Wait(WAIT)) else {
        panic!("the record names the key");
    };
    let (answer, answered) = std::sync::mpsc::channel::<()>();
    let (reads, reading) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|scope| {
        let slow = scope.spawn(move || {
            links.refresh(Duration::ZERO, Patience::AsItIs, || {
                reads.send(()).unwrap();
                answered.recv_timeout(WAIT).unwrap();
                Err(std::io::Error::other("it never answered"))
            })
        });
        reading.recv_timeout(WAIT).unwrap();
        let began = Instant::now();
        // A link that is held goes by the copy, and knows how old it is.
        let held = standing(Duration::ZERO, Patience::AsItIs);
        assert!(matches!(held, Standing::Stands(at) if at == read_at));
        let new = standing(Duration::ZERO, Patience::Wait(Duration::from_millis(50)));
        assert!(matches!(new, Standing::Unread(_)));
        assert!(
            began.elapsed() < WAIT / 2,
            "a link waited for another's read"
        );
        answer.send(()).unwrap();
        assert!(slow.join().unwrap());
    });
    let after = standing(WAIT, Patience::AsItIs);
    assert!(matches!(after, Standing::Unread(why) if why.contains("never answered")));
    // One whose read fails in any way lets the next read.
    assert!(matches!(
        standing(Duration::ZERO, Patience::Wait(WAIT)),
        Standing::Stands(at) if at > read_at
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn node_link_ends_when_the_record_names_another_key() {
    let rig = rig().await;
    let key = identity();
    rig.publish("worker", &key, &rig.authority);
    let _node = rig.echoing("worker", &key).await;
    rig.publish("worker", &identity(), &rig.authority);
    let began = Instant::now();
    while rig.gateway.node_links.linked("worker") {
        assert!(
            began.elapsed() < WAIT,
            "the link outlived the record that named its key"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn node_link_a_station_s_hello_does_not_pass_on_the_node_s_route() {
    let rig = rig().await;
    let key = identity();
    rig.publish("worker", &key, &rig.authority);
    let offer = rig.offer().await;
    let welcomed = rig
        .blocking(move |base| {
            let channel = channel(&base, &offer.path, Vec::new());
            let sealed = prove(channel, &offer.peer, &key, false);
            let hello = Hello {
                station: "worker".to_owned(),
                fresh: true,
            };
            sealed.send(&encode(&hello).unwrap()).unwrap();
            matches!(sealed.receive(Some(WAIT)), Ok(Some(_)))
        })
        .await;
    assert!(!welcomed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn node_link_a_person_without_station_host_is_refused_at_the_gateway() {
    let rig = rig().await;
    let key = identity();
    rig.publish("worker", &key, &rig.authority);
    let node = rig.echoing("worker", &key).await;
    let (person, sign_in) = rig.signed_in("viewer-007");
    let peer = rig.offer().await.peer;
    let end = rig
        .blocking(move |base| {
            let mux = dial_person(&base, &peer, &person, &sign_in);
            let stream = mux.open_with(BOHIO_NODE, &reach("worker")).unwrap();
            let _ = stream.send(b"anything");
            ended(&stream)
        })
        .await;
    assert!(
        matches!(&end, StreamEnd::Refused(why) if why.contains("station.host")),
        "{end:?}"
    );
    assert!(
        node.opened.lock().unwrap().is_empty(),
        "the node was asked for a person who may not reach it"
    );
    assert!(rig.joins().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn node_link_a_person_s_stream_is_joined_recorded_and_ended_with_the_permission() {
    joined_recorded_and_ended(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn node_link_an_older_node_is_joined_recorded_and_ended_with_the_permission() {
    joined_recorded_and_ended(true).await;
}

async fn joined_recorded_and_ended(older: bool) {
    let rig = rig().await;
    let key = identity();
    rig.publish("worker", &key, &rig.authority);
    let node = rig.echoing_as("worker", &key, older).await;
    let (person, sign_in) = rig.signed_in("operator-007");
    let peer = rig.offer().await.peer;
    let away = Arc::clone(&rig.away);
    let (echoed, end) = rig
        .blocking(move |base| {
            let mux = dial_person(&base, &peer, &person, &sign_in);
            let stream = mux.open_with(BOHIO_NODE, &reach("worker")).unwrap();
            stream.send(b"uname --all").unwrap();
            let echoed = stream.receive(Some(WAIT)).unwrap();
            away.store(true, Ordering::SeqCst);
            (echoed, ended(&stream))
        })
        .await;
    assert_eq!(echoed.as_deref(), Some(b"uname --all".as_slice()));
    assert!(
        matches!(&end, StreamEnd::Revoked(why) if why.contains("station.host")),
        "{end:?}"
    );
    {
        let opened = node.opened.lock().unwrap();
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].opener, "operator-007");
        let address: std::net::SocketAddr = opened[0].address.as_ref().unwrap().parse().unwrap();
        assert!(address.ip().is_loopback());
    }
    // What passes unsealed is seen here, so the search that finds nothing in a Bohío session's
    // bytes is one that finds.
    assert_eq!(
        words_in(
            &rig.gateway.node_links.tapped.lock().unwrap(),
            &["uname", "nothing"]
        ),
        ["uname"]
    );
    let began = Instant::now();
    while rig.joins().len() < 2 {
        assert!(began.elapsed() < WAIT, "{:?}", rig.joins());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let joins = rig.joins();
    assert!(
        joins.iter().all(|join| join.actor == "operator-007"
            && join.resource.as_deref() == Some("station:worker"))
    );
    assert!(joins[0].target.ends_with("state=opened"), "{joins:?}");
    assert!(
        joins[1]
            .target
            .contains("state=ended to_node=11 from_node=11"),
        "{joins:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn node_link_streams_past_the_limit_and_to_no_node_are_refused_in_words() {
    let rig = rig_with(|unex| {
        unex.gateway.node_joins = ai6::Limit::at(2);
        unex.gateway.node_joins_per_opener = ai6::Limit::at(1);
    })
    .await;
    let key = identity();
    rig.publish("worker", &key, &rig.authority);
    let (person, sign_in) = rig.signed_in("operator-007");
    let peer = rig.offer().await.peer;
    let (first, second) = ((person.clone(), sign_in.clone()), (person, sign_in));
    let expected = peer.clone();
    let end = rig
        .blocking(move |base| {
            let mux = dial_person(&base, &expected, &first.0, &first.1);
            ended(&mux.open_with(BOHIO_NODE, &reach("worker")).unwrap())
        })
        .await;
    assert!(
        matches!(&end, StreamEnd::Refused(why) if why.contains("no link to this gateway")),
        "{end:?}"
    );
    let _node = rig.echoing("worker", &key).await;
    let (end, again) = rig
        .blocking(move |base| {
            let mux = dial_person(&base, &peer, &second.0, &second.1);
            let held = mux.open_with(BOHIO_NODE, &reach("worker")).unwrap();
            held.send(b"one").unwrap();
            assert!(held.receive(Some(WAIT)).unwrap().is_some());
            let end = ended(&mux.open_with(BOHIO_NODE, &reach("worker")).unwrap());
            // The place comes back with the stream that held it.
            held.close();
            let began = Instant::now();
            let again = loop {
                let next = mux.open_with(BOHIO_NODE, &reach("worker")).unwrap();
                let _ = next.send(b"two");
                if let Ok(Some(echoed)) = next.receive(Some(WAIT)) {
                    break echoed;
                }
                assert!(began.elapsed() < WAIT, "the place never came back");
                std::thread::sleep(Duration::from_millis(50));
            };
            (end, again)
        })
        .await;
    assert!(
        matches!(&end, StreamEnd::Refused(why) if why.contains("as many streams to nodes as one may")),
        "{end:?}"
    );
    assert_eq!(again, b"two");
}

/// Real processes: `ai6 serve` for each Station and `ai6 theater serve` for one's node.
#[cfg(all(feature = "cli", unix))]
mod processes {
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};

    use ai6::directorates::q::sealing::{
        Certificate, SealingKey, SigningKey, StationCertificate, TrustFile, create_private_file,
        publish_station_certificate,
    };
    use serde_json::Value;

    use super::*;
    use crate::station_link_e2e_tests::{build, profile_directory, until};

    /// A process of this test, ended however the test ends; its log is shown when the test failed.
    struct Process {
        child: Child,
        log: PathBuf,
    }

    impl Process {
        fn start(work: &Path, name: &str, command: &mut Command) -> Self {
            let log = work.join(format!("{name}.log"));
            let file = std::fs::File::create(&log).unwrap();
            let child = command
                .env_remove("AI6_CONFIG")
                .stdin(Stdio::null())
                .stdout(file.try_clone().unwrap())
                .stderr(file)
                .spawn()
                .unwrap_or_else(|error| panic!("{name} does not start: {error}"));
            Self { child, log }
        }

        fn stop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    impl Drop for Process {
        fn drop(&mut self) {
            self.stop();
            if std::thread::panicking() {
                let log = std::fs::read_to_string(&self.log).unwrap_or_default();
                eprintln!("{}:\n{log}", self.log.display());
            }
        }
    }

    /// A Station's files: a certificate from `root`, the root pinned, and a bootstrap file that
    /// publishes to `origin`.
    struct Host {
        work: PathBuf,
        config: PathBuf,
        state: PathBuf,
    }

    impl Host {
        fn new(
            work: &Path,
            name: &str,
            root: &SigningKey,
            served: &Served,
            eligible: bool,
        ) -> Self {
            let work = work.join(name);
            let state = work.join("state");
            let provider = work.join("cfg");
            std::fs::create_dir_all(&provider).unwrap();
            std::fs::create_dir_all(&state).unwrap();
            let sealing = SealingKey::open_or_create(&state.join("sealing.key")).unwrap();
            let signing = SigningKey::open_or_create(&state.join("sealing.sign")).unwrap();
            TrustFile {
                roots: vec![root.public_key().to_text()],
                ..Default::default()
            }
            .save(&state.join("sealing.trust"))
            .unwrap();
            let certificate = StationCertificate {
                certificate: Certificate::issue_station(
                    root,
                    name,
                    &sealing.public_key().to_text(),
                    &signing.public_key(),
                    eligible,
                    1,
                    (now() - 60.0, now() + 3600.0),
                ),
                issuer: None,
            };
            create_private_file(
                &state.join("sealing.cert"),
                certificate.to_json().as_bytes(),
            )
            .unwrap();
            publish_station_certificate(&served.registry, &certificate, name, now()).unwrap();
            let config = work.join("ai6.cfg");
            std::fs::write(
                &config,
                format!(
                    "[provider]\nlocation = {:?}\n[registry]\nlocation = {:?}\n[station]\nid = {name:?}\n\
                     state_dir = {:?}\n[unex]\nurl = {:?}\n\
                     station_token = {{ provider = \"inline\", value = {STATION_TOKEN:?} }}\n",
                    provider.display().to_string(),
                    served.directory.path().display().to_string(),
                    state.display().to_string(),
                    served.base,
                ),
            )
            .unwrap();
            Self {
                work,
                config,
                state,
            }
        }

        /// `ai6 serve` on loopback alone.
        fn station(&self, ai6: &Path) -> Process {
            Process::start(
                &self.work,
                "station",
                Command::new(ai6)
                    .args(["serve", "--listen", "127.0.0.1:0", "--config"])
                    .arg(&self.config),
            )
        }

        /// `ai6 theater serve`, a process of its own.
        fn node(&self, ai6: &Path) -> Process {
            Process::start(
                &self.work,
                "node",
                Command::new(ai6)
                    .args(["theater", "serve", "--config"])
                    .arg(&self.config),
            )
        }
    }

    /// Asks for the status of `worker`'s host as `operator-007`, as the app does: Headquarters is
    /// mailed the question and asks the node, as M's `station_host_status` does.
    async fn status(served: &Served) -> (StatusCode, Value) {
        let answered = reqwest::Client::new()
            .post(format!(
                "{}/v1/user/stations/worker/host/status",
                served.base
            ))
            .bearer_auth(&served.operator)
            .send()
            .await
            .unwrap();
        let code = answered.status();
        let text = answered.text().await.unwrap();
        (
            code,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn node_link_a_node_answers_through_the_gateway_with_its_station_up_and_stopped() {
        build(&["-p", "ai6", "--features", "ai6/cli"]);
        let ai6 = profile_directory().join(format!("ai6{}", std::env::consts::EXE_SUFFIX));
        let root = SigningKey::generate();
        let keys = CaseDir::new();
        let key = keys.path().join("link-key");
        let roots = Roots::strict(vec![root.public_key()]);
        let kept: Arc<Mutex<Option<Gateway>>> = Arc::default();
        let keep = Arc::clone(&kept);
        let served = served_configured(ROLES, None, None, move |gateway| {
            let gateway = gateway
                .secret_trust(roots)
                .station_auth(
                    crate::SharedStationToken::Allowed,
                    crate::DEFAULT_REPLAY_ENTRIES,
                )
                .browser_links(&key, false)
                .unwrap();
            *keep.lock().unwrap() = Some(gateway.clone());
            gateway
        })
        .await;
        let gateway = kept.lock().unwrap().take().unwrap();

        let work = CaseDir::new();
        let hq = Host::new(work.path(), "hq", &root, &served, true);
        let worker = Host::new(work.path(), "worker", &root, &served, false);
        let _hq = hq.station(&ai6);
        let _node = worker.node(&ai6);
        until("worker's node to be linked", async || {
            gateway.node_links.linked("worker").then_some(())
        })
        .await;
        let mut station = worker.station(&ai6);
        until("worker's Station to answer", async || {
            worker.state.join("api-token").exists().then_some(())
        })
        .await;
        let record = served.registry.station_node("worker").unwrap().unwrap();
        assert!(
            record.endpoints.is_empty(),
            "the node is reachable without the gateway: {:?}",
            record.endpoints
        );

        let mut last = Value::Null;
        until("the host's status while the Station runs", async || {
            let (code, body) = status(&served).await;
            let ran = code == StatusCode::OK && body["outcome"] == "ran";
            eprintln!("worker's host answered {code}: {body}");
            last = body;
            ran.then_some(())
        })
        .await;
        assert!(
            last["stdout"].as_str().unwrap().contains("station_unit"),
            "{last}"
        );

        // The Station is gone, and its node still answers.
        station.stop();
        let joined = gateway.node_links.tapped.lock().unwrap().len();
        let (code, body) = status(&served).await;
        assert_eq!(code, StatusCode::OK, "{body}");
        assert_eq!(body["outcome"], "ran", "{body}");
        assert!(
            body["stdout"].as_str().unwrap().contains("station_unit"),
            "{body}"
        );

        // The gateway carried it, the node ran the command, and the gateway could read neither the
        // command nor the answer.
        let tapped = gateway.node_links.tapped.lock().unwrap().clone();
        assert!(tapped.len() > joined, "the answer came another way");
        let acts = served
            .registry
            .list_audit_by_action("station.host.act", 50)
            .unwrap();
        assert!(
            acts.iter()
                .any(|act| act.resource.as_deref() == Some("station:worker")
                    && act.target.contains(r#""theater","repair","status""#)),
            "{acts:?}"
        );
        assert_eq!(
            words_in(&tapped, &["theater", "repair", "status", "station_unit"]),
            Vec::<&str>::new()
        );
        let joins = served
            .registry
            .list_audit_by_action(RELAYED_ACTION, 50)
            .unwrap();
        assert!(
            joins.iter().any(|join| join.actor == "station:hq"
                && join.resource.as_deref() == Some("station:worker")
                && join.target.ends_with("state=opened")),
            "{joins:?}"
        );
    }
}
