// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Who may reach a Station's Bohío node, kept in the Registry so every Station and gateway that
//! shares it reads the same answer.
//!
//! Two families of documents, in the factor store both Registries already keep:
//!
//! * `station_nodes`, one per Station: the node's id and endpoints, signed by the Station's own
//!   identity ([`StationNode`]), so a grant to a Station names the Station and follows its node
//!   through a change of key.
//! * `node_grants`, one per grant ([`NodeGrant`]): which node, which subject (Headquarters, a
//!   Station or a person), which Bohío permissions, which directories and programs, until when.
//!   A grant taken away leaves a tombstone, so a grant a Station makes for itself once (the
//!   default one) is not made again.
//!
//! A grant names Bohío's permissions as text; the node refuses a name its Bohío revision does not
//! know where the grant is written and leaves it out where it is read.

use std::fmt;
use std::io;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::factors::{FactorChange, FactorStore};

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
    /// The node's id, `sha256:` and 64 hex digits: what a client pins.
    pub node_id: String,
    /// Where the node can be reached; none for a node that only dials.
    #[serde(default)]
    pub endpoints: Vec<String>,
    /// The account the node runs as.
    pub account: String,
    /// The AI6 version that serves it.
    pub version: String,
    /// When the record was signed, as Unix seconds.
    pub signed_at: f64,
    /// The signing identity's certificate (DER, base64).
    pub certificate: String,
    /// The signature scheme of `signature`, as TLS numbers it.
    pub scheme: u16,
    /// The identity's signature over every field above, base64.
    pub signature: String,
}

impl StationNode {
    /// The record this Station's identity is to sign: everything but the signature.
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
            endpoints,
            account: account.into(),
            version: version.into(),
            signed_at,
            certificate: String::new(),
            scheme: 0,
            signature: String::new(),
        }
    }

    /// This record with its signature.
    #[must_use]
    pub fn signed(
        mut self,
        certificate: impl Into<String>,
        scheme: u16,
        signature: impl Into<String>,
    ) -> Self {
        self.certificate = certificate.into();
        self.scheme = scheme;
        self.signature = signature.into();
        self
    }

    /// Whether `other` says the same thing about the node, whenever it was signed.
    #[must_use]
    pub fn same_node(&self, other: &Self) -> bool {
        self.station == other.station
            && self.node_id == other.node_id
            && self.endpoints == other.endpoints
            && self.account == other.account
            && self.version == other.version
    }
}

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
            (_, Some(id)) if !id.is_empty() => Ok(Self::Station(id.to_owned())),
            _ => Err("a node is `*` or `station:<id>`".to_owned()),
        }
    }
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
            (Some(id), _) if !id.is_empty() => Ok(Self::Station(id.to_owned())),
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
}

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
    /// Seen completing a handshake after it was enrolled: its holder holds the private key.
    Proven {
        /// When, as Unix seconds.
        at: f64,
    },
}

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
}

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
        }
    }

    /// Whether the key was seen completing a handshake.
    #[must_use]
    pub fn proven(&self) -> bool {
        matches!(self.state, BohioKeyState::Proven { .. })
    }

    /// Whether the key stands at `now`: proven, or pending and not lapsed.
    #[must_use]
    pub fn stands(&self, now: f64) -> bool {
        match self.state {
            BohioKeyState::Proven { .. } => true,
            BohioKeyState::Pending { expires_at } => now <= expires_at,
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
}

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
        }
    }

    /// Whether the answer is yes and still stands at `now`.
    #[must_use]
    pub fn permits(&self, now: f64) -> bool {
        self.allowed && now <= self.expires_at
    }

    fn key(&self) -> String {
        format!("{}~{}", self.station, self.person)
    }
}

/// What is kept under a grant's ID.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum Document {
    Live(Box<NodeGrant>),
    Deleted { by: String, at: f64 },
}

fn read_document(text: &str) -> io::Result<Document> {
    serde_json::from_str(text)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "a node grant is unreadable"))
}

fn write_document(document: &Document) -> io::Result<String> {
    serde_json::to_string(document).map_err(io::Error::other)
}

/// The signed node records and the grants the Registry keeps.
pub trait NodeGrantStore: FactorStore {
    /// `station`'s signed node record; none when it published none.
    ///
    /// # Errors
    ///
    /// `InvalidData` for a document this Registry did not write; the store's own errors.
    fn station_node(&self, station: &str) -> io::Result<Option<StationNode>> {
        self.factor_get(NODES, station)?
            .map(|text| decode_node(&text))
            .transpose()
    }

    /// Every Station's signed node record.
    ///
    /// # Errors
    ///
    /// As [`station_node`](Self::station_node).
    fn station_nodes(&self) -> io::Result<Vec<StationNode>> {
        self.factor_documents(NODES)?
            .into_iter()
            .map(|(_, text)| decode_node(&text))
            .collect()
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

    /// Every grant that has not been taken away.
    ///
    /// # Errors
    ///
    /// `InvalidData` for a document this Registry did not write; the store's own errors.
    fn node_grants(&self) -> io::Result<Vec<NodeGrant>> {
        let mut grants = Vec::new();
        for (_, text) in self.factor_documents(GRANTS)? {
            if let Document::Live(grant) = read_document(&text)? {
                grants.push(*grant);
            }
        }
        Ok(grants)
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
                Document::Deleted { .. } => Ok(None),
            },
            None => Ok(None),
        }
    }

    /// Makes `grant` unless its ID was ever used, by a grant or by one taken away; whether it
    /// was made.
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

    /// Takes the grant `id` away, leaving a tombstone that keeps the ID from being used again;
    /// whether a grant was there.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn revoke_node_grant(&self, id: &str, by: &str, at: f64) -> io::Result<bool> {
        let text = write_document(&Document::Deleted {
            by: by.to_owned(),
            at,
        })?;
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

    /// Every Bohío client key people enrolled.
    ///
    /// # Errors
    ///
    /// `InvalidData` for a document this Registry did not write; the store's own errors.
    fn bohio_keys(&self) -> io::Result<Vec<BohioKey>> {
        self.factor_documents(KEYS)?
            .into_iter()
            .map(|(_, text)| decode_key(&text))
            .collect()
    }

    /// The key `id`, when someone enrolled it and it has not been taken away.
    ///
    /// # Errors
    ///
    /// As [`bohio_keys`](Self::bohio_keys).
    fn bohio_key(&self, id: &str) -> io::Result<Option<BohioKey>> {
        self.factor_get(KEYS, id)?
            .map(|text| decode_key(&text))
            .transpose()
    }

    /// Enrols `key` as pending, unless someone holds the ID: one key belongs to one person. A
    /// pending enrolment that lapsed is not held; the same person enrolling again is `Kept`.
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
    /// by then: a handshake with a node proves its holder has the private key. The person it
    /// belongs to when it was proved now; none when it was not pending, or not in time.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn prove_bohio_key(&self, id: &str, seen_at: f64) -> io::Result<Option<String>> {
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
            if seen_at < key.enrolled_at || seen_at > expires_at {
                return Ok(FactorChange::Keep);
            }
            key.state = BohioKeyState::Proven { at: seen_at };
            proved = Some(key.person.clone());
            serde_json::to_string(&key)
                .map(FactorChange::Put)
                .map_err(io::Error::other)
        })?;
        Ok(proved)
    }

    /// Takes the key `id` away if `person` holds it.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn remove_bohio_key(&self, id: &str, person: &str) -> io::Result<KeyRemoved> {
        let mut outcome = KeyRemoved::Unknown;
        self.factor_update(KEYS, id, &mut |held| {
            let Some(held) = held else {
                outcome = KeyRemoved::Unknown;
                return Ok(FactorChange::Keep);
            };
            if decode_key(held)?.person == person {
                outcome = KeyRemoved::Removed;
                Ok(FactorChange::Remove)
            } else {
                outcome = KeyRemoved::HeldByAnother;
                Ok(FactorChange::Keep)
            }
        })?;
        Ok(outcome)
    }

    /// The gateway's answers about who may reach which Station's host.
    ///
    /// # Errors
    ///
    /// `InvalidData` for a document this Registry did not write; the store's own errors.
    fn host_answers(&self) -> io::Result<Vec<HostAnswer>> {
        self.factor_documents(ANSWERS)?
            .into_iter()
            .map(|(_, text)| {
                serde_json::from_str(&text).map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidData, "a host answer is unreadable")
                })
            })
            .collect()
    }

    /// Keeps `answer` in place of the one held for its person and Station.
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
            serde_json::from_str::<HostAnswer>(text).is_ok_and(|answer| now <= answer.expires_at)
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
            vec!["tcp://host:17630".to_owned()],
            "ai6",
            "1",
            10.0,
        )
        .signed("cert", 1027, "sig")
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
                .revoke_node_grant("default:a", "person:p", 2.0)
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
                .revoke_node_grant("default:a", "person:p", 3.0)
                .unwrap()
        );
        assert!(
            !registry
                .revoke_node_grant("never-made", "person:p", 3.0)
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
        assert_eq!(registry.prove_bohio_key(KEY, 9.0).unwrap(), None);
        assert_eq!(registry.prove_bohio_key(KEY, 611.0).unwrap(), None);
        assert!(!registry.bohio_key(KEY).unwrap().unwrap().proven());
        assert_eq!(
            registry.prove_bohio_key(KEY, 300.0).unwrap().as_deref(),
            Some("ana")
        );
        assert!(registry.bohio_key(KEY).unwrap().unwrap().proven());
        assert_eq!(registry.prove_bohio_key(KEY, 301.0).unwrap(), None);
        // A proved key stays held by its person for good.
        assert_eq!(
            registry
                .enrol_bohio_key(&key_of("bo", 9000.0), 9000.0)
                .unwrap(),
            Enrolled::HeldByAnother
        );
        assert_eq!(
            registry.remove_bohio_key(KEY, "bo").unwrap(),
            KeyRemoved::HeldByAnother
        );
        assert_eq!(
            registry.remove_bohio_key(KEY, "ana").unwrap(),
            KeyRemoved::Removed
        );
        assert_eq!(
            registry.remove_bohio_key(KEY, "ana").unwrap(),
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
    }

    fn a_second_handle_reads_the_grants_the_first_made(store: &dyn Store) {
        let mut one = grant("g1");
        one.subject = NodeSubject::Station("b".to_owned());
        one.node = NodeScope::Station("a".to_owned());
        one.expires_at = Some(99.0);
        store.handle().put_node_grant_once(&one).unwrap();
        assert_eq!(store.handle().node_grants().unwrap(), [one]);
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
        assert!(NodeScope::Every.covers("x"));
        assert!(NodeScope::Station("x".to_owned()).covers("x"));
        assert!(!NodeScope::Station("x".to_owned()).covers("y"));
    }
}
