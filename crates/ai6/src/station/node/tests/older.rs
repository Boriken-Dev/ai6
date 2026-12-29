//! A node and the peers that reach it while one of the two has not been replaced yet: a client that
//! dials it, a node this Station dials, and the gateway that holds the node's link.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use bohio_client::Open;
use bohio_client::connect::Opener;
use bohio_client::relay::{Relay, relay_with};
use cabuya::auth::{self, Sealed};
use cabuya::mux::{Limits as MuxLimits, LinkState, Mux, Side};
use coqui_transport::{Channel, Failure};
use coqui_transport_web::Limits as TransportLimits;
use coqui_transport_web::websocket::{Frames, Listener, ServerTls};

use super::*;
use crate::station::node::gateway::{self, NodeGateway, ThroughGateway};
use crate::station::older_links;
use crate::wire::link::{
    BOHIO_NODE, DOCUMENT_PATH, GUATIAO_MEDIA_TYPE, LinkDocument, NODE_OFFER_PATH, NodeHello, Offer,
    Relayed, Transport, Welcome, decode, encode,
};

/// How often a loop of these tests looks whether it is over.
const LOOK: Duration = Duration::from_millis(20);
const MAX_MESSAGE: usize = 1 << 20;

/// A node of its own that lets `client` read its info.
fn granting(client: &Identity) -> (tempfile::TempDir, Running) {
    let dir = tempfile::tempdir().unwrap();
    LocalGrants::new(dir.path())
        .add(LocalGrant::new(
            client.peer_id().to_string(),
            vec!["info".to_owned()],
            0.0,
        ))
        .unwrap();
    let node = start(parts(dir.path())).unwrap();
    (dir, node)
}

/// Two calls, so that a link that ends after its first answer is noticed.
fn reads_info(link: &dyn Open) {
    for _ in 0..2 {
        let info = Control::open(link)
            .unwrap()
            .info(Some(WAIT))
            .expect("the granted peer reads info");
        assert!(!info.os.is_empty());
    }
}

/// Moves messages both ways until either side ends, and then ends both.
fn join(one: &dyn Channel, other: &dyn Channel) {
    let over = AtomicBool::new(false);
    let pass = |from: &dyn Channel, to: &dyn Channel| {
        while !over.load(Ordering::SeqCst) {
            match from.receive(Some(LOOK)) {
                Ok(Some(message)) if to.send(&message).is_ok() => {}
                Err(Failure::Timeout) => {}
                _ => break,
            }
        }
        over.store(true, Ordering::SeqCst);
    };
    thread::scope(|scope| {
        scope.spawn(|| pass(one, other));
        pass(other, one);
    });
    one.close();
    other.close();
}

#[test]
fn an_older_client_reads_what_the_node_grants_it() {
    let client = Identity::generate(Method::DEFAULT).unwrap();
    let (_dir, node) = granting(&client);
    let settings = Settings::default();
    let proof = Proof::builder(client)
        .responders(Trust::pinned([node.id()]))
        .build()
        .unwrap();
    let socket = TcpStream::connect(node.tcp_address().unwrap()).unwrap();
    let channel = bohio_client::link::stream(socket, &settings).unwrap();
    let length = settings.record_length(proof.method());
    let established = auth::prove_out(&proof, &channel, WAIT, length).unwrap();
    let sealed = Sealed::new(&channel, established.session);
    let (opener, opens) = Opener::pair(&settings);
    let ((), streams) = older_links::older(&sealed, Side::Dialed, |near| {
        thread::scope(|scope| {
            scope.spawn(|| {
                Mux::run(near, Side::Dialed, settings.limits(), None, |mux| {
                    opens.run(mux, &settings);
                });
            });
            reads_info(&opener);
            opener.close();
        });
    });
    channel.close();
    assert!(
        streams >= 2,
        "each call has a stream of its own, and all pass the older mux: {streams}"
    );
}

#[test]
fn an_older_node_answers_what_this_station_asks_it() {
    let client = Identity::generate(Method::DEFAULT).unwrap();
    let (_dir, node) = granting(&client);
    let behind = connect(&node, client.clone()).unwrap();
    let settings = Settings::default();
    // The node in front of `behind`, with a key of its own.
    let front = Identity::generate(Method::DEFAULT).unwrap();
    let proof = Proof::builder(client)
        .responders(Trust::pinned([front.peer_id()]))
        .build()
        .unwrap();
    let answering = Proof::builder(front)
        .initiators(Trust::asked(|_, _, _| true))
        .build()
        .unwrap();
    let (dialed, answered) = older_links::pipe();
    let streams = thread::scope(|scope| {
        let (behind, settings) = (&behind, &settings);
        let serving = scope.spawn(move || {
            let length = settings.record_length(answering.method());
            let established = auth::prove(&answering, &answered, WAIT, length).unwrap();
            let sealed = Sealed::new(&answered, established.session);
            let ((), streams) = older_links::older(&sealed, Side::Answered, |near| {
                Mux::run(near, Side::Answered, settings.limits(), None, |mux| {
                    thread::scope(|scope| {
                        while matches!(mux.link_state(), LinkState::Up) {
                            let Ok(Some(incoming)) = mux.accept(Some(LOOK)) else {
                                continue;
                            };
                            let onward =
                                behind.open(&incoming.protocol, &incoming.metadata).unwrap();
                            scope.spawn(move || join(&incoming.stream, &*onward));
                        }
                    });
                });
            });
            streams
        });
        let link = Connection::over(dialed, &proof, settings).expect("the older node is linked");
        reads_info(&link);
        drop(link);
        serving.join().unwrap()
    });
    assert!(
        streams >= 2,
        "each call has a stream of its own, and all pass the older mux: {streams}"
    );
}

/// The stream a gateway opened to a node, as the way another Station takes to it.
struct Given(Arc<Relay>);

impl ThroughGateway for Given {
    fn open(&self, _station: &str, _wait: Duration) -> Result<Arc<Relay>, String> {
        Ok(Arc::clone(&self.0))
    }
}

/// Answers the two documents a node asks a gateway for before it dials, until `stop`.
fn answer_documents(listener: &TcpListener, offer: &Offer, stop: &AtomicBool) {
    listener.set_nonblocking(true).unwrap();
    while !stop.load(Ordering::SeqCst) {
        let Ok((mut socket, _)) = listener.accept() else {
            thread::sleep(LOOK);
            continue;
        };
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(WAIT)).unwrap();
        let mut request = Vec::new();
        let mut byte = [0];
        while !request.ends_with(b"\r\n\r\n") && matches!(socket.read(&mut byte), Ok(1)) {
            request.push(byte[0]);
        }
        let request = String::from_utf8_lossy(&request).into_owned();
        let path = request.split(' ').nth(1).unwrap_or_default();
        let body = match path.trim_start_matches('/') {
            NODE_OFFER_PATH => encode(offer).unwrap(),
            DOCUMENT_PATH => encode(&LinkDocument {
                transports: vec![Transport::WebSocket],
            })
            .unwrap(),
            other => panic!("the node asked for {other:?}"),
        };
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {GUATIAO_MEDIA_TYPE}\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n",
            body.len()
        );
        socket
            .write_all(&[head.as_bytes(), &body].concat())
            .unwrap();
    }
}

/// Opens a stream to the node on the gateway's `mux` and takes it as another Station does.
fn reach<C: Channel>(mux: &Mux<'_, C>, client: Identity, node: coqui_peer::PeerId) {
    let relayed = encode(&Relayed {
        opener: "station:asking".to_owned(),
        address: None,
    })
    .unwrap();
    thread::scope(|scope| {
        let stream = Arc::new(mux.open_with(BOHIO_NODE, &relayed).unwrap());
        let relay = relay_with(scope, stream, &Settings::default(), |stream| {
            cabuya::mux::Stream::end(stream)
        });
        let link = gateway::connect(&Given(Arc::clone(&relay)), "hq", client, node, WAIT);
        if let Ok(link) = &link {
            reads_info(&**link);
        }
        relay.close();
        link.expect("the node is reached through the gateway");
    });
}

/// The node keeps its link to a gateway, one that was not replaced yet when `older`, and another
/// Station reaches it there; how many streams passed the older mux.
fn reached_through_a_gateway(older: bool) -> usize {
    let client = Identity::generate(Method::DEFAULT).unwrap();
    let (dir, mut node) = granting(&client);
    let id = node.id();
    let key = Identity::generate(Method::DEFAULT).unwrap();
    let mut transport = TransportLimits::default();
    transport.max_message = auth::MAX_PROOF_MESSAGE;
    let links = Listener::builder("127.0.0.1:0".parse().unwrap(), ServerTls::Plain)
        .limits(transport)
        .frames(Frames::Binary)
        .build()
        .unwrap();
    let documents = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", documents.local_addr().unwrap());
    let offer = Offer {
        peer: key.peer_id().to_string(),
        path: format!("ws://{}/link", links.local_addr().unwrap()),
        max_message: MAX_MESSAGE,
    };
    let stop = Arc::new(AtomicBool::new(false));
    let answering = {
        let stop = Arc::clone(&stop);
        thread::spawn(move || answer_documents(&documents, &offer, &stop))
    };
    let _status = gateway::keep_linked(
        &mut node,
        NodeGateway::try_new(&origin, &[]).unwrap(),
        "hq".to_owned(),
        dir.path().to_owned(),
    );

    let channel = links.next(Some(WAIT)).unwrap().handshake().unwrap();
    let proof = Proof::builder(key)
        .initiators(Trust::asked(|_, _, _| true))
        .build()
        .unwrap();
    let limits = MuxLimits::default();
    let length = proof.method().record_length(MAX_MESSAGE);
    let established = auth::prove(&proof, &channel, WAIT, length).unwrap();
    assert_eq!(established.peer, id, "the node proves its node key");
    let sealed = Sealed::new(&channel, established.session);
    let hello: NodeHello = decode(&sealed.receive(Some(WAIT)).unwrap().unwrap()).unwrap();
    assert_eq!(hello.station, "hq");
    let welcome = Welcome {
        max_message: MAX_MESSAGE,
    };
    sealed.send(&encode(&welcome).unwrap()).unwrap();
    let streams = if older {
        let ((), streams) = older_links::older(&sealed, Side::Answered, |near| {
            Mux::run(near, Side::Answered, limits, None, |mux| {
                reach(mux, client, id);
            });
        });
        streams
    } else {
        Mux::run(&sealed, Side::Answered, limits, None, |mux| {
            reach(mux, client, id);
        });
        0
    };
    stop.store(true, Ordering::SeqCst);
    channel.close();
    drop(node);
    answering.join().unwrap();
    streams
}

#[test]
fn a_node_is_reached_through_the_gateway_it_keeps_a_link_to() {
    assert_eq!(reached_through_a_gateway(false), 0);
}

#[test]
fn a_node_is_reached_through_an_older_gateway() {
    assert_eq!(reached_through_a_gateway(true), 1);
}

/// What a side unpacks is said in a credit on stream 0, which the older mux passes over; a kind it
/// does not know ends its link, so none may be sent to a peer that has not asked for it.
#[test]
fn an_older_mux_passes_over_a_credit_on_no_stream_and_ends_on_an_unknown_kind() {
    let frame = |kind: u8| [&[kind][..], &0_u32.to_le_bytes(), &1_u32.to_le_bytes()].concat();
    let while_nothing_ends_it = Duration::from_millis(500);
    assert!(older_links::survives(&frame(2), while_nothing_ends_it));
    assert!(!older_links::survives(&frame(8), WAIT));
}
