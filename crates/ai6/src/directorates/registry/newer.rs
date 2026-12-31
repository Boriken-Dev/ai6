// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Records a newer version stored, as this one reads them.
//!
//! Every kind of stored record is in [`KINDS`], which says what a field this version does not know does to it. Of a kind
//! that is read past, [`read`] leaves the field out of what this version works with and [`keep`] puts it back where the
//! record is written again. A kind whose fields say what is allowed refuses the whole record instead, since what the
//! field forbids would be allowed without a word. Whichever it is, a record that cannot be read is left out of its list
//! alone, and [`left_out`] names it.
//!
//! The types stay strict, so a typing mistake in what a person or a tool sends is still refused.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fmt;
use std::io;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use serde::de::value::StringDeserializer;
use serde::de::{
    DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, IntoDeserializer, MapAccess,
    SeqAccess, VariantAccess, Visitor,
};

use super::limits::RegistryLimits;
use crate::bounds::Limit;

/// Puts what `stored` holds and the kind does not know back into `written`, within a size.
type Keep = fn(Kind, &str, (&[u8], Vec<u8>), Limit) -> Vec<u8>;

/// What a field this version does not know does to a stored record.
#[derive(Clone, Copy)]
pub(super) enum Newer {
    /// It is read past and kept where this version writes the record again.
    Past(Keep),
    /// It is read past and kept, and the record is taken as the stricter case, which the text says.
    Stricter(Keep, &'static str),
    /// The whole record is refused, for the reason the text gives.
    Refused(&'static str),
    /// There is none: the text says what is kept instead of a record with fields.
    NoFields(#[expect(dead_code, reason = "it is for who reads the table")] &'static str),
}

/// One kind of stored record.
pub(super) struct Entry {
    pub(super) kind: Kind,
    /// Its name in the log.
    name: &'static str,
    /// Its folders and files in the root of the file Registry.
    pub(super) files: &'static [&'static str],
    /// Its tables of the SQL Registry that hold a record as text. A table with a column for each field (`ai6_rec_`)
    /// needs none: another version's column is another version of the database, which a build that does not know it
    /// refuses to open.
    #[cfg(test)]
    pub(super) tables: &'static [&'static str],
    pub(super) newer: Newer,
}

macro_rules! kinds {
    ($($kind:ident, $name:literal, [$($file:literal),*], [$($table:literal),*], $newer:expr;)*) => {
        /// The kinds of records the Registry keeps.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub(crate) enum Kind { $($kind),* }

        /// Every kind, and what a field this version does not know does to it.
        pub(super) const KINDS: &[Entry] = &[$(Entry {
            kind: Kind::$kind,
            name: $name,
            files: &[$($file),*],
            #[cfg(test)]
            tables: &[$($table),*],
            newer: $newer,
        }),*];
    };
}

const PLACES_WORK: &str = "it says what an Agent is to do and under which conditions, and a condition this version does \
                           not know would be left out of the work";
const SAYS_WHO_MAY: &str =
    "it says what somebody may do, and a limit this version does not know would not be held";
const HOLDS_THE_WORK: &str =
    "it says who holds the work, and a condition of that would let two hold it";
const SEALED: &str =
    "it is sealed or signed, or says to whom; what is not understood of it is not trusted";
const TOLD_TO: &str =
    "it says who may be told of it, and a bound this version does not know would not be held";

kinds! {
    Account, "account", ["accounts"], [], Newer::Past(keep::<super::accounts::AccountState>);
    Context, "Run context", ["contexts"], [], Newer::Past(replaced);
    AssistantLog, "conversation entry", ["assistant-log"], [], Newer::Past(replaced);
    AgentRecord, "Agent record", ["agent-records"], ["ai6_agent_records"], Newer::Past(keep::<super::agent_records::AgentRecord>);
    Usage, "usage ledger", ["usage"], [], Newer::Past(keep::<crate::directorates::medical::usage::MissionUsage>);
    Timeline, "timeline event", ["timeline"], [], Newer::Past(replaced);
    Logbook, "Station logbook", ["logbook"], [], Newer::Past(keep::<Vec<super::logbook::StationReport>>);
    Ledger, "Run ledger", ["ledgers"], [], Newer::Past(keep::<super::ledgers::LedgerMeta>);
    Audit, "audit record", ["audit"], [], Newer::Past(replaced);
    FinalReport, "final report", ["final-reports"], [], Newer::Past(replaced);
    Sleeper, "Sleeper authorization", ["sleepers"], [], Newer::Past(keep::<super::sleepers::SleeperAuthorization>);
    IssueLinks, "list of linked issues", ["mission-issues"], ["ai6_mission_issues"], Newer::Past(keep::<Vec<super::mission_issues::IssueLink>>);
    IssueOutbox, "issue comment to send", ["issue-outbox"], ["ai6_issue_outbox"], Newer::Past(keep::<super::mission_issues::OutboxEntry>);
    IssueQuestions, "list of issue questions", ["issue-questions"], ["ai6_issue_questions"], Newer::Past(keep::<Vec<super::mission_issues::IssueQuestion>>);
    IssueReplies, "list of issue replies", ["issue-replies"], ["ai6_issue_replies"], Newer::Past(keep::<Vec<super::mission_issues::IssueReply>>);
    IssueProposal, "issue proposal", ["issue-proposals"], ["ai6_issue_proposals"], Newer::Past(keep::<super::mission_issues::IssueProposal>);
    MissionReview, "Mission review", ["mission-reviews"], ["ai6_mission_reviews"], Newer::Past(keep::<super::reviews::MissionReview>);
    MissionWait, "Mission wait", ["mission-waits"], [], Newer::Past(replaced);
    SourceCursor, "Source cursor", ["sources"], [], Newer::Past(replaced);
    Station, "Station check-in", ["stations"], ["ai6_stations"], Newer::Past(own_fields);
    TrialSuite, "trial suite", ["trial-suites"], ["ai6_trial_suites"], Newer::Past(replaced);
    Principal, "person", ["principals"], ["ai6_principals"], Newer::Past(keep::<super::principals::PrincipalRecord>);
    OoPreferences, "Outer Office preferences", ["oo-preferences"], ["ai6_oo_preferences"], Newer::Past(own_fields);

    AgentLink, "app link", ["agent-links"], ["ai6_agent_links"],
        Newer::Stricter(keep::<super::agent_links::AgentLinkRecord>, "it is listed and can be revoked, and gives no tools");
    ApiKey, "API key", ["api-keys"], [],
        Newer::Stricter(keep::<super::api_keys::ApiKeyRecord>, "it is listed and can be removed, and lets nobody in");
    AccessToken, "sign-in", ["access-tokens"], [],
        Newer::Stricter(keep::<crate::AccessTokenRecord>, "it can be revoked, and lets nobody in");
    Hold, "hold", ["holds"], [], Newer::Stricter(replaced, "it holds the whole Agent or route it names");
    StationStop, "Station stop", ["stops"], [], Newer::Stricter(replaced, "the Station stays stopped");

    AgentLinkCode, "app link code", ["agent-link-codes"], [], Newer::Refused(SAYS_WHO_MAY);
    Factor, "second factor", ["factors"], [], Newer::Refused("one that cannot be read is not the same as none, which asks for nothing");
    ClearanceGrant, "clearance grant", ["clearance-grants"], [], Newer::Refused(SAYS_WHO_MAY);
    ClassAuthorization, "class authorization", ["class-authorizations"], [], Newer::Refused(SAYS_WHO_MAY);
    Approval, "approval", ["approvals"], [], Newer::Refused(SAYS_WHO_MAY);
    AgentRole, "Agent role", ["agent-roles"], ["ai6_agent_roles"], Newer::Refused(SAYS_WHO_MAY);
    Configuration, "configuration record", [], [], Newer::Refused(SAYS_WHO_MAY);
    Quarantine, "quarantine", ["quarantine"], [], Newer::Refused("an Agent it covers in a way this version does not know would be given work");
    Control, "control", ["controls"], ["ai6_controls"], Newer::Refused("it is an order to a Station, and a condition of it would be left out");
    Brief, "brief", ["new", "claimed", "done", "failed", "held", "vetting", "proposals", "provenance"], [], Newer::Refused(PLACES_WORK);
    Run, "Run record", ["runs"], [], Newer::Refused("it says what the Run is held to, and a restriction this version does not know would not be held");
    Charge, "charge", ["charges"], [], Newer::Refused(PLACES_WORK);
    Report, "Report", ["reports", "report-sources", "report-clearances", "report-versions"], [], Newer::Refused(TOLD_TO);
    Referral, "referral", ["referrals"], [], Newer::Past(keep::<super::referrals::Referral>);
    ReportOpening, "opening of a Report", ["report-openings"], [], Newer::Past(replaced);
    Cable, "Cable", ["cables"], [], Newer::Refused(TOLD_TO);
    Mail, "mail between gateways", ["mail"], ["ai6_gateway_mail"], Newer::Refused("it is an order to one gateway, read once and removed");
    Sealed, "sealed value", ["sealed"], ["ai6_sealed_values"], Newer::Refused(SEALED);
    SealingKey, "sealing key", ["sealing-keys"], ["ai6_sealing_keys"], Newer::Refused(SEALED);
    Lease, "lease", ["leases", "claims", "headquarters"], ["ai6_leases"], Newer::Refused(HOLDS_THE_WORK);
    MissionId, "Mission ID", ["mission-ids"], [], Newer::Refused("two Missions would be given one ID");
    StationSettings, "Station settings", ["station-settings"], ["ai6_station_settings"], Newer::Refused("they bound what a Station takes on");

    CableQuotas, "Cable quotas", ["cable-quotas.json"], [], Newer::NoFields("a number for each bucket");
    IssueCursors, "issue cursors", ["issue-cursors"], ["ai6_issue_cursors"], Newer::NoFields("a text of the tracker's");
    AccessTokenDigests, "sign-in digests", ["access-token-digests"], [], Newer::NoFields("the ID of a sign-in");
    Cancels, "cancels", ["cancels"], [], Newer::NoFields("a time");
    Frames, "frames between gateways", ["relay", "frames"], ["ai6_gateway_frames"], Newer::NoFields("the bytes a gateway sent");
    Codes, "app link codes", [], ["ai6_agent_link_codes"], Newer::NoFields("a column for each part of a code");
    Factors, "second factors", [], ["ai6_factors"], Newer::NoFields("a text the gateway reads");
    Marks, "marks of the Registry", [".ai6-registry.lock", "audit-pruned", "clock"], ["ai6_clock", "ai6_schema"], Newer::NoFields("a number or nothing");
}

/// The documents kept by family in the store of the second factors, and what a field this version does not know does to
/// one. A family is `loose` where its type reads past the field and the document is written whole, without it.
#[cfg(test)]
pub(super) const DOCUMENTS: &[(&str, Newer)] = {
    const LOOSE: Newer = Newer::Past(replaced);
    const HOST: Newer = Newer::Refused(SEALED);
    &[
        (
            "pins",
            Newer::Refused("it says which certificates sign an account in"),
        ),
        ("station_nodes", HOST),
        ("node_grants", HOST),
        ("bohio_keys", HOST),
        ("node_people", HOST),
        ("repair_requests", Newer::Refused(SAYS_WHO_MAY)),
        ("totp", Newer::Refused("it is a second factor")),
        ("totp_enrolling", Newer::Refused("it is a second factor")),
        ("passkey", Newer::Refused("it is a second factor")),
        (
            "passkey_registering",
            Newer::Refused("it is a second factor"),
        ),
        ("passkey_ceremony", Newer::Refused("it is a second factor")),
        (
            "assistant-session",
            Newer::Stricter(replaced, "it can be ended, and lets nobody in"),
        ),
        (
            "assistant-proposal",
            Newer::Stricter(
                replaced,
                "it is listed and can be turned down, and is not confirmed",
            ),
        ),
        ("station-links", LOOSE),
        ("station-link-up", LOOSE),
        ("station-proof", LOOSE),
        ("gateway-link-keys", LOOSE),
        (
            "gateway-relay",
            Newer::NoFields("a text sealed with the relay key, to check the key by"),
        ),
        ("gateway-presence", LOOSE),
        ("gateway-watch", LOOSE),
        ("gateway-taken", LOOSE),
        ("gateway-run", LOOSE),
        ("gateway-brief", LOOSE),
        ("gateway-attach", LOOSE),
        ("gateway-ticket", LOOSE),
        ("gateway-attach-client", LOOSE),
        ("liaison-carry", LOOSE),
        ("liaison-link", LOOSE),
        ("pairing-open", LOOSE),
        ("pending", LOOSE),
        ("flow", LOOSE),
        ("assistant-mcp-budget", LOOSE),
        ("device-generation", LOOSE),
        ("account-sign-in", LOOSE),
    ]
};

impl Kind {
    fn entry(self) -> &'static Entry {
        // The table is written in the order of the kinds.
        &KINDS[self as usize]
    }

    /// Its name in the log.
    pub(super) fn name(self) -> &'static str {
        self.entry().name
    }

    /// The tables of the SQL Registry that hold its records as text.
    #[cfg(test)]
    pub(super) fn tables(self) -> &'static [&'static str] {
        self.entry().tables
    }

    /// The kind the file Registry keeps at `path`, by the first part of it below `root`.
    fn at(root: &Path, path: &Path) -> Option<Self> {
        let first = path.strip_prefix(root).ok()?.components().next()?;
        let first = first.as_os_str().to_str()?;
        KINDS
            .iter()
            .find(|entry| entry.files.contains(&first))
            .map(|entry| entry.kind)
    }

    /// `written`, which takes the place of `stored`, with what the kind keeps of it within `limit`.
    pub(super) fn kept(self, key: &str, stored: &[u8], written: Vec<u8>, limit: Limit) -> Vec<u8> {
        match self.entry().newer {
            Newer::Past(keep) | Newer::Stricter(keep, _) => {
                keep(self, key, (stored, written), limit)
            }
            Newer::Refused(_) | Newer::NoFields(_) => written,
        }
    }

    /// The size past which a stored record of the kind is not read.
    fn limit(self, limits: &RegistryLimits) -> Limit {
        match self {
            Self::Account => limits.accounts.record_bytes,
            Self::AgentRecord => limits.agents.record_bytes,
            Self::Usage => limits.usage.ledger_bytes,
            Self::Logbook => limits.logbook.record_bytes(),
            Self::Principal => limits.principals.record_bytes,
            Self::AgentLink => limits.agent_links.record_bytes,
            Self::ApiKey => limits.api_keys.record_bytes,
            Self::AccessToken => limits.tokens.record_bytes,
            _ => Limit::UNBOUNDED,
        }
    }
}

/// `written` as it is, for a kind that is only ever written whole: what is written is another record in the place of the
/// first, or the first again, and nothing of the one before belongs to it.
fn replaced(_: Kind, _: &str, (_, written): (&[u8], Vec<u8>), _: Limit) -> Vec<u8> {
    written
}

/// `written` as it is, for a kind whose own type holds the fields it does not know.
fn own_fields(_: Kind, _: &str, (_, written): (&[u8], Vec<u8>), _: Limit) -> Vec<u8> {
    written
}

/// What the file Registry writes at `path` when `written` takes the place of what is there: with the fields the kind
/// keeps.
pub(super) fn over_file<'w>(
    root: &Path,
    path: &Path,
    written: &'w [u8],
    limits: &RegistryLimits,
) -> Cow<'w, [u8]> {
    let Some(kind) = Kind::at(root, path) else {
        return Cow::Borrowed(written);
    };
    if matches!(kind.entry().newer, Newer::Refused(_) | Newer::NoFields(_)) {
        return Cow::Borrowed(written);
    }
    match std::fs::read(path) {
        Ok(stored) => {
            Cow::Owned(kind.kept(&key_of(path), &stored, written.to_vec(), kind.limit(limits)))
        }
        Err(_) => Cow::Borrowed(written),
    }
}

/// `written`, the text a row of the SQL Registry gets in the place of `stored`, with the fields the kind keeps.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(super) fn over_row(
    kind: Kind,
    key: &str,
    stored: Option<String>,
    written: String,
    limit: Limit,
) -> String {
    let Some(stored) = stored else {
        return written;
    };
    let kept = kind.kept(key, stored.as_bytes(), written.into_bytes(), limit);
    // JSON is UTF-8, whichever of the two it is.
    String::from_utf8(kept).unwrap_or_default()
}

/// The key a record's file is named by.
pub(super) fn key_of(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The record in the file at `path`, for a list: `None` for one that is gone since the folder was read, and for one that
/// cannot be read, which is named in the log.
pub(super) fn listed<T>(
    kind: Kind,
    path: &Path,
    read: impl FnOnce(&[u8]) -> io::Result<T>,
) -> Option<T> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                left_out(kind, &key_of(path));
            }
            return None;
        }
    };
    listed_as(kind, &key_of(path), read(&bytes))
}

/// `read`, a stored record named `key`, for a list: one that cannot be read is named in the log and left out.
pub(super) fn listed_as<T>(kind: Kind, key: &str, read: io::Result<T>) -> Option<T> {
    read.map_err(|_| left_out(kind, key)).ok()
}

/// One step to a value inside a record.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Key(String),
    At(usize),
}

// typed-boundary: free-form a stored record of any kind, compared member by member
type Json = serde_json::Value;

/// A field a read passed over: the steps that lead to it, and what it holds.
type Passed = (Vec<Step>, Json);

/// The fields a read passed over.
#[derive(Default)]
struct Seen {
    path: RefCell<Vec<Step>>,
    fields: RefCell<Vec<Passed>>,
}

impl Seen {
    fn below<T>(&self, step: Step, read: impl FnOnce() -> T) -> T {
        self.path.borrow_mut().push(step);
        let read = read();
        self.path.borrow_mut().pop();
        read
    }

    fn passed(&self, key: String, value: Json) {
        let mut path = self.path.borrow().clone();
        path.push(Step::Key(key));
        self.fields.borrow_mut().push((path, value));
    }
}

/// A deserializer, visitor, seed or access that hands on what it wraps and notes in `seen` each field of a struct that the
/// struct does not name.
struct Past<'s, T> {
    inner: T,
    seen: &'s Seen,
    /// The fields of the struct that is read, when one is.
    fields: Option<&'static [&'static str]>,
    /// The entry of the list, or the key of the table, that is read next.
    at: usize,
    key: String,
}

impl<'s, T> Past<'s, T> {
    fn new(inner: T, seen: &'s Seen) -> Self {
        Self {
            inner,
            seen,
            fields: None,
            at: 0,
            key: String::new(),
        }
    }
}

macro_rules! hand_on {
    ($($method:ident)*) => {
        $(fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, D::Error> {
            self.inner.$method(Past::new(visitor, self.seen))
        })*
    };
}

impl<'de, D: Deserializer<'de>> Deserializer<'de> for Past<'_, D> {
    type Error = D::Error;

    hand_on! {
        deserialize_any deserialize_bool deserialize_i8 deserialize_i16 deserialize_i32 deserialize_i64
        deserialize_i128 deserialize_u8 deserialize_u16 deserialize_u32 deserialize_u64 deserialize_u128
        deserialize_f32 deserialize_f64 deserialize_char deserialize_str deserialize_string deserialize_bytes
        deserialize_byte_buf deserialize_option deserialize_unit deserialize_seq deserialize_map
        deserialize_identifier deserialize_ignored_any
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        self.inner
            .deserialize_unit_struct(name, Past::new(visitor, self.seen))
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        self.inner
            .deserialize_newtype_struct(name, Past::new(visitor, self.seen))
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        self.inner
            .deserialize_tuple(len, Past::new(visitor, self.seen))
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        self.inner
            .deserialize_tuple_struct(name, len, Past::new(visitor, self.seen))
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        let mut visitor = Past::new(visitor, self.seen);
        visitor.fields = Some(fields);
        self.inner.deserialize_struct(name, fields, visitor)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, D::Error> {
        self.inner
            .deserialize_enum(name, variants, Past::new(visitor, self.seen))
    }

    fn is_human_readable(&self) -> bool {
        self.inner.is_human_readable()
    }
}

macro_rules! visit_on {
    ($($method:ident: $type:ty),*) => {
        $(fn $method<E: serde::de::Error>(self, value: $type) -> Result<V::Value, E> {
            self.inner.$method(value)
        })*
    };
}

impl<'de, V: Visitor<'de>> Visitor<'de> for Past<'_, V> {
    type Value = V::Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.expecting(formatter)
    }

    visit_on! {
        visit_bool: bool, visit_i64: i64, visit_i128: i128, visit_u64: u64, visit_u128: u128, visit_f64: f64,
        visit_char: char, visit_str: &str, visit_borrowed_str: &'de str, visit_string: String, visit_bytes: &[u8],
        visit_borrowed_bytes: &'de [u8], visit_byte_buf: Vec<u8>
    }

    fn visit_none<E: serde::de::Error>(self) -> Result<V::Value, E> {
        self.inner.visit_none()
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<V::Value, E> {
        self.inner.visit_unit()
    }

    fn visit_some<D: Deserializer<'de>>(self, value: D) -> Result<V::Value, D::Error> {
        self.inner.visit_some(Past::new(value, self.seen))
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, value: D) -> Result<V::Value, D::Error> {
        self.inner.visit_newtype_struct(Past::new(value, self.seen))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, list: A) -> Result<V::Value, A::Error> {
        self.inner.visit_seq(Past::new(list, self.seen))
    }

    fn visit_map<A: MapAccess<'de>>(self, table: A) -> Result<V::Value, A::Error> {
        let mut table = Past::new(table, self.seen);
        table.fields = self.fields;
        self.inner.visit_map(table)
    }

    fn visit_enum<A: EnumAccess<'de>>(self, chosen: A) -> Result<V::Value, A::Error> {
        self.inner.visit_enum(Past::new(chosen, self.seen))
    }
}

impl<'de, S: DeserializeSeed<'de>> DeserializeSeed<'de> for Past<'_, S> {
    type Value = S::Value;

    fn deserialize<D: Deserializer<'de>>(self, value: D) -> Result<S::Value, D::Error> {
        self.inner.deserialize(Past::new(value, self.seen))
    }
}

impl<'de, A: SeqAccess<'de>> SeqAccess<'de> for Past<'_, A> {
    type Error = A::Error;

    fn next_element_seed<S: DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<Option<S::Value>, A::Error> {
        let (seen, at) = (self.seen, self.at);
        self.at += 1;
        seen.below(Step::At(at), || {
            self.inner.next_element_seed(Past::new(seed, seen))
        })
    }

    fn size_hint(&self) -> Option<usize> {
        self.inner.size_hint()
    }
}

impl<'de, A: MapAccess<'de>> MapAccess<'de> for Past<'_, A> {
    type Error = A::Error;

    fn next_key_seed<S: DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<Option<S::Value>, A::Error> {
        while let Some(key) = self.inner.next_key::<String>()? {
            if self
                .fields
                .is_some_and(|fields| !fields.contains(&key.as_str()))
            {
                self.seen.passed(key, self.inner.next_value()?);
                continue;
            }
            self.key.clone_from(&key);
            let key: StringDeserializer<A::Error> = key.into_deserializer();
            return seed.deserialize(key).map(Some);
        }
        Ok(None)
    }

    fn next_value_seed<S: DeserializeSeed<'de>>(&mut self, seed: S) -> Result<S::Value, A::Error> {
        let (seen, key) = (self.seen, std::mem::take(&mut self.key));
        seen.below(Step::Key(key), || {
            self.inner.next_value_seed(Past::new(seed, seen))
        })
    }
}

impl<'de, 's, A: EnumAccess<'de>> EnumAccess<'de> for Past<'s, A> {
    type Error = A::Error;
    type Variant = Past<'s, A::Variant>;

    fn variant_seed<S: DeserializeSeed<'de>>(
        self,
        seed: S,
    ) -> Result<(S::Value, Self::Variant), A::Error> {
        // The variant's name is the key its content stands under.
        let (name, content) = self.inner.variant::<String>()?;
        let mut content = Past::new(content, self.seen);
        content.key.clone_from(&name);
        let name: StringDeserializer<A::Error> = name.into_deserializer();
        Ok((seed.deserialize(name)?, content))
    }
}

impl<'de, A: VariantAccess<'de>> VariantAccess<'de> for Past<'_, A> {
    type Error = A::Error;

    fn unit_variant(self) -> Result<(), A::Error> {
        self.inner.unit_variant()
    }

    fn newtype_variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<S::Value, A::Error> {
        let seen = self.seen;
        seen.below(Step::Key(self.key), || {
            self.inner.newtype_variant_seed(Past::new(seed, seen))
        })
    }

    fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value, A::Error> {
        let seen = self.seen;
        seen.below(Step::Key(self.key), || {
            self.inner.tuple_variant(len, Past::new(visitor, seen))
        })
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, A::Error> {
        let seen = self.seen;
        seen.below(Step::Key(self.key), || {
            let mut visitor = Past::new(visitor, seen);
            visitor.fields = Some(fields);
            self.inner.struct_variant(fields, visitor)
        })
    }
}

/// The document `text` holds, read past every field its type does not name, and whether there was one. For ending or
/// listing what a newer version stored; what it allows is not judged from it.
pub fn read_past<T: serde::de::DeserializeOwned>(text: &str) -> Option<(T, bool)> {
    let (read, passed) = passing::<T>(text.as_bytes()).ok()?;
    Some((read, !passed.is_empty()))
}

/// `text` as a `T`, and the fields it holds that `T` does not know.
fn passing<T: DeserializeOwned>(text: &[u8]) -> serde_json::Result<(T, Vec<Passed>)> {
    let seen = Seen::default();
    let mut source = serde_json::Deserializer::from_slice(text);
    let read = T::deserialize(Past::new(&mut source, &seen))?;
    source.end()?;
    Ok((read, seen.fields.into_inner()))
}

/// What was said of the records of this process, each once.
static SAID: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// What was said of the records of this process.
#[cfg(test)]
pub(super) fn said() -> Vec<String> {
    let all = SAID.lock().unwrap_or_else(PoisonError::into_inner);
    all.iter().cloned().collect()
}

/// Whether `said` is new; past a bound nothing is, so a Registry full of such records does not fill the log.
fn fresh(said: &str) -> bool {
    let mut all = SAID.lock().unwrap_or_else(PoisonError::into_inner);
    all.len() < 1_000 && all.insert(said.to_owned())
}

/// A stored record of `kind`, named `key`, without the fields this version does not know, and whether it holds any. The
/// log names them once.
///
/// # Errors
///
/// That the record is not one of the kind. The text says where, and may quote what stands there: it is for the reader of
/// this one record, never for a list of them ([`left_out`]).
pub(super) fn read_noting<T: DeserializeOwned>(
    kind: Kind,
    key: &str,
    text: &[u8],
) -> serde_json::Result<(T, bool)> {
    let (read, passed) = passing(text)?;
    if !passed.is_empty() {
        let mut names: Vec<String> = passed.iter().map(|(path, _)| dotted(path)).collect();
        names.sort_unstable();
        names.dedup();
        let said = format!("{} {key:?}: {}", kind.name(), names.join(", "));
        if fresh(&said) {
            let so = match kind.entry().newer {
                Newer::Stricter(_, so) => {
                    format!("; until a version that knows them reads it, {so}")
                }
                Newer::Past(_) | Newer::Refused(_) | Newer::NoFields(_) => String::new(),
            };
            tracing::warn!(
                "a stored record holds fields this version does not know, and is read without them: {said}{so}"
            );
        }
    }
    Ok((read, !passed.is_empty()))
}

/// [`read_noting`] where the kind is used as it is without those fields.
///
/// # Errors
///
/// As [`read_noting`].
pub(super) fn read<T: DeserializeOwned>(
    kind: Kind,
    key: &str,
    text: &[u8],
) -> serde_json::Result<T> {
    read_noting(kind, key, text).map(|(read, _)| read)
}

/// Says once that the record `key` of `kind` cannot be read here and is left out of its list: its key, never what it
/// holds.
pub(super) fn left_out(kind: Kind, key: &str) {
    let said = format!("{} {key:?} cannot be read", kind.name());
    if fresh(&said) {
        let why = match kind.entry().newer {
            Newer::Refused(why) => {
                format!("; one with a field of a newer version is refused: {why}")
            }
            Newer::Past(_) | Newer::Stricter(..) | Newer::NoFields(_) => String::new(),
        };
        tracing::warn!(
            "a stored record is left out of its list, and the rest is listed: {said} by this version{why}"
        );
    }
}

/// `written`, a record of the type `T` that takes the place of `stored`, with the fields of `stored` that `T` does not
/// know put back where they stood. In a list they go with their entry: one that is still there as it was, or the only one
/// that changed in a list as long as before. Those of an entry that is gone go with it, and so do all of them where
/// the whole would be longer than `limit`.
pub(super) fn keep<T: DeserializeOwned + Serialize>(
    kind: Kind,
    key: &str,
    (stored, written): (&[u8], Vec<u8>),
    limit: Limit,
) -> Vec<u8> {
    let Ok((known, passed)) = passing::<T>(stored) else {
        return written;
    };
    if passed.is_empty() {
        return written;
    }
    let (Ok(known), Ok(mut whole)) = (
        serde_json::to_value(&known),
        serde_json::from_slice::<Json>(&written),
    ) else {
        return written;
    };
    for (path, value) in passed {
        put_back(&mut whole, &known, &path, value);
    }
    match serde_json::to_vec(&whole) {
        Ok(kept) if limit.allows(kept.len()) => kept,
        _ => {
            tracing::warn!(
                "the fields of {} {key:?} that this version does not know are lost: with them the record is longer than \
                 its limit",
                kind.name()
            );
            written
        }
    }
}

/// Sets `value` at `path` in `whole`, which took the place of `known`.
fn put_back(whole: &mut Json, known: &Json, path: &[Step], value: Json) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    match first {
        Step::Key(key) if rest.is_empty() => {
            if let Some(table) = whole.as_object_mut() {
                table.entry(key.clone()).or_insert(value);
            }
        }
        Step::Key(key) => {
            if let (Some(whole), Some(known)) = (whole.get_mut(key), known.get(key)) {
                put_back(whole, known, rest, value);
            }
        }
        Step::At(at) => {
            if let (Some(whole), Some(known)) = (whole.as_array_mut(), known.as_array())
                && let Some(now) = now_at(whole, known, *at)
            {
                put_back(&mut whole[now], &known[*at], rest, value);
            }
        }
    }
}

/// Where the entry `at` of `known` stands in `whole`. A field put back already makes an entry differ from the known one,
/// so an entry counts as unchanged when it holds all that the known one does.
fn now_at(whole: &[Json], known: &[Json], at: usize) -> Option<usize> {
    let entry = known.get(at)?;
    let same = |now: &Json, was: &Json| holds(now, was);
    if whole.get(at).is_some_and(|now| same(now, entry)) {
        return Some(at);
    }
    let mut found = whole
        .iter()
        .enumerate()
        .filter(|(_, now)| same(now, entry))
        .map(|(at, _)| at);
    if let Some(first) = found.next() {
        return found.next().is_none().then_some(first);
    }
    let changed = whole
        .iter()
        .zip(known)
        .filter(|(now, was)| !same(now, was))
        .count();
    (whole.len() == known.len() && changed == 1).then_some(at)
}

/// Whether `now` is `was`, or `was` with more fields.
fn holds(now: &Json, was: &Json) -> bool {
    match (now, was) {
        (Json::Object(now), Json::Object(was)) => was
            .iter()
            .all(|(key, was)| now.get(key).is_some_and(|now| holds(now, was))),
        (Json::Array(now), Json::Array(was)) => {
            now.len() == was.len() && now.iter().zip(was).all(|(now, was)| holds(now, was))
        }
        (now, was) => now == was,
    }
}

fn dotted(path: &[Step]) -> String {
    path.iter()
        .map(|step| match step {
            Step::Key(key) => key.clone(),
            Step::At(at) => at.to_string(),
        })
        .collect::<Vec<_>>()
        .join(".")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde::Deserialize;
    use serde_json::{Value, json};

    use super::*;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Book {
        name: String,
        #[serde(default)]
        shelf: Option<Shelf>,
        #[serde(default)]
        pages: Vec<Page>,
        #[serde(default)]
        by_name: BTreeMap<String, Page>,
        #[serde(default)]
        cover: Cover,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Shelf {
        row: u32,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Page {
        number: u32,
        #[serde(default, alias = "body")]
        text: String,
    }

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "snake_case")]
    enum Cover {
        #[default]
        Plain,
        Bound {
            colour: String,
        },
        In(Shelf),
    }

    fn stored() -> Value {
        json!({
            "name": "one", "isbn": 7,
            "shelf": {"row": 1, "room": "b"},
            "pages": [{"number": 1, "text": "x", "ink": "red"}, {"number": 2, "body": "y", "ink": "blue"}],
            "by_name": {"first": {"number": 1, "ink": "green"}},
            "cover": {"bound": {"colour": "red", "gilt": true}},
        })
    }

    fn kept(change: impl FnOnce(&mut Book)) -> Value {
        let text = stored().to_string();
        let mut book: Book = read(Kind::Usage, "one", text.as_bytes()).unwrap();
        change(&mut book);
        let written = serde_json::to_vec(&book).unwrap();
        let kept = keep::<Book>(
            Kind::Usage,
            "one",
            (text.as_bytes(), written),
            Limit::UNBOUNDED,
        );
        serde_json::from_slice(&kept).unwrap()
    }

    #[test]
    fn a_field_at_any_depth_is_read_past_named_and_put_back() {
        let text = stored().to_string();
        assert!(serde_json::from_str::<Book>(&text).is_err());
        let (book, passed) = passing::<Book>(text.as_bytes()).unwrap();
        assert_eq!(
            book.pages[1].text, "y",
            "another name of a field is a name of it"
        );
        let mut names: Vec<String> = passed.iter().map(|(path, _)| dotted(path)).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "by_name.first.ink",
                "cover.bound.gilt",
                "isbn",
                "pages.0.ink",
                "pages.1.ink",
                "shelf.room"
            ]
        );
        let whole = kept(|book| book.name = "two".to_owned());
        assert_eq!(whole["name"], "two");
        assert_eq!(whole["isbn"], 7);
        assert_eq!(whole["shelf"], json!({"row": 1, "room": "b"}));
        assert_eq!(whole["pages"][1]["ink"], "blue");
        assert_eq!(whole["by_name"]["first"]["ink"], "green");
        assert_eq!(whole["cover"]["bound"]["gilt"], true);
    }

    #[test]
    fn the_fields_of_a_list_go_with_their_entry() {
        let page = |number| Page {
            number,
            text: "new".to_owned(),
        };
        let whole = kept(|book| book.pages.insert(0, page(9)));
        assert_eq!(whole["pages"][0].get("ink"), None);
        assert_eq!(whole["pages"][1]["ink"], "red");
        assert_eq!(whole["pages"][2]["ink"], "blue");
        let whole = kept(|book| drop(book.pages.remove(0)));
        assert_eq!(
            whole["pages"],
            json!([{"number": 2, "text": "y", "ink": "blue"}])
        );
        let whole = kept(|book| book.pages[0].text = "changed".to_owned());
        assert_eq!(whole["pages"][0]["ink"], "red");
        // Which of two that changed is which cannot be told, so neither is given the other's.
        let whole = kept(|book| book.pages = vec![page(8), page(9)]);
        assert!(!whole["pages"].to_string().contains("ink"));
        let whole = kept(|book| book.shelf = None);
        assert_eq!(
            whole["shelf"],
            Value::Null,
            "what is gone does not come back"
        );
        let whole = kept(|book| book.cover = Cover::In(Shelf { row: 3 }));
        assert_eq!(whole["cover"], json!({"in": {"row": 3}}));
    }

    #[test]
    fn a_value_of_the_wrong_shape_is_still_refused_and_a_record_stays_within_its_limit() {
        assert!(read::<Book>(Kind::Usage, "x", br#"{"name": 1}"#).is_err());
        assert!(read::<Book>(Kind::Usage, "x", br#"{"name": "a"} more"#).is_err());
        assert!(read::<Book>(Kind::Usage, "x", br#"{"nam": "a"}"#).is_err());
        assert!(read::<Book>(Kind::Usage, "x", br#"{"name": "a", "cover": "torn"}"#).is_err());
        let text = stored().to_string();
        let written = br#"{"name":"two"}"#.to_vec();
        let kept = keep::<Book>(
            Kind::Usage,
            "one",
            (text.as_bytes(), written.clone()),
            Limit::at(20),
        );
        assert_eq!(kept, written);
    }
}
