// src/auth.rs of cabuya 0596853f416c178d3c600ae243554953e91d9f27, unchanged but for its tests, a word of a comment and what reads and writes a
// key file, which are left out, and `super::Error` for `crate::Error`.
// What proves that older links go on working is this copy, so it is never edited.

//! Proving a peer before any byte reaches the application, and keeping everything after it inside the session the proof made.
//! A plain message after the handshake comes from whoever carries the connection, so none is ever taken.
//!
//! An endpoint proves by one [`Method`], chosen when it is built and never negotiated on a connection: a peer of the other method
//! fails the proof, and nothing falls back.

use core::fmt;
use core::str::FromStr;
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use coqui_builder::NonDefault;
use coqui_peer::{Established, Framing, Handshake, KeyMaterial, PeerId, TrustStore};
use coqui_peer_noise as noise;
use coqui_peer_webcrypto as webcrypto;
use coqui_transport::{Channel, Failure};

use super::Error;

/// A proof fits in a few short messages; this also bounds what an unproven peer can make us hold.
pub const MAX_PROOF_MESSAGE: usize = 3072;
/// What a WebCrypto record adds to a message: the type byte and the tag.
const WEBCRYPTO_OVERHEAD: usize = 17;
/// The most of a message one Noise part holds: 65535 bytes less the tag and the type byte.
const NOISE_PART: usize = 65_518;
/// A Noise key change: its length field, type byte and tag.
const NOISE_KEY_CHANGE: usize = 19;
/// How often a live session asks whether its peer is still allowed.
const RECHECK: Duration = Duration::from_secs(1);
/// RFC 8410's PKCS#8 header of an X25519 private key: a 48-byte document is this and the 32 bytes of the key.
const PKCS8_X25519_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x6e, 0x04, 0x22, 0x04, 0x20,
];
/// How every WebCrypto handshake message starts, which a Noise message of 32 bytes never does.
const WEBCRYPTO_START: &[u8] = b"{\"profile\":\"dev.boriken.coqui.peer-webcrypto/";

/// The proof an endpoint runs. A key belongs to one method: a peer id names a key of one type, so it can be proved only by its own
/// method, and an endpoint never holds keys of both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Method {
    /// `coqui-peer-webcrypto`: P-256 signatures and ECDH, for browsers whose WebCrypto has no X25519.
    WebCrypto,
    /// `coqui-peer-noise`: `Noise_XX_25519_AESGCM_SHA256`, with PIN pairing in the browser as well.
    Noise,
}

impl Method {
    /// The method a new identity gets when nothing names one. An existing identity keeps its own.
    pub const DEFAULT: Self = Self::Noise;

    /// Every method, in no order of preference.
    pub const ALL: [Self; 2] = [Self::WebCrypto, Self::Noise];

    /// The name a key of this method is stored under, as in [`KeyMaterial::method`]: `webcrypto` or `noise`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::WebCrypto => webcrypto::METHOD,
            Self::Noise => noise::METHOD,
        }
    }

    /// The longest record a message of `message` bytes can become in this method's session, whatever key limit its sender
    /// runs. A channel's limit for sealed messages is set from it, never from the message length. Under Noise a sender may
    /// change keys before any part of a record, each change 19 bytes, so this is `noise::record_length` and 19 more per part.
    #[must_use]
    pub const fn record_length(self, message: usize) -> usize {
        match self {
            Self::WebCrypto => message.saturating_add(WEBCRYPTO_OVERHEAD),
            Self::Noise => {
                let parts = message.div_ceil(NOISE_PART);
                let parts = if parts == 0 { 1 } else { parts };
                noise::record_length(message).saturating_add(parts.saturating_mul(NOISE_KEY_CHANGE))
            }
        }
    }

    /// The method a stored key belongs to, if it is one of these.
    #[must_use]
    pub fn of_key(material: &KeyMaterial) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|method| method.name() == material.method)
    }
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Method {
    type Err = Error;

    /// `webcrypto` or `noise`, exactly.
    fn from_str(text: &str) -> Result<Self, Error> {
        Self::ALL
            .into_iter()
            .find(|method| method.name() == text)
            .ok_or_else(|| Error::Identity("the method is webcrypto or noise".to_owned()))
    }
}

/// A private key, of one method.
#[derive(Clone)]
#[non_exhaustive]
pub enum Identity {
    /// A P-256 key.
    WebCrypto(webcrypto::Identity),
    /// An X25519 key.
    Noise(noise::Identity),
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identity")
            .field("method", &self.method())
            .field("peer", &self.peer_id())
            .finish()
    }
}

impl From<webcrypto::Identity> for Identity {
    fn from(identity: webcrypto::Identity) -> Self {
        Self::WebCrypto(identity)
    }
}

impl From<noise::Identity> for Identity {
    fn from(identity: noise::Identity) -> Self {
        Self::Noise(identity)
    }
}

/// The error and each cause beneath it, so a file that cannot be written says why.
fn identity_failed(error: impl std::error::Error) -> Error {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(next) = cause {
        text = format!("{text}: {next}");
        cause = next.source();
    }
    Error::Identity(text)
}

impl Identity {
    /// A new key of `method`, from the operating system's generator.
    ///
    /// # Errors
    ///
    /// [`Error::Identity`] when the generator fails.
    pub fn generate(method: Method) -> Result<Self, Error> {
        match method {
            Method::WebCrypto => webcrypto::Identity::generate()
                .map(Self::WebCrypto)
                .map_err(identity_failed),
            Method::Noise => noise::Identity::generate()
                .map(Self::Noise)
                .map_err(identity_failed),
        }
    }

    /// The key a 32-byte `secret` makes: the same secret is always the same key and peer id, so a controller that holds
    /// another program's secret knows that program's id without a file. Each end of a link has its own secret
    /// ([`Proof::handed`] refuses a peer with its own id). Noise only, where the secret is the X25519 private key. Treat
    /// `secret` as a key: it must come from a generator, never from a password or a guessable value.
    ///
    /// # Errors
    ///
    /// [`Error::Identity`] for [`Method::WebCrypto`], whose P-256 keys are not made from bytes this way.
    pub fn from_secret(method: Method, secret: &[u8; 32]) -> Result<Self, Error> {
        match method {
            Method::WebCrypto => Err(Error::Identity(
                "a key made from a secret is only of the noise method".to_owned(),
            )),
            Method::Noise => {
                // PKCS#8 of RFC 8410: the fixed header of an X25519 private key, then the key.
                let mut der = [0u8; 48];
                der[..16].copy_from_slice(&PKCS8_X25519_PREFIX);
                der[16..].copy_from_slice(secret);
                let made = noise::Identity::from_pkcs8_der(&der);
                // Clears this copy only: the caller's secret and the Noise library's own copy are theirs to drop.
                der.fill(0);
                std::hint::black_box(&der);
                made.map(Self::Noise).map_err(identity_failed)
            }
        }
    }

    /// This identity, if it is of `method`.
    ///
    /// # Errors
    ///
    /// [`Error::Identity`] naming both methods when it is not.
    pub fn of_method(self, method: Method) -> Result<Self, Error> {
        if self.method() == method {
            Ok(self)
        } else {
            Err(Error::Identity(format!(
                "this identity proves by {}, not {method}; a key belongs to one method, so {method} needs an identity of its own",
                self.method()
            )))
        }
    }

    /// Its method.
    #[must_use]
    pub const fn method(&self) -> Method {
        match self {
            Self::WebCrypto(_) => Method::WebCrypto,
            Self::Noise(_) => Method::Noise,
        }
    }

    /// Its peer id: the SHA-256 of its public key's SubjectPublicKeyInfo.
    #[must_use]
    pub fn peer_id(&self) -> PeerId {
        match self {
            Self::WebCrypto(identity) => identity.peer_id(),
            Self::Noise(identity) => identity.peer_id(),
        }
    }

    /// Its public key as a trust store keeps it, naming its method.
    #[must_use]
    pub fn key_material(&self) -> KeyMaterial {
        match self {
            Self::WebCrypto(identity) => identity.key_material(),
            Self::Noise(identity) => identity.key_material(),
        }
    }
}

/// What the host is asked about a proven key: the key, whether this side answered the connection, and the connection's source
/// when the host gave one. It is `true` to admit.
pub type Asking = dyn Fn(&KeyMaterial, bool, Option<SocketAddr>) -> bool + Send + Sync;

/// Whom a proof admits, decided after the peer proved its key and never before.
#[derive(Clone)]
#[non_exhaustive]
pub enum Trust {
    /// These ids, fixed when the proof is built. An empty set admits nobody.
    Pinned(BTreeSet<PeerId>),
    /// The keys a store accepts, of the proof's own method, read at each handshake. A responder records a proved stranger as
    /// waiting.
    Store(TrustStore),
    /// The host decides, at each handshake and after the proof, from the proven key, whether this side answered, and the
    /// connection's source. It is asked once, never for a key whose proof failed, and records nothing itself: a host that
    /// queues a refused stranger does it in its own closure. Build it with [`Trust::asked`].
    Asked(Arc<Asking>),
}

impl fmt::Debug for Trust {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pinned(ids) => f.debug_tuple("Pinned").field(ids).finish(),
            Self::Store(store) => f.debug_tuple("Store").field(store).finish(),
            Self::Asked(_) => f.debug_tuple("Asked").field(&"..").finish(),
        }
    }
}

impl Trust {
    /// Admits exactly these ids.
    pub fn pinned(ids: impl IntoIterator<Item = PeerId>) -> Self {
        Self::Pinned(ids.into_iter().collect())
    }

    /// Admits what `admit` answers `true` to: it gets the proven key, whether this side answered the connection and that
    /// connection's source. Under either method it runs once per handshake, after the proof held.
    pub fn asked(
        admit: impl Fn(&KeyMaterial, bool, Option<SocketAddr>) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self::Asked(Arc::new(admit))
    }

    fn webcrypto(self) -> webcrypto::Trust {
        match self {
            Self::Pinned(ids) => webcrypto::Trust::Pinned(ids),
            Self::Store(store) => webcrypto::Trust::Store(store),
            Self::Asked(admit) => {
                webcrypto::Trust::asked(move |key, answering, source| admit(key, answering, source))
            }
        }
    }

    fn noise(self) -> noise::Trust {
        match self {
            Self::Pinned(ids) => noise::Trust::Pinned(ids),
            Self::Store(store) => noise::Trust::Store(store),
            Self::Asked(admit) => {
                noise::Trust::asked(move |key, answering, source| admit(key, answering, source))
            }
        }
    }
}

/// An endpoint's proof: its identity's method, with whom it admits in each role. It is a [`coqui_peer::Method`], so [`prove`] and
/// [`prove_out`] run it, and its handshake ends in a [`Session`] of that method.
#[derive(Clone)]
#[non_exhaustive]
pub enum Proof {
    /// The WebCrypto method.
    WebCrypto(webcrypto::WebCrypto),
    /// The Noise method.
    Noise(noise::Noise),
}

impl fmt::Debug for Proof {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Proof")
            .field("method", &self.method())
            .finish_non_exhaustive()
    }
}

impl From<webcrypto::WebCrypto> for Proof {
    fn from(method: webcrypto::WebCrypto) -> Self {
        Self::WebCrypto(method)
    }
}

impl From<noise::Noise> for Proof {
    fn from(method: noise::Noise) -> Self {
        Self::Noise(method)
    }
}

/// Builds a [`Proof`]: [`Proof::builder`], the settings by name, then [`build`](Self::build).
#[derive(Debug)]
#[must_use]
pub struct ProofBuilder {
    inner: Inner,
    refusal: Option<&'static str>,
}

#[derive(Debug)]
enum Inner {
    WebCrypto(webcrypto::WebCryptoBuilder),
    Noise(noise::NoiseBuilder),
}

impl ProofBuilder {
    /// Whom [`prove_out`] admits.
    pub fn responders(mut self, trust: Trust) -> Self {
        self.inner = match self.inner {
            Inner::WebCrypto(builder) => Inner::WebCrypto(builder.responders(trust.webcrypto())),
            Inner::Noise(builder) => Inner::Noise(builder.responders(trust.noise())),
        };
        self
    }

    /// Whom [`prove`] admits.
    pub fn initiators(mut self, trust: Trust) -> Self {
        self.inner = match self.inner {
            Inner::WebCrypto(builder) => Inner::WebCrypto(builder.initiators(trust.webcrypto())),
            Inner::Noise(builder) => Inner::Noise(builder.initiators(trust.noise())),
        };
        self
    }

    /// What one key may carry in each direction: WebCrypto's session limit, Noise's key limit. The default is each method's
    /// (2^38 bytes for both), with no floor; any other, [`Proof::non_defaults`] says so.
    pub fn key_limit(mut self, bytes: u64) -> Self {
        self.inner = match self.inner {
            Inner::WebCrypto(builder) => Inner::WebCrypto(builder.session_limit(bytes)),
            Inner::Noise(builder) => Inner::Noise(builder.key_limit(bytes)),
        };
        self
    }

    /// Whether a sender changes its key at the limit by itself, which Noise does unless told not to. WebCrypto has no key
    /// change, so it takes only `false`: [`build`](Self::build) refuses `true` there.
    pub fn rekey(mut self, rekey: bool) -> Self {
        match self.inner {
            Inner::WebCrypto(_) if rekey => {
                self.refusal = Some("webcrypto has no key change: a session ends at its limit");
            }
            Inner::WebCrypto(_) => {}
            Inner::Noise(builder) => self.inner = Inner::Noise(builder.rekey(rekey)),
        }
        self
    }

    /// The longest handshake message WebCrypto takes; [`build`](Self::build) refuses it under Noise, whose handshake messages
    /// have fixed lengths and no such setting.
    pub fn max_message(mut self, bytes: usize) -> Self {
        match self.inner {
            Inner::WebCrypto(builder) => self.inner = Inner::WebCrypto(builder.max_message(bytes)),
            Inner::Noise(_) => {
                self.refusal = Some(
                    "noise has no handshake message limit: its messages are 32, 96 and 64 bytes",
                );
            }
        }
        self
    }

    /// The proof.
    ///
    /// # Errors
    ///
    /// [`Error::Proof`] when a setting the identity's method does not have was given.
    pub fn build(self) -> Result<Proof, Error> {
        if let Some(reason) = self.refusal {
            return Err(Error::Proof(reason.to_owned()));
        }
        Ok(match self.inner {
            Inner::WebCrypto(builder) => Proof::WebCrypto(builder.build().map_err(proof_failed)?),
            Inner::Noise(builder) => Proof::Noise(builder.build().map_err(proof_failed)?),
        })
    }
}

impl Proof {
    /// A builder for the proof of `identity`'s method, in neither role until
    /// [`responders`](ProofBuilder::responders) or [`initiators`](ProofBuilder::initiators).
    pub fn builder(identity: Identity) -> ProofBuilder {
        let inner = match identity {
            Identity::WebCrypto(identity) => {
                Inner::WebCrypto(webcrypto::WebCrypto::builder().identity(identity))
            }
            Identity::Noise(identity) => Inner::Noise(noise::Noise::builder().identity(identity)),
        };
        ProofBuilder {
            inner,
            refusal: None,
        }
    }

    /// The proof of two programs that each hold a key handed to them at start and know the other's peer id: it admits `peer` and
    /// nobody else, whether this side dials or answers. A peer holding any other key has another id and is refused, so the
    /// handed secrets are the only thing that lets a link through; the session still has fresh keys from the handshake.
    ///
    /// # Errors
    ///
    /// [`Error::Proof`] when `peer` is `identity`'s own id (a link to oneself proves nothing), or the proof cannot be built.
    pub fn handed(identity: Identity, peer: PeerId) -> Result<Self, Error> {
        if identity.peer_id() == peer {
            return Err(Error::Proof(
                "a handed proof pins the other end's id, which is not this end's own".to_owned(),
            ));
        }
        Self::builder(identity)
            .responders(Trust::pinned([peer]))
            .initiators(Trust::pinned([peer]))
            .build()
    }

    /// Its method.
    #[must_use]
    pub const fn method(&self) -> Method {
        match self {
            Self::WebCrypto(_) => Method::WebCrypto,
            Self::Noise(_) => Method::Noise,
        }
    }

    /// Its identity's peer id.
    #[must_use]
    pub fn peer_id(&self) -> PeerId {
        match self {
            Self::WebCrypto(method) => method.identity().peer_id(),
            Self::Noise(method) => method.identity().peer_id(),
        }
    }

    /// Every setting that asks less than its method's default, for the host to show.
    #[must_use]
    pub fn non_defaults(&self) -> Vec<NonDefault> {
        match self {
            Self::WebCrypto(method) => method.non_defaults(),
            Self::Noise(method) => method.non_defaults(),
        }
    }
}

/// A proof that failed, in its method's own words.
#[derive(Debug)]
#[non_exhaustive]
pub enum ProofError {
    /// WebCrypto's.
    WebCrypto(webcrypto::Error),
    /// Noise's.
    Noise(noise::Error),
}

impl fmt::Display for ProofError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WebCrypto(error) => error.fmt(f),
            Self::Noise(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ProofError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::WebCrypto(error) => Some(error),
            Self::Noise(error) => Some(error),
        }
    }
}

/// A [`Proof`]'s handshake in progress.
#[non_exhaustive]
pub enum ProofHandshake {
    /// WebCrypto's.
    WebCrypto(webcrypto::WebCryptoHandshake),
    /// Noise's.
    Noise(noise::NoiseHandshake),
}

impl fmt::Debug for ProofHandshake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProofHandshake").finish_non_exhaustive()
    }
}

impl Handshake for ProofHandshake {
    type Output = Session;
    type Error = ProofError;

    fn framing(&self) -> Framing {
        match self {
            Self::WebCrypto(handshake) => handshake.framing(),
            Self::Noise(handshake) => handshake.framing(),
        }
    }

    fn receive(&mut self, input: &[u8]) -> Result<(), ProofError> {
        match self {
            Self::WebCrypto(handshake) => handshake.receive(input).map_err(ProofError::WebCrypto),
            Self::Noise(handshake) => handshake.receive(input).map_err(ProofError::Noise),
        }
    }

    fn transmit(&mut self) -> Result<Option<Vec<u8>>, ProofError> {
        match self {
            Self::WebCrypto(handshake) => handshake.transmit().map_err(ProofError::WebCrypto),
            Self::Noise(handshake) => handshake.transmit().map_err(ProofError::Noise),
        }
    }

    fn is_complete(&self) -> bool {
        match self {
            Self::WebCrypto(handshake) => handshake.is_complete(),
            Self::Noise(handshake) => handshake.is_complete(),
        }
    }

    fn finish(self) -> Result<Established<Session>, ProofError> {
        match self {
            Self::WebCrypto(handshake) => handshake
                .finish()
                .map(|done| Established {
                    peer: done.peer,
                    key: done.key,
                    session: Session::WebCrypto(done.session),
                })
                .map_err(ProofError::WebCrypto),
            Self::Noise(handshake) => handshake
                .finish()
                .map(|done| Established {
                    peer: done.peer,
                    key: done.key,
                    session: Session::Noise(done.session),
                })
                .map_err(ProofError::Noise),
        }
    }
}

impl coqui_peer::Method for Proof {
    type Handshake = ProofHandshake;

    fn name(&self) -> &'static str {
        self.method().name()
    }

    fn initiate(&self) -> Result<ProofHandshake, ProofError> {
        match self {
            Self::WebCrypto(method) => method
                .initiate()
                .map(ProofHandshake::WebCrypto)
                .map_err(ProofError::WebCrypto),
            Self::Noise(method) => method
                .initiate()
                .map(ProofHandshake::Noise)
                .map_err(ProofError::Noise),
        }
    }

    fn respond(&self, source: Option<SocketAddr>) -> Result<ProofHandshake, ProofError> {
        match self {
            Self::WebCrypto(method) => method
                .respond(source)
                .map(ProofHandshake::WebCrypto)
                .map_err(ProofError::WebCrypto),
            Self::Noise(method) => method
                .respond(source)
                .map(ProofHandshake::Noise)
                .map_err(ProofError::Noise),
        }
    }
}

/// The session a proof ended in, of its method.
#[non_exhaustive]
pub enum Session {
    /// WebCrypto's.
    WebCrypto(webcrypto::Session),
    /// Noise's.
    Noise(noise::Session),
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("method", &self.method())
            .finish_non_exhaustive()
    }
}

impl From<webcrypto::Session> for Session {
    fn from(session: webcrypto::Session) -> Self {
        Self::WebCrypto(session)
    }
}

impl From<noise::Session> for Session {
    fn from(session: noise::Session) -> Self {
        Self::Noise(session)
    }
}

impl Session {
    /// Its method.
    #[must_use]
    pub const fn method(&self) -> Method {
        match self {
            Self::WebCrypto(_) => Method::WebCrypto,
            Self::Noise(_) => Method::Noise,
        }
    }

    /// The session id both ends agree on. It is not secret.
    #[must_use]
    pub fn id(&self) -> &[u8; 32] {
        match self {
            Self::WebCrypto(session) => session.id(),
            Self::Noise(session) => session.id(),
        }
    }

    /// Bytes secret to the two peers and bound to this run, under `label`; another label or length gives unrelated bytes.
    ///
    /// # Errors
    ///
    /// [`Error::Proof`] when the method refuses the length.
    pub fn export(&self, label: &str, out: &mut [u8]) -> Result<(), Error> {
        match self {
            Self::WebCrypto(session) => session.export(label, out).map_err(proof_failed),
            Self::Noise(session) => session.export(label, out).map_err(proof_failed),
        }
    }

    fn split(self) -> (Sealer, Opener) {
        match self {
            Self::WebCrypto(session) => {
                let (sealer, opener) = session.split();
                (Sealer::WebCrypto(sealer), Opener::WebCrypto(opener))
            }
            Self::Noise(session) => {
                let (sealer, opener) = session.split();
                (Sealer::Noise(sealer), Opener::Noise(opener))
            }
        }
    }
}

enum Sealer {
    WebCrypto(webcrypto::Sealer),
    Noise(noise::Sealer),
}

impl Sealer {
    fn seal(&mut self, message: &[u8]) -> Result<Vec<u8>, ()> {
        match self {
            Self::WebCrypto(sealer) => sealer.seal(message).map_err(drop),
            Self::Noise(sealer) => sealer.seal(message).map_err(drop),
        }
    }

    fn close(&mut self) -> Result<Vec<u8>, ()> {
        match self {
            Self::WebCrypto(sealer) => sealer.close().map_err(drop),
            Self::Noise(sealer) => sealer.close().map_err(drop),
        }
    }
}

enum Opener {
    WebCrypto(webcrypto::Opener),
    Noise(noise::Opener),
}

impl Opener {
    fn open(&mut self, record: &[u8]) -> Result<Option<Vec<u8>>, ()> {
        match self {
            Self::WebCrypto(opener) => opener.open(record).map_err(drop),
            Self::Noise(opener) => opener.open(record).map_err(drop),
        }
    }

    fn verify_end(&self) -> Result<(), ()> {
        match self {
            Self::WebCrypto(opener) => opener.verify_end().map_err(drop),
            Self::Noise(opener) => opener.verify_end().map_err(drop),
        }
    }
}

/// Runs the responder's side of the proof on `channel`, within `limit`, and gives a peer that proved itself `session_message`
/// from before the last message of the proof goes out, so the peer's first message after that meets the new limit. Size
/// `session_message` with [`Method::record_length`].
///
/// # Errors
///
/// [`Error::Proof`] for a refused or malformed proof, naming the peer's method when its first message shows it proves by
/// another; [`Error::Channel`] for silence or a failed channel.
pub fn prove<M: coqui_peer::Method, C: Channel>(
    method: &M,
    channel: &C,
    limit: Duration,
    session_message: usize,
) -> Result<Established<<M::Handshake as Handshake>::Output>, Error> {
    let proof = method.respond(None).map_err(proof_failed)?;
    drive(proof, method.name(), channel, limit, session_message)
}

/// [`prove`], as the side that connected. A peer that proves by another method ends the connection, which this reports as the
/// channel failing.
///
/// # Errors
///
/// As [`prove`].
pub fn prove_out<M: coqui_peer::Method, C: Channel>(
    method: &M,
    channel: &C,
    limit: Duration,
    session_message: usize,
) -> Result<Established<<M::Handshake as Handshake>::Output>, Error> {
    let proof = method.initiate().map_err(proof_failed)?;
    drive(proof, method.name(), channel, limit, session_message)
}

fn proof_failed(error: impl fmt::Display) -> Error {
    Error::Proof(error.to_string())
}

/// The method a refused first message shows its sender proves by, when that is not `ours`. Only a responder's first message can
/// show this: an initiator of another method gets no answer at all.
fn other_method(ours: &str, message: &[u8]) -> Option<Method> {
    if message.starts_with(WEBCRYPTO_START) {
        (ours != webcrypto::METHOD).then_some(Method::WebCrypto)
    } else if message.len() == 32 && message.first() != Some(&b'{') {
        (ours != noise::METHOD).then_some(Method::Noise)
    } else {
        None
    }
}

/// The next message, within `deadline`.
pub(crate) fn next<C: Channel>(channel: &C, deadline: Instant) -> Result<Vec<u8>, Error> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(Error::Channel(Failure::Timeout));
    }
    match channel.receive(Some(left)) {
        Ok(Some(message)) => Ok(message),
        Ok(None) => Err(Error::Channel(Failure::PathLost)),
        Err(failure) => Err(failure.into()),
    }
}

fn drive<H: Handshake, C: Channel>(
    mut proof: H,
    ours: &str,
    channel: &C,
    limit: Duration,
    session_message: usize,
) -> Result<Established<H::Output>, Error> {
    let deadline = Instant::now() + limit;
    let mut first = true;
    loop {
        let mut outgoing = Vec::new();
        while let Some(out) = proof.transmit().map_err(proof_failed)? {
            outgoing.push(out);
        }
        let complete = proof.is_complete();
        if complete {
            channel.set_max_message(session_message);
        }
        for out in &outgoing {
            channel.send(out)?;
        }
        if complete {
            return proof.finish().map_err(proof_failed);
        }
        let message = next(channel, deadline)?;
        let answering = first && outgoing.is_empty();
        first = false;
        if let Err(error) =
            check_size(&message).and_then(|()| proof.receive(&message).map_err(proof_failed))
        {
            return Err(match other_method(ours, &message).filter(|_| answering) {
                Some(theirs) => match ours.parse() {
                    Ok(ours) => Error::OtherMethod { peer: theirs, ours },
                    Err(_) => error,
                },
                None => error,
            });
        }
    }
}

fn check_size(message: &[u8]) -> Result<(), Error> {
    if message.len() > MAX_PROOF_MESSAGE {
        return Err(Error::Proof("a proof message is over its limit".to_owned()));
    }
    Ok(())
}

/// How often a kept record is tried again while waiting to receive.
const FLUSH_POLL: Duration = Duration::from_millis(20);
/// How often a send that waits for room looks for it.
const ROOM_POLL: Duration = Duration::from_millis(1);

struct SealerState {
    sealer: Sealer,
    /// A record the channel had no room for. Sealing takes the next sequence number, so it is sent as it is, or the
    /// peer would meet a gap.
    waiting: Option<Vec<u8>>,
}

/// A channel whose every message is inside a session. Anything that does not open ends it, and so does a connection cut before
/// the peer's close record, which is how a relay would hide what it held back.
pub struct Sealed<'a, C: Channel> {
    under: Under<'a, C>,
    /// A `wake` no `receive` has spent: a wait for room to deliver a kept record ends on it too.
    woken: AtomicBool,
    sealer: Mutex<SealerState>,
    opener: Mutex<Opener>,
    method: Method,
    allowed: Option<Box<dyn Fn() -> bool + Send + Sync + 'a>>,
    checked: Mutex<Instant>,
    revoked: AtomicBool,
    recheck: Duration,
}

impl<C: Channel> core::fmt::Debug for Sealed<'_, C> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Sealed").finish_non_exhaustive()
    }
}

/// The channel a [`Sealed`] runs over, borrowed or its own.
enum Under<'a, C: Channel> {
    Borrowed(&'a C),
    Owned(C),
}

impl<C: Channel + 'static> Sealed<'static, C> {
    /// Protects `channel` with `session`, of either method, and owns it: as [`Sealed::new`], for a holder that cannot keep a
    /// borrow, such as [`Mux::start`](crate::mux::Mux::start). Dropping it drops `channel` and sends no close record, which
    /// [`Channel::close`] sends before it closes `channel`.
    #[must_use]
    pub fn owning(channel: C, session: impl Into<Session>) -> Self {
        Self::over(Under::Owned(channel), session.into())
    }
}

impl<'a, C: Channel> Sealed<'a, C> {
    /// Protects `channel` with `session`, of either method.
    #[must_use]
    pub fn new(channel: &'a C, session: impl Into<Session>) -> Self {
        Self::over(Under::Borrowed(channel), session.into())
    }

    fn over(under: Under<'a, C>, session: Session) -> Self {
        let method = session.method();
        let (sealer, opener) = session.split();
        Self {
            under,
            woken: AtomicBool::new(false),
            sealer: Mutex::new(SealerState {
                sealer,
                waiting: None,
            }),
            opener: Mutex::new(opener),
            method,
            allowed: None,
            checked: Mutex::new(Instant::now()),
            revoked: AtomicBool::new(false),
            recheck: RECHECK,
        }
    }

    /// Ends the link within about a second once `allowed` says no, for a peer removed from a store while connected. A check that
    /// cannot tell has to say no: a store that cannot be read must not keep a link alive.
    ///
    /// The first failed check answers [`Failure::Permission`] from `receive` and leaves the channel open, so a [`Mux`](crate::mux::Mux)
    /// over it can close each stream with [`CloseReason::Revoked`](crate::mux::CloseReason::Revoked) before the owner closes the
    /// channel; any later `receive` closes it.
    #[must_use]
    pub fn with_check(mut self, allowed: impl Fn() -> bool + Send + Sync + 'a) -> Self {
        self.allowed = Some(Box::new(allowed));
        self
    }

    /// The method of the session it was given.
    #[must_use]
    pub const fn method(&self) -> Method {
        self.method
    }

    /// How often [`Sealed::with_check`] asks: a second unless set.
    #[must_use]
    pub const fn with_check_every(mut self, recheck: Duration) -> Self {
        self.recheck = recheck;
        self
    }

    fn channel(&self) -> &C {
        match &self.under {
            Under::Borrowed(channel) => channel,
            Under::Owned(channel) => channel,
        }
    }

    /// Sends a kept record, if there is one. [`Failure::NoProgress`] means it is still kept.
    fn flush(&self, state: &mut SealerState) -> Result<(), Failure> {
        let Some(record) = state.waiting.take() else {
            return Ok(());
        };
        let sent = self.channel().send(&record);
        if sent == Err(Failure::NoProgress) {
            state.waiting = Some(record);
        }
        sent
    }

    fn still_allowed(&self) -> bool {
        let Some(allowed) = &self.allowed else {
            return true;
        };
        let mut checked = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
        if checked.elapsed() < self.recheck {
            return true;
        }
        *checked = Instant::now();
        allowed()
    }
}

impl<C: Channel> Channel for Sealed<'_, C> {
    /// [`Failure::NoProgress`] means this message was not taken, so send it again. A record has to go in the order it was sealed, so
    /// one the link cannot take yet is kept and goes before anything else: it is already this channel's to deliver, and is never sent
    /// as if it were another caller's message.
    fn send(&self, message: &[u8]) -> Result<(), Failure> {
        let mut state = self.sealer.lock().unwrap_or_else(PoisonError::into_inner);
        self.flush(&mut state)?;
        let record = state.sealer.seal(message).map_err(|_| Failure::Protocol)?;
        match self.channel().send(&record) {
            Err(Failure::NoProgress) => {
                state.waiting = Some(record);
                Ok(())
            }
            other => other,
        }
    }

    /// As `send`, waiting up to `timeout` for room for a record kept from before; [`Failure::Timeout`] means this message was not
    /// taken.
    fn send_timeout(&self, message: &[u8], timeout: Option<Duration>) -> Result<(), Failure> {
        let until = timeout.map(|limit| Instant::now() + limit);
        // Offered again rather than left to the channel's own wait, which would hold the sealer all that time: a receive and a
        // close need it, and two ends each sending into a full link would then never read.
        loop {
            match self.send(message) {
                Err(Failure::NoProgress) if until.is_none_or(|at| Instant::now() < at) => {
                    std::thread::sleep(ROOM_POLL);
                }
                Err(Failure::NoProgress) => return Err(Failure::Timeout),
                other => return other,
            }
        }
    }

    fn receive(&self, timeout: Option<Duration>) -> Result<Option<Vec<u8>>, Failure> {
        // The first answer leaves the channel open, so a mux over it can still tell each stream why before its owner closes the
        // channel; any later call closes it.
        if self.revoked.load(Ordering::SeqCst) {
            self.channel().close();
            return Err(Failure::Permission);
        }
        if !self.still_allowed() {
            self.revoked.store(true, Ordering::SeqCst);
            return Err(Failure::Permission);
        }
        let mut opener = self.opener.lock().unwrap_or_else(PoisonError::into_inner);
        let until = timeout.map(|limit| Instant::now() + limit);
        let incoming = loop {
            // With nothing more to send, this is what delivers a kept record.
            let waiting = {
                let mut state = self.sealer.lock().unwrap_or_else(PoisonError::into_inner);
                match self.flush(&mut state) {
                    Ok(()) => false,
                    Err(Failure::NoProgress) => true,
                    Err(failure) => return Err(failure),
                }
            };
            if !waiting {
                break self
                    .channel()
                    .receive(until.map(|at| at.saturating_duration_since(Instant::now())));
            }
            let left = until.map_or(FLUSH_POLL, |at| {
                at.saturating_duration_since(Instant::now())
            });
            match self.channel().receive(Some(left.min(FLUSH_POLL))) {
                Err(Failure::Timeout)
                    if until.is_none_or(|at| Instant::now() < at)
                        && !self.woken.load(Ordering::SeqCst) => {}
                other => break other,
            }
        };
        // Whatever ended the wait spent any wake there was, as the channel beneath spent its own.
        self.woken.store(false, Ordering::SeqCst);
        let incoming = incoming?;
        let Some(record) = incoming else {
            return match opener.verify_end() {
                Ok(()) => Ok(None),
                Err(_) => Err(Failure::PathLost),
            };
        };
        match opener.open(&record) {
            Ok(opened) => Ok(opened),
            Err(_) => {
                self.channel().close();
                Err(Failure::Protocol)
            }
        }
    }

    /// Sends this side's close record, then ends the channel. Safe to call more than once.
    fn close(&self) {
        let mut state = self.sealer.lock().unwrap_or_else(PoisonError::into_inner);
        // Out of order, the close record would read as tampering, so a link that cannot take what comes before it ends without one.
        if self.flush(&mut state).is_ok()
            && let Ok(record) = state.sealer.close()
        {
            let _ = self.channel().send(&record);
        }
        drop(state);
        self.channel().close();
    }

    /// Passed to the channel beneath, so a reader blocked in `receive` ends at once.
    fn wake(&self) {
        self.woken.store(true, Ordering::SeqCst);
        self.channel().wake();
    }

    fn unwake(&self) {
        self.woken.store(false, Ordering::SeqCst);
        self.channel().unwake();
    }

    fn set_max_message(&self, bytes: usize) {
        self.channel()
            .set_max_message(self.method.record_length(bytes));
    }
}
