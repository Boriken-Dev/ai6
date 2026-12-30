// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Bohío node made in this process for one Theater: `access = { sources = { … } }`.
//!
//! The node serves the sources the Theater's record names, from the provider libraries the Station loaded, and nothing
//! of this machine. It listens nowhere and has one peer, this Station, over a pipe in memory on which both sides prove
//! their keys. It is made when something is first asked of the Theater and ends when nothing was asked for a while and
//! nothing runs there; the next call makes it again, so what a Run holds of the Theater (a folder, the environment) is
//! good after an idle hour. A Theater whose record changed gets a [`MadeNode`] of its own, and what runs through the
//! one before it goes on there.

mod secrets;
#[cfg(all(test, unix))]
mod tests;
mod used;

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use bohio::access::Sources;
use bohio::config::{AccessConfig, NodeConfig, SourceTable, SourceTables, Span};
use bohio::gateway::MadeFor;
use bohio::node::{MemoryGrants, MemoryKeys, Node, NodeError};
use bohio::policy::{Grant, Permission};
use bohio_client::connect::{Cause, Connection};
use bohio_client::link::stream;
use bohio_client::{Error, Open, OpenOptions};
use bohio_proto::protocol;
use cabuya::auth::{Identity, Method, Proof, Trust};
use cabuya::mux::LinkStream;
use coqui_peer::PeerId;
use coqui_transport::{Channel as _, memory};
use guatiao::{Map, Value};

pub(crate) use secrets::{SecretReader, SourceSecrets};
use used::Used;

use crate::bootstrap::SecretRef;
use crate::directorates::m::provider_secrets::{SecretBearing, Zeroizing, resolve_named};
use crate::station::plugins::WITHHELD;

/// What this Station may do on the node: what a Theater offers, on the sources the record names and no others.
const NEEDS: [Permission; 5] = [
    Permission::Info,
    Permission::FsRead,
    Permission::FsWrite,
    Permission::Exec,
    Permission::Shell,
];

/// The limits of a made node: `[transports]` of the `station` record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MadeLimits {
    /// How long nothing was asked of the Theater before its node ends.
    pub(crate) idle: Duration,
    /// Streams the Station may open in a minute.
    pub(crate) opens_per_minute: u32,
    /// Streams open at once, and so the programs, terminals and transfers.
    pub(crate) streams: usize,
    /// How long the reading of a secret may take.
    pub(crate) secret_wait: Duration,
}

/// A source of a Theater as its record writes it.
pub(crate) struct SourceSpec {
    pub(crate) name: String,
    pub(crate) provider: String,
    /// The provider's settings, a secret that Bohío asks for at every opening by the text that stands for it.
    pub(crate) settings: Map,
    /// The provider's own schema of them.
    pub(crate) schema: Option<Value>,
}

/// What a node is made from.
pub(crate) struct Recipe {
    pub(crate) sources: Vec<SourceSpec>,
    pub(crate) access: AccessConfig,
    pub(crate) secrets: Arc<SourceSecrets>,
    /// The Station's loaded providers these sources name, for a node of its own.
    pub(crate) lend: Box<dyn Fn() -> Result<Sources, String> + Send + Sync>,
    pub(crate) limits: MadeLimits,
}

/// The node of one Theater, whether or not it is running: the link to it, made when it is needed.
pub(crate) struct MadeNode {
    recipe: Recipe,
    /// The key this Station proves, its own node key.
    station: Identity,
    /// The key the node proves, made here and kept nowhere.
    host: Identity,
    /// How long making the node and its link may take before another call stops waiting for it.
    timeout: Duration,
    state: Mutex<State>,
    made: Condvar,
    own: Weak<Self>,
}

#[derive(Default)]
struct State {
    living: Option<Arc<Living>>,
    making: bool,
    /// How many makings have ended, and why the last failed when it did.
    ended: u64,
    failed: Option<String>,
}

/// A node that runs, by its link: the node ends when the link does.
pub(super) struct Living {
    link: Connection,
    since: Instant,
    /// Milliseconds from `since` to the last use.
    used: AtomicU64,
    /// Open streams that hold the node.
    holding: AtomicUsize,
    /// Dropped with the node, which ends the thread that watches it.
    _watch: Sender<()>,
}

impl Living {
    fn touch(&self) {
        let at = u64::try_from(self.since.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.used.store(at, Ordering::Relaxed);
    }

    fn taken(&self) {
        self.touch();
        self.holding.fetch_add(1, Ordering::SeqCst);
    }

    fn given_back(&self) {
        self.touch();
        self.holding.fetch_sub(1, Ordering::SeqCst);
    }

    /// How long nothing was asked of the node; nothing while something is open on it.
    fn idle(&self) -> Duration {
        if self.holding.load(Ordering::SeqCst) > 0 {
            return Duration::ZERO;
        }
        self.since
            .elapsed()
            .saturating_sub(Duration::from_millis(self.used.load(Ordering::Relaxed)))
    }
}

/// Says that a making ended, however it did.
struct Making<'a>(&'a MadeNode, Option<Result<Arc<Living>, String>>);

impl Drop for Making<'_> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.making = false;
        state.ended += 1;
        match self.1.take() {
            Some(Ok(living)) => {
                state.living = Some(living);
                state.failed = None;
            }
            Some(Err(why)) => state.failed = Some(why),
            None => state.failed = Some("the making of its node failed".to_owned()),
        }
        drop(state);
        self.0.made.notify_all();
    }
}

impl MadeNode {
    /// The node `recipe` describes, whose one peer proves `station`. Nothing is made or asked yet.
    ///
    /// # Errors
    ///
    /// No key could be made for the node.
    pub(crate) fn new(
        recipe: Recipe,
        station: Identity,
        timeout: Duration,
    ) -> Result<Arc<Self>, String> {
        let host = Identity::generate(Method::DEFAULT)
            .map_err(|error| format!("no key could be made for the Theater's node: {error}"))?;
        Ok(Arc::new_cyclic(|own| Self {
            recipe,
            station,
            host,
            timeout,
            state: Mutex::default(),
            made: Condvar::new(),
            own: own.clone(),
        }))
    }

    /// The id the node proves.
    pub(crate) fn id(&self) -> PeerId {
        self.host.peer_id()
    }

    /// `words` of a failed call without the secrets a source was given, and with the reason the link leaves out: why
    /// the node was not made (`gone`), or why a secret the words name was not read.
    pub(crate) fn told(&self, words: &str, gone: bool) -> String {
        let secrets = &self.recipe.secrets;
        let why = self.lock().failed.clone().filter(|_| gone);
        let why = why.or_else(|| secrets.why_unread(words));
        let words = secrets.redact(words);
        match why {
            Some(why) => format!("{words}: {}", secrets.redact(&why)),
            None => words,
        }
    }

    /// Whether the node runs now.
    #[cfg(all(test, unix))]
    pub(crate) fn runs(&self) -> bool {
        self.lock().living.is_some()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The node, made when it does not run; `holds` counts it in use until [`Living::given_back`]. One call makes it
    /// and the others wait for that one, no lock held meanwhile.
    fn living(&self, holds: bool) -> Result<Arc<Living>, String> {
        let until = Instant::now() + self.timeout;
        let mut state = self.lock();
        let seen = state.ended;
        loop {
            if let Some(living) = &state.living {
                if living.link.is_up() {
                    if holds {
                        living.taken();
                    } else {
                        living.touch();
                    }
                    return Ok(Arc::clone(living));
                }
                state.living = None;
            }
            if !state.making {
                // A call that waited for a making that failed is told why; it does not try again itself.
                if state.ended != seen
                    && let Some(why) = &state.failed
                {
                    return Err(why.clone());
                }
                state.making = true;
                drop(state);
                let mut making = Making(self, None);
                making.1 = Some(self.make());
                drop(making);
                state = self.lock();
                continue;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("its node is still being made".to_owned());
            }
            state = self
                .made
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The sources as Bohío takes them, with each secret it does not ask for itself read into them.
    fn tables(&self) -> Result<SourceTables, String> {
        let secrets = &self.recipe.secrets;
        let read = |reference: &SecretRef| -> Result<Zeroizing<String>, String> {
            secrets.read(reference)
        };
        let mut tables = SourceTables::new();
        for source in &self.recipe.sources {
            let mut settings = source
                .settings
                .clone_in(guatiao::Alloc::wiping())
                .map_err(|_| "its settings cannot be held".to_owned())?;
            SecretBearing {
                schemas: source
                    .schema
                    .as_slice()
                    .iter()
                    .collect::<Vec<_>>()
                    .as_slice(),
                ..SecretBearing::default()
            }
            .resolve(&mut settings, &read)
            .and_then(|()| resolve_named(&mut settings, &|name| secrets.moved_out(name), &read))
            .map_err(|why| format!("source.{}: its setting {why}", source.name))?;
            let mut table: SourceTable = guatiao_serde::adapt::from_value(&settings.into())
                .map_err(|_| format!("source.{}: its settings cannot be read", source.name))?;
            table.provider = Some(source.provider.clone());
            tables.insert(source.name.clone(), table);
        }
        Ok(tables)
    }

    /// The settings of the node: nothing of its own but what serves the sources, and limits that a Run's commands do
    /// not reach.
    fn config(&self) -> NodeConfig {
        let MadeLimits {
            opens_per_minute,
            streams,
            ..
        } = self.recipe.limits;
        let mut config = NodeConfig::default();
        config.link.max_opens_per_minute = opens_per_minute;
        config.link.max_pending_opens = streams;
        config.link.max_streams = streams;
        config.link.max_streams_per_peer = streams;
        config.execution.max_processes = streams;
        config.execution.max_processes_per_peer = streams;
        config.shell.max_sessions = streams;
        config.shell.max_sessions_per_peer = streams;
        config.filesystem.max_transfers = streams;
        config.filesystem.max_transfers_per_peer = streams;
        config.sessions.enabled = false;
        config.forward.enabled = false;
        config.secrets.keep = Span(Duration::ZERO);
        // What it says of a system is the far machine's: this one's name, shells and architecture are not.
        config.made_for = Some(MadeFor {
            by: self.station.peer_id(),
            kind: None,
            os: None,
            arch: None,
        });
        config.access = until_lent(&self.recipe.access);
        config
    }

    fn make(&self) -> Result<Arc<Living>, String> {
        let words = |error: NodeError| self.refused(&error.to_string());
        let lent = (self.recipe.lend)()?;
        lent.defer_secrets();
        lent.reconfigure(&self.tables()?, &self.recipe.access)
            .map_err(|(key, why)| self.refused(&format!("{key}: {why}")))?;
        let config = self.config();
        let settings = config.link.settings();
        let (keys, grants) = (MemoryKeys::new(), MemoryGrants::new());
        let peer = self.station.peer_id();
        keys.accept(peer);
        grants.set(peer, Grant::allowing(NEEDS).with_fs_roots(["/"]));
        let node = Node::new(config, self.host.clone(), Arc::new(keys), Arc::new(grants))
            .map_err(words)?
            .with_sources(lent)
            .with_secrets(Arc::clone(&self.recipe.secrets) as Arc<_>)
            .map_err(words)?;

        let started =
            |error: std::io::Error| format!("the link to its node did not start: {error}");
        // Each way holds what one stream may have on its way.
        let (near, far) = memory::pipe(settings.window as usize);
        let far = stream(far, &settings).map_err(started)?;
        let near = stream(near, &settings).map_err(started)?;
        std::thread::Builder::new()
            .name("ai6-theater-node".to_owned())
            .spawn(move || {
                node.serve_channel(&far, None);
                far.close();
            })
            .map_err(started)?;
        let proof = Proof::builder(self.station.clone())
            .responders(Trust::pinned([self.host.peer_id()]))
            .build()
            .map_err(|error| format!("the link to its node cannot be proved: {error}"))?;
        let link = Connection::over(near, &proof, &settings)
            .map_err(|error| format!("the link to its node was not made: {error}"))?;
        let (watch, gone) = channel();
        let living = Arc::new(Living {
            link,
            since: Instant::now(),
            used: AtomicU64::new(0),
            holding: AtomicUsize::new(0),
            _watch: watch,
        });
        let (own, idle) = (Weak::clone(&self.own), self.recipe.limits.idle);
        std::thread::Builder::new()
            .name("ai6-theater-idle".to_owned())
            .spawn(move || watch_idle(&own, idle, &gone))
            .map_err(started)?;
        Ok(living)
    }

    /// The words of a refusal that may be told: a provider given a secret could quote it.
    fn refused(&self, words: &str) -> String {
        let secrets = &self.recipe.secrets;
        if secrets.any() && !secrets.said(words) {
            WITHHELD.to_owned()
        } else {
            secrets.redact(words)
        }
    }

    /// Ends the node when it was idle for `idle`; else how long until it may be.
    fn end_idle(&self, idle: Duration) -> Option<Duration> {
        let mut state = self.lock();
        let waited = state.living.as_ref()?.idle();
        if waited < idle {
            return Some(idle - waited);
        }
        let ended = state.living.take();
        drop(state);
        // Closed and not only let go: the stream that carries the calls is held elsewhere and would keep the node.
        // No lock is held.
        if let Some(ended) = ended {
            ended.link.close();
        }
        None
    }

    fn opened<T>(
        &self,
        protocol: &str,
        open: impl FnOnce(&Connection) -> Result<T, Error>,
        wrap: impl FnOnce(T, Arc<Living>, bool) -> T,
    ) -> Result<T, Error> {
        let holds = protocol != protocol::CONTROL;
        let living = self.living(holds).map_err(Error::Link)?;
        match open(&living.link) {
            Ok(opened) => Ok(wrap(opened, living, holds)),
            Err(error) => {
                if holds {
                    living.given_back();
                }
                Err(error)
            }
        }
    }
}

/// What the node has before the lent sources take the place of its own, which nothing can ask for: its own source for
/// each capability of `access` that names one, since Bohío switches off for good what a node is made without.
fn until_lent(access: &AccessConfig) -> AccessConfig {
    let own = |names: &Option<Vec<String>>| {
        let named = names.as_ref().is_some_and(|names| !names.is_empty());
        (!named).then(Vec::new)
    };
    AccessConfig {
        terminal: own(&access.terminal),
        desktop: Some(Vec::new()),
        fs: own(&access.fs),
        exec: own(&access.exec),
        ..AccessConfig::default()
    }
}

/// Ends the node of `made` once it was idle for `idle`; returns when it ended any other way.
fn watch_idle(made: &Weak<MadeNode>, idle: Duration, gone: &Receiver<()>) {
    let mut wait = idle;
    while let Err(RecvTimeoutError::Timeout) = gone.recv_timeout(wait) {
        let Some(left) = made.upgrade().and_then(|made| made.end_idle(idle)) else {
            return;
        };
        wait = left;
    }
}

impl Open for MadeNode {
    fn open(&self, protocol: &str, metadata: &[u8]) -> Result<Box<dyn LinkStream>, Error> {
        self.opened(
            protocol,
            |link| link.open(protocol, metadata),
            |stream, living, holds| Box::new(Used::new(stream, living, holds)),
        )
    }

    fn open_with(
        &self,
        protocol: &str,
        metadata: &[u8],
        options: &OpenOptions,
    ) -> Result<Box<dyn LinkStream>, Error> {
        self.opened(
            protocol,
            |link| link.open_with(protocol, metadata, options),
            |stream, living, holds| Box::new(Used::new(stream, living, holds)),
        )
    }

    fn open_cause(
        &self,
        protocol: &str,
        metadata: &[u8],
    ) -> Result<(Box<dyn LinkStream>, Cause), Error> {
        self.opened(
            protocol,
            |link| link.open_cause(protocol, metadata),
            |(stream, cause), living, holds| {
                (Box::new(Used::new(stream, living, holds)) as Box<_>, cause)
            },
        )
    }

    fn bulk_window(&self) -> Option<u32> {
        self.lock()
            .living
            .as_ref()
            .and_then(|living| living.link.bulk_window())
    }

    fn proven_host(&self) -> Option<PeerId> {
        Some(self.id())
    }
}
