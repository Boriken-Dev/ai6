// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Who may reach a Station's Bohío node, kept in the Registry so every Station and gateway that
//! shares it reads the same answer.
//!
//! Documents in the factor store both Registries already keep, each one signed ([`Seal`]) by a key
//! the reader's own trust roots vouch for, because whoever can write the Registry is not thereby
//! allowed to reach a host:
//!
//! * `station_nodes`, one per Station: the node's id, its repair key's id and its endpoints, signed
//!   by the Station's own certificate ([`StationNode`]), so a grant to a Station names the Station
//!   and follows its node through a change of key.
//! * `node_grants`, one per grant ([`NodeGrant`]): which node, which subject (Headquarters, a
//!   Station or a person), which Bohío permissions, which directories and programs, until when.
//!   Signed by the gateway. A grant taken away leaves a signed tombstone ([`GrantEnd`]), so its ID
//!   is not used again.
//! * `bohio_keys`, the keys people enrolled, and `node_people`, the gateway's answers to whether a
//!   person holds `station.host`: signed by the gateway. A node that saw a key complete a
//!   handshake adds its Station's signed proof ([`KeyProof`]).
//!
//! The Registry itself checks nothing of this: a node, which pins the roots, does
//! ([`check`]); a document that does not hold is ignored and reported.
//!
//! A grant names Bohío's permissions as text; the node refuses a name its Bohío revision does not
//! know where the grant is written and leaves it out where it is read.

use std::fmt;
use std::io;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::factors::{FactorChange, FactorStore};

// ---- sealing -------------------------------------------------------------------------------------

/// A signature over one document, and when it was made. The document says what it is for (its kind
/// and key are part of what is signed), so a signed document moved under another key does not
/// verify.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seal {
    /// The signer's certificate, as JSON.
    pub signer: String,
    /// The signature, hex.
    pub signature: String,
    /// When it was signed, as Unix seconds. A node keeps the newest it has seen for each document
    /// and ignores an older one, so a document replaced by an earlier copy of itself stays as it was.
    pub at: f64,
}

/// Signs what a document says: the gateway for a grant, a person's answer or an enrolled key, a
/// Station for its own node record and for the proof of a key.
pub trait Sealer: Send + Sync {
    /// The signer's certificate (JSON) and the signature (hex) over `statement`.
    ///
    /// # Errors
    ///
    /// Why this signer cannot sign.
    fn sign(&self, statement: &[u8], at: f64) -> Result<(String, String), String>;
}

/// Who may sign a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    /// The gateway: a key a pinned root certified for host grants.
    Gateway,
    /// This Station, and no other.
    Station(String),
}

/// What a signature that held says of its signer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    /// Whether the signer is a Station whose certificate marks it Headquarters-eligible.
    pub headquarters_eligible: bool,
    /// Whom the signer's certificate names (`gateway`, `station:<id>`).
    pub subject: String,
    /// The serial of the signer's certificate: a node refuses a lower one than it has seen for
    /// the same subject.
    pub serial: u64,
}

/// Checks the signature of a document against the roots the checking Station pins.
pub trait Checker: Send + Sync {
    /// Whether `statement` carries a signature of `role` made at its time `now`.
    ///
    /// # Errors
    ///
    /// Why it does not hold.
    fn check(
        &self,
        role: &Role,
        signer: &str,
        statement: &[u8],
        signature: &str,
        now: f64,
    ) -> Result<Signed, String>;
}

/// A document that is signed.
pub trait Sealed: Serialize + Clone {
    /// What the document is, signed into it.
    const KIND: &'static str;

    /// The key it is kept under.
    fn doc_key(&self) -> String;

    /// The document with nothing of the signature in it, as it was signed.
    #[must_use]
    fn bare(&self) -> Self;

    /// The seal it carries.
    fn seal_of(&self) -> Option<&Seal>;

    /// The document with `seal`.
    #[must_use]
    fn with_seal(self, seal: Option<Seal>) -> Self;
}

fn statement_of<T: Sealed>(doc: &T, key: &str, at: f64) -> Result<Vec<u8>, String> {
    let body = serde_json::to_string(&doc.bare()).map_err(|error| error.to_string())?;
    Ok(format!(
        "ai6 host document\n{}\n{key}\n{:016x}\n{body}",
        T::KIND,
        at.to_bits()
    )
    .into_bytes())
}

/// `doc`, signed by `by` at `at`.
///
/// # Errors
///
/// Why `by` cannot sign.
pub fn seal<T: Sealed>(doc: T, by: &dyn Sealer, at: f64) -> Result<T, String> {
    let key = doc.doc_key();
    let statement = statement_of(&doc, &key, at)?;
    let (signer, signature) = by.sign(&statement, at)?;
    Ok(doc.with_seal(Some(Seal {
        signer,
        signature,
        at,
    })))
}

/// Whether `doc`, held under `key`, carries a signature of `role` that holds at `now`.
///
/// # Errors
///
/// Why it does not: unsigned, signed by another, kept under another key, or a signature that fails.
pub fn check<T: Sealed>(
    doc: &T,
    key: &str,
    role: &Role,
    checker: &dyn Checker,
    now: f64,
) -> Result<Signed, String> {
    if doc.doc_key() != key {
        return Err(format!(
            "it names {:?} and is kept under {key:?}",
            doc.doc_key()
        ));
    }
    let seal = doc.seal_of().ok_or("it is not signed")?;
    let statement = statement_of(doc, key, seal.at)?;
    checker.check(role, &seal.signer, &statement, &seal.signature, now)
}

macro_rules! sealed {
    ($kind:ty, $name:literal, $key:expr, |$self_:ident| $bare:expr) => {
        impl Sealed for $kind {
            const KIND: &'static str = $name;
            fn doc_key(&self) -> String {
                let $self_ = self;
                $key
            }
            fn bare(&self) -> Self {
                let $self_ = self;
                $bare
            }
            fn seal_of(&self) -> Option<&Seal> {
                self.seal.as_ref()
            }
            fn with_seal(mut self, seal: Option<Seal>) -> Self {
                self.seal = seal;
                self
            }
        }
    };
}

/// The family a Station's signed node record is kept in; each key is a Station ID.
const NODES: &str = "station_nodes";

/// The family the grants are kept in; each key is a grant's ID.
const GRANTS: &str = "node_grants";

/// A Station's Bohío node, as the Station signed it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StationNode {
    /// The Station.
    pub station: String,
    /// The node's id, `sha256:` and 64 hex digits: what a client pins, and what a Station's
    /// Theater work dials with.
    pub node_id: String,
    /// The id of the key this Station's repairs of other Stations' hosts dial with, empty when it
    /// has none. Only this key, and only while the Station holds the Headquarters lease, is
    /// Headquarters; the node's own key is the Station's and nothing more.
    #[serde(default)]
    pub repair_id: String,
    /// Where the node can be reached; none for a node that only dials.
    #[serde(default)]
    pub endpoints: Vec<String>,
    /// The account the node runs as.
    pub account: String,
    /// The AI6 version that serves it.
    pub version: String,
    /// The absolute path of the `ai6` the node itself runs (`<install_dir>/node/bin/ai6`), which
    /// the repairs asked of its host run; empty when it does not say, and the host's `PATH` finds
    /// `ai6` then.
    #[serde(default)]
    pub program: String,
    /// The bootstrap file the node was started with, which those repairs are given.
    #[serde(default)]
    pub config: String,
    /// When the record was signed, as Unix seconds.
    pub signed_at: f64,
    /// The Station's signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal: Option<Seal>,
}

impl StationNode {
    /// The record this Station is to sign: everything but the signature.
    #[must_use]
    pub fn unsigned(
        station: impl Into<String>,
        node_id: impl Into<String>,
        endpoints: Vec<String>,
        account: impl Into<String>,
        version: impl Into<String>,
        signed_at: f64,
    ) -> Self {
        Self {
            station: station.into(),
            node_id: node_id.into(),
            repair_id: String::new(),
            endpoints,
            account: account.into(),
            version: version.into(),
            program: String::new(),
            config: String::new(),
            signed_at,
            seal: None,
        }
    }

    /// This record with the program and bootstrap file the repairs of its host run.
    #[must_use]
    pub fn running(mut self, program: impl Into<String>, config: impl Into<String>) -> Self {
        self.program = program.into();
        self.config = config.into();
        self
    }

    /// This record with `repair_id` as the key its repairs dial with.
    #[must_use]
    pub fn repairing(mut self, repair_id: impl Into<String>) -> Self {
        self.repair_id = repair_id.into();
        self
    }

    /// Whether `other` says the same thing about the node, whenever it was signed.
    #[must_use]
    pub fn same_node(&self, other: &Self) -> bool {
        self.station == other.station
            && self.node_id == other.node_id
            && self.repair_id == other.repair_id
            && self.endpoints == other.endpoints
            && self.account == other.account
            && self.version == other.version
            && self.program == other.program
            && self.config == other.config
    }
}

sealed!(StationNode, "station_node", this.station.clone(), |this| {
    let mut bare = this.clone();
    bare.seal = None;
    bare
});

/// Which node a grant is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeScope {
    /// The node of every Station.
    Every,
    /// The node of one Station.
    Station(String),
}

impl NodeScope {
    /// Whether this scope names the node of `station`.
    #[must_use]
    pub fn covers(&self, station: &str) -> bool {
        match self {
            Self::Every => true,
            Self::Station(own) => own == station,
        }
    }
}

impl fmt::Display for NodeScope {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Every => formatter.write_str("*"),
            Self::Station(id) => write!(formatter, "station:{id}"),
        }
    }
}

impl FromStr for NodeScope {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        match (text, text.strip_prefix("station:")) {
            ("*", _) => Ok(Self::Every),
            (_, Some(id)) => station_id(id).map(Self::Station),
            _ => Err("a node is `*` or `station:<id>`".to_owned()),
        }
    }
}

/// `id` as a Station ID, which is also its charge scope's name, so `station:<id>` means the same
/// Station here as in a charge; `station:*` is the charge template, and every node is `*`.
fn station_id(id: &str) -> Result<String, String> {
    if id == "*" {
        return Err("`station:*` names no Station; every node is `*`".to_owned());
    }
    super::store::validate_station_id(id)
        .map(|()| id.to_owned())
        .map_err(|error| format!("`station:{id}`: {error}"))
}

/// Who a grant is to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeSubject {
    /// The Station that holds the Headquarters lease now, so M wherever it runs.
    Headquarters,
    /// A Station's node.
    Station(String),
    /// A person, through a Bohío client key they enrolled.
    Person(String),
}

impl fmt::Display for NodeSubject {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Headquarters => formatter.write_str("headquarters"),
            Self::Station(id) => write!(formatter, "station:{id}"),
            Self::Person(id) => write!(formatter, "person:{id}"),
        }
    }
}

impl FromStr for NodeSubject {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        if text == "headquarters" {
            return Ok(Self::Headquarters);
        }
        match (text.strip_prefix("station:"), text.strip_prefix("person:")) {
            (Some(id), _) => station_id(id).map(Self::Station),
            (_, Some(id)) if !id.is_empty() => Ok(Self::Person(id.to_owned())),
            _ => Err("a subject is `headquarters`, `station:<id>` or `person:<id>`".to_owned()),
        }
    }
}

macro_rules! text_serde {
    ($($kind:ty),+) => {$(
        impl Serialize for $kind {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $kind {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = String::deserialize(deserializer)?;
                text.parse().map_err(serde::de::Error::custom)
            }
        }
    )+};
}

text_serde!(NodeScope, NodeSubject);

/// A right to a node.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeGrant {
    /// The grant's ID.
    pub id: String,
    /// The node it is for.
    pub node: NodeScope,
    /// Who it is to.
    pub subject: NodeSubject,
    /// Bohío's permission names.
    pub allow: Vec<String>,
    /// The directories file operations are confined to; none allows no file operation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fs_roots: Vec<String>,
    /// The programs `exec` and `shell` may start; none lets them run any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub programs: Vec<String>,
    /// Where `forward.connect` may reach, as Bohío writes the rules (`HOST:PORT`, a CIDR network, `unix:PATH`);
    /// none allows nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forward_connect: Vec<String>,
    /// What `forward.listen` may bind, as Bohío writes the rules (`127.0.0.1:0`, `127.0.0.1:18090-18099`,
    /// `unix:PATH`); none allows nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forward_listen: Vec<String>,
    /// When the grant ends, as Unix seconds; none does not end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<f64>,
    /// Who made it: a person, `station:<id>`, or `local` for one made on the host.
    pub issued_by: String,
    /// When it was made, as Unix seconds.
    pub issued_at: f64,
    /// The gateway's signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal: Option<Seal>,
}

sealed!(NodeGrant, "node_grant", this.id.clone(), |this| {
    let mut bare = this.clone();
    bare.seal = None;
    bare
});

impl NodeGrant {
    /// A grant of `allow` on `node` to `subject`.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        node: NodeScope,
        subject: NodeSubject,
        allow: Vec<String>,
        issued_by: impl Into<String>,
        issued_at: f64,
    ) -> Self {
        Self {
            id: id.into(),
            node,
            subject,
            allow,
            fs_roots: Vec::new(),
            programs: Vec::new(),
            forward_connect: Vec::new(),
            forward_listen: Vec::new(),
            expires_at: None,
            issued_by: issued_by.into(),
            issued_at,
            seal: None,
        }
    }

    /// Whether the grant still holds at `now`.
    #[must_use]
    pub fn live(&self, now: f64) -> bool {
        self.expires_at.is_none_or(|end| now < end)
    }
}

/// The family the Bohío client keys people enrolled are kept in; each key is the key's ID.
const KEYS: &str = "bohio_keys";

/// The family the gateway's answers to "may this person reach this Station's host" are kept in;
/// each key is the Station and the person.
const ANSWERS: &str = "node_people";

/// Where a person's Bohío client key stands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BohioKeyState {
    /// Enrolled, and not yet seen completing a handshake with a node.
    Pending {
        /// When the enrolment lapses unproved, as Unix seconds.
        expires_at: f64,
    },
    /// Taken away by the person: the document stays, signed, so an older copy of it cannot bring
    /// the key back.
    Removed {
        /// When, as Unix seconds.
        at: f64,
    },
}

/// A Station's statement that it saw a key complete a handshake: its holder holds the private key.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyProof {
    /// The key's ID.
    pub key: String,
    /// When that key was enrolled: a proof is for one enrolment, not for the next of the same key.
    pub enrolled_at: f64,
    /// The Station that saw the handshake.
    pub station: String,
    /// When it saw it, as Unix seconds.
    pub at: f64,
    /// That Station's signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal: Option<Seal>,
}

sealed!(KeyProof, "bohio_key_proof", this.key.clone(), |this| {
    let mut bare = this.clone();
    bare.seal = None;
    bare
});

/// A Bohío client key a person enrolled through the gateway.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BohioKey {
    /// The key's ID, `sha256:` and 64 hex digits.
    pub id: String,
    /// The person it belongs to: one key, one person.
    pub person: String,
    /// What the person calls it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// When it was enrolled, as Unix seconds.
    pub enrolled_at: f64,
    /// Where it stands.
    pub state: BohioKeyState,
    /// The gateway's signature over everything above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal: Option<Seal>,
    /// A Station's proof that its holder holds the private key; not part of what the gateway signs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<KeyProof>,
}

sealed!(BohioKey, "bohio_key", this.id.clone(), |this| {
    let mut bare = this.clone();
    bare.seal = None;
    bare.proof = None;
    bare
});

impl BohioKey {
    /// A key `id` of `person`, enrolled at `at` and lapsing at `expires_at` unless a node sees
    /// it complete a handshake.
    #[must_use]
    pub fn pending(
        id: impl Into<String>,
        person: impl Into<String>,
        label: Option<String>,
        at: f64,
        expires_at: f64,
    ) -> Self {
        Self {
            id: id.into(),
            person: person.into(),
            label,
            enrolled_at: at,
            state: BohioKeyState::Pending { expires_at },
            seal: None,
            proof: None,
        }
    }

    /// Whether a Station saw the key complete a handshake (its proof, not yet checked).
    #[must_use]
    pub fn proven(&self) -> bool {
        self.proof.is_some()
    }

    /// Whether the key stands at `now`: not removed, and proven or pending and not lapsed.
    #[must_use]
    pub fn stands(&self, now: f64) -> bool {
        match self.state {
            BohioKeyState::Removed { .. } => false,
            BohioKeyState::Pending { expires_at } => self.proven() || now <= expires_at,
        }
    }
}

/// What enrolling a key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enrolled {
    /// The key is now held, pending.
    Made,
    /// The person already holds it; nothing changed.
    Kept,
    /// Another person holds it.
    HeldByAnother,
}

/// What taking a key away did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRemoved {
    /// It was removed.
    Removed,
    /// Nobody holds it.
    Unknown,
    /// Another person holds it.
    HeldByAnother,
}

/// The gateway's answer, at one time, to whether a person holds `station.host` on a Station: the
/// node reads it and accepts the person's keys only while it stands.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostAnswer {
    /// The person.
    pub person: String,
    /// The Station.
    pub station: String,
    /// Whether the person holds `station.host` on the Station.
    pub allowed: bool,
    /// When the gateway asked, as Unix seconds.
    pub at: f64,
    /// When the answer lapses, as Unix seconds; a lapsed one answers nothing.
    pub expires_at: f64,
    /// The gateway's signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal: Option<Seal>,
}

sealed!(HostAnswer, "node_answer", this.key(), |this| {
    let mut bare = this.clone();
    bare.seal = None;
    bare
});

impl HostAnswer {
    /// The answer that `person` does or does not hold `station.host` on `station`, asked at `at`
    /// and standing until `expires_at`.
    #[must_use]
    pub fn new(
        person: impl Into<String>,
        station: impl Into<String>,
        allowed: bool,
        at: f64,
        expires_at: f64,
    ) -> Self {
        Self {
            person: person.into(),
            station: station.into(),
            allowed,
            at,
            expires_at,
            seal: None,
        }
    }

    /// Whether the answer is yes and still stands at `now`.
    #[must_use]
    pub fn permits(&self, now: f64) -> bool {
        self.allowed && now <= self.expires_at
    }

    /// The key the answer is kept under.
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}~{}", self.station, self.person)
    }
}

/// What is kept under a grant's ID.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum Document {
    Live(Box<NodeGrant>),
    Deleted(GrantEnd),
}

/// A grant taken away, signed by the gateway.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrantEnd {
    /// The grant's ID.
    pub id: String,
    /// Who took it away.
    pub by: String,
    /// When, as Unix seconds.
    pub at: f64,
    /// The gateway's signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal: Option<Seal>,
}

sealed!(GrantEnd, "node_grant_end", this.id.clone(), |this| {
    let mut bare = this.clone();
    bare.seal = None;
    bare
});

fn read_document(text: &str) -> io::Result<Document> {
    serde_json::from_str(text)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "a node grant is unreadable"))
}

fn write_document(document: &Document) -> io::Result<String> {
    serde_json::to_string(document).map_err(io::Error::other)
}

/// A grant as the Registry holds it: made, or taken away.
#[derive(Debug, Clone, PartialEq)]
pub enum GrantDoc {
    /// A grant.
    Live(Box<NodeGrant>),
    /// A grant taken away.
    Ended(GrantEnd),
}

/// Every document the nodes answer by, read whole and undecoded documents set apart: one that
/// cannot be read is named in `unreadable` and never fails the others.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostDocuments {
    /// The Stations' node records, with the key each is kept under.
    pub nodes: Vec<(String, StationNode)>,
    /// The grants and the tombstones of those taken away, with their keys.
    pub grants: Vec<(String, GrantDoc)>,
    /// The enrolled keys, with their keys.
    pub keys: Vec<(String, BohioKey)>,
    /// The gateway's answers, with their keys.
    pub answers: Vec<(String, HostAnswer)>,
    /// `family/key` of each document that could not be decoded.
    pub unreadable: Vec<String>,
}

/// The signed node records and the grants the Registry keeps. It keeps them: it does not check
/// what is signed (see [`check`]).
pub trait NodeGrantStore: FactorStore {
    /// `station`'s node record, as it was written; none when it published none. Not checked.
    ///
    /// # Errors
    ///
    /// `InvalidData` for a document this Registry did not write; the store's own errors.
    fn station_node(&self, station: &str) -> io::Result<Option<StationNode>> {
        self.factor_get(NODES, station)?
            .map(|text| decode_node(&text))
            .transpose()
    }

    /// Every node record that is kept under its own Station's ID, as written. Not checked.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn station_nodes(&self) -> io::Result<Vec<StationNode>> {
        Ok(self
            .factor_documents(NODES)?
            .into_iter()
            .filter_map(|(key, text)| decode_node(&text).ok().filter(|node| node.station == key))
            .collect())
    }

    /// The Station whose node `id` is, by its node's id or its repair key's; none when it is no
    /// Station's. The letters of an id may be of either case. Signatures are not checked: a record
    /// that is not believed still says whose node it is taken for.
    ///
    /// # Errors
    ///
    /// `InvalidData` naming the Station whose record does not read, when no other record has `id`;
    /// the store's own errors.
    fn station_of_node(&self, id: &str) -> io::Result<Option<String>> {
        let mut unread = None;
        for (station, text) in self.factor_documents(NODES)? {
            match decode_node(&text) {
                Ok(node)
                    if node.node_id.eq_ignore_ascii_case(id)
                        || node.repair_id.eq_ignore_ascii_case(id) =>
                {
                    return Ok(Some(station));
                }
                Ok(_) => {}
                Err(error) => unread = Some((station, error)),
            }
        }
        match unread {
            None => Ok(None),
            Some((station, error)) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the node record of Station {station:?} does not read ({error})"),
            )),
        }
    }

    /// Keeps `node` as its Station's record, replacing the one held.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a Station ID the Registry does not take; the store's own errors.
    fn publish_station_node(&self, node: &StationNode) -> io::Result<()> {
        super::store::validate_station_id(&node.station)?;
        let text = serde_json::to_string(node).map_err(io::Error::other)?;
        self.factor_update(NODES, &node.station, &mut |_| {
            Ok(FactorChange::Put(text.clone()))
        })
    }

    /// All the documents the nodes answer by, each decoded alone.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn host_documents(&self) -> io::Result<HostDocuments> {
        let mut found = HostDocuments::default();
        // One read of the four families: one snapshot, and one round trip on a distant database.
        let [nodes, grants, keys, answers] =
            <[_; 4]>::try_from(self.factor_documents_of(&[NODES, GRANTS, KEYS, ANSWERS])?)
                .map_err(|_| {
                    io::Error::other("a Registry answered for other families than were asked")
                })?;
        for (key, text) in nodes {
            match decode_node(&text) {
                Ok(node) => found.nodes.push((key, node)),
                Err(_) => found.unreadable.push(format!("{NODES}/{key}")),
            }
        }
        for (key, text) in grants {
            match read_document(&text) {
                Ok(Document::Live(grant)) => found.grants.push((key, GrantDoc::Live(grant))),
                Ok(Document::Deleted(end)) => found.grants.push((key, GrantDoc::Ended(end))),
                Err(_) => found.unreadable.push(format!("{GRANTS}/{key}")),
            }
        }
        for (key, text) in keys {
            match decode_key(&text) {
                Ok(held) => found.keys.push((key, held)),
                Err(_) => found.unreadable.push(format!("{KEYS}/{key}")),
            }
        }
        for (key, text) in answers {
            match serde_json::from_str(&text) {
                Ok(answer) => found.answers.push((key, answer)),
                Err(_) => found.unreadable.push(format!("{ANSWERS}/{key}")),
            }
        }
        Ok(found)
    }

    /// Every grant that has not been taken away, as written. Not checked.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn node_grants(&self) -> io::Result<Vec<NodeGrant>> {
        Ok(self
            .host_documents()?
            .grants
            .into_iter()
            .filter_map(|(_, doc)| match doc {
                GrantDoc::Live(grant) => Some(*grant),
                GrantDoc::Ended(_) => None,
            })
            .collect())
    }

    /// The grant `id`, when it is held and has not been taken away.
    ///
    /// # Errors
    ///
    /// As [`node_grants`](Self::node_grants).
    fn node_grant(&self, id: &str) -> io::Result<Option<NodeGrant>> {
        match self.factor_get(GRANTS, id)? {
            Some(text) => match read_document(&text)? {
                Document::Live(grant) => Ok(Some(*grant)),
                Document::Deleted(_) => Ok(None),
            },
            None => Ok(None),
        }
    }

    /// Makes `grant` (signed by the gateway before it is given) unless its ID was ever used, by a
    /// grant or by one taken away; whether it was made.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an ID or Station the Registry does not take or a grant that allows
    /// nothing; the store's own errors.
    fn put_node_grant_once(&self, grant: &NodeGrant) -> io::Result<bool> {
        if grant.allow.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a node grant must allow something",
            ));
        }
        let text = write_document(&Document::Live(Box::new(grant.clone())))?;
        let mut made = false;
        self.factor_update(GRANTS, &grant.id, &mut |held| {
            made = held.is_none();
            Ok(if made {
                FactorChange::Put(text.clone())
            } else {
                FactorChange::Keep
            })
        })?;
        Ok(made)
    }

    /// Takes the grant `id` away, leaving a tombstone signed by `sealer` (none leaves it unsigned,
    /// which a node does not believe) that keeps the ID from being used again; whether a grant was
    /// there.
    ///
    /// # Errors
    ///
    /// The store's own errors; why `sealer` cannot sign.
    fn revoke_node_grant(
        &self,
        id: &str,
        by: &str,
        at: f64,
        sealer: Option<&dyn Sealer>,
    ) -> io::Result<bool> {
        let mut end = GrantEnd {
            id: id.to_owned(),
            by: by.to_owned(),
            at,
            seal: None,
        };
        if let Some(sealer) = sealer {
            end = seal(end, sealer, at).map_err(io::Error::other)?;
        }
        let text = write_document(&Document::Deleted(end))?;
        let mut was_live = false;
        self.factor_update(GRANTS, id, &mut |held| {
            was_live =
                held.is_some_and(|text| matches!(read_document(text), Ok(Document::Live(_))));
            Ok(if was_live {
                FactorChange::Put(text.clone())
            } else {
                FactorChange::Keep
            })
        })?;
        Ok(was_live)
    }

    /// Every Bohío client key people enrolled and have not removed, as written. Not checked.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn bohio_keys(&self) -> io::Result<Vec<BohioKey>> {
        Ok(self
            .host_documents()?
            .keys
            .into_iter()
            .map(|(_, held)| held)
            .filter(|held| !matches!(held.state, BohioKeyState::Removed { .. }))
            .collect())
    }

    /// The key `id`, when someone enrolled it and it has not been taken away.
    ///
    /// # Errors
    ///
    /// As [`bohio_keys`](Self::bohio_keys).
    fn bohio_key(&self, id: &str) -> io::Result<Option<BohioKey>> {
        Ok(self
            .factor_get(KEYS, id)?
            .map(|text| decode_key(&text))
            .transpose()?
            .filter(|held| !matches!(held.state, BohioKeyState::Removed { .. })))
    }

    /// Enrols `key` (signed by the gateway before it is given) as pending, unless someone holds
    /// the ID: one key belongs to one person. A pending enrolment that lapsed, or one the person
    /// removed, is not held; the same person enrolling again is `Kept`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an ID that is not `sha256:` and 64 hex digits, or an empty person; the
    /// store's own errors.
    fn enrol_bohio_key(&self, key: &BohioKey, now: f64) -> io::Result<Enrolled> {
        check_key_id(&key.id)?;
        if key.person.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a Bohío key belongs to a person",
            ));
        }
        let text = serde_json::to_string(key).map_err(io::Error::other)?;
        let mut outcome = Enrolled::Made;
        self.factor_update(KEYS, &key.id, &mut |held| {
            let Some(held) = held else {
                outcome = Enrolled::Made;
                return Ok(FactorChange::Put(text.clone()));
            };
            let held = decode_key(held)?;
            if held.person == key.person && held.stands(now) {
                outcome = Enrolled::Kept;
                Ok(FactorChange::Keep)
            } else if held.person != key.person && held.stands(now) {
                outcome = Enrolled::HeldByAnother;
                Ok(FactorChange::Keep)
            } else {
                outcome = Enrolled::Made;
                Ok(FactorChange::Put(text.clone()))
            }
        })?;
        Ok(outcome)
    }

    /// Takes `id` as proved if it is pending, was enrolled before `seen_at` and had not lapsed
    /// by then: a handshake with a node proves its holder has the private key. The proof is
    /// signed by `sealer`, which is this Station's (none leaves it unsigned, which a node does not
    /// believe). The person it belongs to when it was proved now; none when it was not pending, or
    /// not in time.
    ///
    /// # Errors
    ///
    /// The store's own errors; why `sealer` cannot sign.
    fn prove_bohio_key(
        &self,
        id: &str,
        seen_at: f64,
        station: &str,
        sealer: Option<&dyn Sealer>,
    ) -> io::Result<Option<String>> {
        let mut proved = None;
        self.factor_update(KEYS, id, &mut |held| {
            proved = None;
            let Some(held) = held else {
                return Ok(FactorChange::Keep);
            };
            let mut key = decode_key(held)?;
            let BohioKeyState::Pending { expires_at } = key.state else {
                return Ok(FactorChange::Keep);
            };
            if key.proven() || seen_at < key.enrolled_at || seen_at > expires_at {
                return Ok(FactorChange::Keep);
            }
            let mut proof = KeyProof {
                key: key.id.clone(),
                enrolled_at: key.enrolled_at,
                station: station.to_owned(),
                at: seen_at,
                seal: None,
            };
            if let Some(sealer) = sealer {
                proof = seal(proof, sealer, seen_at).map_err(io::Error::other)?;
            }
            key.proof = Some(proof);
            proved = Some(key.person.clone());
            serde_json::to_string(&key)
                .map(FactorChange::Put)
                .map_err(io::Error::other)
        })?;
        Ok(proved)
    }

    /// Takes the key `id` away if `person` holds it, leaving a tombstone signed by `sealer` (none
    /// leaves it unsigned, which a node does not believe) so an older copy of the enrolment cannot
    /// bring it back.
    ///
    /// # Errors
    ///
    /// The store's own errors; why `sealer` cannot sign.
    fn remove_bohio_key(
        &self,
        id: &str,
        person: &str,
        at: f64,
        sealer: Option<&dyn Sealer>,
    ) -> io::Result<KeyRemoved> {
        let mut outcome = KeyRemoved::Unknown;
        self.factor_update(KEYS, id, &mut |held| {
            let Some(held) = held else {
                outcome = KeyRemoved::Unknown;
                return Ok(FactorChange::Keep);
            };
            let held = decode_key(held)?;
            if matches!(held.state, BohioKeyState::Removed { .. }) {
                outcome = KeyRemoved::Unknown;
                return Ok(FactorChange::Keep);
            }
            if held.person != person {
                outcome = KeyRemoved::HeldByAnother;
                return Ok(FactorChange::Keep);
            }
            outcome = KeyRemoved::Removed;
            let mut gone = held;
            gone.state = BohioKeyState::Removed { at };
            gone.proof = None;
            gone.seal = None;
            if let Some(sealer) = sealer {
                gone = seal(gone, sealer, at).map_err(io::Error::other)?;
            }
            serde_json::to_string(&gone)
                .map(FactorChange::Put)
                .map_err(io::Error::other)
        })?;
        Ok(outcome)
    }

    /// The gateway's answers about who may reach which Station's host, as written. Not checked.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn host_answers(&self) -> io::Result<Vec<HostAnswer>> {
        Ok(self
            .host_documents()?
            .answers
            .into_iter()
            .map(|(_, answer)| answer)
            .collect())
    }

    /// Keeps `answer` (signed by the gateway before it is given) in place of the one held for its
    /// person and Station.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn put_host_answer(&self, answer: &HostAnswer) -> io::Result<()> {
        let text = serde_json::to_string(answer).map_err(io::Error::other)?;
        self.factor_update(ANSWERS, &answer.key(), &mut |_| {
            Ok(FactorChange::Put(text.clone()))
        })
    }

    /// Removes the answers that lapsed before `now`; how many went.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn drop_lapsed_host_answers(&self, now: f64) -> io::Result<usize> {
        self.factor_retain(ANSWERS, &mut |_, text| {
            // One a newer version answered lapses at its own time too.
            super::read_past::<HostAnswer>(text).is_some_and(|(answer, _)| now <= answer.expires_at)
        })
    }
}

impl<T: FactorStore + ?Sized> NodeGrantStore for T {}

fn decode_key(text: &str) -> io::Result<BohioKey> {
    serde_json::from_str(text)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "a Bohío key is unreadable"))
}

/// A Bohío key's ID: `sha256:` and 64 hex digits.
fn check_key_id(id: &str) -> io::Result<()> {
    let digits = id.strip_prefix("sha256:").unwrap_or_default();
    if digits.len() == 64 && digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a Bohío key's ID is `sha256:` and 64 hex digits",
        ))
    }
}

fn decode_node(text: &str) -> io::Result<StationNode> {
    serde_json::from_str(text).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "a Station node record is unreadable",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::registry::suite::{Store, backend_tests};

    backend_tests!(
        a_station_node_is_published_and_replaced,
        a_node_or_repair_key_names_its_station,
        a_grant_taken_away_leaves_a_tombstone_that_keeps_its_id,
        a_second_handle_reads_the_grants_the_first_made,
        a_key_belongs_to_one_person_and_a_handshake_proves_it,
        a_pending_key_that_lapsed_is_not_held,
        host_answers_are_replaced_and_the_lapsed_ones_go
    );

    fn node(station: &str, id: &str) -> StationNode {
        StationNode::unsigned(
            station,
            id,
            vec!["tcp://host:7000".to_owned()],
            "ai6",
            "1",
            10.0,
        )
    }

    fn a_node_or_repair_key_names_its_station(store: &dyn Store) {
        let registry = store.handle();
        registry
            .publish_station_node(&node("a", "sha256:aa").repairing("sha256:ab"))
            .unwrap();
        registry
            .publish_station_node(&node("b", "sha256:bb"))
            .unwrap();
        for (id, station) in [
            ("sha256:aa", Some("a")),
            ("sha256:AB", Some("a")),
            ("sha256:bb", Some("b")),
            ("sha256:cc", None),
        ] {
            assert_eq!(
                registry.station_of_node(id).unwrap().as_deref(),
                station,
                "{id}"
            );
        }
        // A record that does not read may be the one asked for, unless another has the id.
        registry
            .factor_update(NODES, "c", &mut |_| Ok(FactorChange::Put("{".to_owned())))
            .unwrap();
        assert_eq!(
            registry.station_of_node("sha256:bb").unwrap().as_deref(),
            Some("b")
        );
        let unread = registry.station_of_node("sha256:cc").unwrap_err();
        assert_eq!(unread.kind(), io::ErrorKind::InvalidData);
        assert!(unread.to_string().contains("Station \"c\""), "{unread}");
    }

    fn grant(id: &str) -> NodeGrant {
        NodeGrant::new(
            id,
            NodeScope::Every,
            NodeSubject::Headquarters,
            vec!["info".to_owned()],
            "local",
            1.0,
        )
    }

    fn a_station_node_is_published_and_replaced(store: &dyn Store) {
        let registry = store.handle();
        assert_eq!(registry.station_node("a").unwrap(), None);
        registry
            .publish_station_node(&node("a", "sha256:1"))
            .unwrap();
        registry
            .publish_station_node(&node("b", "sha256:2"))
            .unwrap();
        registry
            .publish_station_node(&node("a", "sha256:3"))
            .unwrap();
        assert_eq!(
            registry.station_node("a").unwrap().unwrap().node_id,
            "sha256:3"
        );
        assert_eq!(registry.station_nodes().unwrap().len(), 2);
        assert!(
            registry
                .publish_station_node(&node("", "sha256:4"))
                .is_err()
        );
    }

    fn a_grant_taken_away_leaves_a_tombstone_that_keeps_its_id(store: &dyn Store) {
        let registry = store.handle();
        assert!(registry.put_node_grant_once(&grant("default:a")).unwrap());
        assert!(!registry.put_node_grant_once(&grant("default:a")).unwrap());
        assert!(
            registry
                .revoke_node_grant("default:a", "person:p", 2.0, None)
                .unwrap()
        );
        assert!(registry.node_grants().unwrap().is_empty());
        assert_eq!(registry.node_grant("default:a").unwrap(), None);
        assert!(
            !registry.put_node_grant_once(&grant("default:a")).unwrap(),
            "a grant taken away was made again"
        );
        assert!(
            !registry
                .revoke_node_grant("default:a", "person:p", 3.0, None)
                .unwrap()
        );
        assert!(
            !registry
                .revoke_node_grant("never-made", "person:p", 3.0, None)
                .unwrap()
        );
        let nothing = NodeGrant::new(
            "empty",
            NodeScope::Every,
            NodeSubject::Headquarters,
            Vec::new(),
            "local",
            1.0,
        );
        assert!(registry.put_node_grant_once(&nothing).is_err());
    }

    const KEY: &str = "sha256:0000000000000000000000000000000000000000000000000000000000000001";

    fn key_of(person: &str, at: f64) -> BohioKey {
        BohioKey::pending(KEY, person, Some("laptop".to_owned()), at, at + 600.0)
    }

    fn a_key_belongs_to_one_person_and_a_handshake_proves_it(store: &dyn Store) {
        let registry = store.handle();
        assert_eq!(
            registry
                .enrol_bohio_key(&key_of("ana", 10.0), 10.0)
                .unwrap(),
            Enrolled::Made
        );
        assert_eq!(
            registry
                .enrol_bohio_key(&key_of("ana", 11.0), 11.0)
                .unwrap(),
            Enrolled::Kept
        );
        assert_eq!(
            registry.enrol_bohio_key(&key_of("bo", 12.0), 12.0).unwrap(),
            Enrolled::HeldByAnother
        );
        assert_eq!(registry.bohio_key(KEY).unwrap().unwrap().person, "ana");
        // A handshake before the enrolment, or after it lapsed, proves nothing.
        assert_eq!(registry.prove_bohio_key(KEY, 9.0, "a", None).unwrap(), None);
        assert_eq!(
            registry.prove_bohio_key(KEY, 611.0, "a", None).unwrap(),
            None
        );
        assert!(!registry.bohio_key(KEY).unwrap().unwrap().proven());
        assert_eq!(
            registry
                .prove_bohio_key(KEY, 300.0, "a", None)
                .unwrap()
                .as_deref(),
            Some("ana")
        );
        assert!(registry.bohio_key(KEY).unwrap().unwrap().proven());
        assert_eq!(
            registry.prove_bohio_key(KEY, 301.0, "a", None).unwrap(),
            None
        );
        // A proved key stays held by its person for good.
        assert_eq!(
            registry
                .enrol_bohio_key(&key_of("bo", 9000.0), 9000.0)
                .unwrap(),
            Enrolled::HeldByAnother
        );
        assert_eq!(
            registry.remove_bohio_key(KEY, "bo", 9100.0, None).unwrap(),
            KeyRemoved::HeldByAnother
        );
        assert_eq!(
            registry.remove_bohio_key(KEY, "ana", 9100.0, None).unwrap(),
            KeyRemoved::Removed
        );
        assert_eq!(
            registry.remove_bohio_key(KEY, "ana", 9100.0, None).unwrap(),
            KeyRemoved::Unknown
        );
        assert!(registry.bohio_keys().unwrap().is_empty());
        assert!(
            registry
                .enrol_bohio_key(
                    &BohioKey::pending("sha256:short", "ana", None, 1.0, 2.0),
                    1.0
                )
                .is_err()
        );
    }

    fn a_pending_key_that_lapsed_is_not_held(store: &dyn Store) {
        let registry = store.handle();
        registry
            .enrol_bohio_key(&key_of("ana", 10.0), 10.0)
            .unwrap();
        assert_eq!(
            registry
                .enrol_bohio_key(&key_of("bo", 700.0), 700.0)
                .unwrap(),
            Enrolled::Made,
            "ana's enrolment lapsed unproved"
        );
        assert_eq!(registry.bohio_key(KEY).unwrap().unwrap().person, "bo");
    }

    fn host_answers_are_replaced_and_the_lapsed_ones_go(store: &dyn Store) {
        let registry = store.handle();
        registry
            .put_host_answer(&HostAnswer::new("ana", "a", true, 10.0, 70.0))
            .unwrap();
        registry
            .put_host_answer(&HostAnswer::new("ana", "b", true, 10.0, 20.0))
            .unwrap();
        registry
            .put_host_answer(&HostAnswer::new("ana", "a", false, 30.0, 90.0))
            .unwrap();
        let mut held = registry.host_answers().unwrap();
        held.sort_by(|one, other| one.station.cmp(&other.station));
        assert_eq!(held.len(), 2);
        assert!(!held[0].permits(40.0), "the newer answer is no");
        assert!(held[1].permits(15.0) && !held[1].permits(21.0));
        assert_eq!(registry.drop_lapsed_host_answers(50.0).unwrap(), 1);
        assert_eq!(registry.host_answers().unwrap().len(), 1);

        // One a newer version answered permits nothing here, and goes at its own end.
        let newer = r#"{"person":"bo","station":"a","allowed":true,"at":10.0,"expires_at":70.0,"with":"a badge"}"#;
        registry
            .factor_update(ANSWERS, "newer", &mut |_| {
                Ok(FactorChange::Put(newer.to_owned()))
            })
            .unwrap();
        assert_eq!(registry.host_answers().unwrap().len(), 1);
        assert_eq!(registry.drop_lapsed_host_answers(60.0).unwrap(), 0);
        assert!(registry.factor_get(ANSWERS, "newer").unwrap().is_some());
        assert_eq!(registry.drop_lapsed_host_answers(80.0).unwrap(), 1);
        assert_eq!(registry.factor_get(ANSWERS, "newer").unwrap(), None);
    }

    fn a_second_handle_reads_the_grants_the_first_made(store: &dyn Store) {
        let mut one = grant("g1");
        one.subject = NodeSubject::Station("b".to_owned());
        one.node = NodeScope::Station("a".to_owned());
        one.expires_at = Some(99.0);
        store.handle().put_node_grant_once(&one).unwrap();
        assert_eq!(store.handle().node_grants().unwrap(), [one]);
    }

    #[cfg(feature = "daemon")]
    use super::super::node_seal::fixtures::Authority;

    #[cfg(feature = "daemon")]
    #[test]
    fn a_signature_made_for_another_key_does_not_vouch_for_the_name_the_document_carries() {
        let authority = Authority::new();
        let a = authority.station("a", true);
        // Station a signs the statement of key "b" over a record that names Station a: the
        // signature holds for where the record is kept, so only the record's own name refuses it.
        let record = node("a", "sha256:1");
        let statement = statement_of(&record, "b", 5.0).unwrap();
        let (signer, signature) = a.sign(&statement, 5.0).unwrap();
        let forged = record.with_seal(Some(Seal {
            signer,
            signature,
            at: 5.0,
        }));
        let refused = check(
            &forged,
            "b",
            &Role::Station("a".to_owned()),
            &authority.checker(),
            6.0,
        )
        .unwrap_err();
        assert!(refused.contains("is kept under"), "{refused}");
    }

    #[cfg(feature = "daemon")]
    #[test]
    fn a_document_counts_only_when_the_right_signer_signed_it_for_its_own_key() {
        let authority = Authority::new();
        let checker = authority.checker();
        let gateway = authority.gateway();
        let signed = seal(grant("g"), &gateway, 5.0).unwrap();
        assert!(check(&signed, "g", &Role::Gateway, &checker, 6.0).is_ok());
        // Another key, an unsigned document, a changed one and the wrong signer all fail.
        assert!(check(&signed, "other", &Role::Gateway, &checker, 6.0).is_err());
        assert!(check(&grant("g"), "g", &Role::Gateway, &checker, 6.0).is_err());
        let mut widened = signed.clone();
        widened.allow.push("exec".to_owned());
        assert!(check(&widened, "g", &Role::Gateway, &checker, 6.0).is_err());
        let station = authority.station("a", false);
        let by_station = seal(grant("g"), &station, 5.0).unwrap();
        assert!(
            check(&by_station, "g", &Role::Gateway, &checker, 6.0).is_err(),
            "a Station's key is not the gateway's"
        );
        // A root nobody pins vouches for nothing.
        let stranger = Authority::new().gateway();
        let forged = seal(grant("g"), &stranger, 5.0).unwrap();
        assert!(check(&forged, "g", &Role::Gateway, &checker, 6.0).is_err());
    }

    #[cfg(feature = "daemon")]
    #[test]
    fn a_node_record_is_a_stations_own_and_only_for_its_own_key() {
        let authority = Authority::new();
        let checker = authority.checker();
        let a = authority.station("a", true);
        let record = seal(node("a", "sha256:1"), &a, 5.0).unwrap();
        let signed = check(&record, "a", &Role::Station("a".to_owned()), &checker, 6.0).unwrap();
        assert!(signed.headquarters_eligible);
        // Kept under another Station's key, or signed by another Station.
        assert!(check(&record, "b", &Role::Station("b".to_owned()), &checker, 6.0).is_err());
        let b = authority.station("b", false);
        let forged = seal(node("a", "sha256:1"), &b, 5.0).unwrap();
        assert!(check(&forged, "a", &Role::Station("a".to_owned()), &checker, 6.0).is_err());
    }

    #[test]
    fn scopes_and_subjects_read_back_as_written() {
        for text in ["*", "station:a"] {
            assert_eq!(text.parse::<NodeScope>().unwrap().to_string(), text);
        }
        for text in ["headquarters", "station:a", "person:p"] {
            assert_eq!(text.parse::<NodeSubject>().unwrap().to_string(), text);
        }
        for text in ["", "station:", "person:", "everyone"] {
            assert!(text.parse::<NodeSubject>().is_err(), "{text}");
        }
        assert!("station:".parse::<NodeScope>().is_err());
    }

    #[test]
    fn a_station_in_a_scope_or_subject_is_one_a_charge_could_name() {
        for text in ["station:*", "station:a:b", "station:a b", "station:a\tb"] {
            assert!(text.parse::<NodeScope>().is_err(), "{text}");
            assert!(text.parse::<NodeSubject>().is_err(), "{text}");
        }
        let long = format!("station:{}", "a".repeat(129));
        assert!(long.parse::<NodeScope>().is_err());
        let error = "station:*".parse::<NodeScope>().unwrap_err();
        assert!(error.contains("every node is `*`"), "{error}");
        assert!(NodeScope::Every.covers("x"));
        assert!(NodeScope::Station("x".to_owned()).covers("x"));
        assert!(!NodeScope::Station("x".to_owned()).covers("y"));
    }
}
