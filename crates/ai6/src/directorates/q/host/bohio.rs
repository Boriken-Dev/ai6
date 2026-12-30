// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a Theater behind a Bohío node (another Station's, or one that is no Station's) gives
//! besides its sources: the reverse forward over Bohío's listen protocol, when the node's grant to
//! this Station holds `forward.listen`, and the link that carries one to a further node.
//!
//! The link is one of its own, as an ssh Theater's login is: the sources of the Theater hold theirs.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bohio_client::connect::Connection;
use bohio_client::dial::Address;
use bohio_client::forward::{Bind, ForwardSettings, RemoteForward, Target};
use bohio_client::link::Settings as LinkSettings;
use bohio_client::{Error, Open};
use bohio_proto::protocol::LISTEN;
use cabuya::auth::{Method, Proof, Trust};
use coqui_peer::PeerId;
use coqui_transport::Failure;
use guatiao::Status;
use guatiao::library::ProviderError;

use super::{PlatformProbe, Reach};
use crate::directorates::q::transport::{Forward, ForwardHandle, ForwardInfo, ForwardSpec};

/// How this Station gets a link to a node.
#[derive(Clone)]
pub enum Way {
    /// Dial the node: where it listens, the id it must prove, and the file of this Station's node key.
    Dial {
        /// The node's endpoint, as its node record or the Theater's record names it.
        endpoint: String,
        /// The id the node must prove.
        server: PeerId,
        /// The file that holds this Station's node key.
        identity: PathBuf,
        /// How long dialing takes.
        timeout: Duration,
    },
    /// A link a node of this process already holds, to a node that dials in: no forward goes over it.
    Held(Arc<dyn Open>),
    /// A link this Station made to the node through Universal Exports or another Theater's node,
    /// proved with its own key.
    Linked(Arc<Connection>),
}

/// Finds the way to the node now; asked at every use, so a node record that changed is followed.
pub type FindWay = Box<dyn Fn() -> Result<Way, String> + Send + Sync>;

/// A link to a node, and the reverse forward over Bohío's listen protocol on it.
pub struct BohioReach {
    find: FindWay,
    listen: AtomicBool,
    link: Mutex<Option<Held>>,
    /// How long the node is given to say what it offers this Station (`[transports] node_offers_wait`).
    offers_wait: Duration,
}

/// The link made for one node, and the node it was made for.
struct Held {
    key: (String, PeerId),
    connection: Arc<Connection>,
}

impl BohioReach {
    /// A reach over the way `find` names; nothing touches the network until a forward is opened or
    /// [`Reach::learn`] runs.
    pub fn new(find: FindWay) -> Self {
        Self {
            find,
            listen: AtomicBool::new(false),
            link: Mutex::new(None),
            offers_wait: crate::station::limits::TransportLimits::default()
                .node_offers_wait
                .0,
        }
    }

    /// Gives the node `wait` to say what it offers, instead of the `[transports]` default.
    #[must_use]
    pub fn offers_wait(mut self, wait: Duration) -> Self {
        self.offers_wait = wait;
        self
    }

    /// The link to the node for another link to go through, whichever side made it.
    pub(crate) fn link(&self) -> Result<Arc<dyn Open>, ProviderError> {
        match (self.find)().map_err(refused)? {
            Way::Held(link) => Ok(link),
            way => Ok(self.connect(way)?),
        }
    }

    /// The link to the node, made when there is none that is up for the node `find` names now.
    fn connection(&self) -> Result<Arc<Connection>, ProviderError> {
        self.connect((self.find)().map_err(refused)?)
    }

    fn connect(&self, way: Way) -> Result<Arc<Connection>, ProviderError> {
        let (endpoint, server, identity, timeout) = match way {
            Way::Dial {
                endpoint,
                server,
                identity,
                timeout,
            } => (endpoint, server, identity, timeout),
            Way::Linked(connection) => return Ok(connection),
            Way::Held(_) => {
                return Err(refused(
                    "the node dials this Station and no forward goes over the link it holds"
                        .to_owned(),
                ));
            }
        };
        let mut held = self.link.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(link) = &*held
            && link.key == (endpoint.clone(), server)
            && link.connection.is_up()
        {
            return Ok(Arc::clone(&link.connection));
        }
        let key = crate::private_file::open_link_key(&identity, Method::DEFAULT)
            .map_err(|error| refused(format!("{}: {error}", identity.display())))?;
        let proof = Proof::builder(key)
            .responders(Trust::pinned([server]))
            .build()
            .map_err(|error| refused(format!("the proof cannot be built: {error}")))?;
        let address = Address::parse(&endpoint)
            .map_err(|error| refused(format!("the node's endpoint is not an address: {error}")))?;
        let settings = LinkSettings::default();
        // The address is out of a record, so it must reach no device and start no program.
        let mut opening = settings.opening();
        opening.within = timeout;
        let connection = Arc::new(
            Connection::connect(&address, &opening, &proof, &settings)
                .map_err(|error| refused(not_linked(&address, server, &error)))?,
        );
        *held = Some(Held {
            key: (endpoint, server),
            connection: Arc::clone(&connection),
        });
        Ok(connection)
    }
}

impl Reach for BohioReach {
    fn forwards(&self) -> bool {
        self.listen.load(Ordering::SeqCst)
    }

    /// Asks the node what it offers this Station now: a forward is offered only when its grant holds
    /// `forward.listen`.
    fn learn(&self) {
        let offers = self
            .connection()
            .and_then(|connection| {
                connection
                    .opener()
                    .capabilities(self.offers_wait)
                    .map_err(|error| refused(error.to_string()))
            })
            .map(|capabilities| capabilities.offers.iter().any(|offer| offer == LISTEN))
            .unwrap_or(false);
        self.listen.store(offers, Ordering::SeqCst);
    }

    fn forward(&self, spec: &ForwardSpec) -> Result<Forward, ProviderError> {
        let link: Arc<dyn Open> = self.connection()?;
        let host = if spec.remote_host.contains(':') {
            format!("[{}]", spec.remote_host)
        } else {
            spec.remote_host.clone()
        };
        let bind: Bind = format!("{host}:{}", spec.remote_port)
            .parse()
            .map_err(|_| {
                refused(format!(
                    "{:?} is not an address to listen on",
                    spec.remote_host
                ))
            })?;
        let local: Target = spec
            .target
            .parse()
            .map_err(|_| refused(format!("{:?} is not a target", spec.target)))?;
        let report: Arc<dyn Fn(&bohio_client::Error) + Send + Sync> = Arc::new(|error| {
            tracing::warn!(%error, "a connection to a forward over a Station's node could not be bridged");
        });
        let forward = RemoteForward::open(link, &bind, &local, &ForwardSettings::default(), report)
            .map_err(|error| refused(format!("the node refused the forward: {error}")))?;
        let bound: Bind = forward
            .address()
            .parse()
            .map_err(|_| refused("the node answered an address that is not one".to_owned()))?;
        let Bind::Tcp { host, port } = bound else {
            return Err(refused(
                "the node bound something other than a port".to_owned(),
            ));
        };
        let info = ForwardInfo {
            remote_host: host,
            remote_port: port,
        };
        Ok(Forward::new(
            info,
            Box::new(Closing(Mutex::new(Some(forward)))),
        ))
    }

    fn trusted_key_note(&self) -> Option<String> {
        None
    }
}

/// Ends a reverse forward.
struct Closing(Mutex<Option<RemoteForward>>);

impl ForwardHandle for Closing {
    /// The forward ends once the connections it carries have, which a connection may take as long as it
    /// likes: the wait is on a thread of its own, so closing never holds up the caller.
    fn close(&self) {
        if let Some(forward) = self.0.lock().unwrap_or_else(PoisonError::into_inner).take() {
            std::thread::spawn(move || forward.close());
        }
    }
}

/// Why there is no link: the node is not reached, ends the link as it does for a key it does not
/// take, or does not prove its id.
fn not_linked(address: &Address, server: PeerId, error: &Error) -> String {
    match error {
        Error::Unreached(_) | Error::Transport(Failure::Timeout) => {
            format!("{address} does not answer: {error}")
        }
        Error::Transport(_) => format!("{address} does not take this Station: {error}"),
        _ => format!("{address} does not prove the id {server}: {error}"),
    }
}

fn refused(text: String) -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_REFUSED, &text)
}

/// The host's system, asked of the node's description instead of a `uname` there.
pub fn platform_of(
    describe: impl Fn() -> Result<(String, String), ProviderError> + Send + Sync + 'static,
) -> PlatformProbe {
    Box::new(move || {
        let (os, arch) = describe()?;
        let known = |word: String| (word != "unknown").then_some(word);
        Ok((known(os), known(arch)))
    })
}
