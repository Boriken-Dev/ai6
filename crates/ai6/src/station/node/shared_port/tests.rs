use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::routing::get;
use bohio_client::connect::Connection;
use bohio_client::control::Control;
use bohio_client::dial::Address;
use bohio_client::link::Settings;
use cabuya::auth::{Identity, Method, Proof, Trust};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use super::*;
use crate::station::limits::NodeLimits;
use crate::station::node::local::{LocalGrant, LocalGrants, LocalTrust};
use crate::station::node::serve::{NodeParts, Running, start};

const WAIT: Duration = Duration::from_secs(30);

/// A node of this process that listens on no port of its own, and a key it lets read `info`.
pub(crate) struct Fixture {
    pub(crate) node: Running,
    pub(crate) client: Identity,
    _dir: tempfile::TempDir,
}

pub(crate) fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let client = Identity::generate(Method::DEFAULT).unwrap();
    LocalGrants::new(dir.path())
        .add(LocalGrant::new(
            client.peer_id().to_string(),
            vec!["info".to_owned()],
            0.0,
        ))
        .unwrap();
    let trust = Arc::new(LocalTrust::new(dir.path()));
    let node = start(NodeParts::new(
        dir.path(),
        NodeLimits::default(),
        trust.clone(),
        trust,
    ))
    .unwrap();
    assert!(node.endpoints().is_empty(), "the node opens no port");
    Fixture {
        node,
        client,
        _dir: dir,
    }
}

impl Fixture {
    /// Whether a Bohío client of the granted key reads the node's `info` over `address`.
    pub(crate) async fn reads_info(&self, address: SocketAddr) -> bool {
        let proof = Proof::builder(self.client.clone())
            .responders(Trust::pinned([self.node.id()]))
            .build()
            .expect("a proof");
        tokio::task::spawn_blocking(move || {
            let settings = Settings::default();
            let mut opening = settings.opening();
            opening.within = WAIT;
            let address = Address::parse(&format!("tcp://{address}")).expect("an address");
            let link = Connection::connect(&address, &opening, &proof, &settings)?;
            Control::open(&link)?.info(Some(WAIT))
        })
        .await
        .unwrap()
        .is_ok_and(|info| !info.os.is_empty())
    }
}

/// What `address` sends back for `bytes`, until it closes (`None` when it stays open past a
/// short wait).
pub(crate) async fn answer(address: SocketAddr, bytes: &[u8]) -> Option<Vec<u8>> {
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream.write_all(bytes).await.unwrap();
    let mut heard = Vec::new();
    let read = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut heard)).await;
    read.ok()?.ok();
    Some(heard)
}

/// How many silent connections a case's listener keeps waiting.
const ROOM: usize = 8;

async fn api(handoff: Handoff, wait: Duration) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new().route("/ping", get(|| async { "pong" }));
    let serving = tokio::spawn(async move {
        let _ = axum::serve(Shared::new(listener, handoff, wait, ROOM), app).await;
    });
    (address, serving)
}

#[test]
fn the_first_byte_names_the_arrival() {
    assert_eq!(Arrival::of(0x00), Arrival::Bohio);
    assert_eq!(Arrival::of(0x16), Arrival::Tls);
    for letter in (b'A'..=b'Z').chain(b'a'..=b'z') {
        assert_eq!(Arrival::of(letter), Arrival::Http, "{letter:#x}");
    }
    for other in [0x01, 0x15, 0x17, b'0', b' ', 0x7f, 0xff] {
        assert_eq!(Arrival::of(other), Arrival::Other, "{other:#x}");
    }
}

#[tokio::test]
async fn classify_peeks_the_byte_and_leaves_it_to_be_read() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mut client = TcpStream::connect(address).await.unwrap();
    let (stream, _) = listener.accept().await.unwrap();
    // Nothing sent yet: no first byte within the wait.
    assert_eq!(
        classify(&stream, Duration::from_millis(100)).await,
        Arrival::Other
    );
    client.write_all(b"GET /").await.unwrap();
    assert_eq!(classify(&stream, WAIT).await, Arrival::Http);
    let mut read = [0_u8; 5];
    let mut stream = stream;
    stream.read_exact(&mut read).await.unwrap();
    assert_eq!(&read, b"GET /", "the byte was peeked, not consumed");
}

#[tokio::test]
async fn a_bohio_client_reaches_an_in_process_node_on_the_api_port() {
    let fixture = fixture();
    let (address, _serving) = api(fixture.node.handoff(), WAIT).await;
    assert!(
        fixture.reads_info(address).await,
        "the granted key reads info on the API port"
    );
}

#[tokio::test]
async fn an_http_request_and_a_tls_hello_are_not_diverted_on_the_api_port() {
    let fixture = fixture();
    let (address, _serving) = api(fixture.node.handoff(), WAIT).await;
    let heard = answer(
        address,
        b"GET /ping HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    )
    .await
    .expect("the request is answered");
    let text = String::from_utf8_lossy(&heard);
    assert!(
        text.starts_with("HTTP/1.1 200") && text.ends_with("pong"),
        "the HTTP server answered: {text}"
    );
    // A TLS hello reaches the HTTP server, which refuses it as it always did; it is not the node's.
    let heard = answer(address, &[0x16, 0x03, 0x01, 0x00, 0x00, 0x00])
        .await
        .expect("a TLS hello is closed or refused");
    assert!(
        heard.is_empty() || heard.starts_with(b"HTTP/1.1 400"),
        "the HTTP server refused the hello: {heard:?}"
    );
    assert!(fixture.reads_info(address).await, "the node still answers");
}

#[tokio::test]
async fn a_connection_that_starts_with_any_other_byte_is_closed_on_the_api_port() {
    let fixture = fixture();
    let (address, _serving) = api(fixture.node.handoff(), WAIT).await;
    for byte in [0x01, 0x17, b'0', 0xff] {
        let heard = answer(address, &[byte, b'x', b'y', b'\r', b'\n'])
            .await
            .expect("the connection is closed");
        assert!(heard.is_empty(), "{byte:#x} was answered: {heard:?}");
    }
}

#[tokio::test]
async fn a_silent_connection_is_closed_after_the_wait() {
    let (address, _serving) = api(Handoff::none(), Duration::from_millis(200)).await;
    let mut stream = TcpStream::connect(address).await.unwrap();
    let mut heard = Vec::new();
    let ended = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut heard)).await;
    assert!(ended.is_ok(), "the connection stayed open");
    assert!(heard.is_empty());
}

/// Whether the server has closed `stream`, which has sent nothing.
async fn closed(stream: &mut TcpStream) -> bool {
    let mut byte = [0_u8; 1];
    tokio::time::timeout(Duration::from_millis(500), stream.read(&mut byte))
        .await
        .is_ok()
}

#[tokio::test]
async fn silent_connections_hold_up_no_request_and_are_bounded_in_number() {
    // They may wait far longer than the case, so only their number can end one.
    let (address, _serving) = api(Handoff::none(), WAIT).await;
    let mut silent = Vec::new();
    for _ in 0..ROOM * 5 {
        silent.push(TcpStream::connect(address).await.unwrap());
        // More of them than there is room for never keeps a client that speaks waiting.
        if silent.len() % ROOM == 0 {
            let started = std::time::Instant::now();
            let heard = answer(
                address,
                b"GET /ping HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
            )
            .await
            .expect("a request is answered while others say nothing");
            assert!(String::from_utf8_lossy(&heard).ends_with("pong"));
            assert!(started.elapsed() < Duration::from_secs(2), "it waited");
        }
    }
    let newest = silent.split_off(silent.len() - (ROOM - 1));
    for mut oldest in silent.into_iter().take(ROOM * 3) {
        assert!(
            closed(&mut oldest).await,
            "a silent connection past the room stayed"
        );
    }
    for mut kept in newest {
        assert!(
            !closed(&mut kept).await,
            "a silent connection within the room was closed"
        );
    }
}

#[tokio::test]
async fn a_kept_alive_connection_is_served_again_after_the_first_byte_wait() {
    let wait = Duration::from_millis(200);
    let (address, _serving) = api(Handoff::none(), wait).await;
    let mut stream = TcpStream::connect(address).await.unwrap();
    for _ in 0..2 {
        stream
            .write_all(b"GET /ping HTTP/1.1\r\nHost: x\r\n\r\n")
            .await
            .unwrap();
        let mut heard = Vec::new();
        while !heard.ends_with(b"pong") {
            let read = tokio::time::timeout(Duration::from_secs(5), stream.read_buf(&mut heard));
            assert_ne!(read.await.unwrap().unwrap(), 0, "the connection was closed");
        }
        tokio::time::sleep(wait * 3).await;
    }
}

#[tokio::test]
async fn with_no_node_in_process_a_bohio_socket_is_closed_and_http_is_served() {
    let fixture = fixture();
    let (address, _serving) = api(Handoff::none(), WAIT).await;
    assert!(
        !fixture.reads_info(address).await,
        "a node of another process served a socket this one accepted"
    );
    let heard = answer(
        address,
        b"GET /ping HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    )
    .await
    .unwrap();
    assert!(String::from_utf8_lossy(&heard).ends_with("pong"));
}
