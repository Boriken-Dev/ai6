// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The proxy a Mission's web tools go through when the harness runs on the Station's host.
//!
//! A Run whose Operation's `web` reaches a host gets a loopback HTTP proxy of its own. The
//! harness's environment names it (`HTTP_PROXY`, `HTTPS_PROXY`, an empty `NO_PROXY`), with a
//! token for that Run in the proxy URL, and Claude Code's `WebFetch` sends every request, and
//! each hop of a redirect it follows, through it as a new request.
//!
//! The proxy resolves the host itself, refuses the request when any address the name has is one
//! the Run's `web_denied` names, connects, and checks the address it actually connected to
//! before it relays a byte. The check is therefore made on the connection that carries the
//! request, so a name that resolves differently the second time, and a redirect to a denied
//! address, are refused where the old resolve-then-fetch check could not see them.
//!
//! A refusal is `403` with a body naming the host, the address and the `web_denied` entry. A
//! request with no token, or with another Run's, is `407`.
//!
//! The harness's own traffic goes through the proxy too (its model's API), so a harness's own
//! hosts ([`Own`]) are passed without the Run's host and address checks.

use std::collections::BTreeMap;
use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;

use base64::Engine as _;
use subtle::ConstantTimeEq as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::task::{JoinHandle, JoinSet};

use crate::directorates::section_00::agent::RunNetwork;
use crate::directorates::section_00::denied::DenyList;
use crate::directorates::section_00::gate::host_in;
use crate::station::limits::WebProxyLimits;

/// What a resolver answers: every address a name has.
pub(crate) type Resolved = Pin<Box<dyn Future<Output = io::Result<Vec<IpAddr>>> + Send>>;

/// How the proxy resolves a host and port to addresses.
pub(crate) type Resolver = Arc<dyn Fn(String, u16) -> Resolved + Send + Sync>;

/// The system's resolver.
pub(crate) fn system_resolver() -> Resolver {
    Arc::new(|host, port| {
        Box::pin(async move {
            Ok(tokio::net::lookup_host((host.as_str(), port))
                .await?
                .map(|address| address.ip())
                .collect())
        })
    })
}

/// A host, and optionally a port, the Run's harness reaches for its own work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Own {
    host: String,
    port: Option<u16>,
}

impl Own {
    /// `host` on any port.
    pub(crate) fn host(host: &str) -> Self {
        Self {
            host: normalized(host),
            port: None,
        }
    }

    /// `host` on `port` only.
    pub(crate) fn authority(host: &str, port: u16) -> Self {
        Self {
            host: normalized(host),
            port: Some(port),
        }
    }

    fn matches(&self, host: &str, port: u16) -> bool {
        self.host == host && self.port.is_none_or(|own| own == port)
    }
}

/// The hosts of the URLs the Station put in `environment` (a gateway's address, a Cable
/// endpoint): each is where the harness reaches the Station's own services.
pub(crate) fn own_from_environment(environment: &BTreeMap<String, String>) -> Vec<Own> {
    environment
        .values()
        .filter_map(|value| url::Url::parse(value.trim()).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .filter_map(|url| {
            let port = url.port_or_known_default()?;
            Some(Own::authority(url.host_str()?, port))
        })
        .collect()
}

/// What a Run's proxy lets through.
#[derive(Debug, Clone)]
pub(crate) struct Policy {
    /// The hosts a `limited` policy reaches; none for `denied`; `None` for `open`.
    allow: Option<Vec<String>>,
    /// Each `web_denied` entry with the list it makes alone, to name the one that refused.
    denied: Vec<(String, DenyList)>,
    own: Vec<Own>,
}

impl Policy {
    /// The policy of `network`, with `own` passed whatever it says.
    ///
    /// # Errors
    ///
    /// The message of the `web_denied` entry that is none of a category, a network, an address
    /// and a host name.
    pub(crate) fn new(network: &RunNetwork, own: Vec<Own>) -> Result<Self, String> {
        let allow = match network.policy.as_str() {
            "open" => None,
            "limited" => Some(
                network
                    .allowed_hosts
                    .iter()
                    .map(|host| host.to_ascii_lowercase())
                    .collect(),
            ),
            _ => Some(Vec::new()),
        };
        let denied = network
            .denied
            .iter()
            .map(|entry| Ok((entry.clone(), DenyList::parse(&[entry.as_str()])?)))
            .collect::<Result<_, String>>()?;
        Ok(Self { allow, denied, own })
    }

    fn is_own(&self, host: &str, port: u16) -> bool {
        self.own.iter().any(|own| own.matches(host, port))
    }

    /// Why `host` may not be reached by its name, when it may not.
    fn name_refusal(&self, host: &str) -> Option<String> {
        if let Some((entry, _)) = self.denied.iter().find(|(_, list)| list.denies_name(host)) {
            return Some(format!(
                "{host} is one the Run's web_denied names ({entry})"
            ));
        }
        match &self.allow {
            Some(allow) if host.parse::<IpAddr>().is_ok() || !host_in(host, allow) => Some(
                format!("{host} is not among the hosts the Run's web reaches"),
            ),
            _ => None,
        }
    }

    /// Why `host` may not be reached at `address`, when it may not.
    fn address_refusal(&self, host: &str, address: IpAddr) -> Option<String> {
        self.denied
            .iter()
            .find(|(_, list)| list.denies_address(address))
            .map(|(entry, _)| {
                format!("{host} reaches {address}, which the Run's web_denied names ({entry})")
            })
    }
}

/// `host` as the checks read it: lowercase, no brackets round an IPv6 address and no trailing dot.
fn normalized(host: &str) -> String {
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

/// A request the proxy answers instead of relaying.
#[derive(Debug)]
struct Refusal {
    status: u16,
    reason: &'static str,
    message: String,
}

impl Refusal {
    fn new(status: u16, reason: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            reason,
            message: message.into(),
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let challenge = if self.status == 407 {
            "Proxy-Authenticate: Basic realm=\"ai6 run\"\r\n"
        } else {
            ""
        };
        format!(
            "HTTP/1.1 {} {}\r\n{challenge}Content-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            self.status,
            self.reason,
            self.message.len(),
            self.message
        )
        .into_bytes()
    }
}

struct Shared {
    policy: Policy,
    limits: WebProxyLimits,
    resolve: Resolver,
    token: String,
}

/// One Run's proxy. Dropping it stops the listener and every connection it serves.
#[derive(Debug)]
pub(crate) struct RunProxy {
    address: SocketAddr,
    token: String,
    task: JoinHandle<()>,
}

impl RunProxy {
    /// Starts the proxy of one Run on a loopback port of its own, with a token of its own.
    ///
    /// # Errors
    ///
    /// The listener could not be bound.
    pub(crate) async fn start(
        policy: Policy,
        limits: WebProxyLimits,
        resolve: Resolver,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let shared = Arc::new(Shared {
            policy,
            limits,
            resolve,
            token: token.clone(),
        });
        let task = tokio::spawn(accept_loop(listener, shared));
        Ok(Self {
            address,
            token,
            task,
        })
    }

    /// The loopback address the proxy listens on.
    #[cfg(test)]
    pub(crate) fn address(&self) -> SocketAddr {
        self.address
    }

    /// The URL a harness is given: the Run's token is the password.
    pub(crate) fn url(&self) -> String {
        format!("http://run:{}@{}", self.token, self.address)
    }

    /// Sets the proxy variables of a Run's `environment`: the proxy for both schemes, nothing
    /// excepted, and none of the Agent's own proxy settings.
    pub(crate) fn apply(&self, environment: &mut BTreeMap<String, String>) {
        for name in [
            "http_proxy",
            "https_proxy",
            "all_proxy",
            "no_proxy",
            "ALL_PROXY",
        ] {
            environment.remove(name);
        }
        let url = self.url();
        environment.insert("HTTP_PROXY".to_owned(), url.clone());
        environment.insert("HTTPS_PROXY".to_owned(), url);
        environment.insert("NO_PROXY".to_owned(), String::new());
    }
}

impl Drop for RunProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    let permits = usize::try_from(shared.limits.connections.get().unwrap_or(u64::MAX))
        .unwrap_or(usize::MAX)
        .min(Semaphore::MAX_PERMITS);
    let slots = Arc::new(Semaphore::new(permits));
    let mut tasks = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((stream, peer)) = accepted else { continue };
                if !peer.ip().is_loopback() {
                    continue;
                }
                let shared = shared.clone();
                match slots.clone().try_acquire_owned() {
                    Ok(permit) => {
                        tasks.spawn(async move {
                            serve(stream, &shared).await;
                            drop(permit);
                        });
                    }
                    Err(_) => {
                        tasks.spawn(async move {
                            let busy = Refusal::new(503, "Service Unavailable", "the Run's proxy is serving as many connections as it may");
                            let mut stream = stream;
                            let _ = stream.write_all(&busy.bytes()).await;
                        });
                    }
                }
            }
            Some(_) = tasks.join_next(), if !tasks.is_empty() => {}
        }
    }
}

/// A request's head as read: the lines, and the bytes that came after the blank line.
struct Head {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    rest: Vec<u8>,
}

async fn read_head(stream: &mut TcpStream, limit: usize) -> Result<Head, Refusal> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let end = loop {
        if let Some(at) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break at;
        }
        if buffer.len() > limit {
            return Err(Refusal::new(
                431,
                "Request Header Fields Too Large",
                "the request head is larger than the proxy reads",
            ));
        }
        let read = stream
            .read(&mut chunk)
            .await
            .map_err(|_| Refusal::new(400, "Bad Request", "the request could not be read"))?;
        if read == 0 {
            return Err(Refusal::new(
                400,
                "Bad Request",
                "the request ended before its head did",
            ));
        }
        buffer.extend_from_slice(&chunk[..read]);
    };
    if end > limit {
        return Err(Refusal::new(
            431,
            "Request Header Fields Too Large",
            "the request head is larger than the proxy reads",
        ));
    }
    let rest = buffer.split_off(end + 4);
    buffer.truncate(end);
    let text = String::from_utf8_lossy(&buffer).into_owned();
    let mut lines = text.split("\r\n");
    let bad = || Refusal::new(400, "Bad Request", "the request line is not understood");
    let mut parts = lines.next().ok_or_else(bad)?.split(' ');
    let (method, target, version) = (
        parts.next().ok_or_else(bad)?,
        parts.next().ok_or_else(bad)?,
        parts.next().ok_or_else(bad)?,
    );
    if parts.next().is_some() || !version.starts_with("HTTP/1.") {
        return Err(bad());
    }
    let mut headers = Vec::new();
    for line in lines {
        let (name, value) = line.split_once(':').ok_or_else(|| {
            Refusal::new(400, "Bad Request", "a header line has no name and colon")
        })?;
        if name.is_empty() || name.contains(|c: char| c.is_whitespace()) {
            return Err(Refusal::new(
                400,
                "Bad Request",
                "a header name is not valid",
            ));
        }
        headers.push((name.to_owned(), value.trim().to_owned()));
    }
    Ok(Head {
        method: method.to_owned(),
        target: target.to_owned(),
        headers,
        rest,
    })
}

fn header<'a>(head: &'a Head, name: &str) -> Option<&'a str> {
    head.headers
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// Whether the request carries this Run's token as the password of its Basic credentials.
fn authorized(head: &Head, token: &str) -> bool {
    let Some(credentials) = header(head, "proxy-authorization")
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("basic"))
        .and_then(|(_, encoded)| {
            base64::engine::general_purpose::STANDARD
                .decode(encoded.trim())
                .ok()
        })
    else {
        return false;
    };
    let Some(at) = credentials.iter().position(|byte| *byte == b':') else {
        return false;
    };
    credentials[at + 1..].ct_eq(token.as_bytes()).into()
}

async fn serve(mut stream: TcpStream, shared: &Shared) {
    let head_timeout = shared.limits.head_timeout.0;
    let head = match tokio::time::timeout(
        head_timeout,
        read_head(&mut stream, shared.limits.head_bytes.or_max()),
    )
    .await
    {
        Ok(Ok(head)) => head,
        Ok(Err(refusal)) => {
            let _ = stream.write_all(&refusal.bytes()).await;
            return;
        }
        Err(_) => return,
    };
    if !authorized(&head, &shared.token) {
        let refusal = Refusal::new(
            407,
            "Proxy Authentication Required",
            "this Run's proxy token is required",
        );
        let _ = stream.write_all(&refusal.bytes()).await;
        return;
    }
    let outcome = if head.method.eq_ignore_ascii_case("CONNECT") {
        tunnel(&mut stream, head, shared).await
    } else {
        forward(&mut stream, head, shared).await
    };
    if let Err(refusal) = outcome {
        if refusal.status == 403 {
            tracing::info!("a Run's web proxy refused a request: {}", refusal.message);
        }
        let _ = stream.write_all(&refusal.bytes()).await;
    }
}

/// `host:port` of a CONNECT target.
fn authority(target: &str) -> Option<(String, u16)> {
    let (host, port) = target.rsplit_once(':')?;
    let port = port.parse::<u16>().ok().filter(|port| *port != 0)?;
    let host = normalized(host);
    (!host.is_empty()).then_some((host, port))
}

/// Resolves `host`, checks every address it has and the one connected to, and connects.
async fn connect_checked(shared: &Shared, host: &str, port: u16) -> Result<TcpStream, Refusal> {
    let own = shared.policy.is_own(host, port);
    if !own && let Some(why) = shared.policy.name_refusal(host) {
        return Err(Refusal::new(403, "Forbidden", why));
    }
    let addresses = match host.parse::<IpAddr>() {
        Ok(address) => vec![address],
        Err(_) => (shared.resolve)(host.to_owned(), port)
            .await
            .map_err(|error| {
                Refusal::new(
                    502,
                    "Bad Gateway",
                    format!("{host} could not be resolved ({error})"),
                )
            })?,
    };
    if addresses.is_empty() {
        return Err(Refusal::new(
            502,
            "Bad Gateway",
            format!("{host} has no address"),
        ));
    }
    if !own {
        for address in &addresses {
            if let Some(why) = shared.policy.address_refusal(host, *address) {
                return Err(Refusal::new(403, "Forbidden", why));
            }
        }
    }
    let timeout = shared.limits.connect_timeout.0;
    let mut failure = String::from("no address answered");
    for address in addresses {
        match tokio::time::timeout(timeout, TcpStream::connect(SocketAddr::new(address, port)))
            .await
        {
            Ok(Ok(stream)) => {
                // The address the connection reached is the one that counts.
                let reached = stream.peer_addr().map_or(address, |peer| peer.ip());
                if !own && let Some(why) = shared.policy.address_refusal(host, reached) {
                    return Err(Refusal::new(403, "Forbidden", why));
                }
                return Ok(stream);
            }
            Ok(Err(error)) => failure = format!("{address}: {error}"),
            Err(_) => failure = format!("{address}: timed out after {}s", timeout.as_secs()),
        }
    }
    Err(Refusal::new(
        502,
        "Bad Gateway",
        format!("{host} could not be reached ({failure})"),
    ))
}

async fn relay(client: &mut TcpStream, upstream: &mut TcpStream) {
    let _ = tokio::io::copy_bidirectional(client, upstream).await;
}

async fn tunnel(client: &mut TcpStream, head: Head, shared: &Shared) -> Result<(), Refusal> {
    let (host, port) = authority(&head.target)
        .ok_or_else(|| Refusal::new(400, "Bad Request", "CONNECT needs a host and a port"))?;
    let mut upstream = connect_checked(shared, &host, port).await?;
    client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await
        .map_err(|_| Refusal::new(502, "Bad Gateway", "the client went away"))?;
    if !head.rest.is_empty() && upstream.write_all(&head.rest).await.is_err() {
        return Ok(());
    }
    relay(client, &mut upstream).await;
    Ok(())
}

/// The headers that belong to the hop to the proxy and not to the request.
const HOP_HEADERS: [&str; 5] = [
    "proxy-authorization",
    "proxy-connection",
    "connection",
    "keep-alive",
    "host",
];

async fn forward(client: &mut TcpStream, head: Head, shared: &Shared) -> Result<(), Refusal> {
    let url = url::Url::parse(&head.target)
        .ok()
        .filter(|url| url.scheme() == "http")
        .ok_or_else(|| {
            Refusal::new(
                400,
                "Bad Request",
                "a plain request to this proxy names an absolute http URL; use CONNECT for https",
            )
        })?;
    let host = url
        .host_str()
        .map(normalized)
        .filter(|host| !host.is_empty())
        .ok_or_else(|| Refusal::new(400, "Bad Request", "the URL names no host"))?;
    let port = url.port_or_known_default().unwrap_or(80);
    let mut upstream = connect_checked(shared, &host, port).await?;
    let mut request = format!(
        "{} {}{} HTTP/1.1\r\nHost: {}\r\n",
        head.method,
        url.path(),
        url.query()
            .map(|query| format!("?{query}"))
            .unwrap_or_default(),
        match url.port() {
            Some(port) => format!("{}:{port}", url.host_str().unwrap_or_default()),
            None => url.host_str().unwrap_or_default().to_owned(),
        }
    );
    for (name, value) in &head.headers {
        if !HOP_HEADERS.iter().any(|hop| name.eq_ignore_ascii_case(hop)) {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    request.push_str("Connection: close\r\n\r\n");
    if upstream.write_all(request.as_bytes()).await.is_err()
        || (!head.rest.is_empty() && upstream.write_all(&head.rest).await.is_err())
    {
        return Err(Refusal::new(
            502,
            "Bad Gateway",
            format!("{host} closed the connection"),
        ));
    }
    relay(client, &mut upstream).await;
    Ok(())
}

#[cfg(test)]
#[path = "egress_tests.rs"]
mod tests;
