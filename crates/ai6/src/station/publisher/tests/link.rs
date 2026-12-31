//! A Station's link to a gateway, against a gateway that serves the same Runs over HTTP and over
//! the link: what is published on one is held for the other, a sequence the gateway holds is a
//! `409` on either, and an unknown Run is a `404` on either. The link is dialled on the transport
//! the gateway's link document offers: WebTransport where it answers, the WebSocket where it does
//! not.

use std::net::SocketAddr;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

use cabuya::auth::{self, Identity, Method, Proof, Trust};
use cabuya::link::{self, Host, Options, Services};
use cabuya::mux::{Limits as MuxLimits, LinkState, Mux, Side};
use cabuya::peers::{NoEvents, PeerRecord, PeerStore};
use coqui_transport_web::websocket::{Frames, Listener, ServerTls};
use coqui_transport_web::{Channel as _, Limits as TransportLimits};
use rcgen::{CertificateParams, KeyPair};
use rustls::pki_types::PrivatePkcs8KeyDer;

use super::*;
use crate::station::limits::GatewayLink;
use crate::station::older_links::{self, Proven};
use crate::wire::link::{
    DIPTEL, Enrolment, Handed, Hello, LinkDocument, ORDERS, Offer, Publish, Reply, Transport,
    Welcome, decode, encode,
};

const WAIT: Duration = Duration::from_secs(10);
/// What a link carries at most; the gateway states it as its own limit.
const MAX_MESSAGE: usize = 1 << 20;

/// One order the test gives the live link, and where the Station's answer goes.
type OrderCall = (Order, Vec<u8>, mpsc::Sender<Option<Done>>);

/// The gateway's side of a link: its key, the key the Station enrolled, and the Runs it holds.
pub(super) struct FakeLink {
    identity: Identity,
    address: SocketAddr,
    enrolled: Mutex<Option<String>>,
    enrolments: AtomicUsize,
    welcomed: AtomicUsize,
    up: AtomicBool,
    /// Whether the Station said it was the first link of its process, on the last welcome.
    fresh: Mutex<Option<bool>>,
    /// Offers a link at all; without it the enrolment is a 404.
    offering: AtomicBool,
    /// Welcomes no key.
    refusing: AtomicBool,
    /// Ends the link being served.
    ending: AtomicBool,
    /// Ends the link without answering the next event the Station publishes on it.
    losing_reply: AtomicBool,
    /// Answers a size as a gateway of an earlier version, which does not know the request.
    older: AtomicBool,
    /// Holds its links with the mux of a gateway that was not replaced yet.
    older_mux: AtomicBool,
    /// Streams that went through that mux.
    through_older_mux: AtomicUsize,
    /// What the link document offers, most preferred first.
    document: Mutex<Vec<Transport>>,
    /// The transport each link that was welcomed came over, in order.
    came_over: Mutex<Vec<&'static str>>,
    orders: Mutex<mpsc::Sender<OrderCall>>,
    taking: Mutex<Receiver<OrderCall>>,
    stopping: AtomicBool,
    accepting: Mutex<Option<thread::JoinHandle<()>>>,
    webtransport: Mutex<Option<thread::JoinHandle<()>>>,
}

impl FakeLink {
    pub(super) fn start(runs: Runs, stated: Stated) -> Arc<Self> {
        let mut transport = TransportLimits::default();
        transport.max_message = auth::MAX_PROOF_MESSAGE;
        let listener = Listener::builder("127.0.0.1:0".parse().unwrap(), ServerTls::Plain)
            .limits(transport)
            .frames(Frames::Binary)
            .build()
            .unwrap();
        let (orders, taking) = mpsc::channel();
        let link = Arc::new(Self {
            identity: Identity::generate(Method::Noise).unwrap(),
            address: listener.local_addr().unwrap(),
            enrolled: Mutex::new(None),
            enrolments: AtomicUsize::new(0),
            welcomed: AtomicUsize::new(0),
            up: AtomicBool::new(false),
            fresh: Mutex::new(None),
            offering: AtomicBool::new(true),
            refusing: AtomicBool::new(false),
            ending: AtomicBool::new(false),
            losing_reply: AtomicBool::new(false),
            older: AtomicBool::new(false),
            older_mux: AtomicBool::new(false),
            through_older_mux: AtomicUsize::new(0),
            document: Mutex::new(vec![Transport::WebSocket]),
            came_over: Mutex::new(Vec::new()),
            orders: Mutex::new(orders),
            taking: Mutex::new(taking),
            stopping: AtomicBool::new(false),
            accepting: Mutex::new(None),
            webtransport: Mutex::new(None),
        });
        let accepting = {
            let link = Arc::clone(&link);
            thread::spawn(move || {
                while !link.stopping.load(Ordering::SeqCst) {
                    let Ok(Some(pending)) = listener.next(Some(Duration::from_millis(50))) else {
                        continue;
                    };
                    if !link.offering.load(Ordering::SeqCst) {
                        continue;
                    }
                    let (link, runs, stated) = (Arc::clone(&link), runs.clone(), stated.clone());
                    thread::spawn(move || {
                        if let Ok(channel) = pending.handshake() {
                            link.serve(&channel, &runs, &stated, "websocket");
                            channel.close();
                        }
                    });
                }
            })
        };
        *link.accepting.lock().unwrap() = Some(accepting);
        link
    }

    /// Also answers WebTransport on a UDP port of its own and offers it first; the port.
    pub(super) fn offer_webtransport(self: &Arc<Self>, runs: &Runs, stated: &Stated) -> u16 {
        let key = KeyPair::generate().unwrap();
        let certificate = CertificateParams::new(vec!["localhost".to_owned()])
            .unwrap()
            .self_signed(&key)
            .unwrap();
        let config = Arc::new(
            rustls::ServerConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate.der().clone()],
                PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
            )
            .unwrap(),
        );
        let mut transport = TransportLimits::default();
        transport.max_message = auth::MAX_PROOF_MESSAGE;
        let listener = coqui_transport_web::webtransport::Listener::builder(
            "127.0.0.1:0".parse::<SocketAddr>().unwrap(),
            config,
        )
        .limits(transport)
        .build()
        .unwrap();
        let port = listener.local_addr().port();
        self.offer(vec![Transport::WebTransport { port }, Transport::WebSocket]);
        let (link, runs, stated) = (Arc::clone(self), runs.clone(), stated.clone());
        let accepting = thread::spawn(move || {
            while !link.stopping.load(Ordering::SeqCst) {
                let Ok(Some(pending)) = listener.next(Some(Duration::from_millis(50))) else {
                    continue;
                };
                let (link, runs, stated) = (Arc::clone(&link), runs.clone(), stated.clone());
                thread::spawn(move || {
                    if let Ok(channel) = pending.handshake() {
                        link.serve(&channel, &runs, &stated, "webtransport");
                        channel.close();
                    }
                });
            }
        });
        self.webtransport.lock().unwrap().replace(accepting);
        port
    }

    /// What the link document offers from now on.
    pub(super) fn offer(&self, transports: Vec<Transport>) {
        *self.document.lock().unwrap() = transports;
    }

    /// What `GET /v1/links` answers.
    pub(super) fn document(&self) -> Vec<u8> {
        encode(&LinkDocument {
            transports: self.document.lock().unwrap().clone(),
        })
        .unwrap()
    }

    /// The transport each welcomed link came over, in order.
    fn came_over(&self) -> Vec<&'static str> {
        self.came_over.lock().unwrap().clone()
    }

    pub(super) fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.ending.store(true, Ordering::SeqCst);
        if let Some(accepting) = self.accepting.lock().unwrap().take() {
            let _ = accepting.join();
        }
        if let Some(accepting) = self.webtransport.lock().unwrap().take() {
            let _ = accepting.join();
        }
    }

    /// What the HTTP route `POST /v1/station/link` answers; `None` is a `404`.
    pub(super) fn enrol(&self, body: &[u8]) -> Option<String> {
        if !self.offering.load(Ordering::SeqCst) {
            return None;
        }
        let enrolment: Enrolment = serde_json::from_slice(body).unwrap();
        *self.enrolled.lock().unwrap() = Some(enrolment.peer);
        self.enrolments.fetch_add(1, Ordering::SeqCst);
        // An address, not a path: the Station dials what the origin joined with this gives.
        Some(
            serde_json::to_string(&Offer {
                peer: self.identity.peer_id().to_string(),
                path: format!("ws://{}/link", self.address),
                max_message: MAX_MESSAGE,
            })
            .unwrap(),
        )
    }

    pub(super) fn up(&self) -> bool {
        self.up.load(Ordering::SeqCst)
    }

    fn welcomed(&self) -> usize {
        self.welcomed.load(Ordering::SeqCst)
    }

    fn enrolments(&self) -> usize {
        self.enrolments.load(Ordering::SeqCst)
    }

    /// Ends the link being served and offers none again.
    fn end_for_good(&self) {
        self.offering.store(false, Ordering::SeqCst);
        self.ending.store(true, Ordering::SeqCst);
        until("the link ends", || !self.up());
    }

    /// Gives the live link an order and waits for the Station's answer.
    fn give(&self, order: Order, frame: Vec<u8>) -> Option<Done> {
        let (answer, answered) = mpsc::channel();
        self.orders
            .lock()
            .unwrap()
            .send((order, frame, answer))
            .unwrap();
        answered.recv_timeout(WAIT).ok().flatten()
    }

    fn serve<C: coqui_transport_web::Channel>(
        self: &Arc<Self>,
        channel: &C,
        runs: &Runs,
        stated: &Stated,
        over: &'static str,
    ) {
        let proof = Proof::builder(self.identity.clone())
            .initiators(Trust::asked(|_, _, _| true))
            .build()
            .unwrap();
        let limits = MuxLimits::default();
        let older = self.older_mux.load(Ordering::SeqCst);
        let Ok((peer, sealed)) = Proven::prove(
            older,
            Side::Answered,
            &proof,
            channel,
            WAIT,
            limits.max_frame + limits.max_metadata,
        ) else {
            return;
        };
        let peer = peer.to_string();
        let stopping = Arc::clone(self);
        let sealed = sealed.with_check(
            move || !stopping.ending.load(Ordering::SeqCst),
            Duration::from_millis(50),
        );
        let Ok(Some(hello)) = sealed.receive(Some(WAIT)) else {
            return;
        };
        let Some(hello) = decode::<Hello>(&hello) else {
            return;
        };
        let held = self.enrolled.lock().unwrap().clone();
        if self.refusing.load(Ordering::SeqCst) || held.as_deref() != Some(peer.as_str()) {
            return;
        }
        if sealed
            .send(
                &encode(&Welcome {
                    max_message: MAX_MESSAGE,
                })
                .unwrap(),
            )
            .is_err()
        {
            return;
        }
        *self.fresh.lock().unwrap() = Some(hello.fresh);
        self.welcomed.fetch_add(1, Ordering::SeqCst);
        self.came_over.lock().unwrap().push(over);
        self.up.store(true, Ordering::SeqCst);
        let (this, runs, stated) = (Arc::clone(self), runs.clone(), stated.clone());
        let services = Services::default().with(
            DIPTEL,
            Box::new(move |stream, _| {
                while let Ok(Some(message)) = stream.receive(None) {
                    let reply = this.apply(&runs, &stated, &message);
                    if this.losing_reply.swap(false, Ordering::SeqCst) {
                        // The event is held, and the Station never hears so.
                        break;
                    }
                    if stream.send(&encode(&reply).unwrap()).is_err() {
                        break;
                    }
                }
                stream.close();
            }),
        );
        let store = Grants(peer.clone());
        let host = Host {
            store: &store,
            services: &services,
            events: &NoEvents,
        };
        let mut options = Options::default();
        options.limits.max_message = MAX_MESSAGE;
        options.recheck = Duration::from_millis(50);
        if older {
            let ((), streams) = older_links::older(&sealed, Side::Answered, |near| {
                self.hold(near, options, &peer, &host);
            });
            self.through_older_mux.fetch_add(streams, Ordering::SeqCst);
        } else {
            self.hold(&sealed, options, &peer, &host);
        }
        self.up.store(false, Ordering::SeqCst);
        sealed.close();
    }

    /// Serves `channel` and gives the Station its orders, until the link ends.
    fn hold<C: coqui_transport_web::Channel>(
        &self,
        channel: &C,
        options: Options,
        peer: &str,
        host: &Host<'_>,
    ) {
        link::serve_with(channel, Side::Answered, options, None, peer, host, |mux| {
            self.carry_orders(mux);
        });
    }

    /// What the gateway does with one request on the stream: the HTTP route's answer.
    fn apply(&self, runs: &Runs, stated: &Stated, message: &[u8]) -> Reply {
        let Some(request) = decode::<Publish>(message) else {
            return Reply {
                status: 400,
                registered: None,
            };
        };
        let status = |line: &str| Reply {
            status: line.split(' ').next().unwrap().parse().unwrap(),
            registered: None,
        };
        match request {
            Publish::LoginMoved(_) => status("202 Accepted"),
            Publish::Register(registration) => {
                let answer =
                    held_register(runs, stated, &serde_json::to_value(&registration).unwrap());
                Reply {
                    status: 201,
                    registered: Some(serde_json::from_value(answer).unwrap()),
                }
            }
            Publish::Lifecycle {
                run_id,
                sequence,
                report,
            } => status(held_event(
                runs,
                stated,
                (&run_id, "lifecycle", sequence),
                &serde_json::to_vec(&report).unwrap(),
                "link",
            )),
            Publish::Terminal {
                run_id,
                sequence,
                frame,
            } => status(held_event(
                runs,
                stated,
                (&run_id, "terminal", sequence),
                &frame.0,
                "link",
            )),
            Publish::Size {
                run_id,
                columns,
                rows,
            } => {
                let held = held_size(runs, &run_id, (columns, rows), "link");
                status(if self.older.load(Ordering::SeqCst) {
                    "400 Bad Request"
                } else {
                    held
                })
            }
        }
    }

    /// Gives the Station each order the test queues, until the link ends.
    fn carry_orders<C: coqui_transport_web::Channel>(&self, mux: &Mux<'_, C>) {
        let Ok(stream) = mux.open(ORDERS) else {
            return;
        };
        while matches!(mux.link_state(), LinkState::Up) && !self.ending.load(Ordering::SeqCst) {
            let call = self
                .taking
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_millis(50));
            let Ok((order, frame, answer)) = call else {
                continue;
            };
            let message = encode(&Handed {
                order,
                frame: guatiao::Bytes(frame),
            })
            .unwrap();
            let done = stream
                .send(&message)
                .ok()
                .and_then(|()| stream.receive(Some(WAIT)).ok().flatten())
                .and_then(|bytes| decode::<Done>(&bytes));
            let _ = answer.send(done);
        }
    }
}

/// What the gateway grants the Station on its link: `diptel/1`.
struct Grants(String);

impl PeerStore for Grants {
    fn get(&self, peer: &str) -> Result<Option<PeerRecord>, cabuya::Error> {
        Ok((peer == self.0).then(|| PeerRecord::new(peer).granting(DIPTEL)))
    }

    fn put(&self, _: &PeerRecord) -> Result<(), cabuya::Error> {
        Ok(())
    }

    fn remove(&self, _: &str) -> Result<(), cabuya::Error> {
        Ok(())
    }
}

fn linked(gateway: &Restartable, limits: PublisherLimits, dir: &std::path::Path) -> Arc<Publisher> {
    Publisher::start(
        Config::try_new(&gateway.origin(), "t")
            .unwrap()
            .limits(limits)
            .link("hq", dir.join("link-key")),
    )
    .unwrap()
}

/// Waits until both ends have the link: the gateway has it once it sent its welcome, and what the
/// Station publishes before it read that goes over HTTP.
fn until_linked(gateway: &Restartable, publisher: &Publisher) {
    until("the link is up at both ends", || {
        gateway.link().up() && publisher.health().link.up
    });
}

#[test]
fn a_station_on_the_link_publishes_a_run_and_receives_a_control_over_it() {
    publishes_a_run_and_receives_a_control(&Restartable::start_with_link());
}

#[test]
fn a_station_works_the_same_on_a_link_to_an_older_gateway() {
    let gateway = Restartable::start_with_link();
    gateway.link().older_mux.store(true, Ordering::SeqCst);
    publishes_a_run_and_receives_a_control(&gateway);
    gateway.link().end_for_good();
    until("the older gateway's link is over", || {
        // The stream the Station publishes on, and the one the gateway gives orders on.
        gateway.link().through_older_mux.load(Ordering::SeqCst) == 2
    });
}

fn publishes_a_run_and_receives_a_control(gateway: &Restartable) {
    let directory = tempfile::tempdir().unwrap();
    let publisher = linked(gateway, quick(), directory.path());
    let mut deliveries = publisher.receive_controls("hq").unwrap();
    until_linked(gateway, &publisher);
    // What a Station was handed and never reported is asked for once a process, by whichever of
    // its HTTP poll and its link asks first; here the poll did.
    assert_eq!(*gateway.link().fresh.lock().unwrap(), Some(false));

    let telemetry = telemetry_of(&publisher, "mission-a");
    telemetry.bind(RunId::try_new("run-a").unwrap());
    telemetry.publish_lifecycle("working");
    telemetry.publish_terminal(b"over the link");
    // Longer than one frame of the link, so it crosses in parts.
    let long = "a long line of output ".repeat(20_000);
    telemetry.publish_terminal(long.as_bytes());
    let expected = [b"over the link", long.as_bytes()].concat();
    until("the Run's output reaches the gateway", || {
        gateway.output("run-a") == expected
    });
    assert_eq!(
        gateway.lifecycle("run-a"),
        Some(("working".to_owned(), None))
    );
    assert!(gateway.has_brief("run-a"));
    let routes = gateway.routes("run-a");
    assert!(
        !routes.is_empty() && routes.iter().all(|route| *route == "link"),
        "{routes:?}"
    );

    // The gateway gives the Station a control on the link, and the Station's loop answers it.
    let control = MissionControl::builder(
        ControlId::new("control-1").unwrap(),
        OperationId::new("operation-a").unwrap(),
        GatewayMissionId::new("mission-a").unwrap(),
        ControlAction::Resume,
    )
    .message("carry on")
    .unwrap()
    .build();
    let (_, frame) = control_frames(&control).unwrap();
    let applying = {
        let expected = control.clone();
        thread::spawn(move || {
            let delivery = deliveries.blocking_recv().unwrap();
            assert_eq!(delivery.control, expected);
            delivery
                .outcome
                .send(ControlOutcome::applied("working"))
                .unwrap();
        })
    };
    let done = gateway.link().give(Order::Control, frame).unwrap();
    assert_eq!(
        done,
        Done::Control(ControlReport::new(
            "hq",
            "applied",
            Some("working".to_owned()),
            None
        ))
    );
    applying.join().unwrap();
    assert_eq!(gateway.link().welcomed(), 1);
}

#[test]
fn a_station_that_loses_the_link_publishes_over_http_and_loses_nothing() {
    let gateway = Restartable::start_with_link();
    let directory = tempfile::tempdir().unwrap();
    let publisher = linked(&gateway, quick(), directory.path());
    let _controls = publisher.receive_controls("hq").unwrap();
    until_linked(&gateway, &publisher);
    let telemetry = telemetry_of(&publisher, "mission-a");
    telemetry.bind(RunId::try_new("run-a").unwrap());
    telemetry.publish_lifecycle("working");
    let mut expected = Vec::new();
    for step in 0..5 {
        let part = format!("link-{step} ");
        telemetry.publish_terminal(part.as_bytes());
        expected.extend_from_slice(part.as_bytes());
        until("an event goes over the link", || {
            gateway.output("run-a") == expected
        });
    }

    gateway.link().end_for_good();
    for step in 0..5 {
        let part = format!("http-{step} ");
        telemetry.publish_terminal(part.as_bytes());
        expected.extend_from_slice(part.as_bytes());
        until("an event goes over HTTP", || {
            gateway.output("run-a") == expected
        });
    }

    // Every sequence is held once and none is missing, whichever way it came.
    let sequences = gateway.sequences("run-a");
    let contiguous: Vec<u64> = (1..=sequences.len() as u64).collect();
    assert_eq!(sequences, contiguous);
    let routes = gateway.routes("run-a");
    assert!(
        routes.contains(&"link") && routes.contains(&"http"),
        "{routes:?}"
    );
    assert!(
        routes
            .windows(2)
            .all(|pair| !(pair[0] == "http" && pair[1] == "link")),
        "the link is not used again once the gateway offers none: {routes:?}"
    );
}

#[test]
fn a_station_on_the_link_says_the_size_of_a_runs_terminal_there() {
    for older in [false, true] {
        let gateway = Restartable::start_with_link();
        gateway.link().older.store(older, Ordering::SeqCst);
        let directory = tempfile::tempdir().unwrap();
        let publisher = linked(&gateway, quick(), directory.path());
        let _controls = publisher.receive_controls("hq").unwrap();
        until_linked(&gateway, &publisher);
        let telemetry = telemetry_of(&publisher, "mission-a");
        telemetry.bind(RunId::try_new("run-a").unwrap());
        telemetry.publish_terminal_size(100, 30);
        telemetry.publish_terminal(b"after the size");
        until("the output arrives", || {
            gateway.output("run-a") == b"after the size"
        });
        assert_eq!(gateway.sizes("run-a").first(), Some(&(100, 30, "link")));
        // A gateway that refuses it keeps the link.
        assert_eq!(gateway.routes("run-a"), ["link"]);
        assert_eq!(gateway.link().welcomed(), 1);
    }
}

#[test]
fn an_event_whose_answer_the_link_lost_is_held_once() {
    let gateway = Restartable::start_with_link();
    let directory = tempfile::tempdir().unwrap();
    let publisher = linked(&gateway, quick(), directory.path());
    let _controls = publisher.receive_controls("hq").unwrap();
    until_linked(&gateway, &publisher);
    let telemetry = telemetry_of(&publisher, "mission-a");
    telemetry.bind(RunId::try_new("run-a").unwrap());
    telemetry.publish_terminal(b"before ");
    until("the first event arrives", || {
        gateway.output("run-a") == b"before "
    });

    // The gateway takes the next event and the link dies before the Station hears so.
    gateway.link().losing_reply.store(true, Ordering::SeqCst);
    telemetry.publish_terminal(b"unheard ");
    telemetry.publish_terminal(b"after");
    until("everything arrives", || {
        gateway.output("run-a") == b"before unheard after"
    });
    let sequences = gateway.sequences("run-a");
    assert_eq!(
        sequences,
        (1..=sequences.len() as u64).collect::<Vec<_>>(),
        "no event twice and none missing"
    );
    assert_eq!(gateway.output("run-a"), b"before unheard after");
}

#[test]
fn a_station_told_to_hold_the_link_says_when_it_cannot_and_still_publishes() {
    // A gateway that knows no Station links: the enrolment is a 404.
    let gateway = Restartable::start();
    let directory = tempfile::tempdir().unwrap();
    let limits = PublisherLimits {
        gateway_link: GatewayLink::On,
        ..quick()
    };
    let publisher = linked(&gateway, limits, directory.path());
    let _controls = publisher.receive_controls("hq").unwrap();
    until("the Station says why it has no link", || {
        publisher
            .health()
            .link
            .error
            .is_some_and(|why| why.contains("does not know Station links"))
    });
    let health = publisher.health().link;
    assert_eq!(health.mode, "on");
    assert!(!health.up);
    let telemetry = telemetry_of(&publisher, "mission-a");
    telemetry.bind(RunId::try_new("run-a").unwrap());
    telemetry.publish_terminal(b"over HTTP");
    until("HTTP carries it", || {
        gateway.output("run-a") == b"over HTTP"
    });
    assert!(gateway.routes("run-a").iter().all(|route| *route == "http"));
}

#[test]
fn a_gateway_that_does_not_hold_the_stations_key_is_told_apart_from_one_with_no_links() {
    let gateway = Restartable::start_with_link();
    gateway.link().refusing.store(true, Ordering::SeqCst);
    let directory = tempfile::tempdir().unwrap();
    let limits = PublisherLimits {
        gateway_link: GatewayLink::On,
        ..quick()
    };
    let publisher = linked(&gateway, limits, directory.path());
    let _controls = publisher.receive_controls("hq").unwrap();
    until("the Station says why", || {
        publisher
            .health()
            .link
            .error
            .is_some_and(|why| why.contains("did not accept the key this Station enrolled"))
    });
    assert_eq!(gateway.link().welcomed(), 0);
}

#[test]
fn a_station_set_to_http_only_never_dials() {
    let gateway = Restartable::start_with_link();
    let directory = tempfile::tempdir().unwrap();
    let limits = PublisherLimits {
        gateway_link: GatewayLink::Off,
        ..quick()
    };
    let publisher = linked(&gateway, limits, directory.path());
    let _controls = publisher.receive_controls("hq").unwrap();
    let telemetry = telemetry_of(&publisher, "mission-a");
    telemetry.bind(RunId::try_new("run-a").unwrap());
    telemetry.publish_terminal(b"plain");
    until("HTTP carries it", || gateway.output("run-a") == b"plain");
    thread::sleep(Duration::from_millis(500));
    assert_eq!(gateway.link().enrolments(), 0, "nothing was enrolled");
    assert!(!publisher.health().link.up);
    assert_eq!(publisher.health().link.error, None);
}

#[test]
fn a_station_dials_webtransport_when_the_document_offers_it_and_publishes_over_it() {
    let gateway = Restartable::start_with_link();
    gateway
        .link()
        .offer_webtransport(&gateway.runs, &gateway.stated);
    let directory = tempfile::tempdir().unwrap();
    let publisher = linked(&gateway, quick(), directory.path());
    let _controls = publisher.receive_controls("hq").unwrap();
    until_linked(&gateway, &publisher);
    assert_eq!(gateway.link().came_over(), ["webtransport"]);

    let telemetry = telemetry_of(&publisher, "mission-a");
    telemetry.bind(RunId::try_new("run-a").unwrap());
    let frame: Vec<u8> = (0..=255).collect();
    telemetry.publish_terminal(&frame);
    until("the Run's output reaches the gateway", || {
        gateway.output("run-a") == frame
    });
    let routes = gateway.routes("run-a");
    assert!(
        !routes.is_empty() && routes.iter().all(|route| *route == "link"),
        "{routes:?}"
    );
}

#[test]
fn a_station_dials_the_websocket_when_the_webtransport_address_does_not_answer() {
    let gateway = Restartable::start_with_link();
    // A UDP port that is held and answers nothing.
    let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    gateway.link().offer(vec![
        Transport::WebTransport {
            port: silent.local_addr().unwrap().port(),
        },
        Transport::WebSocket,
    ]);
    let limits = PublisherLimits {
        link_proof_wait: crate::bounds::Seconds(Duration::from_secs(2)),
        ..quick()
    };
    let directory = tempfile::tempdir().unwrap();
    let publisher = linked(&gateway, limits, directory.path());
    let _controls = publisher.receive_controls("hq").unwrap();
    until_linked(&gateway, &publisher);
    assert_eq!(gateway.link().came_over(), ["websocket"]);
}

#[test]
fn a_station_dials_the_websocket_when_the_document_offers_nothing_else() {
    let gateway = Restartable::start_with_link();
    let directory = tempfile::tempdir().unwrap();
    let publisher = linked(&gateway, quick(), directory.path());
    let _controls = publisher.receive_controls("hq").unwrap();
    until_linked(&gateway, &publisher);
    assert_eq!(gateway.link().came_over(), ["websocket"]);
}
