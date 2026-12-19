//! A Run's web proxy: what it refuses, what it relays and who may use it. The origin is a
//! stand-in HTTP server on this machine, and the resolver is a table, so no name is looked up.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;
use crate::directorates::section_00::agent::RunNetwork;

/// A stand-in origin: it answers `/start` with a redirect to `internal.example` and every other
/// path with a page, and keeps the paths it was asked for.
struct Standin {
    port: u16,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Standin {
    /// An origin on this machine's loopback address, and no other.
    async fn start() -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        Self::serving(listener, Arc::new(Mutex::new(Vec::new())))
    }

    /// Two origins on one port, on `127.0.0.1` and on `127.0.0.2`, that share what they saw.
    async fn pair() -> (Self, Self) {
        let first = Self::start().await;
        let second = TcpListener::bind((Ipv4Addr::new(127, 0, 0, 2), first.port))
            .await
            .unwrap();
        let second = Self::serving(second, first.seen.clone());
        (first, second)
    }

    fn serving(listener: TcpListener, seen: Arc<Mutex<Vec<String>>>) -> Self {
        let port = listener.local_addr().unwrap().port();
        let log = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let log = log.clone();
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    let mut chunk = [0u8; 1024];
                    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
                        match stream.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(read) => head.extend_from_slice(&chunk[..read]),
                        }
                    }
                    let text = String::from_utf8_lossy(&head).into_owned();
                    let path = text.split(' ').nth(1).unwrap_or_default().to_owned();
                    log.lock().unwrap().push(path.clone());
                    let reply = if path == "/start" {
                        format!(
                            "HTTP/1.1 302 Found\r\nLocation: http://internal.example:{}/secret\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            stream.local_addr().unwrap().port()
                        )
                    } else {
                        let body = if path == "/secret" { "secret" } else { "hello" };
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    };
                    let _ = stream.write_all(reply.as_bytes()).await;
                });
            }
        });
        Self { port, seen }
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

/// Names that resolve to this machine's loopback addresses, and how many times one was asked.
fn table(asked: Arc<Mutex<Vec<String>>>) -> Resolver {
    Arc::new(move |host, _| {
        asked.lock().unwrap().push(host.clone());
        Box::pin(async move {
            match host.as_str() {
                "public.example" | "rebind.example" => Ok(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]),
                "internal.example" => Ok(vec![IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2))]),
                other => Err(io::Error::other(format!("{other} is not in the table"))),
            }
        })
    })
}

fn network(policy: &str, hosts: &[&str], denied: &[&str]) -> RunNetwork {
    RunNetwork {
        policy: serde_json::from_value(policy.into()).unwrap(),
        allowed_hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
        denied: denied.iter().map(|entry| (*entry).to_owned()).collect(),
        locked: false,
    }
}

/// The limits the tests start from: any port may be tunnelled to, since the origins' are ephemeral.
fn test_limits() -> WebProxyLimits {
    WebProxyLimits {
        connect_ports: Vec::new(),
        ..WebProxyLimits::default()
    }
}

/// What the proxy reported, in the order it did.
type Reports = Arc<Mutex<Vec<Refused>>>;

/// A proxy with `limits`, a table resolver (and what it was asked), and what it reports.
async fn proxy_with(
    limits: WebProxyLimits,
    network: &RunNetwork,
    own: Vec<Own>,
    connect: Option<Connector>,
) -> (RunProxy, Arc<Mutex<Vec<String>>>, Reports) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let reports: Reports = Arc::new(Mutex::new(Vec::new()));
    let kept = reports.clone();
    let services = Services {
        resolve: table(asked.clone()),
        connect: connect.unwrap_or_else(system_connector),
        capacity: Capacity::new(&limits),
        report: Arc::new(move |refused| kept.lock().unwrap().push(refused)),
    };
    let proxy = RunProxy::start(Policy::new(network, own).unwrap(), limits, services)
        .await
        .unwrap();
    (proxy, asked, reports)
}

async fn proxy_for(network: &RunNetwork, own: Vec<Own>) -> (RunProxy, Arc<Mutex<Vec<String>>>) {
    let (proxy, asked, _) = proxy_with(test_limits(), network, own, None).await;
    (proxy, asked)
}

fn token_of(proxy: &RunProxy) -> String {
    url::Url::parse(&proxy.url())
        .unwrap()
        .password()
        .unwrap()
        .to_owned()
}

fn credentials(token: &str) -> String {
    format!(
        "Proxy-Authorization: Basic {}\r\n",
        base64::engine::general_purpose::STANDARD.encode(format!("run:{token}"))
    )
}

/// What the proxy answered to `request`: its status and everything after the head.
async fn ask(proxy: &RunProxy, request: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(proxy.address()).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut answer))
        .await
        .expect("the proxy answered in time")
        .unwrap();
    let text = String::from_utf8_lossy(&answer).into_owned();
    let status = text
        .split(' ')
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or_else(|| panic!("no status in {text:?}"));
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, body)| body)
        .unwrap_or("");
    (status, body.to_owned())
}

fn get(proxy: &RunProxy, url: &str) -> String {
    format!(
        "GET {url} HTTP/1.1\r\nHost: ignored\r\n{}\r\n",
        credentials(&token_of(proxy))
    )
}

fn default_denied() -> [&'static str; 4] {
    ["loopback", "link-local", "metadata", "private"]
}

#[tokio::test]
async fn a_host_that_resolves_to_a_denied_address_is_refused_at_connect() {
    let origin = Standin::start().await;
    let (proxy, _) = proxy_for(&network("open", &[], &default_denied()), Vec::new()).await;
    let url = format!("http://rebind.example:{}/", origin.port);
    let (status, body) = ask(&proxy, &get(&proxy, &url)).await;
    assert_eq!(status, 403, "{body}");
    assert!(
        body.contains("rebind.example") && body.contains("127.0.0.1") && body.contains("loopback"),
        "the refusal names the host, the address and the class: {body}"
    );
    // The same name over a tunnel.
    let connect = format!(
        "CONNECT rebind.example:{} HTTP/1.1\r\nHost: x\r\n{}\r\n",
        origin.port,
        credentials(&token_of(&proxy))
    );
    let (status, _) = ask(&proxy, &connect).await;
    assert_eq!(status, 403);
    assert!(origin.seen().is_empty(), "no byte reached the origin");
}

#[tokio::test]
async fn a_redirect_to_a_denied_address_is_refused() {
    let (origin, _beyond) = Standin::pair().await;
    // Only 127.0.0.2 is denied: the first hop's address is allowed, the redirect's is not.
    let (proxy, _) = proxy_for(&network("open", &[], &["127.0.0.2"]), Vec::new()).await;
    let first = format!("http://public.example:{}/start", origin.port);
    let request = get(&proxy, &first);
    let mut stream = TcpStream::connect(proxy.address()).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.unwrap();
    let answer = String::from_utf8_lossy(&answer).into_owned();
    assert!(answer.starts_with("HTTP/1.1 302"), "{answer}");
    let location = answer
        .lines()
        .find_map(|line| line.strip_prefix("Location: "))
        .expect("the redirect names a place");
    // A harness follows it as a request of its own, through the proxy.
    let (status, body) = ask(&proxy, &get(&proxy, location)).await;
    assert_eq!(status, 403, "{body}");
    assert!(
        body.contains("internal.example") && body.contains("127.0.0.2"),
        "{body}"
    );
    assert_eq!(
        origin.seen(),
        ["/start"],
        "the redirect's target was never fetched"
    );
}

#[tokio::test]
async fn a_request_without_the_runs_token_is_refused() {
    let origin = Standin::start().await;
    let policy = network("open", &[], &[]);
    let (proxy, _) = proxy_for(&policy, Vec::new()).await;
    let (other, _) = proxy_for(&policy, Vec::new()).await;
    let url = format!("http://public.example:{}/", origin.port);
    let bare = format!("GET {url} HTTP/1.1\r\nHost: x\r\n\r\n");
    let wrong = format!(
        "GET {url} HTTP/1.1\r\nHost: x\r\n{}\r\n",
        credentials("not-it")
    );
    let another_runs = format!(
        "GET {url} HTTP/1.1\r\nHost: x\r\n{}\r\n",
        credentials(&token_of(&other))
    );
    let connect = format!(
        "CONNECT public.example:{} HTTP/1.1\r\nHost: x\r\n\r\n",
        origin.port
    );
    for request in [bare, wrong, another_runs, connect] {
        let (status, _) = ask(&proxy, &request).await;
        assert_eq!(status, 407, "{request}");
    }
    assert!(origin.seen().is_empty());
    let (status, body) = ask(&proxy, &get(&proxy, &url)).await;
    assert_eq!((status, body.as_str()), (200, "hello"));
}

#[tokio::test]
async fn the_proxy_listens_only_on_loopback() {
    let (proxy, _) = proxy_for(&network("open", &[], &[]), Vec::new()).await;
    assert!(proxy.address().ip().is_loopback(), "{}", proxy.address());
    assert!(proxy.url().contains("@127.0.0.1:"), "{}", proxy.url());
    let mut environment = BTreeMap::from([
        ("http_proxy".to_owned(), "http://elsewhere:3128".to_owned()),
        ("NO_PROXY".to_owned(), "internal.example".to_owned()),
        ("PATH".to_owned(), "/bin".to_owned()),
    ]);
    proxy.apply(&mut environment);
    assert_eq!(environment["HTTPS_PROXY"], proxy.url());
    assert_eq!(environment["HTTP_PROXY"], proxy.url());
    assert_eq!(environment["NO_PROXY"], "", "nothing is excepted");
    assert!(!environment.contains_key("http_proxy"));
    assert_eq!(environment["PATH"], "/bin");
}

#[tokio::test]
async fn a_host_outside_a_limited_policy_is_refused_by_name_before_it_is_resolved() {
    let origin = Standin::start().await;
    let (proxy, asked) = proxy_for(
        &network("limited", &["public.example"], &default_denied()),
        Vec::new(),
    )
    .await;
    let url = format!("http://rebind.example:{}/", origin.port);
    let (status, body) = ask(&proxy, &get(&proxy, &url)).await;
    assert_eq!(status, 403, "{body}");
    assert!(body.contains("not among the hosts"), "{body}");
    assert!(asked.lock().unwrap().is_empty(), "no lookup was made");
    let ip = format!("http://127.0.0.1:{}/", origin.port);
    let (status, _) = ask(&proxy, &get(&proxy, &ip)).await;
    assert_eq!(status, 403, "an address is no listed host");
}

#[tokio::test]
async fn a_harness_own_host_is_passed_whatever_web_denied_says() {
    let origin = Standin::start().await;
    let own = vec![Own::authority("rebind.example", origin.port)];
    let (proxy, _) = proxy_for(
        &network("limited", &["docs.example"], &default_denied()),
        own,
    )
    .await;
    let url = format!("http://rebind.example:{}/", origin.port);
    let (status, body) = ask(&proxy, &get(&proxy, &url)).await;
    assert_eq!((status, body.as_str()), (200, "hello"));
    let other_port = format!(
        "http://rebind.example:{}/",
        origin.port.wrapping_add(1).max(1)
    );
    let (status, _) = ask(&proxy, &get(&proxy, &other_port)).await;
    assert_eq!(status, 403, "only its own port is its own");
}

#[tokio::test]
async fn a_tunnel_to_an_allowed_host_relays_both_ways() {
    let origin = Standin::start().await;
    let (proxy, _) = proxy_for(&network("open", &[], &["127.0.0.2"]), Vec::new()).await;
    let mut stream = TcpStream::connect(proxy.address()).await.unwrap();
    let connect = format!(
        "CONNECT public.example:{} HTTP/1.1\r\nHost: x\r\n{}\r\n",
        origin.port,
        credentials(&token_of(&proxy))
    );
    stream.write_all(connect.as_bytes()).await.unwrap();
    let mut established = [0u8; 39];
    stream.read_exact(&mut established).await.unwrap();
    assert!(established.starts_with(b"HTTP/1.1 200 Connection Established"));
    stream
        .write_all(b"GET /through HTTP/1.1\r\nHost: public.example\r\n\r\n")
        .await
        .unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.unwrap();
    assert!(String::from_utf8_lossy(&answer).ends_with("hello"));
    assert_eq!(origin.seen(), ["/through"]);
}

#[tokio::test]
async fn only_the_endpoints_the_station_sets_are_the_harnesss_own() {
    let environment = BTreeMap::from([
        (
            "ANTHROPIC_BASE_URL".to_owned(),
            "http://gateway.example:4000/v1".to_owned(),
        ),
        (
            "AI6_CABLE_MCP_URL".to_owned(),
            "http://127.0.0.1:8123/mcp".to_owned(),
        ),
        ("CRM_URL".to_owned(), "http://rebind.example:9/".to_owned()),
        ("AI6_COVER".to_owned(), "Q".to_owned()),
    ]);
    let own = own_from_environment(&environment);
    assert!(own.contains(&Own::authority("gateway.example", 4000)));
    assert!(own.contains(&Own::authority("127.0.0.1", 8123)));
    assert_eq!(own.len(), 2, "{own:?}");
}

#[tokio::test]
async fn an_agents_own_url_to_a_denied_host_is_still_refused() {
    let origin = Standin::start().await;
    let environment = BTreeMap::from([
        (
            "ANTHROPIC_BASE_URL".to_owned(),
            "http://gateway.example:4000/v1".to_owned(),
        ),
        (
            "CRM_URL".to_owned(),
            format!("http://rebind.example:{}/", origin.port),
        ),
    ]);
    let (proxy, _) = proxy_for(
        &network("open", &[], &default_denied()),
        own_from_environment(&environment),
    )
    .await;
    let url = format!("http://rebind.example:{}/", origin.port);
    let (status, body) = ask(&proxy, &get(&proxy, &url)).await;
    assert_eq!(status, 403, "{body}");
    assert!(origin.seen().is_empty());
}

#[tokio::test]
async fn a_refusal_is_reported_once_in_a_window_and_the_others_are_counted() {
    let origin = Standin::start().await;
    let limits = WebProxyLimits {
        refusal_report_every: crate::bounds::Seconds::new(3600),
        ..test_limits()
    };
    let (proxy, _, reports) = proxy_with(
        limits,
        &network("open", &[], &default_denied()),
        Vec::new(),
        None,
    )
    .await;
    let url = format!("http://rebind.example:{}/", origin.port);
    for _ in 0..3 {
        let (status, _) = ask(&proxy, &get(&proxy, &url)).await;
        assert_eq!(status, 403);
    }
    let held = reports.lock().unwrap().clone();
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].host, "rebind.example");
    assert!(held[0].why.contains("loopback"), "{held:?}");
    assert_eq!(held[0].suppressed, 0);
    // With no wait between reports every refusal is one, and none is counted unreported.
    let every = WebProxyLimits {
        refusal_report_every: crate::bounds::Seconds::new(0),
        ..test_limits()
    };
    let (proxy, _, reports) = proxy_with(
        every,
        &network("open", &[], &default_denied()),
        Vec::new(),
        None,
    )
    .await;
    for _ in 0..2 {
        ask(&proxy, &get(&proxy, &url)).await;
    }
    assert_eq!(reports.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_tunnel_reaches_only_the_ports_the_station_lists() {
    let origin = Standin::start().await;
    let limits = WebProxyLimits {
        connect_ports: vec![443, 80],
        ..test_limits()
    };
    let (proxy, _, _) = proxy_with(limits, &network("open", &[], &[]), Vec::new(), None).await;
    let connect = format!(
        "CONNECT public.example:{} HTTP/1.1\r\nHost: x\r\n{}\r\n",
        origin.port,
        credentials(&token_of(&proxy))
    );
    let (status, body) = ask(&proxy, &connect).await;
    assert_eq!(status, 403, "{body}");
    assert!(body.contains("not a port"), "{body}");
    assert!(origin.seen().is_empty());
}

#[tokio::test]
async fn a_tunnel_that_moves_nothing_is_closed_after_the_idle_time() {
    let origin = Standin::start().await;
    let limits = WebProxyLimits {
        tunnel_idle: crate::bounds::Seconds(Duration::from_millis(300)),
        ..test_limits()
    };
    let (proxy, _, _) = proxy_with(limits, &network("open", &[], &[]), Vec::new(), None).await;
    let mut stream = TcpStream::connect(proxy.address()).await.unwrap();
    let connect = format!(
        "CONNECT public.example:{} HTTP/1.1\r\nHost: x\r\n{}\r\n",
        origin.port,
        credentials(&token_of(&proxy))
    );
    stream.write_all(connect.as_bytes()).await.unwrap();
    let mut established = [0u8; 39];
    stream.read_exact(&mut established).await.unwrap();
    // Nothing is sent: the proxy ends the tunnel, which the client sees as the end of its stream.
    let mut rest = Vec::new();
    let waited = std::time::Instant::now();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut rest))
        .await
        .expect("the idle tunnel was closed")
        .unwrap();
    assert!(rest.is_empty());
    assert!(
        waited.elapsed() < Duration::from_secs(5),
        "{:?}",
        waited.elapsed()
    );
}

#[tokio::test]
async fn a_tunnel_that_keeps_moving_is_closed_after_the_total_time() {
    let origin = Standin::start().await;
    let limits = WebProxyLimits {
        tunnel_idle: crate::bounds::Seconds::new(30),
        tunnel_total: crate::bounds::Seconds(Duration::from_millis(600)),
        ..test_limits()
    };
    let (proxy, _, _) = proxy_with(limits, &network("open", &[], &[]), Vec::new(), None).await;
    let mut stream = TcpStream::connect(proxy.address()).await.unwrap();
    let connect = format!(
        "CONNECT public.example:{} HTTP/1.1\r\nHost: x\r\n{}\r\n",
        origin.port,
        credentials(&token_of(&proxy))
    );
    stream.write_all(connect.as_bytes()).await.unwrap();
    let mut established = [0u8; 39];
    stream.read_exact(&mut established).await.unwrap();
    let waited = std::time::Instant::now();
    // A byte every 100 ms never lets the idle time pass; the total time ends it.
    let closed = loop {
        if waited.elapsed() > Duration::from_secs(10) {
            panic!("the tunnel outlived its total time");
        }
        if stream.write_all(b"x").await.is_err() {
            break true;
        }
        let mut one = [0u8; 1];
        if let Ok(Ok(0) | Err(_)) =
            tokio::time::timeout(Duration::from_millis(100), stream.read(&mut one)).await
        {
            break true;
        }
    };
    assert!(closed && waited.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn the_stations_connection_cap_answers_the_connection_past_it_busy() {
    let origin = Standin::start().await;
    let limits = WebProxyLimits {
        station_connections: crate::bounds::Limit::at(1),
        ..test_limits()
    };
    let (proxy, _, _) = proxy_with(limits, &network("open", &[], &[]), Vec::new(), None).await;
    let connect = format!(
        "CONNECT public.example:{} HTTP/1.1\r\nHost: x\r\n{}\r\n",
        origin.port,
        credentials(&token_of(&proxy))
    );
    let mut first = TcpStream::connect(proxy.address()).await.unwrap();
    first.write_all(connect.as_bytes()).await.unwrap();
    let mut established = [0u8; 39];
    first.read_exact(&mut established).await.unwrap();
    // The first tunnel holds the one slot; the next connection is told so.
    let (status, body) = ask(&proxy, &connect).await;
    assert_eq!(status, 503, "{body}");
    drop(first);
}

#[tokio::test]
async fn a_lookup_that_never_answers_is_given_up_on() {
    let limits = WebProxyLimits {
        lookup_timeout: crate::bounds::Seconds(Duration::from_millis(300)),
        ..test_limits()
    };
    let services = Services {
        resolve: Arc::new(|_, _| Box::pin(std::future::pending())),
        connect: system_connector(),
        capacity: Capacity::new(&limits),
        report: Arc::new(|_| {}),
    };
    let proxy = RunProxy::start(
        Policy::new(&network("open", &[], &[]), Vec::new()).unwrap(),
        limits,
        services,
    )
    .await
    .unwrap();
    let (status, body) = ask(&proxy, &get(&proxy, "http://slow.example:80/")).await;
    assert_eq!(status, 504, "{body}");
}

#[tokio::test]
async fn the_address_a_connection_reached_is_checked_whatever_the_name_resolved_to() {
    // The name resolves to an allowed address, and the connection lands on a denied one.
    let (_allowed, denied) = Standin::pair().await;
    let port = denied.port;
    let landing: Connector = Arc::new(move |_requested| {
        Box::pin(TcpStream::connect(SocketAddr::new(
            IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2)),
            port,
        )))
    });
    let (proxy, _, _) = proxy_with(
        test_limits(),
        &network("open", &[], &["127.0.0.2"]),
        Vec::new(),
        Some(landing),
    )
    .await;
    let url = format!("http://public.example:{port}/");
    let (status, body) = ask(&proxy, &get(&proxy, &url)).await;
    assert_eq!(status, 403, "{body}");
    assert!(body.contains("127.0.0.2"), "{body}");
    assert!(
        denied.seen().is_empty(),
        "no byte reached the denied origin"
    );
}
