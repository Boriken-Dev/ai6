//! How the gateways sharing one Registry reach each other: through the Registry alone.
//!
//! A gateway puts mail and frames in the Registry and every gateway asks, at an interval, for what
//! is newer than what it last saw ([`ai6::GatewayRelayStore`] and `factor_since`). There is no
//! gateway-to-gateway connection and no address to know, so a replica can start and stop at any
//! time and a load balancer may send a request and its follow-up to different gateways.
//!
//! One poller thread per gateway does all the asking, so the load a gateway puts on the Registry
//! is fixed by `[unex.relay]` and does not grow with the traffic: per `poll`, one read of the new
//! mail; per `presence_every`, one write saying the gateway is up and one read of who else is;
//! per `resync`, one full read of each family it mirrors, which is how a removal is seen. A
//! stream's frames are read and written only while a gateway shows or ingests one that another
//! gateway ingests or shows.
//!
//! - **Mail** ([`Relay::send`], [`Relay::take`], [`Relay::ask`]): a wake-up plus an exactly-once
//!   take. The poller wakes the local takers of an addressee when new mail for it appears; a taker
//!   deletes the oldest piece of its addressee, so input stays in order and no two gateways
//!   deliver one.
//! - **Frames** ([`Relay::watch`], [`Relay::publish`]): a gateway that shows a stream it does not
//!   ingest renews a watch document; the gateway that ingests it writes frames to the Registry only
//!   while another gateway watches, and a gateway alone writes none.
//! - **Mirrors** ([`Relay::mirror`]): a typed copy of a family of documents, kept current by delta
//!   reads and replaced whole at each resync.
//! - **Presence**: each gateway writes `gateway-presence/<instance>` every `presence_every`. A
//!   gateway that has just started has read none of it, so [`Relay::is_up`] saying no is not
//!   proof that a gateway is down: before a gateway takes or deletes what another holds on the
//!   ground that it is not up, it reads that gateway's document (`Relay::up_in_registry`), and
//!   never inside a step that runs under the Registry's lock.
//!
//! Times in a document are the writer's wall clock, so gateways need synchronized clocks to the
//! extent of `presence_ttl` and `watch_ttl`, as Stations do for leases.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ai6::UnexRelayLimits;
use ai6::directorates::registry::backend::RegistryBackend;
use ai6::directorates::registry::factors::FactorChange;
use ai6::{FrameRow, GatewayMail};
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{Notify, broadcast};

use crate::{ApiError, Gateway, GatewayConfig, authorize_resource_action, bearer, resolve_user};

/// The family a gateway's presence document is kept under.
const PRESENCE_FAMILY: &str = "gateway-presence";

/// The family a gateway's watch of a stream is kept under.
const WATCH_FAMILY: &str = "gateway-watch";

/// The family that records which mail was taken, so a piece put back is not delivered again.
const TAKEN_FAMILY: &str = "gateway-taken";

/// The family of the document that says which relay key the gateways of a Registry hold.
const KEY_FAMILY: &str = "gateway-relay";

/// The key of that document, and the text it holds sealed.
const KEY_CHECK: &str = "key-check";
const KEY_CANARY: &[u8] = b"ai6 gateways share one relay key";

/// The most the poller sleeps between looks at what is due, so a changed setting is noticed.
const LONGEST_SLEEP: Duration = Duration::from_secs(1);

/// The least a wait is, so a setting of nearly zero cannot make the poller spin.
const LEAST_SLEEP: Duration = Duration::from_millis(5);

/// How many pages of new mail one look reads before it leaves the rest for the next.
const PAGES_PER_LOOK: usize = 8;

/// Why mail did not go or come.
#[derive(Debug)]
#[non_exhaustive]
pub enum RelayError {
    /// The addressee already has as much waiting as `[unex.relay] mail_per_addressee` allows.
    Full,
    /// Nobody answered within the time asked.
    Timeout,
    /// No `[unex] relay_key` is loaded, so nothing can be sealed or opened and nothing is relayed.
    NoKey,
    /// This gateway's relay key is not the one the other gateways seal with: what it seals they cannot
    /// open and what they seal it cannot, so it relays nothing. Holds the fingerprint of its key.
    KeyMismatch(String),
    /// The system made no random bytes to seal with.
    Entropy,
    /// The relay cannot run: its poller did not start.
    Unavailable(String),
    /// The Registry did not answer, or refused.
    Registry(io::Error),
}

impl std::fmt::Display for RelayError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Full => formatter.write_str("the addressee has too much mail waiting"),
            Self::Timeout => formatter.write_str("nobody answered in time"),
            Self::NoKey => formatter.write_str("no [unex] relay_key is loaded"),
            Self::KeyMismatch(fingerprint) => write!(
                formatter,
                "the relay key (fingerprint {fingerprint}) is not the one the other gateways hold"
            ),
            Self::Entropy => formatter.write_str("the system made no random bytes to seal with"),
            Self::Unavailable(why) => write!(formatter, "the relay cannot run: {why}"),
            Self::Registry(error) => write!(formatter, "the Registry: {error}"),
        }
    }
}

impl std::error::Error for RelayError {}

impl From<io::Error> for RelayError {
    fn from(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::QuotaExceeded {
            Self::Full
        } else {
            Self::Registry(error)
        }
    }
}

/// The key the gateways sharing a Registry seal what they leave in it with: ChaCha20-Poly1305,
/// each seal bound to what it protects (the associated data), so a sealed text moved to another
/// mail, frame or place does not open.
pub struct RelayKey {
    aead: LessSafeKey,
    bytes: [u8; 32],
}

impl std::fmt::Debug for RelayKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("RelayKey(..)")
    }
}

/// The label a key's fingerprint is made over.
const FINGERPRINT_LABEL: &[u8] = b"ai6 relay key fingerprint v1";

/// The label the subkey that names documents is made with.
const DOC_KEY_LABEL: &[u8] = b"ai6 gateway doc key v1";

/// The label a write lease's holder is sealed under.
const LEASE_HOLDER_LABEL: &str = "ai6 gateway write lease holder v1";

/// What the associated data of a seal is made of: each part with its length in front, so two parts
/// cannot be run together into a third.
fn aad(label: &str, parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for part in std::iter::once(label.as_bytes()).chain(parts.iter().copied()) {
        out.extend_from_slice(&(part.len() as u64).to_be_bytes());
        out.extend_from_slice(part);
    }
    out
}

/// The associated data of a piece of mail: its identity, addressee, kind and expiry, all in clear
/// beside the sealed body, so a body lifted into another mail does not open there, and a mail that
/// outlives its expiry cannot be given a new one.
fn mail_aad(mail_id: &str, addressee: &str, kind: &str, expires: f64) -> Vec<u8> {
    aad(
        "ai6 relay mail v1",
        &[
            mail_id.as_bytes(),
            addressee.as_bytes(),
            kind.as_bytes(),
            &expires.to_bits().to_be_bytes(),
        ],
    )
}

/// The associated data of a document: its family and key, so a document sealed for one place does
/// not open in another.
fn doc_aad(family: &str, key: &str) -> Vec<u8> {
    aad(
        "ai6 relay document v1",
        &[family.as_bytes(), key.as_bytes()],
    )
}

/// The associated data of a frame: its stream and sequence number.
fn frame_aad(stream: &str, seq: u64) -> Vec<u8> {
    aad(
        "ai6 relay frame v1",
        &[stream.as_bytes(), &seq.to_be_bytes()],
    )
}

impl RelayKey {
    /// The key a file's text holds: 32 bytes, base64.
    ///
    /// # Errors
    ///
    /// Says what is wrong with the text, never what it holds.
    pub fn parse(text: &str) -> Result<Self, String> {
        let decoded = URL_SAFE_NO_PAD
            .decode(text.trim())
            .map_err(|_| "the relay key is not base64".to_owned())?;
        let bytes: [u8; 32] = decoded
            .try_into()
            .map_err(|_| "the relay key is not 32 bytes".to_owned())?;
        let unbound = UnboundKey::new(&CHACHA20_POLY1305, &bytes)
            .map_err(|_| "the relay key is not 32 bytes".to_owned())?;
        Ok(Self {
            aead: LessSafeKey::new(unbound),
            bytes,
        })
    }

    /// The name a document is kept under for `parts`: an HMAC-SHA-256, under a subkey of this key
    /// made for document names (HKDF-style, label `ai6 gateway doc key v1`), of the parts with their
    /// lengths. A reader of the Registry without the key cannot recover an address, an account name
    /// or a peer from a name, or confirm a guess at one.
    pub(crate) fn doc_key(&self, family: &str, parts: &[&str]) -> String {
        use hmac::{KeyInit, Mac};
        let Ok(mut subkey) = hmac::Hmac::<Sha256>::new_from_slice(&self.bytes) else {
            return String::new();
        };
        subkey.update(DOC_KEY_LABEL);
        let subkey = subkey.finalize().into_bytes();
        let Ok(mut mac) = hmac::Hmac::<Sha256>::new_from_slice(&subkey) else {
            return String::new();
        };
        let mut named: Vec<&[u8]> = vec![family.as_bytes()];
        named.extend(parts.iter().map(|part| part.as_bytes()));
        mac.update(&aad("ai6 relay document name v1", &named));
        data_encoding::HEXLOWER.encode(&mac.finalize().into_bytes())
    }

    /// A key of its own for what is made under `label`: an HMAC-SHA-256 of the label under this
    /// key, so a use of it cannot be turned against another.
    pub(crate) fn subkey(&self, label: &str) -> [u8; 32] {
        use hmac::{KeyInit, Mac};
        let mut key = [0u8; 32];
        if let Ok(mut mac) = hmac::Hmac::<Sha256>::new_from_slice(&self.bytes) {
            mac.update(&aad("ai6 relay subkey v1", &[label.as_bytes()]));
            key.copy_from_slice(&mac.finalize().into_bytes());
        }
        key
    }

    /// The key kept in the file at `path`, made there when there is none: 32 random bytes, written
    /// readable by this user alone. Of gateways that start together, all end with the key written
    /// first.
    ///
    /// # Errors
    ///
    /// Says why the file cannot be read, made or parsed.
    pub fn open_or_create(path: &std::path::Path) -> Result<Self, String> {
        let at = |what: &str, error: &dyn std::fmt::Display| {
            format!("the relay key {}: {what}: {error}", path.display())
        };
        let read = || match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(at("cannot be read", &error)),
        };
        ai6::private_file::open_or_create(
            path,
            read,
            || {
                let mut text = coqui_access_kit::secret::generate("")
                    .map_err(|_| "the system made no random bytes".to_owned())?;
                text.push('\n');
                Ok((Self::parse(&text)?, text))
            },
            |error| at("cannot be written", &error),
        )
    }

    /// A short name of this key that says nothing of it (an HMAC of a fixed label, cut short): two
    /// gateways that hold the same key give the same one, which is how a mismatch is seen.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        use hmac::{KeyInit, Mac};
        // A key of any length is accepted by HMAC.
        let Ok(mut mac) = hmac::Hmac::<Sha256>::new_from_slice(&self.bytes) else {
            return String::new();
        };
        mac.update(FINGERPRINT_LABEL);
        data_encoding::HEXLOWER.encode(&mac.finalize().into_bytes()[..8])
    }

    /// `plain` sealed for `aad`, as text.
    fn seal(&self, aad: &[u8], plain: &[u8]) -> Result<String, RelayError> {
        let mut nonce = [0u8; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| RelayError::Entropy)?;
        let mut sealed = plain.to_vec();
        self.aead
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(aad),
                &mut sealed,
            )
            .map_err(|_| RelayError::Entropy)?;
        let mut bytes = nonce.to_vec();
        bytes.extend_from_slice(&sealed);
        Ok(URL_SAFE_NO_PAD.encode(bytes))
    }

    /// What `sealed` holds when it was sealed for `aad` under this key; `None` for anything else.
    fn open(&self, aad: &[u8], sealed: &str) -> Option<Vec<u8>> {
        let mut bytes = URL_SAFE_NO_PAD.decode(sealed).ok()?;
        if bytes.len() < NONCE_LEN {
            return None;
        }
        let mut nonce = [0u8; NONCE_LEN];
        nonce.copy_from_slice(&bytes[..NONCE_LEN]);
        self.aead
            .open_in_place(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(aad),
                &mut bytes[NONCE_LEN..],
            )
            .ok()
            .map(|plain| plain.to_vec())
    }
}

/// A frame in mail is base64 text, not an array of numbers.
pub(crate) mod frame_text {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(frame: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(frame))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(deserializer)?;
        STANDARD.decode(text).map_err(serde::de::Error::custom)
    }
}

/// A guatiao value in its wire form that may hold what a person typed: its `Debug` says how long it is alone.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Sealed(#[serde(with = "frame_text")] Vec<u8>);

impl Sealed {
    pub(crate) fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl std::fmt::Debug for Sealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{} bytes]", self.0.len())
    }
}

/// What a gateway mails another. One tagged enum the gateway owns: a phase that moves more state
/// through mail adds its variants here; the cases of this crate use two more of their own. The
/// whole body is sealed under the relay key when it is sent, and its kind is left in the
/// clear beside it so a taker can pick the kinds it knows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum MailBody {
    /// A terminal input a person typed at a Run, for the Station that holds it: mailed to
    /// `station:<id>`, or to `station:` when no Station is known to hold the Run.
    AgentInput {
        /// The Operation that owns the Mission.
        operation: String,
        /// The Mission.
        mission: String,
        /// The Run the input is for.
        run: String,
        /// The guatiao channel frame, as the viewer sent it.
        #[serde(with = "frame_text")]
        frame: Vec<u8>,
    },
    /// A live read of an Operation's trackers, for the Headquarters Station: mailed to the post
    /// `source-reads:`.
    SourceRead {
        /// What to read.
        read: ai6::SourceRead,
    },
    /// What the Headquarters Station found, for the gateway that asked.
    SourceReadAnswer {
        /// What it found, or why it could not read.
        answer: ai6::SourceReadAnswer,
    },
    /// A request for an MCP server's tools, for the Station asked or any Station: mailed to
    /// `mcp-tools:<station>` or to `mcp-tools:`.
    McpTools {
        /// The server and the Station asked.
        request: ai6::McpToolsRequest,
    },
    /// A Station's listing of a server's tools, for the gateway that asked.
    McpToolsAnswer {
        /// What the Station found.
        answer: ai6::McpToolsAnswer,
    },
    /// An operator's pairing request for a Station: mailed to `pairing:<station>`. Its action
    /// holds invitation secrets and PINs, which are in the Registry only inside the sealed body.
    Pairing {
        /// What the person asked of the Station.
        request: ai6::PairingRequest,
    },
    /// A Station's answer to a pairing request, for the gateway that asked.
    PairingAnswer {
        /// The answer, which may hold an invitation secret or a PIN.
        answer: ai6::PairingAnswer,
    },
    /// A gateway that shows a Run asks the gateways that ingest its frames to offer what they
    /// hold of them: mailed to `gateway:<instance>`.
    RunWanted {
        /// The Run whose frames are wanted.
        run: String,
    },
    /// What a gateway holds of a Run's frames, for the gateway that asked.
    RunHave {
        /// The Run.
        run: String,
        /// The highest sequence number it holds; 0 when none.
        last: u64,
    },
    /// A note a case sends.
    #[cfg(test)]
    Probe {
        /// What the note says.
        note: String,
    },
    /// What answers a [`Probe`](Self::Probe).
    #[cfg(test)]
    Echo {
        /// What the note said.
        note: String,
    },
    /// A person's repair of a Station's host, for the Headquarters Station: mailed to
    /// `host:<headquarters>`. It names the target Station; the gateway never reaches it.
    Host {
        /// What the person asked.
        request: ai6::station::node::host::HostRequest,
    },
    /// The Headquarters Station's answer to a host request, for the gateway that asked.
    HostAnswer {
        /// What came of it.
        answer: ai6::station::node::host::HostAnswer,
    },
    /// A person's attach request for a Station's Run: mailed to `hub:<id>`.
    HubCommand {
        /// The command for the Station's hub.
        command: ai6::directorates::section_00::hub::HubCommand,
    },
    /// The login of an account is another than it was, for a Station that holds it: mailed to `accounts:<id>`.
    LoginMoved {
        /// The account.
        account: ai6::AccountRef,
    },
    /// A sign-in to an account a person started, for the Station that runs it: mailed to `accounts:<id>`.
    SignInStart {
        /// The sign-in.
        id: String,
        /// The `ai6::wire::sign_in::SignInOrder`, which may hold what a person typed.
        order: Sealed,
    },
    /// What the person said to a sign-in under way: mailed to `accounts:<id>`.
    SignInWord {
        /// The sign-in.
        id: String,
        /// The `ai6::wire::sign_in::SignInWord`, which may hold a code, a password or a key.
        word: Sealed,
    },
}

impl MailBody {
    /// The kinds of mail this gateway knows; mail of any other kind stays in the post for a gateway
    /// that does.
    ///
    /// A taker of a post that holds several kinds names the ones it reads, never this list: the
    /// whole list would take what another taker of the post is there for.
    #[cfg(test)]
    pub const KINDS: &'static [&'static str] = &[
        "agent_input",
        "source_read",
        "source_read_answer",
        "mcp_tools",
        "mcp_tools_answer",
        "pairing",
        "pairing_answer",
        "host",
        "host_answer",
        "run_wanted",
        "run_have",
        "hub_command",
        "login_moved",
        "sign_in_start",
        "sign_in_word",
        "probe",
        "echo",
    ];
    /// The kinds of mail this gateway knows; mail of any other kind stays in the post for a gateway
    /// that does.
    ///
    /// A taker of a post that holds several kinds names the ones it reads, never this list: the
    /// whole list would take what another taker of the post is there for.
    #[cfg(not(test))]
    pub const KINDS: &'static [&'static str] = &[
        "agent_input",
        "source_read",
        "source_read_answer",
        "mcp_tools",
        "mcp_tools_answer",
        "pairing",
        "pairing_answer",
        "host",
        "host_answer",
        "run_wanted",
        "run_have",
        "hub_command",
        "login_moved",
        "sign_in_start",
        "sign_in_word",
    ];

    /// The word the mail is filed under.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match *self {
            Self::AgentInput { .. } => "agent_input",
            Self::SourceRead { .. } => "source_read",
            Self::SourceReadAnswer { .. } => "source_read_answer",
            Self::McpTools { .. } => "mcp_tools",
            Self::McpToolsAnswer { .. } => "mcp_tools_answer",
            Self::Pairing { .. } => "pairing",
            Self::PairingAnswer { .. } => "pairing_answer",
            Self::Host { .. } => "host",
            Self::HostAnswer { .. } => "host_answer",
            Self::RunWanted { .. } => "run_wanted",
            Self::RunHave { .. } => "run_have",
            Self::HubCommand { .. } => "hub_command",
            Self::LoginMoved { .. } => "login_moved",
            Self::SignInStart { .. } => "sign_in_start",
            Self::SignInWord { .. } => "sign_in_word",
            #[cfg(test)]
            Self::Probe { .. } => "probe",
            #[cfg(test)]
            Self::Echo { .. } => "echo",
        }
    }
}

/// A piece of mail taken from an addressee's post.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Delivered {
    /// The mail's identity.
    pub id: String,
    /// What it says.
    pub body: MailBody,
}

impl Delivered {
    /// Where an answer to this mail goes: [`Relay::ask`] takes its answer from there.
    #[must_use]
    pub fn reply_to(&self) -> String {
        answer_address(&self.id)
    }
}

fn answer_address(id: &str) -> String {
    format!("answer:{id}")
}

/// Takes a request back out of the post when the caller that sent it stops waiting (its time ran
/// out, or it was dropped), so no taker is handed what nobody waits for.
struct Withdraw {
    relay: Arc<Relay>,
    id: String,
    armed: bool,
}

impl Drop for Withdraw {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (relay, id) = (Arc::clone(&self.relay), std::mem::take(&mut self.id));
        // A failure leaves the request to expire with its mail.
        drop(runtime.spawn_blocking(move || {
            relay.stats.write();
            let _ = relay.registry.mail_take(&id);
        }));
    }
}

/// How many requests a gateway has sent and is still waiting for the answers of: held in memory by
/// this process, so its bound is per gateway.
#[derive(Debug, Default)]
pub(crate) struct Waiting(AtomicU64);

/// One place among a gateway's waiting requests, given back when dropped.
#[derive(Debug)]
pub(crate) struct WaitingSlot<'a>(&'a AtomicU64);

impl Waiting {
    /// A place for one more request, or `None` when `most` are already waiting.
    pub(crate) fn admit(&self, most: ai6::Limit) -> Option<WaitingSlot<'_>> {
        let mut seen = self.0.load(Ordering::Acquire);
        loop {
            if !most.allows(seen.saturating_add(1)) {
                return None;
            }
            match self
                .0
                .compare_exchange(seen, seen + 1, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return Some(WaitingSlot(&self.0)),
                Err(now) => seen = now,
            }
        }
    }
}

impl Drop for WaitingSlot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// What a gateway says of itself in the Registry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Presence {
    /// The gateway process: new at each start.
    pub instance: String,
    /// When it started, in Unix seconds.
    pub started_at: f64,
    /// When it last said it was up.
    pub seen: f64,
    /// The origin people reach it at.
    pub public_origin: String,
    /// A short name of its relay key (see [`RelayKey::fingerprint`]), absent without one: gateways
    /// that show different ones cannot read each other's mail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_fingerprint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WatchDoc {
    instance: String,
    stream: String,
    /// When the watch stops holding, in Unix seconds; 0 once it ended.
    expires: f64,
}

/// What `GET /v1/user/gateways` answers.
#[derive(Debug, Serialize)]
pub(crate) struct Gateways {
    gateways: Vec<GatewayEntry>,
}

#[derive(Debug, Serialize)]
struct GatewayEntry {
    #[serde(flatten)]
    presence: Presence,
    /// Whether this is the gateway that answered.
    this: bool,
}

/// How much the poller has asked of the Registry, for a test and an operator to see that the load
/// does not follow the traffic.
#[derive(Debug, Default)]
pub struct RelayStats {
    reads: AtomicU64,
    writes: AtomicU64,
    refused: AtomicU64,
    frames_reads: AtomicU64,
    expired: AtomicU64,
}

impl RelayStats {
    /// The reads the relay has made.
    pub fn reads(&self) -> u64 {
        self.reads.load(Ordering::Relaxed)
    }

    /// The writes the relay has made.
    pub fn writes(&self) -> u64 {
        self.writes.load(Ordering::Relaxed)
    }

    /// The pieces of mail and frames the relay refused: not sealed for what they were found as,
    /// delivered before, or of no body it knows.
    pub fn refused(&self) -> u64 {
        self.refused.load(Ordering::Relaxed)
    }

    /// The reads of frames the relay has made: one per poll however many streams are shown, and one
    /// of its own for a guard new to a stream.
    pub fn frames_reads(&self) -> u64 {
        self.frames_reads.load(Ordering::Relaxed)
    }

    /// The pieces of mail taken after they had expired, and dropped: input nobody was there to take
    /// in time.
    pub fn expired(&self) -> u64 {
        self.expired.load(Ordering::Relaxed)
    }

    fn frames_read(&self) {
        self.frames_reads.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn read(&self) {
        self.reads.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn write(&self) {
        self.writes.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

/// How many frames a watcher may fall behind before it misses one: `[relay] frames_rows`, within
/// what a write of it accepts. The buffer is made whole when a watch starts, so a larger number an
/// earlier build stored would take its memory for every stream watched; `frames_rows_notice` says
/// what is used instead.
fn watch_slots(frames_rows: u64) -> usize {
    use ai6::directorates::m::unex_limits::{FRAMES_ROWS_LEAST, FRAMES_ROWS_MOST};
    usize::try_from(frames_rows.clamp(FRAMES_ROWS_LEAST, FRAMES_ROWS_MOST)).unwrap_or(usize::MAX)
}

/// What a person is told when the `[relay] frames_rows` in force is one a write would refuse, so
/// an earlier build stored it: what it still does, and what a watcher's buffer holds instead.
#[must_use]
pub fn frames_rows_notice(frames_rows: u64) -> Option<String> {
    use ai6::directorates::m::unex_limits::{FRAMES_ROWS_LEAST, FRAMES_ROWS_MOST};
    (!(FRAMES_ROWS_LEAST..=FRAMES_ROWS_MOST).contains(&frames_rows)).then(|| {
        format!(
            "unex.relay.frames_rows is {frames_rows}, stored by an earlier build: the Registry \
             keeps that many frames of a stream, a watcher's buffer holds {}, and a write of \
             another number takes {FRAMES_ROWS_LEAST} to {FRAMES_ROWS_MOST}",
            watch_slots(frames_rows)
        )
    })
}

fn stream_digest(stream: &str) -> String {
    data_encoding::HEXLOWER.encode(&Sha256::digest(stream.as_bytes()))
}

/// A typed copy of a family of documents: what the poller has read of it.
pub struct Mirror<T> {
    inner: Arc<MirrorInner<T>>,
}

impl<T> std::fmt::Debug for Mirror<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Mirror")
            .field("family", &self.inner.family)
            .finish_non_exhaustive()
    }
}

impl<T> Clone for Mirror<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

enum MirrorPoll {
    Scheduled,
    Newer(fn(&ai6::RelayHeads) -> u64),
    OnDemand,
}

struct MirrorInner<T> {
    family: String,
    /// How often this copy asks; the relay's `poll` when `None`.
    every: Option<Duration>,
    /// Whether it asks as often as gateways say they are up, instead of as often as `poll`.
    paced_by_presence: bool,
    /// How this copy refreshes between full reads.
    poll: MirrorPoll,
    /// The key the family's documents are sealed under, when they are: a document that does not
    /// open under it (written without the key, or lifted from another place) is no document.
    sealed: Option<Arc<OnceLock<RelayKey>>>,
    poll_lock: Mutex<()>,
    map: Mutex<BTreeMap<String, T>>,
    cursor: AtomicU64,
    resyncs: AtomicU64,
    ready: AtomicBool,
    due: Mutex<Option<Instant>>,
}

impl<T> Mirror<T> {
    /// The delta cursor and the number of full reads. A full read can detect deletions
    /// even when the delta cursor has stayed the same.
    pub(crate) fn version(&self) -> (u64, u64) {
        (
            self.inner.cursor.load(Ordering::SeqCst),
            self.inner.resyncs.load(Ordering::SeqCst),
        )
    }

    /// What `look` makes of the document under `key`, without a copy of it.
    pub(crate) fn peek<R>(&self, key: &str, look: impl FnOnce(&T) -> R) -> Option<R> {
        locked(&self.inner.map).get(key).map(look)
    }

    /// Shows every document, by key, to `look`, without a copy of any.
    pub(crate) fn visit(&self, mut look: impl FnMut(&str, &T)) {
        for (key, value) in &*locked(&self.inner.map) {
            look(key, value);
        }
    }
}

impl<T: Clone> Mirror<T> {
    /// The document under `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<T> {
        locked(&self.inner.map).get(key).cloned()
    }

    /// Every document, by key.
    #[must_use]
    pub fn entries(&self) -> Vec<(String, T)> {
        locked(&self.inner.map)
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    }

    /// Whether the Registry has answered at least once.
    #[must_use]
    pub fn ready(&self) -> bool {
        self.inner.ready.load(Ordering::SeqCst)
    }
}

impl<T: serde::de::DeserializeOwned + Send + Sync + 'static> Mirror<T> {
    /// Pulls any changes newer than this mirror's cursor from the Registry.
    pub(crate) fn sync(&self, relay: &Relay) -> io::Result<()> {
        let _guard = locked(&self.inner.poll_lock);
        let page = usize::try_from(relay.limits().relay.mail_page).unwrap_or(usize::MAX);
        loop {
            relay.stats.read();
            if !self.inner.poll_locked(relay.registry.as_ref(), page)? {
                return Ok(());
            }
        }
    }

    /// Replaces this copy with what the Registry holds, so a document removed there is gone here.
    pub(crate) fn reread(&self, relay: &Relay) -> io::Result<()> {
        relay.stats.read();
        self.inner.resync(relay.registry.as_ref())
    }
}

/// What the poller does to a mirror, whatever it holds.
pub(crate) trait Driver: Send + Sync {
    fn every(&self, limits: &UnexRelayLimits) -> Duration;
    fn due(&self) -> &Mutex<Option<Instant>>;
    /// Reads what is newer than the cursor; true when a full page came back.
    fn poll(&self, registry: &dyn RegistryBackend, page: usize) -> io::Result<bool>;
    /// Whether the Registry may hold something newer than the cursor, by what it said of its newest
    /// revisions (`None`: it did not say, so look).
    fn wants(&self, heads: Option<&ai6::RelayHeads>) -> bool {
        let _ = heads;
        true
    }
    /// Replaces the copy with every document the family holds.
    fn resync(&self, registry: &dyn RegistryBackend) -> io::Result<()>;
}

impl<T> MirrorInner<T> {
    /// What a document says, opened when the family is sealed; `None` for one that does not open.
    fn plain(&self, key: &str, text: String) -> Option<String> {
        let Some(sealed) = &self.sealed else {
            return Some(text);
        };
        let opened = sealed.get()?.open(&doc_aad(&self.family, key), &text)?;
        String::from_utf8(opened).ok()
    }
}

impl<T: serde::de::DeserializeOwned + Send + Sync + 'static> Driver for MirrorInner<T> {
    fn every(&self, limits: &UnexRelayLimits) -> Duration {
        match self.every {
            Some(every) => every,
            None if self.paced_by_presence => limits.presence_every.0,
            None => limits.poll.0,
        }
    }

    fn due(&self) -> &Mutex<Option<Instant>> {
        &self.due
    }

    fn poll(&self, registry: &dyn RegistryBackend, page: usize) -> io::Result<bool> {
        let _guard = locked(&self.poll_lock);
        self.poll_locked(registry, page)
    }

    fn wants(&self, heads: Option<&ai6::RelayHeads>) -> bool {
        match (&self.poll, heads) {
            (MirrorPoll::OnDemand, _) => false,
            (MirrorPoll::Newer(head), Some(heads)) => {
                head(heads) > self.cursor.load(Ordering::SeqCst)
                    || !self.ready.load(Ordering::SeqCst)
            }
            _ => true,
        }
    }

    fn resync(&self, registry: &dyn RegistryBackend) -> io::Result<()> {
        let _guard = locked(&self.poll_lock);
        if self.sealed.as_ref().is_some_and(|key| key.get().is_none()) {
            return Ok(());
        }
        let documents = registry.factor_documents(&self.family)?;
        let mut map = locked(&self.map);
        map.clear();
        for (key, text) in documents {
            let Some(text) = self.plain(&key, text) else {
                continue;
            };
            if let Ok(value) = serde_json::from_str::<T>(&text) {
                map.insert(key, value);
            }
        }
        self.resyncs.fetch_add(1, Ordering::SeqCst);
        self.ready.store(true, Ordering::SeqCst);
        Ok(())
    }
}

impl<T: serde::de::DeserializeOwned> MirrorInner<T> {
    fn poll_locked(&self, registry: &dyn RegistryBackend, page: usize) -> io::Result<bool> {
        if self.sealed.as_ref().is_some_and(|key| key.get().is_none()) {
            return Ok(false);
        }
        let rows = registry.factor_since(&self.family, self.cursor.load(Ordering::SeqCst), page)?;
        let full = rows.len() >= page;
        let mut map = locked(&self.map);
        for (key, text, revision) in rows {
            let text = self.plain(&key, text);
            match text
                .as_deref()
                .ok_or(())
                .and_then(|text| serde_json::from_str::<T>(text).map_err(|_| ()))
            {
                Ok(value) => {
                    map.insert(key, value);
                }
                // A document that is not one of this type is no entry.
                Err(_) => {
                    map.remove(&key);
                }
            }
            self.cursor.fetch_max(revision, Ordering::SeqCst);
        }
        self.ready.store(true, Ordering::SeqCst);
        Ok(full)
    }
}

/// What one flush writes: the stream, its frames, and the highest sequence number written before.
type Flush = (String, Vec<(u64, Vec<u8>)>, u64);

/// One guard's share of a watched stream.
struct Subscriber {
    id: u64,
    frames: FrameSender,
    /// The guard has not been given what the Registry keeps of the stream yet.
    needs_history: bool,
    /// Rows of revision up to this one were given to it by that catch-up.
    after: u64,
    /// The last Registry row sequence number delivered to this subscriber.
    last_seq: u64,
}

enum FrameSender {
    Run(broadcast::Sender<FrameRow>),
    Attach(crate::run_attach::shared::FrameSender),
}

/// A stream this gateway shows that another ingests.
#[derive(Default)]
struct Watched {
    attach: Option<crate::run_attach::shared::Route>,
    subscribers: Vec<Subscriber>,
    /// When the watch document was last written; `None` until it is.
    renewed: Option<Instant>,
}

/// A stream this gateway ingests and keeps the latest of, to write when another gateway shows it.
struct Published {
    ring: VecDeque<(u64, Vec<u8>)>,
    bytes: usize,
    /// The highest sequence number written to the Registry; 0 when none was.
    flushed: u64,
    /// The gateways that were watching at the last write.
    known: HashSet<String>,
    /// When a frame was last offered; a stream nothing is offered to for long is forgotten.
    last: Instant,
}

impl Published {
    fn new() -> Self {
        Self {
            ring: VecDeque::new(),
            bytes: 0,
            flushed: 0,
            known: HashSet::new(),
            last: Instant::now(),
        }
    }
}

#[derive(Default)]
struct Frames {
    watched: HashMap<String, Watched>,
    published: HashMap<String, Published>,
    /// Who watches each stream, and until when, as the Registry last said.
    watchers: HashMap<String, HashMap<String, f64>>,
    /// What the watch documents were last read up to.
    cursor: u64,
    /// What the one read of every watched stream's frames was last read up to.
    read_cursor: u64,
    /// The next guard's number.
    next_guard: u64,
    /// Until when a gateway that published something keeps looking at the watch documents.
    looking_until: Option<Instant>,
}

/// What is known of whether this gateway's key is the one the others hold.
#[derive(Debug, Clone, PartialEq, Eq)]
enum KeyState {
    Unchecked,
    Verified,
    /// The key opens nothing the check document holds; the fingerprint is the key's.
    Mismatch(String),
}

/// When each kind of work is next due.
#[derive(Default)]
struct Schedule {
    mail: Option<Instant>,
    presence: Option<Instant>,
    resync: Option<Instant>,
    watch: Option<Instant>,
    flush: Option<Instant>,
}

/// Wakes the poller before its sleep ends.
#[derive(Default)]
struct Kick {
    flag: Mutex<bool>,
    wake: Condvar,
}

impl Kick {
    fn kick(&self) {
        *locked(&self.flag) = true;
        self.wake.notify_all();
    }

    fn sleep(&self, wait: Duration) {
        let mut flag = locked(&self.flag);
        if !*flag {
            flag = self
                .wake
                .wait_timeout(flag, wait)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        *flag = false;
    }
}

/// One gateway's end of the relay: send and take mail, watch and publish frames, mirror families.
pub struct Relay {
    instance: String,
    started_at: f64,
    registry: Arc<dyn RegistryBackend>,
    config: Arc<GatewayConfig>,
    key: Arc<OnceLock<RelayKey>>,
    /// Whether the key was found to be the one the other gateways hold.
    key_state: Mutex<KeyState>,
    /// Why the poller did not start, when it did not.
    failed: OnceLock<String>,
    /// What the mail was last read up to.
    cursor: AtomicU64,
    /// The local takers of each addressee.
    takers: Mutex<HashMap<String, Arc<Notify>>>,
    drivers: Mutex<Vec<Arc<dyn Driver>>>,
    /// The newest revisions the Registry said it held at the last look, when it said.
    heads: Mutex<Option<ai6::RelayHeads>>,
    presence: Mirror<Presence>,
    frames: Mutex<Frames>,
    watch_lock: Mutex<()>,
    read_frames_lock: Mutex<()>,
    kick: Arc<Kick>,
    stats: RelayStats,
    said_at: Mutex<Option<Instant>>,
    refused_at: Mutex<Option<Instant>>,
    #[cfg(test)]
    pub(crate) pause_lease_take: Mutex<Option<PauseLeaseTake>>,
    /// Stops the poller reading presence, for a test of a gateway that has just started.
    #[cfg(test)]
    presence_frozen: AtomicBool,
    /// Stops this gateway saying it is up, for a test of one that stopped.
    #[cfg(test)]
    presence_silent: AtomicBool,
    /// Makes every document change fail as an unwritable Registry would, for a test.
    #[cfg(test)]
    pub(crate) writes_fail: AtomicBool,
    /// Makes every document read fail as an unreadable Registry would, for a test.
    #[cfg(test)]
    pub(crate) reads_fail: AtomicBool,
    /// Makes every document change take this long before it starts, as a Registry that hangs would.
    #[cfg(test)]
    pub(crate) writes_stall: Mutex<Duration>,
    /// Seconds this gateway's wall clock is made to run ahead (negative: behind), for a test.
    #[cfg(test)]
    pub(crate) clock_skew: Mutex<f64>,
}

#[cfg(test)]
pub(crate) struct PauseLeaseTake {
    pub(crate) entered: Arc<Notify>,
    pub(crate) resume: tokio::sync::oneshot::Receiver<()>,
    pub(crate) finished: Arc<Notify>,
}

impl std::fmt::Debug for Relay {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Relay")
            .field("instance", &self.instance)
            .finish_non_exhaustive()
    }
}

pub(crate) enum RemoteDelivery {
    Taken,
    Missing,
    Expired,
}

impl Relay {
    /// Starts the relay of a gateway over `registry` and the poller that serves it, which ends
    /// when the last handle to the relay is dropped.
    pub(crate) fn start(
        registry: Arc<dyn RegistryBackend>,
        config: Arc<GatewayConfig>,
    ) -> Arc<Self> {
        let presence = Mirror {
            inner: Arc::new(MirrorInner {
                family: PRESENCE_FAMILY.to_owned(),
                every: None,
                paced_by_presence: true,
                poll_lock: Mutex::default(),
                poll: MirrorPoll::Scheduled,
                sealed: None,
                map: Mutex::default(),
                cursor: AtomicU64::new(0),
                resyncs: AtomicU64::new(0),
                ready: AtomicBool::new(false),
                due: Mutex::new(None),
            }),
        };
        let relay = Arc::new(Self {
            instance: uuid::Uuid::new_v4().to_string(),
            started_at: unix_now(),
            registry,
            config,
            key: Arc::default(),
            key_state: Mutex::new(KeyState::Unchecked),
            failed: OnceLock::new(),
            cursor: AtomicU64::new(0),
            takers: Mutex::default(),
            drivers: Mutex::default(),
            heads: Mutex::new(None),
            presence,
            frames: Mutex::default(),
            watch_lock: Mutex::default(),
            read_frames_lock: Mutex::default(),
            kick: Arc::default(),
            stats: RelayStats::default(),
            said_at: Mutex::new(None),
            refused_at: Mutex::new(None),
            #[cfg(test)]
            pause_lease_take: Mutex::new(None),
            #[cfg(test)]
            presence_frozen: AtomicBool::new(false),
            #[cfg(test)]
            presence_silent: AtomicBool::new(false),
            #[cfg(test)]
            writes_fail: AtomicBool::new(false),
            #[cfg(test)]
            reads_fail: AtomicBool::new(false),
            #[cfg(test)]
            writes_stall: Mutex::new(Duration::ZERO),
            #[cfg(test)]
            clock_skew: Mutex::new(0.0),
        });
        locked(&relay.drivers).push(relay.presence.inner.clone());
        let weak = Arc::downgrade(&relay);
        if let Err(error) = std::thread::Builder::new()
            .name("gateway-relay".to_owned())
            .spawn(move || poll_forever(&weak))
        {
            tracing::error!("the gateway relay cannot start its poller: {error}");
            let _ = relay.failed.set(error.to_string());
        }
        relay
    }

    /// How many other gateways this one believes watch `stream` now.
    #[cfg(test)]
    pub(crate) fn watchers_of(&self, stream: &str) -> usize {
        let now = unix_now();
        locked(&self.frames)
            .watchers
            .get(stream)
            .map_or(0, |holders| {
                holders.values().filter(|expires| **expires > now).count()
            })
    }

    /// How many streams this gateway holds frames of to offer.
    #[cfg(test)]
    pub(crate) fn offered_streams(&self) -> usize {
        locked(&self.frames).published.len()
    }

    /// This gateway process.
    #[must_use]
    pub fn instance(&self) -> &str {
        &self.instance
    }

    /// What the relay has asked of the Registry so far.
    #[must_use]
    pub fn stats(&self) -> &RelayStats {
        &self.stats
    }

    /// Sets the key mail is sealed with; the first one set is the one kept.
    pub(crate) fn set_key(&self, key: RelayKey) {
        let _ = self.key.set(key);
    }

    pub(crate) fn limits(&self) -> Arc<ai6::UnexLimits> {
        self.config.unex()
    }

    /// The key to seal with, or why there is none.
    ///
    /// The key is checked against the Registry the first time it is asked for (one read, and one
    /// write for the first gateway of a Registry), which a caller on an async runtime must not do on
    /// its own thread: see [`ready`](Self::ready).
    fn sealing_key(&self) -> Result<&RelayKey, RelayError> {
        if let Some(why) = self.failed.get() {
            return Err(RelayError::Unavailable(why.clone()));
        }
        let key = self.key.get().ok_or(RelayError::NoKey)?;
        let state = locked(&self.key_state).clone();
        match state {
            KeyState::Verified => Ok(key),
            KeyState::Mismatch(fingerprint) => Err(RelayError::KeyMismatch(fingerprint)),
            KeyState::Unchecked => {
                self.check_key()?;
                Ok(key)
            }
        }
    }

    /// [`sealing_key`](Self::sealing_key) from an async caller: a check still to make runs on a
    /// blocking thread.
    pub(crate) async fn ready(self: &Arc<Self>) -> Result<(), RelayError> {
        let unchecked = *locked(&self.key_state) == KeyState::Unchecked;
        let relay = Arc::clone(self);
        if unchecked {
            tokio::task::spawn_blocking(move || relay.sealing_key().map(|_| ()))
                .await
                .map_err(|error| RelayError::Registry(io::Error::other(error)))?
        } else {
            self.sealing_key().map(|_| ())
        }
    }

    /// Compares this gateway's relay key with the one the Registry's other gateways hold, through a
    /// check document (`gateway-relay/key-check`) holding a fixed text sealed under the key, which
    /// the first gateway to look writes and no one replaces. A key that does not open it is a
    /// mismatch that no gateway can see from the other side: what this gateway seals the others
    /// drop as forged, and the reverse. A mismatched gateway keeps running and relays nothing.
    ///
    /// # Errors
    ///
    /// [`RelayError::NoKey`] without a key; [`RelayError::KeyMismatch`] for a different key;
    /// [`RelayError::Registry`] when the Registry cannot say (the check is made again).
    pub fn check_key(&self) -> Result<(), RelayError> {
        let key = self.key.get().ok_or(RelayError::NoKey)?;
        match locked(&self.key_state).clone() {
            KeyState::Verified => return Ok(()),
            KeyState::Mismatch(fingerprint) => return Err(RelayError::KeyMismatch(fingerprint)),
            KeyState::Unchecked => {}
        }
        let aad = aad("ai6 relay key check v1", &[]);
        self.stats.read();
        let mut held = self.registry.factor_get(KEY_FAMILY, KEY_CHECK)?;
        if held.is_none() {
            let sealed = key.seal(&aad, KEY_CANARY)?;
            self.stats.write();
            // Whichever gateway writes first sets it; one that lost the race reads the winner's.
            self.registry
                .factor_update(KEY_FAMILY, KEY_CHECK, &mut |existing| {
                    held = existing.map(str::to_owned);
                    Ok(if existing.is_none() {
                        FactorChange::Put(sealed.clone())
                    } else {
                        FactorChange::Keep
                    })
                })?;
        }
        let verified = held.is_none_or(|text| key.open(&aad, &text).as_deref() == Some(KEY_CANARY));
        let state = if verified {
            KeyState::Verified
        } else {
            let fingerprint = key.fingerprint();
            tracing::error!(
                "this gateway's relay key (fingerprint {fingerprint}) does not open the check document \
                 the other gateways of this Registry wrote: it relays nothing until every gateway \
                 holds the same [unex] relay_key"
            );
            KeyState::Mismatch(fingerprint)
        };
        *locked(&self.key_state) = state.clone();
        match state {
            KeyState::Mismatch(fingerprint) => Err(RelayError::KeyMismatch(fingerprint)),
            _ => Ok(()),
        }
    }

    /// What is wrong with this gateway's relay key, when it is not the one the other gateways hold:
    /// for the gateway to report (a `gateway-relay-key` degradation).
    #[must_use]
    pub fn key_fault(&self) -> Option<String> {
        match &*locked(&self.key_state) {
            KeyState::Mismatch(fingerprint) => Some(format!(
                "the relay key (fingerprint {fingerprint}) is not the one the other gateways of this \
                 Registry hold, so this gateway relays nothing"
            )),
            _ if self.key.get().is_none() && self.others_up() > 0 => Some(format!(
                "no relay key is loaded while {} other gateway(s) of this Registry are up, so the \
                 tries at login, the Station proof nonces and the Liaison claims are this gateway's \
                 alone",
                self.others_up()
            )),
            _ => None,
        }
    }

    fn notifier(&self, addressee: &str) -> Arc<Notify> {
        Arc::clone(
            locked(&self.takers)
                .entry(addressee.to_owned())
                .or_default(),
        )
    }

    fn wake(&self, addressees: impl IntoIterator<Item = impl AsRef<str>>) {
        let takers = locked(&self.takers);
        for addressee in addressees {
            if let Some(notify) = takers.get(addressee.as_ref()) {
                notify.notify_waiters();
            }
        }
    }

    /// Leaves `body` for `to` and returns the mail's identity. Takers on this gateway are woken at
    /// once; those on others within a `poll`.
    ///
    /// # Errors
    ///
    /// [`RelayError::Full`] when `to` has `[unex.relay] mail_per_addressee` pieces waiting;
    /// [`RelayError::Registry`] otherwise.
    pub async fn send(self: &Arc<Self>, to: &str, body: &MailBody) -> Result<String, RelayError> {
        let id = uuid::Uuid::new_v4().to_string();
        self.send_as(&id, to, body, usize::MAX).await?;
        Ok(id)
    }

    /// As [`send`](Self::send), with at most `most` pieces left waiting for `to` when the limit
    /// `[unex.relay] mail_per_addressee` is higher: for a post a setting of its own bounds.
    ///
    /// # Errors
    ///
    /// As [`send`](Self::send).
    pub async fn send_bounded(
        self: &Arc<Self>,
        to: &str,
        body: &MailBody,
        most: usize,
    ) -> Result<String, RelayError> {
        let id = uuid::Uuid::new_v4().to_string();
        self.send_as(&id, to, body, most).await?;
        Ok(id)
    }

    /// As [`send_bounded`](Self::send_bounded), for mail of the identity `id`, which must not be in
    /// use: a caller that keeps a record of its request keys it by the mail.
    ///
    /// # Errors
    ///
    /// As [`send`](Self::send).
    pub async fn send_as(
        self: &Arc<Self>,
        id: &str,
        to: &str,
        body: &MailBody,
        most: usize,
    ) -> Result<(), RelayError> {
        self.ready().await?;
        let key = self.sealing_key()?;
        let limits = self.limits().relay.clone();
        let bound = usize::try_from(limits.mail_per_addressee)
            .unwrap_or(usize::MAX)
            .min(most);
        let text = serde_json::to_string(body).map_err(|error| {
            RelayError::Registry(io::Error::new(io::ErrorKind::InvalidData, error))
        })?;
        let expires = unix_now() + limits.mail_ttl.0.as_secs_f64();
        let kind = body.kind();
        // The body is sealed for this mail alone: the Registry holds no word of it in the clear.
        let sealed = key.seal(&mail_aad(id, to, kind, expires), text.as_bytes())?;
        let mail = GatewayMail::new(id, to, kind, sealed, expires);
        let relay = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            relay.stats.write();
            relay
                .registry
                .mail_put(&mail, u64::try_from(bound).unwrap_or(u64::MAX))
        })
        .await
        .map_err(|error| RelayError::Registry(io::Error::other(error)))??;
        self.wake([to]);
        Ok(())
    }

    /// Takes the oldest piece of one of `kinds` in `to`'s post, waiting up to `wait` for some to
    /// come. Of any number of takers on any number of gateways, each piece goes to exactly one. A
    /// taker names the kinds it reads: mail of any other kind stays where it is, for the taker that
    /// reads it.
    ///
    /// # Errors
    ///
    /// [`RelayError::NoKey`] without a relay key; [`RelayError::Registry`] when the Registry does not
    /// answer.
    pub async fn take(
        self: &Arc<Self>,
        to: &str,
        kinds: &[&str],
        wait: Duration,
    ) -> Result<Option<Delivered>, RelayError> {
        self.take_any(&[to], kinds, wait).await
    }

    /// As [`take`](Self::take) for several posts: the oldest piece of one of `kinds` in the first of
    /// `to` that has any, so the posts are served in the order they
    /// are named and each in revision order. Mail of any other kind stays where it is, for a taker
    /// that reads it.
    ///
    /// # Errors
    ///
    /// As [`take`](Self::take).
    pub async fn take_any(
        self: &Arc<Self>,
        to: &[&str],
        kinds: &[&str],
        wait: Duration,
    ) -> Result<Option<Delivered>, RelayError> {
        self.ready().await?;
        let deadline = tokio::time::Instant::now() + wait;
        let notifiers: Vec<Arc<Notify>> = to
            .iter()
            .map(|addressee| self.notifier(addressee))
            .collect();
        loop {
            // Listening starts before the posts are looked at, so mail that comes between is not
            // missed.
            let mut waiting: Vec<_> = notifiers
                .iter()
                .map(|notify| Box::pin(notify.notified()))
                .collect();
            for notified in &mut waiting {
                notified.as_mut().enable();
            }
            for addressee in to {
                if let Some(delivered) = self.take_now(addressee, kinds).await? {
                    return Ok(Some(delivered));
                }
            }
            let woken = std::future::poll_fn(|context| {
                for notified in &mut waiting {
                    if std::future::Future::poll(notified.as_mut(), context).is_ready() {
                        return std::task::Poll::Ready(());
                    }
                }
                std::task::Poll::Pending
            });
            if tokio::time::timeout_at(deadline, woken).await.is_err() {
                return Ok(None);
            }
        }
    }

    /// The oldest mail in the post now, if any is fit to deliver.
    async fn take_now(
        self: &Arc<Self>,
        to: &str,
        kinds: &[&str],
    ) -> Result<Option<Delivered>, RelayError> {
        let (relay, addressee) = (Arc::clone(self), to.to_owned());
        let kinds: Vec<String> = kinds.iter().map(|kind| (*kind).to_owned()).collect();
        tokio::task::spawn_blocking(move || {
            let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
            relay.take_one(&addressee, &kinds)
        })
        .await
        .map_err(|error| RelayError::Registry(io::Error::other(error)))?
    }

    /// Takes mail until one piece is fit to deliver. What is not is dropped, and said (a few times a
    /// minute): mail that expired, that was not sealed under this key for this very mail (written
    /// by whoever has the Registry but not the key, or lifted from another mail), that was taken
    /// before (put back), or that no known body reads as. What is behind it is still in order.
    fn take_one(&self, to: &str, kinds: &[&str]) -> Result<Option<Delivered>, RelayError> {
        let key = self.sealing_key()?;
        loop {
            self.stats.read();
            let Some(mail) = self.registry.mail_take_next(to, kinds)? else {
                return Ok(None);
            };
            if mail.expires < unix_now() {
                // Taken for good, and never delivered: the mail waited past its expiry.
                self.stats.expired.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let aad = mail_aad(&mail.mail_id, &mail.addressee, &mail.kind, mail.expires);
            let Some(plain) = key.open(&aad, &mail.body) else {
                self.refuse(&format!(
                    "mail {} to {to} does not open under this gateway's relay key",
                    mail.mail_id
                ));
                continue;
            };
            let Ok(body) = serde_json::from_slice::<MailBody>(&plain) else {
                self.refuse(&format!(
                    "mail {} to {to} is not a body this gateway knows",
                    mail.mail_id
                ));
                continue;
            };
            if body.kind() != mail.kind {
                self.refuse(&format!(
                    "mail {} to {to} says another kind than it holds",
                    mail.mail_id
                ));
                continue;
            }
            if !self.first_delivery(&mail) {
                self.refuse(&format!(
                    "mail {} to {to} was delivered before",
                    mail.mail_id
                ));
                continue;
            }
            return Ok(Some(Delivered {
                id: mail.mail_id,
                body,
            }));
        }
    }

    /// Records that `mail` was delivered, for as long as it could still be put back and opened; false
    /// when it already was. The record is in the Registry, so a replay at another gateway is seen.
    fn first_delivery(&self, mail: &GatewayMail) -> bool {
        let mut first = false;
        self.stats.write();
        let result = self
            .registry
            .factor_update(TAKEN_FAMILY, &mail.mail_id, &mut |held| {
                first = held.is_none();
                Ok(if first {
                    FactorChange::Put(mail.expires.to_string())
                } else {
                    FactorChange::Keep
                })
            });
        // With the Registry unable to say, the mail is not delivered: nothing is done twice.
        result.is_ok() && first
    }

    /// Counts what was refused and says so, at most every `[relay] failure_log_interval`.
    fn refuse(&self, what: &str) {
        self.stats.refused.fetch_add(1, Ordering::Relaxed);
        let every = self.limits().relay.failure_log_interval.0;
        let mut said = locked(&self.refused_at);
        if said.is_none_or(|at| at.elapsed() >= every) {
            *said = Some(Instant::now());
            tracing::warn!("the gateway relay refused: {what}");
        }
    }

    /// Mails `body` to `to` and waits up to `wait` for the answer its taker sends to
    /// [`Delivered::reply_to`].
    ///
    /// # Errors
    ///
    /// As [`send`](Self::send) and [`take`](Self::take); [`RelayError::Timeout`] when nobody answers
    /// in time.
    pub async fn ask(
        self: &Arc<Self>,
        to: &str,
        body: &MailBody,
        wait: Duration,
    ) -> Result<MailBody, RelayError> {
        let id = uuid::Uuid::new_v4().to_string();
        self.ask_as(&id, to, body, usize::MAX, MailBody::KINDS, wait)
            .await
    }

    /// As [`ask`](Self::ask) for mail of the identity `id` (so a caller that keeps a record of its
    /// request can key it by the mail), with at most `most` pieces left waiting for `to` when the
    /// limit `[unex.relay] mail_per_addressee` is higher, and an answer of one of `answers`. A
    /// request nobody took when the wait ends, or when the caller gives up, is taken back out of
    /// the post, so no Station is handed what nobody waits for.
    ///
    /// # Errors
    ///
    /// As [`ask`](Self::ask).
    pub async fn ask_as(
        self: &Arc<Self>,
        id: &str,
        to: &str,
        body: &MailBody,
        most: usize,
        answers: &[&str],
        wait: Duration,
    ) -> Result<MailBody, RelayError> {
        self.send_as(id, to, body, most).await?;
        let mut withdraw = Withdraw {
            relay: Arc::clone(self),
            id: id.to_owned(),
            armed: true,
        };
        let answered = self
            .wait_answer(id, answers, wait)
            .await?
            .ok_or(RelayError::Timeout)?;
        // An answer means the request was taken: there is nothing to take back.
        withdraw.armed = false;
        Ok(answered)
    }

    /// Takes the answer of one of `answers` that was sent to the mail `id`, waiting up to `wait` for
    /// it; `None` when none came. For a caller that sent its request with
    /// [`send_as`](Self::send_as) and keeps a record of it beside the wait.
    ///
    /// # Errors
    ///
    /// As [`take`](Self::take).
    pub async fn wait_answer(
        self: &Arc<Self>,
        id: &str,
        answers: &[&str],
        wait: Duration,
    ) -> Result<Option<MailBody>, RelayError> {
        Ok(self
            .take(&answer_address(id), answers, wait)
            .await?
            .map(|delivered| delivered.body))
    }

    /// Sends `body` as the answer to the mail `id`, to whoever [`ask_as`](Self::ask_as)s for it:
    /// at this gateway or another.
    ///
    /// # Errors
    ///
    /// As [`send`](Self::send).
    pub async fn answer(self: &Arc<Self>, id: &str, body: &MailBody) -> Result<(), RelayError> {
        self.send(&answer_address(id), body).await.map(|_| ())
    }

    /// Takes the mail `id` back out of its post when nobody took it, and says whether it did.
    ///
    /// # Errors
    ///
    /// [`RelayError::Registry`] when the Registry does not answer.
    pub async fn withdraw(self: &Arc<Self>, id: &str) -> Result<bool, RelayError> {
        let (relay, id) = (Arc::clone(self), id.to_owned());
        tokio::task::spawn_blocking(move || {
            relay.stats.write();
            relay.registry.mail_take(&id)
        })
        .await
        .map_err(|error| RelayError::Registry(io::Error::other(error)))?
        .map(|taken| taken.is_some())
        .map_err(RelayError::from)
    }

    /// Has the poller keep `driver` current: it asks the Registry for what is new as often as the
    /// driver says, in the same pass as the mirrors.
    pub(crate) fn attach(&self, driver: Arc<dyn Driver>) {
        locked(&self.drivers).push(driver);
        self.kick.kick();
    }

    /// A typed copy of the documents of `family`, kept current by the poller: one read of what is
    /// newer per `poll` (per `every`, when given), and a full read per `resync`. A document that is
    /// not a `T` is left out.
    pub fn mirror<T>(&self, family: &str, every: Option<Duration>) -> Mirror<T>
    where
        T: serde::de::DeserializeOwned + Clone + Send + Sync + 'static,
    {
        self.mirror_by(family, every, None, false)
    }

    /// As [`mirror`](Self::mirror) for a family whose newest write the Registry reports in
    /// [`ai6::RelayHeads`] (`head` reads it): a copy that has read up to it asks nothing, so an idle
    /// family costs no read of its own.
    pub fn mirror_by<T>(
        &self,
        family: &str,
        every: Option<Duration>,
        head: Option<fn(&ai6::RelayHeads) -> u64>,
        sealed: bool,
    ) -> Mirror<T>
    where
        T: serde::de::DeserializeOwned + Clone + Send + Sync + 'static,
    {
        let poll = head.map_or(MirrorPoll::Scheduled, MirrorPoll::Newer);
        self.mirror_with_poll(family, every, poll, sealed)
    }

    /// A sealed family read on demand, with the normal periodic resync to pick up removals.
    pub(crate) fn sealed_mirror_on_demand<T>(&self, family: &str) -> Mirror<T>
    where
        T: serde::de::DeserializeOwned + Clone + Send + Sync + 'static,
    {
        self.mirror_with_poll(family, None, MirrorPoll::OnDemand, true)
    }

    fn mirror_with_poll<T>(
        &self,
        family: &str,
        every: Option<Duration>,
        poll: MirrorPoll,
        sealed: bool,
    ) -> Mirror<T>
    where
        T: serde::de::DeserializeOwned + Clone + Send + Sync + 'static,
    {
        let mirror = Mirror {
            inner: Arc::new(MirrorInner {
                family: family.to_owned(),
                every,
                paced_by_presence: false,
                poll_lock: Mutex::default(),
                poll,
                sealed: sealed.then(|| Arc::clone(&self.key)),
                map: Mutex::default(),
                cursor: AtomicU64::new(0),
                resyncs: AtomicU64::new(0),
                ready: AtomicBool::new(false),
                due: Mutex::new(None),
            }),
        };
        locked(&self.drivers).push(mirror.inner.clone());
        self.kick.kick();
        mirror
    }

    /// Whether the key was checked against the Registry and is the one the other gateways hold.
    pub(crate) fn key_verified(&self) -> bool {
        self.key.get().is_some() && matches!(&*locked(&self.key_state), KeyState::Verified)
    }

    /// The name a document of `family` for `parts` is kept under (see [`RelayKey::doc_key`]).
    ///
    /// # Errors
    ///
    /// [`RelayError::NoKey`] without a relay key.
    pub(crate) fn doc_name(&self, family: &str, parts: &[&str]) -> Result<String, RelayError> {
        Ok(self
            .key
            .get()
            .ok_or(RelayError::NoKey)?
            .doc_key(family, parts))
    }

    /// Runs `work`, which asks the Registry something, on a blocking thread for at most
    /// `[unex.relay] registry_wait`: a Registry that hangs ends in [`RelayError::Timeout`] and not in
    /// a request that never answers.
    ///
    /// # Errors
    ///
    /// What `work` returns, or [`RelayError::Timeout`], or [`RelayError::Registry`] when the thread
    /// failed.
    pub(crate) async fn within_wait<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Relay) -> Result<T, RelayError> + Send + 'static,
    ) -> Result<T, RelayError> {
        let relay = Arc::clone(self);
        let wait = self.limits().relay.registry_wait.0;
        let task = tokio::task::spawn_blocking(move || work(&relay));
        match tokio::time::timeout(wait, task).await {
            Ok(Ok(done)) => done,
            Ok(Err(error)) => Err(RelayError::Registry(io::Error::other(error))),
            Err(_) => Err(RelayError::Timeout),
        }
    }

    /// The key for what is made under `label`, taken from the relay key; `None` without one.
    pub(crate) fn subkey(&self, label: &str) -> Option<[u8; 32]> {
        self.key.get().map(|key| key.subkey(label))
    }

    /// Whether this gateway holds a relay key, so what it keeps in the Registry for every gateway
    /// can be sealed. Without one a gateway counts for itself alone.
    pub(crate) fn shares(&self) -> bool {
        self.key.get().is_some()
    }

    /// The document under `key` in `family`, read from the Registry (not from a mirror).
    ///
    /// # Errors
    ///
    /// [`RelayError::Registry`] when the Registry does not answer.
    pub(crate) fn doc_get(&self, family: &str, key: &str) -> Result<Option<String>, RelayError> {
        let sealing = self.sealing_key()?;
        self.stats.read();
        Ok(self
            .registry
            .factor_get(family, key)?
            .and_then(|text| sealing.open(&doc_aad(family, key), &text))
            .and_then(|plain| String::from_utf8(plain).ok()))
    }

    /// Every document of `family`, opened, read from the Registry (not from a mirror): one that does
    /// not open is none.
    ///
    /// # Errors
    ///
    /// [`RelayError::Registry`] when the Registry does not answer.
    pub(crate) fn doc_list(&self, family: &str) -> Result<Vec<(String, String)>, RelayError> {
        let sealing = self.sealing_key()?;
        #[cfg(test)]
        if self.reads_fail.load(Ordering::SeqCst) {
            return Err(RelayError::Registry(io::Error::other(
                "the Registry cannot be read",
            )));
        }
        self.stats.read();
        Ok(self
            .registry
            .factor_documents(family)?
            .into_iter()
            .filter_map(|(key, text)| {
                let plain = sealing.open(&doc_aad(family, &key), &text)?;
                Some((key, String::from_utf8(plain).ok()?))
            })
            .collect())
    }

    /// Changes the document under `key` in `family` from what is held there, as one step, for a
    /// caller that keeps what it learns of it in `edit`'s captures.
    ///
    /// # Errors
    ///
    /// [`RelayError::Registry`] when the Registry does not answer.
    pub(crate) fn doc_update(
        &self,
        family: &str,
        key: &str,
        edit: &mut ai6::directorates::registry::factors::FactorEdit<'_>,
    ) -> Result<(), RelayError> {
        let sealing = self.sealing_key()?;
        let aad = doc_aad(family, key);
        #[cfg(test)]
        {
            let stall = *locked(&self.writes_stall);
            if !stall.is_zero() {
                std::thread::sleep(stall);
            }
        }
        #[cfg(test)]
        if self.writes_fail.load(Ordering::SeqCst) {
            return Err(RelayError::Registry(io::Error::other(
                "the Registry cannot be written",
            )));
        }
        self.stats.write();
        // The edit sees what the document says, opened, and a document that does not open is
        // none; what it puts is sealed for this family and key.
        let result = self.registry.factor_update(family, key, &mut |held| {
            let plain = held
                .and_then(|text| sealing.open(&aad, text))
                .and_then(|plain| String::from_utf8(plain).ok());
            Ok(match edit(plain.as_deref())? {
                FactorChange::Put(text) => FactorChange::Put(
                    sealing
                        .seal(&aad, text.as_bytes())
                        .map_err(|error| io::Error::other(error.to_string()))?,
                ),
                other => other,
            })
        });
        result.map_err(RelayError::from)
    }

    /// Asks the Registry for the write lease `name` for `holder`, which a holder `replaceable`
    /// names loses to it: the lease, or `None` while another holder's stands.
    ///
    /// # Errors
    ///
    /// [`RelayError::Registry`] when the Registry does not answer.
    pub(crate) fn lease_acquire(
        &self,
        name: &str,
        holder: &str,
        ttl: Duration,
        replaceable: &dyn Fn(&str) -> bool,
    ) -> Result<Option<ai6::directorates::registry::leases::NamedLease>, RelayError> {
        #[cfg(test)]
        {
            let stall = *locked(&self.writes_stall);
            if !stall.is_zero() {
                std::thread::sleep(stall);
            }
        }
        #[cfg(test)]
        if self.writes_fail.load(Ordering::SeqCst) {
            return Err(RelayError::Registry(io::Error::other(
                "the Registry cannot be written",
            )));
        }
        #[cfg(test)]
        let finished = locked(&self.pause_lease_take).take().map(|pause| {
            pause.entered.notify_one();
            let _ = pause.resume.blocking_recv();
            pause.finished
        });
        self.stats.write();
        let result = self.registry.lease_acquire(name, holder, ttl, replaceable);
        #[cfg(test)]
        if let Some(finished) = finished {
            finished.notify_one();
        }
        result.map_err(RelayError::from)
    }

    /// `parts` sealed under the key the gateways' documents are sealed with, for a lease holder: the
    /// seal says a gateway made the holder, and of what.
    ///
    /// # Errors
    ///
    /// The key's own: none set, or one that does not match the Registry's.
    pub(crate) fn seal_lease_holder(&self, parts: &[&str]) -> Result<String, RelayError> {
        let parts: Vec<&[u8]> = parts.iter().map(|part| part.as_bytes()).collect();
        self.sealing_key()?
            .seal(&aad(LEASE_HOLDER_LABEL, &parts), &[])
    }

    /// Whether `sealed` is the seal of `parts` under the key: `false` for anything a gateway of this
    /// Registry did not make, or that was changed.
    pub(crate) fn lease_holder_sealed(&self, parts: &[&str], sealed: &str) -> bool {
        let parts: Vec<&[u8]> = parts.iter().map(|part| part.as_bytes()).collect();
        self.key
            .get()
            .is_some_and(|key| key.open(&aad(LEASE_HOLDER_LABEL, &parts), sealed).is_some())
    }

    /// The write lease `name` if it is held and has not lapsed.
    ///
    /// # Errors
    ///
    /// [`RelayError::Registry`] when the Registry does not answer.
    pub(crate) fn lease_current(
        &self,
        name: &str,
    ) -> Result<Option<ai6::directorates::registry::leases::NamedLease>, RelayError> {
        self.registry.lease_current(name).map_err(RelayError::from)
    }

    /// Gives up `holder`'s write lease `name`.
    ///
    /// # Errors
    ///
    /// [`RelayError::Registry`] when the Registry does not answer.
    pub(crate) fn lease_release(&self, name: &str, holder: &str) -> Result<bool, RelayError> {
        #[cfg(test)]
        if self.writes_fail.load(Ordering::SeqCst) {
            return Err(RelayError::Registry(io::Error::other(
                "the Registry cannot be written",
            )));
        }
        self.stats.write();
        self.registry
            .lease_release(name, holder)
            .map_err(RelayError::from)
    }

    /// [`doc_update`](Self::doc_update) with the Registry's clock: `edit` is also given the time
    /// the Registry reads when the step starts (Unix seconds), so a window kept in a document is the
    /// Registry's and not each gateway's.
    ///
    /// # Errors
    ///
    /// [`RelayError::Registry`] when the Registry does not answer.
    pub(crate) fn doc_update_timed(
        &self,
        family: &str,
        key: &str,
        edit: &mut dyn FnMut(Option<&str>, f64) -> io::Result<FactorChange>,
    ) -> Result<(), RelayError> {
        let sealing = self.sealing_key()?;
        let aad = doc_aad(family, key);
        #[cfg(test)]
        {
            let stall = *locked(&self.writes_stall);
            if !stall.is_zero() {
                std::thread::sleep(stall);
            }
        }
        #[cfg(test)]
        if self.writes_fail.load(Ordering::SeqCst) {
            return Err(RelayError::Registry(io::Error::other(
                "the Registry cannot be written",
            )));
        }
        self.stats.write();
        self.registry
            .factor_update_timed(family, key, &mut |held, at| {
                let plain = held
                    .and_then(|text| sealing.open(&aad, text))
                    .and_then(|plain| String::from_utf8(plain).ok());
                Ok(match edit(plain.as_deref(), at)? {
                    FactorChange::Put(text) => FactorChange::Put(
                        sealing
                            .seal(&aad, text.as_bytes())
                            .map_err(|error| io::Error::other(error.to_string()))?,
                    ),
                    other => other,
                })
            })
            .map_err(RelayError::from)
    }

    /// What a document of `family` under `key` says, opened: `None` for text that does not open
    /// for that place.
    pub(crate) fn open_doc(&self, family: &str, key: &str, text: &str) -> Option<String> {
        let opened = self.key.get()?.open(&doc_aad(family, key), text)?;
        String::from_utf8(opened).ok()
    }

    /// Whether the gateway `instance` is one that said it was up within `presence_ttl`. A note a
    /// gateway left in a document holds only while the gateway does.
    #[must_use]
    pub fn is_up(&self, instance: &str) -> bool {
        if instance == self.instance {
            return true;
        }
        let ttl = self.limits().relay.presence_ttl.0.as_secs_f64();
        self.presence
            .get(instance)
            .is_some_and(|presence| unix_now() - presence.seen <= ttl)
    }

    /// Whether the Registry holds a presence document of the gateway `instance` that is within
    /// `presence_ttl`: the answer for a gateway the mirror does not say is up, which may be only
    /// because this gateway has not read its presence yet. Reads the Registry, so it is not called
    /// inside a step that runs under the Registry's lock.
    ///
    /// # Errors
    ///
    /// [`RelayError::Registry`] when the Registry does not answer.
    pub(crate) fn up_in_registry(&self, instance: &str) -> Result<bool, RelayError> {
        if instance == self.instance {
            return Ok(true);
        }
        self.stats.read();
        let ttl = self.limits().relay.presence_ttl.0.as_secs_f64();
        Ok(self
            .registry
            .factor_get(PRESENCE_FAMILY, instance)?
            .and_then(|text| serde_json::from_str::<Presence>(&text).ok())
            .is_some_and(|presence| unix_now() - presence.seen <= ttl))
    }

    /// Makes this gateway stop saying it is up, as one that stopped does, for a test.
    #[cfg(test)]
    pub(crate) fn go_silent_for_test(&self) {
        self.presence_silent.store(true, Ordering::SeqCst);
    }

    /// Whether `driver` is the presence copy and a test stopped it reading.
    #[cfg(test)]
    fn presence_held(&self, driver: &Arc<dyn Driver>) -> bool {
        self.presence_frozen.load(Ordering::SeqCst)
            && std::ptr::addr_eq(Arc::as_ptr(driver), Arc::as_ptr(&self.presence.inner))
    }

    /// Reads who is up now, for a test whose poll does not come.
    #[cfg(test)]
    pub(crate) fn sync_presence_for_test(&self) -> io::Result<()> {
        self.presence.sync(self)
    }

    /// Makes this gateway as one that has read no presence yet, and keeps it so, for a test.
    #[cfg(test)]
    pub(crate) fn forget_presence_for_test(&self) {
        self.presence_frozen.store(true, Ordering::SeqCst);
        locked(&self.presence.inner.map).clear();
    }

    /// How many gateways other than this one said they were up within `presence_ttl`.
    #[must_use]
    pub fn others_up(&self) -> usize {
        let ttl = self.limits().relay.presence_ttl.0.as_secs_f64();
        let now = unix_now();
        self.presence
            .entries()
            .into_iter()
            .filter(|(_, presence)| {
                presence.instance != self.instance && now - presence.seen <= ttl
            })
            .count()
    }

    /// The gateways that said they were up within `presence_ttl`, this one included, oldest start
    /// first.
    #[must_use]
    pub fn gateways(&self) -> Vec<Presence> {
        let ttl = self.limits().relay.presence_ttl.0.as_secs_f64();
        let now = unix_now();
        let mut found: Vec<Presence> = self
            .presence
            .entries()
            .into_iter()
            .map(|(_, presence)| presence)
            .filter(|presence| presence.instance != self.instance && now - presence.seen <= ttl)
            .collect();
        found.push(self.own_presence(now));
        found.sort_by(|left, right| {
            left.started_at
                .total_cmp(&right.started_at)
                .then_with(|| left.instance.cmp(&right.instance))
        });
        found
    }

    fn own_presence(&self, seen: f64) -> Presence {
        Presence {
            instance: self.instance.clone(),
            started_at: self.started_at,
            seen,
            public_origin: self.config.public_origin().to_owned(),
            key_fingerprint: self.key.get().map(RelayKey::fingerprint),
        }
    }

    /// Shows `stream`, which another gateway ingests: the frames that gateway kept arrive on the
    /// guard first, then each it publishes, in the order they were written to the Registry. A second
    /// guard on a stream already shown is given what is kept too, and the first none of it again.
    /// A frame written again under its sequence number arrives again: a consumer keeps the latest
    /// of each sequence number it is given. Frames that do not open under the relay key for their
    /// stream and sequence number are dropped. Dropping the guard ends the watch.
    #[must_use]
    pub fn watch(self: &Arc<Self>, stream: &str) -> WatchGuard {
        let (sender, receiver) = broadcast::channel(watch_slots(self.limits().relay.frames_rows));
        WatchGuard {
            guard: self.subscribe(stream, None, FrameSender::Run(sender)),
            receiver,
        }
    }

    fn subscribe(
        self: &Arc<Self>,
        stream: &str,
        attach: Option<crate::run_attach::shared::Route>,
        sender: FrameSender,
    ) -> Subscription {
        let id = {
            let mut frames = locked(&self.frames);
            frames.next_guard += 1;
            let id = frames.next_guard;
            let watched = frames.watched.entry(stream.to_owned()).or_default();
            watched.attach = attach;
            watched.subscribers.push(Subscriber {
                id,
                frames: sender,
                needs_history: true,
                after: 0,
                last_seq: 0,
            });
            id
        };
        self.kick.kick();
        Subscription {
            relay: Arc::downgrade(self),
            stream: stream.to_owned(),
            id,
        }
    }

    pub(crate) fn subscribe_attach(
        self: &Arc<Self>,
        stream: &str,
        route: crate::run_attach::shared::Route,
        sender: crate::run_attach::shared::FrameSender,
    ) -> Subscription {
        self.subscribe(stream, Some(route), FrameSender::Attach(sender))
    }

    /// Puts any already committed remote frames ahead of the local delivery in the same queue.
    pub(crate) fn deliver_attach_local(
        &self,
        stream: &str,
        payloads: Vec<Vec<u8>>,
    ) -> io::Result<bool> {
        let _read = locked(&self.read_frames_lock);
        let key = self.sealing_key().map_err(io::Error::other)?;
        let page = usize::try_from(self.limits().relay.frames_rows).unwrap_or(usize::MAX);
        loop {
            let Some(after) = locked(&self.frames)
                .watched
                .get(stream)
                .and_then(|watched| watched.subscribers.first())
                .map(|sub| sub.after)
            else {
                return Ok(false);
            };
            self.stats.read();
            self.stats.frames_read();
            let rows = self.registry.frames_since(&[stream], after, page)?;
            let mut frames = locked(&self.frames);
            let Some(sub) = frames
                .watched
                .get_mut(stream)
                .and_then(|watched| watched.subscribers.first_mut())
            else {
                return Ok(false);
            };
            self.deliver_rows(key, &rows, sub);
            if matches!(&sub.frames, FrameSender::Attach(sender) if sender.is_closed()) {
                return Ok(false);
            }
            if let Some(row) = rows.last() {
                sub.after = row.revision;
            }
            sub.needs_history = false;
            if rows.len() < page.max(1) {
                let FrameSender::Attach(sender) = &mut sub.frames else {
                    return Ok(false);
                };
                for payload in payloads {
                    if !sender.push(payload, self.limits().attach.backlog) {
                        break;
                    }
                }
                return Ok(true);
            }
        }
    }

    /// Appends straight to the watched stream. The factor check and the append share one
    /// Registry write, so neither a cached routing document nor a racing POST can revive a watch.
    /// The batch is one append, kept whole even where it alone passes the stream's bounds (the
    /// next append trims the stream back), so a reader is given all of it or none, in order, and
    /// nothing waits for it: a person that falls behind the bounds is let go by the gap it finds.
    pub(crate) fn deliver_attach_remote(
        &self,
        stream: &str,
        station: &str,
        target: &ai6::directorates::section_00::hub::RunTarget,
        payloads: &[(bool, Vec<u8>)],
    ) -> Result<RemoteDelivery, RelayError> {
        use crate::run_attach::shared::{ATTACH_WATCHES, Route};
        if payloads.is_empty() {
            return Ok(RemoteDelivery::Missing);
        }
        let key = self.sealing_key()?;
        let limits = self.limits().relay.clone();
        self.stats.write();
        let mut expired = false;
        let route_of = |sealed: &str| {
            self.open_doc(ATTACH_WATCHES, stream, sealed)
                .and_then(|text| serde_json::from_str::<Route>(&text).ok())
                .filter(|route| route.gateway != self.instance && route.station == station)
        };
        let appended = self.registry.frames_append_if(
            stream,
            (ATTACH_WATCHES, stream),
            limits.frames_rows,
            limits.frames_bytes,
            &mut |sealed, now| {
                expired = false;
                let Some(route) = route_of(sealed) else {
                    return Ok(false);
                };
                expired = route.expires <= now;
                Ok(!expired)
            },
            &mut |sealed, first, _| {
                let Some(route) = route_of(sealed) else {
                    return Ok(None);
                };
                let rows = payloads
                    .iter()
                    .filter(|(targeted, _)| *targeted || route.target == *target)
                    .enumerate()
                    .map(|(offset, (_, bytes))| {
                        let seq = first + offset as u64;
                        let sealed = key
                            .seal(&frame_aad(stream, seq), bytes)
                            .map_err(io::Error::other)?;
                        Ok((seq, sealed.into_bytes()))
                    })
                    .collect::<io::Result<Vec<_>>>()?;
                Ok((!rows.is_empty()).then_some(rows))
            },
        )?;
        Ok(if appended {
            RemoteDelivery::Taken
        } else if expired {
            RemoteDelivery::Expired
        } else {
            RemoteDelivery::Missing
        })
    }

    /// This gateway's wall clock in Unix seconds. Compare it only with moments other gateways
    /// stamped by their own clocks; a moment the Registry compares is stamped by
    /// [`store_now`](Self::store_now).
    pub(crate) fn wall_now(&self) -> f64 {
        #[cfg(test)]
        {
            unix_now() + *locked(&self.clock_skew)
        }
        #[cfg(not(test))]
        {
            unix_now()
        }
    }

    /// The Registry's own clock in Unix seconds, the one a frame append compares a watch's expiry
    /// with.
    pub(crate) fn store_now(&self) -> io::Result<f64> {
        self.stats.read();
        self.registry.store_now()
    }

    /// How long remains before `stream`'s last successful renewal passes `ttl`, or `None` when
    /// the watch is absent or unrecorded.
    pub(crate) fn watch_remaining(&self, stream: &str, ttl: Duration) -> Option<Duration> {
        let frames = locked(&self.frames);
        let watched = frames.watched.get(stream)?;
        let renewed = watched.renewed?;
        Some(ttl.saturating_sub(renewed.elapsed()))
    }

    /// Offers frame `seq` of `stream`, which this gateway ingests, to the gateways that show it. It
    /// is kept, to the bounds of `[unex.relay] frames_rows` and `frames_bytes`, and written to the
    /// Registry only while another gateway watches; a gateway alone writes nothing. Never blocks.
    pub fn publish(&self, stream: &str, seq: u64, bytes: Vec<u8>) {
        let limits = self.limits().relay.clone();
        let keep_rows = usize::try_from(limits.frames_rows).unwrap_or(usize::MAX);
        let keep_bytes = usize::try_from(limits.frames_bytes).unwrap_or(usize::MAX);
        {
            let mut frames = locked(&self.frames);
            let published = frames
                .published
                .entry(stream.to_owned())
                .or_insert_with(Published::new);
            published.last = Instant::now();
            published.bytes += bytes.len();
            published.ring.push_back((seq, bytes));
            while published.ring.len() > keep_rows || published.bytes > keep_bytes {
                let Some((_, dropped)) = published.ring.pop_front() else {
                    break;
                };
                published.bytes -= dropped.len();
            }
            frames.looking_until = Instant::now().checked_add(limits.watch_ttl.0);
        }
        self.kick.kick();
    }

    /// Offers what this gateway holds of `stream`, which it ingests, to a gateway that starts to show it: when
    /// the offer was forgotten (a stream nothing was offered to for long), `frames` are offered
    /// again; either way the gateway looks at the watches as it does after a frame. A gateway
    /// that shows a quiet stream is thus given its history at the pace of a poll.
    pub fn offer_history(&self, stream: &str, frames: Vec<(u64, Vec<u8>)>) {
        let held = locked(&self.frames).published.contains_key(stream);
        if held {
            let mut frames = locked(&self.frames);
            frames.looking_until = Instant::now().checked_add(self.limits().relay.watch_ttl.0);
            if let Some(published) = frames.published.get_mut(stream) {
                published.last = Instant::now();
            }
            drop(frames);
            self.kick.kick();
        } else {
            for (seq, bytes) in frames {
                self.publish(stream, seq, bytes);
            }
        }
    }

    /// Ends the offer of `stream`: what the Registry holds of it is removed. Whatever ingests a
    /// stream calls this when the stream ends (a Run does), or the frames wait for the sweep that
    /// removes a stream nothing wrote to for a while, and the gateway keeps its copy until then.
    pub fn unpublish(&self, stream: &str) {
        let had = locked(&self.frames).published.remove(stream);
        if had.is_some_and(|published| published.flushed > 0) {
            self.registry.frames_forget(stream).ok();
            self.stats.write();
        }
    }

    fn say(&self, what: &str, error: &io::Error) {
        let every = self.limits().relay.failure_log_interval.0;
        let mut said = locked(&self.said_at);
        if said.is_none_or(|at| at.elapsed() >= every) {
            *said = Some(Instant::now());
            tracing::warn!("the gateway relay: {what}: {error}");
        }
    }
}

/// A watch of one stream. Frames come through [`next`](Self::next); dropping it ends the watch.
pub struct WatchGuard {
    guard: Subscription,
    receiver: broadcast::Receiver<FrameRow>,
}

pub(crate) struct Subscription {
    relay: Weak<Relay>,
    stream: String,
    id: u64,
}

impl std::fmt::Debug for WatchGuard {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WatchGuard")
            .field("stream", &self.guard.stream)
            .finish_non_exhaustive()
    }
}

impl WatchGuard {
    /// The next frame, or `None` once the relay is gone. A watcher that fell behind the bound
    /// skips what it missed.
    pub async fn next(&mut self) -> Option<FrameRow> {
        loop {
            match self.receiver.recv().await {
                Ok(frame) => return Some(frame),
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }
}

impl Subscription {
    /// Writes the watch before the Station can take Attach, and removes it before Detach.
    pub(crate) async fn record(&self) -> io::Result<()> {
        Self::update(self.relay.clone(), self.stream.clone()).await
    }

    pub(crate) async fn end(self) -> io::Result<()> {
        let relay = self.relay.clone();
        let stream = self.stream.clone();
        drop(self);
        Self::update(relay, stream).await
    }

    async fn update(relay: Weak<Relay>, stream: String) -> io::Result<()> {
        tokio::task::spawn_blocking(move || {
            let relay = relay
                .upgrade()
                .ok_or_else(|| io::Error::other("the relay ended"))?;
            let _watch = locked(&relay.watch_lock);
            relay.renew_watch(&stream, &relay.limits().relay)
        })
        .await
        .map_err(io::Error::other)?
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let Some(relay) = self.relay.upgrade() else {
            return;
        };
        if let Some(watched) = locked(&relay.frames).watched.get_mut(&self.stream) {
            watched
                .subscribers
                .retain(|subscriber| subscriber.id != self.id);
        }
        relay.kick.kick();
    }
}

/// Runs the relay's work as it falls due until the relay is dropped.
fn poll_forever(weak: &Weak<Relay>) {
    let mut schedule = Schedule::default();
    loop {
        let Some(relay) = weak.upgrade() else {
            return;
        };
        let wait = relay.work(&mut schedule);
        // The relay is let go before the sleep, so dropping the gateway ends the poller within the
        // longest sleep.
        let kick = Arc::clone(&relay.kick);
        drop(relay);
        kick.sleep(wait);
    }
}

impl Relay {
    /// Does what is due and returns how long to wait for the next.
    fn work(self: &Arc<Self>, schedule: &mut Schedule) -> Duration {
        let limits = self.limits().relay.clone();
        // A key not yet compared with the Registry's is compared as soon as there is one.
        if self.key.get().is_some()
            && *locked(&self.key_state) == KeyState::Unchecked
            && let Err(RelayError::Registry(error)) = self.check_key()
        {
            self.say("checking the relay key", &error);
        }
        let now = Instant::now();
        // A longer interval than the setting now says is cut to it.
        let soon = |due: &mut Option<Instant>, every: Duration| -> bool {
            let at = due.map_or(now, |at| at.min(now + every));
            if at <= now {
                *due = Some(now + every);
                true
            } else {
                *due = Some(at);
                false
            }
        };
        if soon(&mut schedule.mail, limits.poll.0) {
            self.poll_mail(&limits);
        }
        if soon(&mut schedule.presence, limits.presence_every.0) {
            self.write_presence();
        }
        self.poll_mirrors(&limits);
        let pace = self.watch_pace(&limits);
        let watching = pace.is_some();
        if let Some(pace) = pace
            && soon(&mut schedule.watch, pace)
        {
            self.poll_watches(&limits);
        }
        if watching && soon(&mut schedule.flush, limits.frames_flush.0) {
            self.flush_frames(&limits);
        }
        if soon(&mut schedule.resync, limits.resync.0) {
            self.resync(&limits);
        }
        let mut dues = vec![schedule.mail, schedule.presence, schedule.resync];
        if watching {
            dues.extend([schedule.watch, schedule.flush]);
        }
        let now = Instant::now();
        dues.into_iter()
            .flatten()
            .map(|due| due.saturating_duration_since(now))
            .min()
            .unwrap_or(LONGEST_SLEEP)
            .clamp(LEAST_SLEEP, LONGEST_SLEEP)
    }

    /// How often the watch documents are worth reading, if at all: every `poll` while frames are
    /// shown or were just offered, and every third of a `watch_ttl` (a watch is renewed that often)
    /// while this gateway only holds frames of a stream to offer, so a gateway that starts to watch
    /// an idle stream is found and given what is kept.
    fn watch_pace(&self, limits: &UnexRelayLimits) -> Option<Duration> {
        let frames = locked(&self.frames);
        if !frames.watched.is_empty()
            || frames
                .looking_until
                .is_some_and(|until| until > Instant::now())
        {
            Some(limits.poll.0)
        } else if !frames.published.is_empty() {
            Some((limits.watch_ttl.0 / 3).max(limits.poll.0))
        } else {
            None
        }
    }

    fn poll_mail(&self, limits: &UnexRelayLimits) {
        let page = usize::try_from(limits.mail_page).unwrap_or(usize::MAX);
        // One statement over two indexes says whether anything is newer than what was read: the
        // tables are read only when it is, so an idle gateway asks little however many families it
        // follows.
        self.stats.read();
        match self.registry.relay_heads() {
            Ok(heads) => {
                *locked(&self.heads) = Some(heads);
                if heads.mail <= self.cursor.load(Ordering::SeqCst) {
                    return;
                }
            }
            Err(error) => {
                *locked(&self.heads) = None;
                self.say("reading the newest revisions", &error);
            }
        }
        for _ in 0..PAGES_PER_LOOK {
            self.stats.read();
            match self
                .registry
                .mail_since(self.cursor.load(Ordering::SeqCst), page)
            {
                Ok(heads) => {
                    let full = heads.len() >= page;
                    for head in &heads {
                        self.cursor.fetch_max(head.revision, Ordering::SeqCst);
                    }
                    self.wake(heads.iter().map(|head| head.addressee.as_str()));
                    if !full {
                        break;
                    }
                }
                Err(error) => {
                    self.say("reading new mail", &error);
                    break;
                }
            }
        }
    }

    fn write_presence(&self) {
        #[cfg(test)]
        if self.presence_silent.load(Ordering::SeqCst) {
            return;
        }
        let now = unix_now();
        let Ok(text) = serde_json::to_string(&self.own_presence(now)) else {
            return;
        };
        self.stats.write();
        if let Err(error) =
            self.registry
                .factor_update(PRESENCE_FAMILY, &self.instance, &mut |_| {
                    Ok(FactorChange::Put(text.clone()))
                })
        {
            self.say("saying this gateway is up", &error);
        }
    }

    fn poll_mirrors(&self, limits: &UnexRelayLimits) {
        let drivers: Vec<Arc<dyn Driver>> = locked(&self.drivers).clone();
        let page = usize::try_from(limits.mail_page).unwrap_or(usize::MAX);
        let now = Instant::now();
        for driver in drivers {
            #[cfg(test)]
            if self.presence_held(&driver) {
                continue;
            }
            let every = driver.every(limits);
            {
                let mut due = locked(driver.due());
                if due.is_some_and(|at| at > now && at <= now + every) {
                    continue;
                }
                *due = Some(now + every);
                let heads = *locked(&self.heads);
                if !driver.wants(heads.as_ref()) {
                    continue;
                }
            }
            for _ in 0..PAGES_PER_LOOK {
                self.stats.read();
                match driver.poll(self.registry.as_ref(), page) {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(error) => {
                        self.say("reading a mirrored family", &error);
                        break;
                    }
                }
            }
        }
    }

    /// Full reads of what is mirrored, and the tidying only a full read shows the need of.
    pub(crate) fn resync(&self, limits: &UnexRelayLimits) {
        let drivers: Vec<Arc<dyn Driver>> = locked(&self.drivers).clone();
        for driver in drivers {
            #[cfg(test)]
            if self.presence_held(&driver) {
                continue;
            }
            self.stats.read();
            if let Err(error) = driver.resync(self.registry.as_ref()) {
                self.say("reading a mirrored family in full", &error);
            }
        }
        self.stats.read();
        match self.registry.mail_sweep(unix_now()) {
            Ok(swept) => {
                self.stats
                    .expired
                    .fetch_add(swept as u64, Ordering::Relaxed);
            }
            Err(error) => self.say("sweeping expired mail", &error),
        }
        // What was delivered stays on record until it could no longer open: past its expiry a put-back
        // piece is dropped for that alone.
        self.stats.read();
        match self.registry.factor_documents(TAKEN_FAMILY) {
            Ok(documents) => {
                let now = unix_now();
                let gone = |text: &str| text.parse::<f64>().is_ok_and(|expires| expires < now);
                if documents.iter().any(|(_, text)| gone(text)) {
                    self.stats.write();
                    if let Err(error) = self
                        .registry
                        .factor_retain(TAKEN_FAMILY, &mut |_, text| !gone(text))
                    {
                        self.say("forgetting what was delivered", &error);
                    }
                }
            }
            Err(error) => self.say("reading what was delivered", &error),
        }
        // A gateway that stopped without saying so leaves a document that nothing renews. These
        // are moments gateways stamped by their own clocks, so this one's own clock reads them.
        let now = self.wall_now();
        let stale = 4.0 * limits.presence_ttl.0.as_secs_f64();
        for (key, presence) in self.presence.entries() {
            if now - presence.seen > stale {
                self.remove_if_stale(PRESENCE_FAMILY, &key, |text| {
                    serde_json::from_str::<Presence>(text).is_ok_and(|held| now - held.seen > stale)
                });
            }
        }
        let stale = 4.0 * limits.watch_ttl.0.as_secs_f64();
        {
            let mut frames = locked(&self.frames);
            for holders in frames.watchers.values_mut() {
                holders.retain(|_, expires| *expires + stale > now);
            }
            frames.watchers.retain(|_, holders| !holders.is_empty());
            // A stream nothing was offered to for long is forgotten, and what the Registry holds of one
            // that nothing wrote to is swept, but for a stream an attachment still watches: its next
            // sequence number comes from the rows it holds.
            let idle = stale;
            frames
                .published
                .retain(|_, held| held.last.elapsed().as_secs_f64() <= idle);
        }
        // A frame's time is the Registry's own clock (a frame is stamped in the transaction that
        // writes it), so it is swept by that clock: a gateway whose clock runs ahead or behind
        // does not sweep frames early or late.
        match self.store_now() {
            Ok(registry_now) => {
                self.stats.read();
                if let Err(error) = self.registry.frames_sweep(
                    registry_now - stale,
                    crate::run_attach::shared::ATTACH_WATCHES,
                ) {
                    self.say("sweeping frames", &error);
                }
            }
            Err(error) => self.say("reading the Registry's clock to sweep frames", &error),
        }
        self.stats.read();
        match self.registry.factor_documents(WATCH_FAMILY) {
            Ok(documents) => {
                for (key, text) in documents {
                    if serde_json::from_str::<WatchDoc>(&text)
                        .is_ok_and(|doc| doc.expires + stale < now)
                    {
                        self.remove_if_stale(WATCH_FAMILY, &key, |text| {
                            serde_json::from_str::<WatchDoc>(text)
                                .is_ok_and(|doc| doc.expires + stale < now)
                        });
                    }
                }
            }
            Err(error) => self.say("reading the watches", &error),
        }
        // A notifier nobody takes through is forgotten.
        locked(&self.takers).retain(|_, notify| Arc::strong_count(notify) > 1);
    }

    fn remove_if_stale(&self, family: &str, key: &str, stale: impl Fn(&str) -> bool) {
        self.stats.write();
        let result = self.registry.factor_update(family, key, &mut |held| {
            Ok(match held {
                Some(text) if stale(text) => FactorChange::Remove,
                _ => FactorChange::Keep,
            })
        });
        if let Err(error) = result {
            self.say("removing a stale document", &error);
        }
    }

    /// Reads who watches what, renews this gateway's own watches, and reads the frames of the
    /// streams it shows.
    fn poll_watches(&self, limits: &UnexRelayLimits) {
        let page = usize::try_from(limits.mail_page).unwrap_or(usize::MAX);
        let cursor = locked(&self.frames).cursor;
        self.stats.read();
        match self.registry.factor_since(WATCH_FAMILY, cursor, page) {
            Ok(rows) => {
                let mut frames = locked(&self.frames);
                for (_, text, revision) in rows {
                    frames.cursor = frames.cursor.max(revision);
                    let Ok(doc) = serde_json::from_str::<WatchDoc>(&text) else {
                        continue;
                    };
                    if doc.instance == self.instance {
                        continue;
                    }
                    let holders = frames.watchers.entry(doc.stream.clone()).or_default();
                    if doc.expires > 0.0 {
                        holders.insert(doc.instance, doc.expires);
                    } else {
                        holders.remove(&doc.instance);
                    }
                }
            }
            Err(error) => self.say("reading the watches", &error),
        }
        {
            let _watch = locked(&self.watch_lock);
            self.renew_watches(limits);
        }
        let _read = locked(&self.read_frames_lock);
        self.read_frames(limits);
    }

    fn renew_watches(&self, limits: &UnexRelayLimits) {
        let every = limits.watch_ttl.0 / 3;
        let streams: Vec<String> = locked(&self.frames)
            .watched
            .iter()
            .filter(|(_, watched)| {
                watched.subscribers.is_empty()
                    || watched.renewed.is_none_or(|at| at.elapsed() >= every)
            })
            .map(|(stream, _)| stream.clone())
            .collect();
        for stream in streams {
            if let Err(error) = self.renew_watch(&stream, limits) {
                self.say("renewing a watch", &error);
            }
        }
        // Close any attach subscriber whose last successful renewal is older than watch_ttl, while
        // another gateway is up to relay frames to it; a gateway alone has none to miss.
        let others = self.others_up() > 0;
        let mut frames = locked(&self.frames);
        for watched in frames.watched.values_mut() {
            if others
                && watched.attach.is_some()
                && watched
                    .renewed
                    .is_some_and(|at| at.elapsed() > limits.watch_ttl.0)
            {
                for subscriber in &mut watched.subscribers {
                    if let FrameSender::Attach(sender) = &mut subscriber.frames {
                        sender.close();
                    }
                }
            }
        }
    }

    /// The caller holds watch_lock so a renewal cannot overwrite the end of a watch.
    fn renew_watch(&self, stream: &str, limits: &UnexRelayLimits) -> io::Result<()> {
        use crate::run_attach::shared::ATTACH_WATCHES;
        let (attach, ended) = {
            let frames = locked(&self.frames);
            let Some(watched) = frames.watched.get(stream) else {
                return Ok(());
            };
            (watched.attach.clone(), watched.subscribers.is_empty())
        };
        let ttl = limits.watch_ttl.0.as_secs_f64();
        let mut is_attach = false;
        if let Some(mut route) = attach {
            is_attach = true;
            // The append compares this with the Registry's clock, so it is stamped with it: a
            // gateway whose own clock runs behind does not see its watches judged lapsed.
            route.expires = if ended { 0.0 } else { self.store_now()? + ttl };
            self.doc_update(ATTACH_WATCHES, stream, &mut |_| {
                if ended {
                    Ok(FactorChange::Remove)
                } else {
                    Ok(FactorChange::Put(serde_json::to_string(&route)?))
                }
            })
            .map_err(io::Error::other)?;
        } else {
            let doc = WatchDoc {
                instance: self.instance.clone(),
                stream: stream.to_owned(),
                expires: if ended { 0.0 } else { self.wall_now() + ttl },
            };
            let text = serde_json::to_string(&doc)?;
            let key = format!("{}~{}", self.instance, stream_digest(stream));
            self.stats.write();
            self.registry.factor_update(WATCH_FAMILY, &key, &mut |_| {
                Ok(FactorChange::Put(text.clone()))
            })?;
        }
        {
            let mut frames = locked(&self.frames);
            if let Some(watched) = frames.watched.get_mut(stream) {
                if ended && watched.subscribers.is_empty() {
                    frames.watched.remove(stream);
                } else {
                    watched.renewed = (!ended).then(Instant::now);
                }
            }
            if frames.watched.is_empty() {
                frames.read_cursor = 0;
            }
        }
        if is_attach && ended {
            self.stats.write();
            self.registry.frames_forget(stream)?;
        }
        Ok(())
    }

    /// Gives each guard what it is owed: a guard new to a stream is given what the Registry keeps
    /// of it by one read of that stream, and then every guard is given what is new by one read of
    /// all the streams shown, however many there are.
    fn read_frames(&self, limits: &UnexRelayLimits) {
        let Ok(key) = self.sealing_key() else {
            return;
        };
        let page = usize::try_from(limits.frames_rows).unwrap_or(usize::MAX);
        // Streams with a guard that has been given nothing yet; their watch is on record.
        let new: Vec<String> = locked(&self.frames)
            .watched
            .iter()
            .filter(|(_, watched)| {
                watched.renewed.is_some()
                    && watched
                        .subscribers
                        .iter()
                        .any(|subscriber| subscriber.needs_history)
            })
            .map(|(stream, _)| stream.clone())
            .collect();
        for stream in new {
            self.stats.read();
            self.stats.frames_read();
            match self.registry.frames_since(&[stream.as_str()], 0, page) {
                Ok(rows) => {
                    let latest = rows.iter().map(|row| row.revision).max().unwrap_or(0);
                    let mut frames = locked(&self.frames);
                    let Some(watched) = frames.watched.get_mut(&stream) else {
                        continue;
                    };
                    for subscriber in &mut watched.subscribers {
                        if subscriber.needs_history {
                            subscriber.needs_history = false;
                            self.deliver_rows(key, &rows, subscriber);
                            subscriber.after = latest;
                        }
                    }
                }
                Err(error) => self.say("reading frames", &error),
            }
        }
        let (streams, cursor) = {
            let frames = locked(&self.frames);
            let streams: Vec<String> = frames
                .watched
                .iter()
                .filter(|(_, watched)| {
                    watched.renewed.is_some()
                        && watched
                            .subscribers
                            .iter()
                            .any(|subscriber| !subscriber.needs_history)
                })
                .map(|(stream, _)| stream.clone())
                .collect();
            (streams, frames.read_cursor)
        };
        if streams.is_empty() {
            return;
        }
        let names: Vec<&str> = streams.iter().map(String::as_str).collect();
        self.stats.read();
        self.stats.frames_read();
        match self.registry.frames_since(&names, cursor, page) {
            Ok(rows) => {
                let mut frames = locked(&self.frames);
                let cursor_after = rows.last().map_or(cursor, |row| row.revision);
                frames.read_cursor = frames.read_cursor.max(cursor_after);
                for row in &rows {
                    if let Some(watched) = frames.watched.get_mut(&row.stream) {
                        for sub in &mut watched.subscribers {
                            if !sub.needs_history && row.revision > sub.after {
                                self.deliver_rows(key, std::slice::from_ref(row), sub);
                            }
                        }
                    }
                }
                // A revision can carry multiple frames, so advance only after the entire read.
                for watched in frames.watched.values_mut() {
                    for sub in &mut watched.subscribers {
                        if !sub.needs_history {
                            sub.after = sub.after.max(cursor_after);
                        }
                    }
                }
            }
            Err(error) => self.say("reading frames", &error),
        }
    }

    /// Opens each of `rows` and gives it to `to`; a row that does not open for its own stream and
    /// sequence number was not written by a gateway holding the key, and is dropped. Attach streams
    /// are contiguous, so a row that is not the next sequence number (a skipped one, or one already
    /// given, as a stream that restarted its numbers makes) closes the attachment instead of
    /// delivering a hole or dropping a frame without a word.
    fn deliver_rows(&self, key: &RelayKey, rows: &[FrameRow], to: &mut Subscriber) {
        for row in rows {
            if let FrameSender::Attach(sender) = &mut to.frames
                && row.seq != to.last_seq + 1
            {
                sender.close();
                return;
            }
            let opened = std::str::from_utf8(&row.frame)
                .ok()
                .and_then(|sealed| key.open(&frame_aad(&row.stream, row.seq), sealed));
            let Some(frame) = opened else {
                self.refuse(&format!(
                    "frame {} of {} does not open under this gateway's relay key",
                    row.seq, row.stream
                ));
                continue;
            };
            match &mut to.frames {
                FrameSender::Run(sender) => {
                    let mut opened = row.clone();
                    opened.frame = frame;
                    let _ = sender.send(opened);
                }
                FrameSender::Attach(sender) => {
                    to.last_seq = row.seq;
                    sender.push(frame, self.limits().attach.backlog);
                }
            }
        }
    }

    /// Writes the frames this gateway holds of a stream that another gateway watches, each sealed
    /// for its stream and sequence number.
    fn flush_frames(&self, limits: &UnexRelayLimits) {
        let Ok(key) = self.sealing_key() else {
            return;
        };
        let now = unix_now();
        let jobs: Vec<Flush> = {
            let mut frames = locked(&self.frames);
            let Frames {
                published,
                watchers,
                ..
            } = &mut *frames;
            let mut jobs = Vec::new();
            for (stream, held) in published.iter_mut() {
                let live: HashSet<String> = watchers
                    .get(stream)
                    .map(|holders| {
                        holders
                            .iter()
                            .filter(|(_, expires)| **expires > now)
                            .map(|(instance, _)| instance.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                if live.is_empty() {
                    held.known.clear();
                    continue;
                }
                // A gateway that starts to watch is given what is kept, not only what is new.
                if live.iter().any(|instance| !held.known.contains(instance)) {
                    held.flushed = 0;
                }
                held.known = live;
                let mut rows = Vec::new();
                for (seq, frame) in held.ring.iter().filter(|(seq, _)| *seq > held.flushed) {
                    match key.seal(&frame_aad(stream, *seq), frame) {
                        Ok(sealed) => rows.push((*seq, sealed.into_bytes())),
                        Err(error) => {
                            self.say("sealing a frame", &io::Error::other(error.to_string()));
                            break;
                        }
                    }
                }
                if let Some(last) = rows.last().map(|(seq, _)| *seq) {
                    let before = held.flushed;
                    held.flushed = last;
                    jobs.push((stream.clone(), rows, before));
                }
            }
            jobs
        };
        for (stream, rows, before) in jobs {
            self.stats.write();
            if let Err(error) =
                self.registry
                    .frames_append(&stream, &rows, limits.frames_rows, limits.frames_bytes)
            {
                self.say("writing frames", &error);
                if let Some(held) = locked(&self.frames).published.get_mut(&stream) {
                    held.flushed = held.flushed.min(before);
                }
            }
        }
    }
}

/// `GET /v1/user/gateways`: the gateways that are up, each with when it started and where it is
/// reached. Needs `config.read` on `config:unex`.
pub(crate) async fn list(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Json<Gateways>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    authorize_resource_action(&gateway, person, "config:unex".to_owned(), "config.read").await?;
    let relay = gateway.relay.clone().ok_or_else(ApiError::unavailable)?;
    let this = relay.instance().to_owned();
    Ok(Json(Gateways {
        gateways: relay
            .gateways()
            .into_iter()
            .map(|presence| GatewayEntry {
                this: presence.instance == this,
                presence,
            })
            .collect(),
    }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A piece of mail sealed under `key` for itself, as a gateway holding that key writes it.
    pub(crate) fn sealed_mail(
        key: &RelayKey,
        id: &str,
        addressee: &str,
        kind: &str,
        expires: f64,
        body: &str,
    ) -> GatewayMail {
        let sealed = key
            .seal(&mail_aad(id, addressee, kind, expires), body.as_bytes())
            .unwrap();
        GatewayMail::new(id, addressee, kind, sealed, expires)
    }

    fn key(byte: u8) -> RelayKey {
        RelayKey::parse(&URL_SAFE_NO_PAD.encode([byte; 32])).unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn what_the_relay_refuses_or_fails_at_is_logged_as_often_as_the_setting_says() {
        use crate::ha_tests::{Backing, pair, test_limits};
        for (every, again) in [(0, true), (3_600, false)] {
            let mut limits = test_limits();
            limits.relay.failure_log_interval = ai6::Seconds::new(every);
            let pair = pair(Backing::File, limits).await.unwrap();
            let relay = pair.a.gateway.relay().unwrap();
            relay.refuse("a piece of mail");
            let refused = *locked(&relay.refused_at);
            relay.say("a write failed", &io::Error::other("busy"));
            let said = *locked(&relay.said_at);
            assert!(refused.is_some() && said.is_some());
            std::thread::sleep(Duration::from_millis(20));
            relay.refuse("a piece of mail");
            relay.say("a write failed", &io::Error::other("busy"));
            assert_eq!(*locked(&relay.refused_at) != refused, again, "{every}");
            assert_eq!(*locked(&relay.said_at) != said, again, "{every}");
        }
    }

    /// Gateways of two builds share these: a document kept under another name is not found, and
    /// another fingerprint reads as another key.
    #[test]
    fn a_documents_name_and_the_keys_fingerprint_are_the_ones_earlier_gateways_wrote() {
        assert_eq!(
            key(7).doc_key("login-tries", &["login", "address", "127.0.0.1"]),
            "9b4f3bc3a2489741e655453a518b6b4dc0c7a4ca285c3111b0c4f7339b0810fe"
        );
        assert_eq!(key(7).fingerprint(), "e2ce89bd108b8b79");
    }

    #[test]
    fn a_frames_rows_an_earlier_build_stored_makes_a_buffer_a_write_would_accept_and_is_told() {
        for (stored, slots, told) in [
            (2_000, 2_000, false),
            (16, 16, false),
            (65_536, 65_536, false),
            (4, 16, true),
            (100_000, 65_536, true),
            (i64::MAX as u64, 65_536, true),
        ] {
            assert_eq!(watch_slots(stored), slots, "{stored}");
            let notice = frames_rows_notice(stored);
            assert_eq!(notice.is_some(), told, "{notice:?}");
            // The channel is made: a number past what it can hold would end the process.
            drop(broadcast::channel::<u8>(watch_slots(stored)));
        }
        assert!(frames_rows_notice(100_000).unwrap().contains("100000"));
    }

    #[test]
    fn a_seal_opens_for_what_it_was_made_for_and_nothing_else() {
        let (mine, theirs) = (key(1), key(2));
        let aad = mail_aad("m1", "x", "probe", 5.0);
        let sealed = mine.seal(&aad, b"secret").unwrap();
        assert!(!sealed.contains("secret"));
        assert_eq!(mine.open(&aad, &sealed).as_deref(), Some(&b"secret"[..]));
        assert_eq!(theirs.open(&aad, &sealed), None, "another key");
        for other in [
            mail_aad("m2", "x", "probe", 5.0),
            mail_aad("m1", "y", "probe", 5.0),
            mail_aad("m1", "x", "echo", 5.0),
            mail_aad("m1", "x", "probe", 6.0),
            frame_aad("m1", 5),
        ] {
            assert_eq!(mine.open(&other, &sealed), None, "another mail");
        }
        let mut tampered = sealed.clone();
        tampered.replace_range(tampered.len() - 2.., "AA");
        assert_eq!(mine.open(&aad, &tampered), None);
        assert_ne!(
            mine.seal(&aad, b"secret").unwrap(),
            sealed,
            "a fresh nonce each time"
        );
        // Parts are told apart by their lengths, not by where one ends.
        assert_ne!(
            mail_aad("ab", "c", "probe", 1.0),
            mail_aad("a", "bc", "probe", 1.0)
        );
        assert_ne!(frame_aad("a", 1), frame_aad("b", 1));
        assert_ne!(mine.fingerprint(), theirs.fingerprint());
        assert_eq!(mine.fingerprint(), key(1).fingerprint());
        assert_eq!(mine.fingerprint().len(), 16);
    }
}
