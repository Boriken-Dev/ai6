// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The outbound HTTP of AI6: every ureq agent a component calls out with follows the system, its
//! proxy (PAC, proxy login, the environment's variables) and its trust store, through
//! `coqui-syshttp`. A deployment's own authorities (`ca_file`) are added to the system's trust.

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use coqui_syshttp::Resolver;
use coqui_syshttp::tls::Tls;
use coqui_syshttp::ureq::AgentBuilder;
#[cfg(feature = "gate")]
use rmcp::transport::{DynamicTransportError, streamable_http_client::StreamableHttpError};
use ureq::config::Config;

/// How a component reaches the network: which authorities it trusts besides the system's, and
/// which proxy settings decide its routes (the system's, unless one is given). Clones share the
/// TLS configuration, which is made when the first agent is.
#[derive(Clone, Default)]
pub struct Network {
    authorities: Arc<Vec<Vec<u8>>>,
    tls: Arc<Mutex<Option<Arc<Tls>>>>,
    resolver: Option<Resolver>,
}

impl std::fmt::Debug for Network {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Network")
            .field("added_authorities", &self.authorities.len())
            .field("own_proxy_settings", &self.resolver.is_some())
            .finish()
    }
}

impl Network {
    /// The system's trust and the system's proxy.
    #[must_use]
    pub fn system() -> Self {
        static SYSTEM: OnceLock<Network> = OnceLock::new();
        SYSTEM
            .get_or_init(|| Self {
                resolver: Some(Resolver::system()),
                ..Self::default()
            })
            .clone()
    }

    /// The system's trust and `certificates` (DER) besides.
    #[must_use]
    pub fn trusting(certificates: &[Vec<u8>]) -> Self {
        if certificates.is_empty() {
            return Self::system();
        }
        Self {
            authorities: Arc::new(certificates.to_vec()),
            tls: Arc::default(),
            ..Self::system()
        }
    }

    /// The system's trust and the authorities in the PEM file `ca_file`.
    ///
    /// # Errors
    ///
    /// A message naming `ca_file` when the path is relative (Stations share the records that
    /// name it) or the file cannot be read as certificates.
    pub fn trusting_file(ca_file: &Path) -> Result<Self, String> {
        Ok(Self::trusting(&crate::tls::authorities(ca_file)?))
    }

    /// Routes by `resolver` in place of the system's proxy settings.
    #[must_use]
    pub fn resolver(mut self, resolver: Resolver) -> Self {
        self.resolver = Some(resolver);
        self
    }

    fn tls(&self) -> Result<Arc<Tls>, String> {
        let mut held = self.tls.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tls) = &*held {
            return Ok(Arc::clone(tls));
        }
        let tls = Arc::new(
            Tls::builder()
                .trust(crate::tls::trust(&self.authorities))
                .build()
                .map_err(|error| format!("the TLS configuration could not be made: {error}"))?,
        );
        *held = Some(Arc::clone(&tls));
        Ok(tls)
    }

    /// An agent with `config`'s timeouts, redirects and status handling, over this network. Its
    /// proxy and TLS settings are this network's, not `config`'s.
    ///
    /// When the TLS configuration cannot be made, the agent is one whose every request fails with
    /// that reason: nothing is sent over a connection the system's trust did not check.
    #[must_use]
    pub fn agent(&self, config: Config) -> ureq::Agent {
        let built = self.tls().and_then(|tls| {
            let mut builder = AgentBuilder::new().config(config.clone()).shared_tls(tls);
            if let Some(resolver) = &self.resolver {
                builder = builder.resolver(resolver.clone());
            }
            builder
                .build()
                .map_err(|error| format!("the HTTP client could not start: {error}"))
        });
        built.unwrap_or_else(|reason| {
            ureq::Agent::with_parts(config, Unavailable(reason.clone()), Unavailable(reason))
        })
    }
}

#[cfg(feature = "gate")]
impl Network {
    /// A `reqwest` client over this network, for an MCP client: rmcp's transport takes one, and
    /// its own default would follow redirects and trust whatever TLS features other packages of
    /// the build leave `reqwest` with (with none, it cannot be built at all).
    pub(crate) fn mcp_client(&self) -> Result<reqwest::Client, String> {
        let config = self
            .tls()?
            .client_config("")
            .map_err(|error| format!("the TLS configuration could not be made: {error}"))?;
        // No relay: an MCP connection is one route, tried once. No redirect: the bearer token is
        // for the address asked.
        let mut builder = coqui_syshttp::reqwest::builder()
            .tls_config(config)
            .failover(false)
            .configure(|client| client.redirect(reqwest::redirect::Policy::none()));
        if let Some(resolver) = &self.resolver {
            builder = builder.resolver(resolver.clone());
        }
        builder
            .build()
            .map_err(|error| format!("the HTTP client could not start: {error}"))
    }
}

/// Why a request of an MCP client got no answer to read, without the body the endpoint sent.
#[cfg(feature = "gate")]
pub(crate) enum Undelivered {
    /// The endpoint answered this HTTP status, in place of MCP.
    Status(String),
    /// What it answered is not what MCP defines.
    Malformed,
    /// It was not reached; why.
    Unreached(String),
}

#[cfg(feature = "gate")]
impl Undelivered {
    pub(crate) fn of(error: &DynamicTransportError) -> Self {
        use StreamableHttpError as Failure;
        match error.error.downcast_ref::<Failure<reqwest::Error>>() {
            Some(Failure::AuthRequired(_)) => Self::Status("401 Unauthorized".to_owned()),
            Some(Failure::InsufficientScope(_)) => Self::Status("403 Forbidden".to_owned()),
            // rmcp puts the status before the body: "HTTP <status>: <body>".
            Some(Failure::UnexpectedServerResponse(said)) => said
                .strip_prefix("HTTP ")
                .and_then(|said| said.split_once(": "))
                .map_or(Self::Malformed, |(status, _)| {
                    Self::Status(status.to_owned())
                }),
            // The root cause ("connection refused") says more than reqwest's own words.
            Some(Failure::Client(error)) => {
                let first = error as &dyn std::error::Error;
                let causes = std::iter::successors(Some(first), |error| error.source());
                let cause = causes.last().map(ToString::to_string).unwrap_or_default();
                Self::Unreached(cause)
            }
            _ => Self::Unreached(error.error.to_string()),
        }
    }
}

/// A `reqwest` client over the system's trust and proxy, for an MCP client's transport.
#[cfg(test)]
pub(crate) fn mcp_client() -> reqwest::Client {
    Network::system()
        .mcp_client()
        .expect("an HTTP client over the system's trust")
}

/// Runs `work` to its end on a thread and a runtime of its own, so the caller may be on a
/// runtime or on none.
#[cfg(feature = "gate")]
pub(crate) fn block_on<T: Send>(work: impl Future<Output = T> + Send) -> Result<T, String> {
    std::thread::scope(|scope| {
        let run = scope.spawn(|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| format!("no runtime could be started: {error}"))?;
            let answer = runtime.block_on(work);
            // A name lookup still running must not hold the caller.
            runtime.shutdown_background();
            Ok(answer)
        });
        run.join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// An agent over the system's trust and proxy, with `config`'s timeouts, redirects and status
/// handling.
#[must_use]
pub fn agent(config: Config) -> ureq::Agent {
    Network::system().agent(config)
}

/// The connector and resolver of an agent that could not start: each request fails with why.
#[derive(Debug)]
struct Unavailable(String);

impl Unavailable {
    fn error(&self) -> ureq::Error {
        ureq::Error::Io(std::io::Error::other(self.0.clone()))
    }
}

impl ureq::unversioned::resolver::Resolver for Unavailable {
    fn resolve(
        &self,
        _uri: &ureq::http::Uri,
        _config: &Config,
        _timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        Err(self.error())
    }
}

impl ureq::unversioned::transport::Connector<()> for Unavailable {
    type Out = Box<dyn ureq::unversioned::transport::Transport>;

    fn connect(
        &self,
        _details: &ureq::unversioned::transport::ConnectionDetails,
        _chained: Option<()>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        Err(self.error())
    }
}

#[cfg(all(test, feature = "cables-mcp"))]
mod mcp_client_tests {
    use std::io::{ErrorKind, Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::Arc;
    use std::time::Duration;

    use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
    use rmcp::ServerHandler;
    use rmcp::ServiceExt;
    use rmcp::transport::StreamableHttpClientTransport;
    use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
    use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
    use rmcp::transport::streamable_http_server::tower::{
        StreamableHttpServerConfig, StreamableHttpService,
    };
    use rustls::pki_types::PrivatePkcs8KeyDer;

    use super::Network;

    /// An MCP server with nothing to offer: a connection that initializes is the proof.
    #[derive(Clone)]
    struct Empty;

    impl ServerHandler for Empty {}

    /// Forwards one TLS connection to `backend` in plain TCP, both ways, until either side ends.
    fn relay(
        mut tls: rustls::StreamOwned<rustls::ServerConnection, TcpStream>,
        backend: SocketAddr,
    ) {
        let Ok(mut plain) = TcpStream::connect(backend) else {
            return;
        };
        let pause = Some(Duration::from_millis(10));
        if tls.sock.set_read_timeout(pause).is_err() || plain.set_read_timeout(pause).is_err() {
            return;
        }
        let waiting = |error: &std::io::Error| {
            matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
        };
        let mut buffer = [0_u8; 16 * 1024];
        loop {
            match tls.read(&mut buffer) {
                Ok(0) => return,
                Ok(read) if plain.write_all(&buffer[..read]).is_err() => return,
                Ok(_) => {}
                Err(error) if waiting(&error) => {}
                Err(_) => return,
            }
            match plain.read(&mut buffer) {
                Ok(0) => return,
                Ok(read) if tls.write_all(&buffer[..read]).is_err() || tls.flush().is_err() => {
                    return;
                }
                Ok(_) => {}
                Err(error) if waiting(&error) => {}
                Err(_) => return,
            }
        }
    }

    /// An HTTPS front for `backend` with a certificate for 127.0.0.1 from a new authority: its
    /// origin and the authority's certificate (DER), as a deployment's `ca_file` holds it.
    fn https_front(backend: SocketAddr) -> (String, Vec<u8>) {
        let ca_key = KeyPair::generate().unwrap();
        let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
        ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let ca_certificate = ca.self_signed(&ca_key).unwrap();
        let issuer = Issuer::new(ca, ca_key);
        let key = KeyPair::generate().unwrap();
        let leaf = CertificateParams::new(vec!["127.0.0.1".to_owned()])
            .unwrap()
            .signed_by(&key, &issuer)
            .unwrap();
        let config = Arc::new(
            rustls::ServerConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![leaf.der().clone()],
                PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
            )
            .unwrap(),
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("https://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                let connection = rustls::ServerConnection::new(Arc::clone(&config)).unwrap();
                std::thread::spawn(move || {
                    relay(rustls::StreamOwned::new(connection, stream), backend);
                });
            }
        });
        (origin, ca_certificate.der().to_vec())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_mcp_client_reaches_an_https_server_through_the_ca_file_trust() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = listener.local_addr().unwrap();
        let service = StreamableHttpService::<Empty, LocalSessionManager>::new(
            || Ok(Empty),
            Arc::new(LocalSessionManager::default()),
            StreamableHttpServerConfig::default(),
        );
        let router = axum::Router::new().route_service("/mcp", service);
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        let (origin, authority) = https_front(backend);
        let connect = |network: Network| {
            let transport = StreamableHttpClientTransport::with_client(
                network.mcp_client().unwrap(),
                StreamableHttpClientTransportConfig::with_uri(format!("{origin}/mcp")),
            );
            ().serve(transport)
        };

        assert!(
            connect(Network::system()).await.is_err(),
            "the system's trust alone does not hold the deployment's authority"
        );
        let client = connect(Network::trusting(&[authority])).await.unwrap();
        assert!(
            client.peer_info().is_some(),
            "the server answered the initialize"
        );
        client.cancel().await.unwrap();
    }
}
