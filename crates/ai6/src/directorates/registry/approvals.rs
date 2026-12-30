//! Green ink records: an Agent's request to take one irreversible step, the decision on it,
//! and class authorisations (standing approvals of a kind of step).
//!
//! Every Station and Universal Exports read the same records, under the Registry lock:
//! `approvals/pending/OPERATION/ID.json` until a decision, then
//! `approvals/decided/OPERATION/ID.json`; `approvals/missions/OPERATION/MISSION.json` lists a
//! Mission's request IDs; `class-authorizations/OPERATION/ID.json` holds standing approvals. A
//! request that expired undecided stays decided as expired until a person re-arms it, which makes
//! it pending again.
//! Records are trusted like every other Registry record: the signer is whoever the writer
//! authenticated, and nothing is signed cryptographically.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use globset::Glob;
use guatiao::schema::read::{FieldRef, SchemaRef};
use guatiao::schema::{SchemaDoc, vocab};
use guatiao::value::read::bool_or;
use guatiao::{List, Map, TryAsRef, Value};
use guatiao_serde::{SerdeValue, Serializable};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de, ser};
use sha2::{Digest, Sha256};

use super::limits::ApprovalLimits;
use super::store::{AuditRecord, FileRegistry, hex_digest, invalid_data, validate_registry_key};
use crate::bounds::Limit;
use crate::directorates::m::approvals::{ActionScope, clearance_at_least, valid_kind};
use crate::directorates::m::identity::{MissionId, RunId};

pub(crate) mod earlier;
use super::newer::{self, Kind};
use earlier::Earlier;
#[cfg(test)]
mod revision_tests;

/// The signer of a request that expired without a decision.
pub const EXPIRY_SIGNER: &str = "expiry";

/// The `scope.kind` of an `ask_person` question: not a governed green ink step.
pub const QUESTION_KIND: &str = "question";

/// An Agent's JSON Schema for the questions a person answers.
#[derive(Debug, Clone)]
pub struct ApprovalForm(SchemaDoc);

impl ApprovalForm {
    /// The schema with its fields and annotations in declaration order.
    pub fn schema(&self) -> &SchemaDoc {
        &self.0
    }
}

impl From<SchemaDoc> for ApprovalForm {
    fn from(schema: SchemaDoc) -> Self {
        Self(schema)
    }
}

impl PartialEq for ApprovalForm {
    fn eq(&self, other: &Self) -> bool {
        // A retry of a revision can send the same object with a different key order.
        self.0 == other.0 || same_json(self, other)
    }
}

impl Serialize for ApprovalForm {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let schema = self.0.to_value().map_err(ser::Error::custom)?;
        Serializable::from(&schema).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ApprovalForm {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        SchemaDoc::from_value(&decode_approval_value(deserializer)?)
            .map(Self)
            .map_err(de::Error::custom)
    }
}

#[cfg(feature = "cables-mcp")]
impl schemars::JsonSchema for ApprovalForm {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> std::borrow::Cow<'static, str> {
        "AnyValue".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        // Keep the Cable tools' advertised argument schema. AI6 validates the supplied
        // schema against the approval policy when the Agent files the request.
        true.into()
    }
}

/// The person's answers, an object checked against the Agent's [`ApprovalForm`].
#[derive(Debug, Clone, Serialize)]
#[serde(transparent)]
pub struct ApprovalAnswers(SerdeValue);

impl ApprovalAnswers {
    /// The answers a store kept as [`as_map`](Self::as_map) gave them; `None` for what is no object.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub(super) fn of(answers: Value) -> Option<Self> {
        TryAsRef::<Map>::try_as_ref(&answers)?;
        Some(Self(SerdeValue::new(answers)))
    }

    /// The answers by field name, in the order they were supplied.
    pub fn as_map(&self) -> &Map {
        self.0.try_as_ref().expect("answers hold an object")
    }
}

impl Default for ApprovalAnswers {
    fn default() -> Self {
        Self(SerdeValue::new(Map::new().into()))
    }
}

impl PartialEq for ApprovalAnswers {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0 || same_json(self, other)
    }
}

impl<'de> Deserialize<'de> for ApprovalAnswers {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = decode_approval_value(deserializer)?;
        if TryAsRef::<Map>::try_as_ref(&value).is_none() {
            return Err(de::Error::custom("expected an object of form answers"));
        }
        Ok(Self(SerdeValue::new(value)))
    }
}

fn decode_approval_value<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Value, D::Error> {
    // The JSON codec supplies the same key order and number representations as older
    // writers. Use Guatiao's default reader so data URI strings remain strings.
    let wire = crate::wire::OpaqueJson::deserialize(deserializer)?;
    guatiao_serde::from_serde(serde::de::IntoDeserializer::into_deserializer(
        wire.as_deserializer(),
    ))
    .map_err(de::Error::custom)
}

fn same_json(left: &impl Serialize, right: &impl Serialize) -> bool {
    match (serde_json::to_value(left), serde_json::to_value(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

/// An Agent's request to take one step that needs green ink.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRequest {
    /// `green-ink-` and the SHA-256 of the Operation, Run, scope and retry key.
    pub id: String,
    /// The Operation the Mission belongs to.
    pub operation: String,
    /// The Mission whose Agent asked.
    pub mission: MissionId,
    /// The Run that asked, bound to its authenticated tool endpoint.
    pub run: RunId,
    /// The Agent codename, supplied by AI6 rather than the request text.
    pub agent: String,
    /// The step.
    pub scope: ActionScope,
    /// Why the Agent asks, in its own words; shown to the signer, never audited.
    pub reason: String,
    /// When it asked, as Unix seconds.
    pub requested_at: f64,
    /// When the request expires undecided, as Unix seconds.
    pub expires_at: f64,
    /// For a Mission proposal (kind `proposal`), the role the proposed work asks for; a class
    /// authorisation covers it only when it is the parent Mission's role or one the class
    /// authorisation lists in `proposed_roles`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_role: Option<String>,
    /// Who last re-opened it after it expired undecided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rearmed: Option<Rearming>,
    /// What the request is about, for the signer to open; the Agent's own words and addresses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<ApprovalLink>,
    /// Which revision of the request this is: 1, then one more each time the Agent asks again
    /// after a person sent it back.
    #[serde(default = "first_revision", skip_serializing_if = "is_first_revision")]
    pub revision: u32,
    /// The revisions before this one, oldest first, as they were asked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<Revision>,
    /// What the person and the Agent said about the request, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread: Vec<ThreadEntry>,
    /// Who is to act next; the Mission waits for a person only while it is them.
    #[serde(default, skip_serializing_if = "Awaiting::is_person")]
    pub awaiting: Awaiting,
    /// Options the Agent offered for this request; when non-empty, approving picks one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ApprovalOption>,
    /// Whether this is an `ask_person` question with no green ink step behind it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub question: bool,
    /// Short heading for an `ask_person` question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A JSON Schema (`guatiao-intake` form) asking questions to be answered by the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<ApprovalForm>,
    /// The ID of the one of `options` the asker recommends; what `on_expiry` enacts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended: Option<String>,
    /// What becomes of the request if no one decides it before it expires.
    #[serde(default, skip_serializing_if = "OnExpiry::is_park")]
    pub on_expiry: OnExpiry,
    /// The step targets the tracker could not be asked about, each as `KIND TARGET`: they passed
    /// the Mission's links and the shape of a target, and nothing more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<String>,
    /// How many times the expiry asked the request again; at `[approvals] re_asks` it parks.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub re_asks: u32,
    /// Whether the Operation's charge decides the request first, audited as the charge's. A person
    /// may still decide it, and a person's decision replaces the charge's. The Mission waits
    /// either way.
    #[serde(default, skip_serializing_if = "is_false")]
    pub charge: bool,
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

/// What the Station does with a request nobody decided before it expired.
///
/// A mode is the asker's request; a request for [`OnExpiry::EnactRecommendation`] on a step that
/// needs green ink is carried out only where the effective policy accepts it
/// (`approvals.enact_on_expiry_for_green_ink`).
#[non_exhaustive]
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
    coqui_builder::Describe,
)]
#[cfg_attr(feature = "cables-mcp", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum OnExpiry {
    /// The request stays expired, parked for a person to re-arm; nothing is refused and nothing is
    /// taken. The default.
    #[default]
    #[map(rename = "park")]
    #[schema(label = "Park it")]
    Park,
    /// The request is asked again, as the same request with a new deadline.
    #[map(rename = "re_ask")]
    #[schema(label = "Ask again")]
    ReAsk,
    /// The recommended option is taken as if approved, by the expiry and never as a person's
    /// green ink.
    #[map(rename = "enact_recommendation")]
    #[schema(label = "Enact the recommendation")]
    EnactRecommendation,
}

impl OnExpiry {
    fn is_park(&self) -> bool {
        *self == Self::Park
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn first_revision() -> u32 {
    1
}

fn is_first_revision(revision: &u32) -> bool {
    *revision == 1
}

/// Who a pending request waits for.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
#[map(rename_all = "snake_case")]
pub enum Awaiting {
    /// A person decides, or answers.
    #[default]
    Person,
    /// The Agent answers a person's notes or message; its Mission works meanwhile.
    Agent,
}

impl Awaiting {
    fn is_person(&self) -> bool {
        *self == Self::Person
    }
}

/// A revision of a request that a person sent back, kept as it was asked.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    /// Its number.
    pub revision: u32,
    /// The Agent's reason then.
    pub reason: String,
    /// The step's target then.
    pub target: String,
    /// The links then.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<ApprovalLink>,
    /// The options offered then, if any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ApprovalOption>,
    /// The form schema asked then, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<ApprovalForm>,
    /// When it was asked, as Unix seconds.
    pub at: f64,
}

/// What a thread entry is.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadKind {
    /// A person's notes sending the request back to be asked again.
    Rework,
    /// A person's message, to be answered by the Agent.
    Say,
    /// The Agent's answer.
    Reply,
}

/// One message on a request.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreadEntry {
    /// What it is.
    pub kind: ThreadKind,
    /// The authenticated person, or the Agent's codename.
    pub by: String,
    /// When, as Unix seconds.
    pub at: f64,
    /// The words; an Agent's are untrusted like its reason.
    pub text: String,
    /// The revision it was said about.
    pub revision: u32,
    /// For a person's entry, when the Agent was told, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub told_at: Option<f64>,
}

/// A change to a pending request: a person sends it back or talks about it, or the Agent
/// answers or asks again. See [`ApprovalStore::amend_approval`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum Amendment {
    /// A person's notes: the step is not approved and the Agent may ask again.
    Rework {
        /// The authenticated person.
        by: String,
        /// The revision they read and send back.
        revision: u32,
        /// What to change.
        note: String,
        /// When, as Unix seconds.
        at: f64,
    },
    /// A person's message for the Agent to answer.
    Say {
        /// The authenticated person.
        by: String,
        /// The revision they read and speak about.
        revision: u32,
        /// What they say.
        text: String,
        /// When, as Unix seconds.
        at: f64,
    },
    /// The Agent's answer on the request.
    Reply {
        /// The Agent's codename.
        by: String,
        /// What it says.
        text: String,
        /// When, as Unix seconds.
        at: f64,
    },
    /// The Agent asks again after being sent back: the next revision.
    Revise(Revising),
    /// What asked for it is over: it expires undecided at once.
    Withdraw {
        /// When, as Unix seconds.
        at: f64,
    },
    /// The Agent was told what the person said since it was last told.
    Told {
        /// When, as Unix seconds.
        at: f64,
    },
}

/// The Agent's next revision of a request.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Revising {
    /// The Run asking again.
    pub run: RunId,
    /// The new reason.
    pub reason: String,
    /// The new target of the step; its kind stays.
    pub target: String,
    /// The new links.
    pub links: Vec<ApprovalLink>,
    /// The new options offered, if any.
    pub options: Vec<ApprovalOption>,
    /// The new form schema, if any.
    pub form: Option<ApprovalForm>,
    /// The option now recommended, if any.
    pub recommended: Option<String>,
    /// What becomes of the revision if no one decides it before it expires.
    pub on_expiry: OnExpiry,
    /// When it asks, as Unix seconds.
    pub at: f64,
    /// When the revision expires, as Unix seconds.
    pub expires_at: f64,
}

impl Revising {
    /// The next revision, asked by `run` at `at` and waiting until `expires_at`.
    pub fn new(
        run: RunId,
        reason: impl Into<String>,
        target: impl Into<String>,
        links: Vec<ApprovalLink>,
        at: f64,
        expires_at: f64,
    ) -> Self {
        Self {
            run,
            reason: reason.into(),
            target: target.into(),
            links,
            options: Vec::new(),
            form: None,
            recommended: None,
            on_expiry: OnExpiry::Park,
            at,
            expires_at,
        }
    }

    /// Recommends the option `id` on the revised request, and sets what becomes of it if no one
    /// decides it before it expires.
    #[must_use]
    pub fn recommending(mut self, id: Option<String>, on_expiry: OnExpiry) -> Self {
        self.recommended = id;
        self.on_expiry = on_expiry;
        self
    }

    /// Sets the options offered on the revised request.
    #[must_use]
    pub fn options(mut self, options: Vec<ApprovalOption>) -> Self {
        self.options = options;
        self
    }

    /// Sets the form schema on the revised request.
    #[must_use]
    pub fn form(mut self, form: Option<ApprovalForm>) -> Self {
        self.form = form;
        self
    }
}

/// One plan an Agent offers on a green ink request; approving picks one.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalOption {
    /// Short identifier unique within the request.
    pub id: String,
    /// Short title shown to the signer.
    pub title: String,
    /// Markdown detail explaining this plan (the Agent's own words).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// The step target this option covers if approved.
    pub target: String,
}

impl ApprovalOption {
    /// An option `id` with `title`, Markdown `detail` and step `target`.
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        detail: impl Into<String>,
        target: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            detail: detail.into(),
            target: target.into(),
        }
    }

    fn validate(&self, kind: &str, limits: &ApprovalLimits) -> io::Result<()> {
        validate_registry_key(&self.id)?;
        if !limits.name_bytes.allows(self.id.len()) {
            return Err(invalid_input(&format!(
                "an option's id must be at most {} bytes",
                limits.name_bytes
            )));
        }
        if !valid_text(&self.title, limits.signer_bytes, false) {
            return Err(invalid_input(&format!(
                "an option's title must be 1 to {} bytes without control characters",
                limits.signer_bytes
            )));
        }
        if !self.detail.is_empty() && !valid_text(&self.detail, limits.reason_bytes, true) {
            return Err(invalid_input(&format!(
                "an option's detail must be at most {} bytes without control characters other than newlines",
                limits.reason_bytes
            )));
        }
        ActionScope::try_new(kind, &self.target)?;
        Ok(())
    }
}

/// An address an Agent gives with a request: a pull request, a build, a ticket.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalLink {
    /// What to call it.
    pub label: String,
    /// The `https` address.
    pub url: String,
}

impl ApprovalLink {
    /// A link to `url` called `label`.
    pub fn new(label: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            url: url.into(),
        }
    }

    fn validate(&self, limits: &ApprovalLimits) -> io::Result<()> {
        if !valid_text(&self.label, limits.link_label_bytes, false) {
            return Err(invalid_input(&format!(
                "a link's label must be 1 to {} bytes without control characters",
                limits.link_label_bytes
            )));
        }
        if !limits.link_url_bytes.allows(self.url.len()) || !is_plain_https(&self.url) {
            return Err(invalid_input(&format!(
                "a link's address must be https, name a host and carry no credentials, in at \
                 most {} bytes",
                limits.link_url_bytes
            )));
        }
        Ok(())
    }
}

/// Whether `url` is an `https` address with a host. A signer reads where a link goes from its
/// host, so credentials, which can put another name there, and what browsers read as a slash are
/// refused, as are spaces and control characters, which no address needs.
fn is_plain_https(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    !authority.is_empty()
        && !authority.contains('@')
        && !url.chars().any(|character| {
            character.is_control() || character.is_whitespace() || character == '\\'
        })
}

/// A person's re-opening of a request that expired undecided.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rearming {
    /// The authenticated person.
    pub by: String,
    /// When, as Unix seconds.
    pub at: f64,
    /// Why, in their words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// When the Mission's Station took it up, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub told_at: Option<f64>,
}

impl Rearming {
    /// `by`'s re-opening at `at`, for the reason in `note`.
    pub fn new(by: impl Into<String>, at: f64, note: Option<String>) -> Self {
        Self {
            by: by.into(),
            at,
            note,
            told_at: None,
        }
    }
}

impl ApprovalRequest {
    /// Adds what the request is about, for the signer to open.
    #[must_use]
    pub fn links(mut self, links: Vec<ApprovalLink>) -> Self {
        self.links = links;
        self
    }

    /// Offers plans for the signer to choose between when approving.
    #[must_use]
    pub fn options(mut self, options: Vec<ApprovalOption>) -> Self {
        self.options = options;
        self
    }

    /// Attaches a `guatiao-intake` form schema to be answered by the person.
    #[must_use]
    pub fn form(mut self, form: ApprovalForm) -> Self {
        self.form = Some(form);
        self
    }

    /// Marks this request as an `ask_person` question with `title`, with no green ink step.
    #[must_use]
    pub fn asking_question(mut self, title: impl Into<String>) -> Self {
        self.question = true;
        self.title = Some(title.into());
        self
    }

    /// Recommends the option `id` of `options`, and what becomes of the request if no one
    /// decides it before it expires.
    #[must_use]
    pub fn recommending(mut self, id: Option<String>, on_expiry: OnExpiry) -> Self {
        self.recommended = id;
        self.on_expiry = on_expiry;
        self
    }

    /// Has the Operation's charge decide the request first.
    #[must_use]
    pub fn decided_by_charge(mut self) -> Self {
        self.charge = true;
        self
    }

    /// Notes the step targets the tracker could not be asked about.
    #[must_use]
    pub fn unchecked(mut self, unchecked: Vec<String>) -> Self {
        self.unchecked = unchecked;
        self
    }

    /// Names the role a proposed Mission asks for.
    #[must_use]
    pub fn proposing_role(mut self, role: Option<String>) -> Self {
        self.proposed_role = role;
        self
    }

    /// A request with an identity derived from the Run, the scope and a retry key, so
    /// asking again with the same key finds the same request. Its times are set by
    /// [`ApprovalRequest::expiring`].
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an Operation or Agent that is not a Registry key, an empty reason or
    /// retry key or one longer than `limits` allows, or a scope out of bounds.
    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        operation: impl Into<String>,
        mission: MissionId,
        run: RunId,
        agent: impl Into<String>,
        scope: ActionScope,
        reason: impl Into<String>,
        idempotency_key: &str,
        limits: &ApprovalLimits,
    ) -> io::Result<Self> {
        let operation = operation.into();
        if !valid_text(idempotency_key, limits.idempotency_key_bytes, false) {
            return Err(invalid_input(&format!(
                "the idempotency key must be 1 to {} bytes without control characters",
                limits.idempotency_key_bytes
            )));
        }
        let mut digest = Sha256::new();
        for component in [
            operation.as_bytes(),
            run.as_str().as_bytes(),
            scope.kind.as_bytes(),
            scope.target.as_bytes(),
            idempotency_key.as_bytes(),
        ] {
            digest.update((component.len() as u64).to_be_bytes());
            digest.update(component);
        }
        let request = Self {
            id: format!("green-ink-{}", hex_digest(&digest.finalize())),
            operation,
            mission,
            run,
            agent: agent.into(),
            scope,
            reason: reason.into(),
            requested_at: 0.0,
            expires_at: 0.0,
            proposed_role: None,
            rearmed: None,
            links: Vec::new(),
            revision: 1,
            earlier: Vec::new(),
            thread: Vec::new(),
            awaiting: Awaiting::Person,
            options: Vec::new(),
            question: false,
            title: None,
            form: None,
            recommended: None,
            on_expiry: OnExpiry::Park,
            unchecked: Vec::new(),
            re_asks: 0,
            charge: false,
        };
        request.validate_fields(limits)?;
        Ok(request)
    }

    /// Sets when the request was made and how long it waits for a decision.
    #[must_use]
    pub fn expiring(mut self, requested_at: f64, ttl: Duration) -> Self {
        self.requested_at = requested_at;
        self.expires_at = requested_at + ttl.as_secs_f64();
        self
    }

    fn validate_fields(&self, limits: &ApprovalLimits) -> io::Result<()> {
        validate_registry_key(&self.id)?;
        validate_registry_key(&self.operation)?;
        validate_registry_key(&self.agent)?;
        self.scope.validate()?;
        if !valid_text(&self.reason, limits.reason_bytes, true) {
            return Err(invalid_input(&format!(
                "the reason must be 1 to {} bytes without control characters other than newlines",
                limits.reason_bytes
            )));
        }
        if !limits.links.allows(self.links.len()) {
            return Err(invalid_input(&format!(
                "a request carries at most {} links",
                limits.links
            )));
        }
        for link in &self.links {
            link.validate(limits)?;
        }
        if !limits.options.allows(self.options.len()) {
            return Err(invalid_input(&format!(
                "a request offers at most {} options (registry.limits.approvals options)",
                limits.options
            )));
        }
        let mut seen = BTreeSet::new();
        for option in &self.options {
            option.validate(&self.scope.kind, limits)?;
            if !seen.insert(option.id.as_str()) {
                return Err(invalid_input(&format!(
                    "option {:?} appears more than once on the request",
                    option.id
                )));
            }
        }
        if self.question {
            let title = self.title.as_deref().unwrap_or("");
            if !valid_text(title, limits.signer_bytes, false) {
                return Err(invalid_input(&format!(
                    "a question's title must be 1 to {} bytes without control characters",
                    limits.signer_bytes
                )));
            }
            if !self.options.is_empty() {
                return Err(invalid_input("a question does not offer step options"));
            }
            if self.form.is_none() {
                return Err(invalid_input("a question requires a form"));
            }
        }
        if let Some(form) = &self.form {
            validate_form_schema(form, limits)?;
        }
        match &self.recommended {
            Some(id) if !self.options.iter().any(|option| &option.id == id) => {
                return Err(invalid_input(&format!(
                    "the recommended option {id:?} is not one the request offers"
                )));
            }
            None if self.on_expiry == OnExpiry::EnactRecommendation => {
                return Err(invalid_input(
                    "enacting a recommendation on expiry needs a recommended option",
                ));
            }
            _ => {}
        }
        Ok(())
    }

    pub(crate) fn validate(&self, limits: &ApprovalLimits) -> io::Result<()> {
        self.validate_fields(limits)?;
        if !(self.requested_at.is_finite()
            && self.requested_at > 0.0
            && self.expires_at.is_finite()
            && self.expires_at > self.requested_at)
        {
            return Err(invalid_input(
                "a request needs a positive time and an expiry after it",
            ));
        }
        Ok(())
    }
}

/// What became of a request.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
#[map(rename_all = "snake_case")]
pub enum Decision {
    /// A person or a class authorisation approved the step.
    Approved,
    /// A person refused it.
    Rejected,
    /// No one decided before the request expired. The step is not approved, and nothing is
    /// refused: the request's [`OnExpiry`] says what the Station does with it (parked by
    /// default), and a person may re-arm it.
    Expired,
}

/// Who decided a request and how, as a refused ruling names it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DecidedAs {
    /// The authenticated person, `class:ID`, or [`EXPIRY_SIGNER`].
    pub by: String,
    /// What they decided.
    pub decision: Decision,
    /// When, as Unix seconds.
    pub at: f64,
}

/// Why a ruling was refused for the revision it names: carried inside the `AlreadyExists` error
/// of [`ApprovalStore::decide_approval`] and [`ApprovalStore::amend_approval`], to be found with
/// [`StaleRevision::of`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct StaleRevision {
    /// The revision the person read.
    pub signed: u32,
    /// The revision that waits now (or was decided).
    pub waiting: u32,
    /// Who the request waits for.
    pub awaiting: Awaiting,
    /// The Agent that asked `waiting`.
    pub revised_by: String,
    /// When `waiting` was asked, as Unix seconds.
    pub revised_at: f64,
    /// Who decided it and how, when it is no longer pending.
    pub decided: Option<DecidedAs>,
}

impl StaleRevision {
    /// The refusal inside `error`, if it is one.
    pub fn of(error: &io::Error) -> Option<&Self> {
        error.get_ref()?.downcast_ref::<Self>()
    }

    fn of_request(request: &ApprovalRequest, signed: u32, decided: Option<DecidedAs>) -> Self {
        Self {
            signed,
            waiting: request.revision,
            awaiting: request.awaiting,
            revised_by: request.agent.clone(),
            revised_at: request.requested_at,
            decided,
        }
    }

    fn refused(self) -> io::Error {
        io::Error::new(io::ErrorKind::AlreadyExists, self)
    }

    /// `Ok` when `signed` is the revision `request` waits at for a person: it is the one that
    /// waits, and it does not wait for its Agent.
    ///
    /// # Errors
    ///
    /// The refusal [`ApprovalStore::decide_approval`] gives.
    pub fn unless_read(request: &ApprovalRequest, signed: u32) -> Result<(), Self> {
        if request.revision != signed || request.awaiting == Awaiting::Agent {
            return Err(Self::of_request(request, signed, None));
        }
        Ok(())
    }

    /// `Ok` when `signed` is the revision `request` is at, whoever it waits for: what a person
    /// may talk about, or send back, even when it waits for its Agent.
    ///
    /// # Errors
    ///
    /// The refusal [`ApprovalStore::amend_approval`] gives.
    pub fn unless_current(request: &ApprovalRequest, signed: u32) -> Result<(), Self> {
        if request.revision != signed {
            return Err(Self::of_request(request, signed, None));
        }
        Ok(())
    }

    /// The refusal of a ruling on `signed` of a request already decided as `approval` says.
    pub fn of_decided(approval: &Approval, signed: u32) -> Self {
        let decided = DecidedAs {
            by: approval.signer.clone(),
            decision: approval.decision,
            at: approval.at,
        };
        Self::of_request(&approval.request, signed, Some(decided))
    }
}

impl std::fmt::Display for StaleRevision {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(decided) = &self.decided {
            write!(
                formatter,
                "the request was already {} by {}",
                ai6_diptel::word_of(&decided.decision),
                decided.by,
            )?;
            if self.waiting != self.signed {
                write!(
                    formatter,
                    " (revision {} was decided; you read revision {})",
                    self.waiting, self.signed
                )?;
            }
            return Ok(());
        }
        if self.awaiting == Awaiting::Agent {
            return write!(
                formatter,
                "revision {} was sent back to its Agent, so there is nothing to sign until it \
                 asks again (you read revision {})",
                self.waiting, self.signed
            );
        }
        write!(
            formatter,
            "you read revision {}; revision {} waits now",
            self.signed, self.waiting
        )
    }
}

impl std::error::Error for StaleRevision {}

/// Whether `revision`, which a person read, may be signed on the pending `request`.
pub(crate) fn check_read(request: &ApprovalRequest, revision: u32) -> io::Result<()> {
    StaleRevision::unless_read(request, revision).map_err(StaleRevision::refused)
}

/// The refusal of a ruling on `revision` of a request already decided as `approval` says.
pub(super) fn already_decided(approval: &Approval, revision: u32) -> io::Error {
    StaleRevision::of_decided(approval, revision).refused()
}

/// Who withdrew an approval or class authorisation, when and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revocation {
    /// The authenticated person.
    pub by: String,
    /// When, as Unix seconds.
    pub at: f64,
    /// Why, in their words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Revocation {
    /// `by`'s withdrawal at `at`, for the reason in `note`.
    pub fn new(by: impl Into<String>, at: f64, note: Option<String>) -> Self {
        Self {
            by: by.into(),
            at,
            note,
        }
    }
}

/// A decision on one request.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    /// The request decided.
    pub request: ApprovalRequest,
    /// The outcome.
    pub decision: Decision,
    /// The authenticated person who signed, `class:ID` for a class authorisation, or
    /// [`EXPIRY_SIGNER`].
    pub signer: String,
    /// When it was decided, as Unix seconds.
    pub at: f64,
    /// When an approval stops covering the step, as Unix seconds; unset otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<f64>,
    /// What the signer told the Agent, such as why a request was refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Set when an approval was withdrawn before it expired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked: Option<Revocation>,
    /// When the Station told the Agent, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notified_at: Option<f64>,
    /// When a green ink credential was leased against it, as Unix seconds; an approval unlocks
    /// one lease, on any Station, ever.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spent_at: Option<f64>,
    /// When a gate first found the approval covering a step, as Unix seconds. An approval that
    /// lapses with neither this nor `spent_at` set was never used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_at: Option<f64>,
    /// The Run that resolved the Mission another way before the approval lapsed unused. Never
    /// `used_at`: no step was taken under the approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    /// Which offered option was approved, when the request offered options.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option: Option<String>,
    /// Typed answers the person gave to the request's `form`, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<ApprovalAnswers>,
}

impl Approval {
    /// Whether the approval covers its step at `now`: approved, not revoked, not expired.
    pub fn is_live(&self, now: f64) -> bool {
        self.decision == Decision::Approved
            && self.revoked.is_none()
            && self.expires_at.is_some_and(|expires| expires > now)
    }

    /// Whether a person refused the step. A request that expired is not refused.
    pub fn refused(&self) -> bool {
        self.decision == Decision::Rejected
    }

    /// Whether the request expired undecided under [`OnExpiry::Park`]: nothing was refused and
    /// nothing is taken, and a person may re-arm it.
    pub fn parked(&self) -> bool {
        self.decision == Decision::Expired && self.request.on_expiry == OnExpiry::Park
    }

    /// Whether the expiry, and no person, approved the step by enacting the recommendation.
    pub fn enacted_on_expiry(&self) -> bool {
        self.decision == Decision::Approved && self.signer == EXPIRY_SIGNER
    }
}

/// A person's decision, as handed to [`ApprovalStore::decide_approval`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Ruling {
    /// Approved or rejected.
    pub decision: Decision,
    /// The authenticated person.
    pub signer: String,
    /// The revision of the request the person read and decides. The Registry refuses the ruling
    /// when another revision waits, or when the request waits for its Agent: a signature names
    /// what was read.
    pub revision: u32,
    /// When, as Unix seconds.
    pub at: f64,
    /// When an approval stops covering the step.
    pub expires_at: Option<f64>,
    /// What to tell the Agent.
    pub note: Option<String>,
    /// Which offered option the person approved, when the request offered options.
    pub option: Option<String>,
    /// Typed answers the person gave to the request's `form`, if any.
    pub answers: Option<ApprovalAnswers>,
}

impl Ruling {
    /// Approves `revision` of the request until `expires_at`.
    pub fn approve(signer: impl Into<String>, revision: u32, at: f64, expires_at: f64) -> Self {
        Self {
            decision: Decision::Approved,
            signer: signer.into(),
            revision,
            at,
            expires_at: Some(expires_at),
            note: None,
            option: None,
            answers: None,
        }
    }

    /// Refuses `revision` of the request, optionally saying why.
    pub fn reject(signer: impl Into<String>, revision: u32, at: f64, note: Option<String>) -> Self {
        Self {
            decision: Decision::Rejected,
            signer: signer.into(),
            revision,
            at,
            expires_at: None,
            note,
            option: None,
            answers: None,
        }
    }

    /// Adds a note for the Agent.
    #[must_use]
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// Approves the offered option `option`.
    #[must_use]
    pub fn option(mut self, option: impl Into<String>) -> Self {
        self.option = Some(option.into());
        self
    }

    /// Attaches validated form `answers` from the person.
    #[must_use]
    pub fn answers(mut self, answers: ApprovalAnswers) -> Self {
        self.answers = Some(answers);
        self
    }
}

/// The records a read decoded, and the keys of the stored records it could not.
///
/// A record that cannot be decoded is named by its key only: its text may hold a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading<T> {
    /// The records that decoded, in the read's order.
    pub rows: Vec<T>,
    /// The keys of the stored records that did not decode, in the order they were met.
    pub unreadable: Vec<String>,
}

impl<T> Default for Reading<T> {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            unreadable: Vec::new(),
        }
    }
}

impl<T> Reading<T> {
    /// `N records unreadable: key, key`, or `None` when every record decoded.
    pub fn notice(&self) -> Option<String> {
        unreadable_notice(&self.unreadable)
    }
}

/// What [`ApprovalStore::migrate_approvals`] did to the stored requests and decisions, or what
/// it would do ([`ApprovalStore::check_approvals`]).
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApprovalMigration {
    /// How many records an earlier build wrote in a shape this one does not read, now rewritten
    /// in the current shape (from `check_approvals`: that a migration would rewrite).
    pub rewritten: usize,
    /// The IDs of the records that still do not decode, in the order they were met.
    pub unreadable: Vec<String>,
}

/// `N records unreadable: key, key` for `keys`, or `None` for no keys.
pub fn unreadable_notice(keys: &[String]) -> Option<String> {
    match keys {
        [] => None,
        [one] => Some(format!("1 record unreadable: {one}")),
        many => Some(format!(
            "{} records unreadable: {}",
            many.len(),
            many.join(", ")
        )),
    }
}

/// Runs [`ApprovalStore::migrate_approvals`] as a Registry opens and says what it found. A
/// store it cannot write does not stop the Registry from opening: the records stay as they were.
pub(crate) fn migrate_at_open(registry: &(impl ApprovalStore + ?Sized)) {
    match registry.migrate_approvals() {
        Ok(migration) => {
            if migration.rewritten > 0 {
                tracing::info!(
                    rewritten = migration.rewritten,
                    "green ink records an earlier build wrote were rewritten in the current shape"
                );
            }
            if let Some(notice) = unreadable_notice(&migration.unreadable) {
                tracing::warn!("green ink: {notice}");
            }
        }
        Err(error) => {
            tracing::warn!(%error, "green ink records were not checked for an earlier shape");
        }
    }
}

/// Whether `error` says a stored record did not decode, as against the store failing.
pub(crate) fn is_unreadable(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::InvalidData
}

/// A request waiting for a decision, or its decision.
#[derive(Debug, Clone, PartialEq)]
// A decision carries its whole request; boxing it would change every match on this public enum.
#[allow(clippy::large_enum_variant)]
pub enum ApprovalStatus {
    /// No decision yet.
    Pending(ApprovalRequest),
    /// Decided, or expired.
    Decided(Approval),
}

impl ApprovalStatus {
    /// The request either way.
    pub fn request(&self) -> &ApprovalRequest {
        match self {
            Self::Pending(request) => request,
            Self::Decided(approval) => &approval.request,
        }
    }

    /// `pending`, or the decision's spelling.
    pub fn name(&self) -> String {
        match self {
            Self::Pending(_) => "pending".to_owned(),
            Self::Decided(approval) => ai6_diptel::word_of(&approval.decision),
        }
    }
}

/// A standing approval of a kind of step: matching requests are approved without asking, until
/// it expires, runs out of uses or is revoked.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassAuthorization {
    /// `class-` and a random identity.
    pub id: String,
    /// The Operation it applies to.
    pub operation: String,
    /// The step kinds it covers.
    pub kinds: Vec<String>,
    /// A glob the request's target must match, such as `origin:refs/heads/ai6/*`.
    pub target_pattern: String,
    /// Agent codenames it covers; `*` is every Agent.
    #[serde(default)]
    pub agents: Vec<String>,
    /// Roles it covers: a Mission for one of them is covered whatever its Agent.
    #[serde(default)]
    pub roles: Vec<String>,
    /// The lowest Agent clearance it covers.
    pub clearance_min: String,
    /// How many requests it may approve; unlimited when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_uses: Option<u32>,
    /// How many it has approved.
    #[serde(default)]
    pub uses: u32,
    /// When it stops applying, as Unix seconds.
    pub expires_at: f64,
    /// The authenticated person who granted it.
    pub signer: String,
    /// When it was granted, as Unix seconds.
    pub created_at: f64,
    /// Set when it was withdrawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked: Option<Revocation>,
    /// For kind `proposal`: roles a proposed Mission may ask for besides its parent Mission's
    /// own role. Empty: only the parent's role, or none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposed_roles: Vec<String>,
}

impl ClassAuthorization {
    /// The roles, besides the parent Mission's own, a proposal it covers may ask for.
    #[must_use]
    pub fn for_proposed_roles(mut self, roles: Vec<String>) -> Self {
        self.proposed_roles = roles;
        self
    }

    /// Whether a request may use it: one that proposes no role, its parent Mission's own
    /// role (`role`) or one listed in `proposed_roles`.
    pub fn allows_proposed_role(&self, request: &ApprovalRequest, role: Option<&str>) -> bool {
        match request.proposed_role.as_deref() {
            None => true,
            Some(proposed) => {
                role == Some(proposed)
                    || self.proposed_roles.iter().any(|listed| listed == proposed)
            }
        }
    }

    /// A class authorisation of `kinds` on targets matching `target_pattern`, covering no
    /// Agent until [`ClassAuthorization::for_agents`] or [`ClassAuthorization::for_roles`]
    /// names some, for clearance `field` and above.
    pub fn new(
        operation: impl Into<String>,
        kinds: Vec<String>,
        target_pattern: impl Into<String>,
        signer: impl Into<String>,
        created_at: f64,
        expires_at: f64,
    ) -> Self {
        Self {
            id: format!("class-{}", uuid::Uuid::new_v4().simple()),
            operation: operation.into(),
            kinds,
            target_pattern: target_pattern.into(),
            agents: Vec::new(),
            roles: Vec::new(),
            clearance_min: "field".to_owned(),
            max_uses: None,
            uses: 0,
            expires_at,
            signer: signer.into(),
            created_at,
            revoked: None,
            proposed_roles: Vec::new(),
        }
    }

    /// The Agents it covers; `*` covers every Agent.
    #[must_use]
    pub fn for_agents(mut self, agents: Vec<String>) -> Self {
        self.agents = agents;
        self
    }

    /// The roles it covers.
    #[must_use]
    pub fn for_roles(mut self, roles: Vec<String>) -> Self {
        self.roles = roles;
        self
    }

    /// The lowest clearance it covers.
    #[must_use]
    pub fn clearance_min(mut self, clearance: impl Into<String>) -> Self {
        self.clearance_min = clearance.into();
        self
    }

    /// How many requests it may approve.
    #[must_use]
    pub fn max_uses(mut self, uses: u32) -> Self {
        self.max_uses = Some(uses);
        self
    }

    /// Whether it still approves: not revoked, not expired, uses left.
    pub fn is_live(&self, now: f64) -> bool {
        self.revoked.is_none()
            && self.expires_at > now
            && self.max_uses.is_none_or(|max| self.uses < max)
    }

    /// Whether it covers a request from `agent`, on a Mission for `role`, at `clearance`.
    pub fn covers(
        &self,
        agent: &str,
        role: Option<&str>,
        clearance: &str,
        scope: &ActionScope,
    ) -> bool {
        let named = |listed: &String| listed == "*" || listed == agent;
        let who = self.agents.iter().any(named)
            || role.is_some_and(|role| self.roles.iter().any(|listed| listed == role));
        who && clearance_at_least(clearance, &self.clearance_min)
            && self.kinds.contains(&scope.kind)
            && Glob::new(&self.target_pattern)
                .is_ok_and(|glob| glob.compile_matcher().is_match(&scope.target))
    }

    /// Checks the bounds of a record before it is stored.
    ///
    /// # Errors
    ///
    /// `InvalidInput` naming what is wrong: no kinds or an invalid one, a pattern that is not
    /// a glob, neither Agents nor roles, an unknown clearance, a non-positive use limit, an
    /// expiry not after the grant, or more entries or longer text than `limits` allows.
    pub fn validate(&self, limits: &ApprovalLimits) -> io::Result<()> {
        validate_registry_key(&self.id)?;
        validate_registry_key(&self.operation)?;
        let entries = limits.class_entries;
        if self.kinds.is_empty()
            || !entries.allows(self.kinds.len())
            || !self.kinds.iter().all(|kind| valid_kind(kind))
        {
            return Err(invalid_input(&format!(
                "a class authorisation names 1 to {entries} valid step kinds"
            )));
        }
        if !valid_text(&self.target_pattern, limits.pattern_bytes, false)
            || Glob::new(&self.target_pattern).is_err()
        {
            return Err(invalid_input(&format!(
                "the target pattern must be a glob of 1 to {} bytes",
                limits.pattern_bytes
            )));
        }
        let names = self.agents.iter().chain(&self.roles);
        if (self.agents.is_empty() && self.roles.is_empty())
            || !entries.allows(self.agents.len())
            || !entries.allows(self.roles.len())
            || names
                .clone()
                .any(|name| !valid_text(name, limits.name_bytes, false))
        {
            return Err(invalid_input(&format!(
                "a class authorisation covers 1 to {entries} Agents or roles"
            )));
        }
        if !entries.allows(self.proposed_roles.len())
            || self
                .proposed_roles
                .iter()
                .any(|name| !valid_text(name, limits.name_bytes, false))
        {
            return Err(invalid_input(&format!(
                "a class authorisation lists at most {entries} proposed roles"
            )));
        }
        if !clearance_at_least(&self.clearance_min, "desk") {
            return Err(invalid_input("clearance_min must be desk, field or 00"));
        }
        if self.max_uses == Some(0) {
            return Err(invalid_input("max_uses must be at least 1"));
        }
        if !valid_text(&self.signer, limits.signer_bytes, false) {
            return Err(invalid_input(&format!(
                "the signer must be 1 to {} bytes",
                limits.signer_bytes
            )));
        }
        if !(self.created_at.is_finite()
            && self.created_at > 0.0
            && self.expires_at.is_finite()
            && self.expires_at > self.created_at)
        {
            return Err(invalid_input(
                "a class authorisation needs a positive grant time and an expiry after it",
            ));
        }
        Ok(())
    }
}

impl FileRegistry {
    /// Every stored request (`false`) and decision (`true`) file, in every Operation.
    fn approval_files(&self) -> io::Result<Vec<(bool, PathBuf)>> {
        let mut files = Vec::new();
        for (state, decided) in [("pending", false), ("decided", true)] {
            let directory = self.root.join("approvals").join(state);
            let entries = match fs::read_dir(&directory) {
                Ok(entries) => entries,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            for entry in entries {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    files.extend(json_files(&entry.path())?.into_iter().map(|p| (decided, p)));
                }
            }
        }
        Ok(files)
    }

    /// What the stored record at `path` comes to: as it is, rewritten, or not a record.
    fn earlier_in(&self, decided: bool, path: &Path) -> io::Result<Earlier<String>> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Earlier::Current),
            Err(error) => return Err(error),
        };
        let limit = self.current_limits().approvals.record_bytes;
        let Some(text) = limit
            .allows(bytes.len())
            .then(|| String::from_utf8(bytes).ok())
            .flatten()
        else {
            return Ok(Earlier::Unreadable);
        };
        Ok(match earlier::current_text(decided, &text) {
            Earlier::Rewritten(now) if !limit.allows(now.len()) => Earlier::Unreadable,
            read => read,
        })
    }

    fn read_json<T: for<'de> Deserialize<'de>>(&self, path: &Path) -> io::Result<Option<T>> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if !self
            .current_limits()
            .approvals
            .record_bytes
            .allows(bytes.len())
        {
            return Err(invalid_data("green ink record exceeds the size limit"));
        }
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|error| invalid_data(format!("invalid green ink record: {error}")))
    }

    fn write_json(&self, path: &Path, value: &impl Serialize) -> io::Result<()> {
        let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
        if !self
            .current_limits()
            .approvals
            .record_bytes
            .allows(bytes.len())
        {
            return Err(invalid_data("green ink record exceeds the size limit"));
        }
        self.write_atomic(path, &bytes)
    }

    fn approvals_dir(&self, state: &str, operation: &str) -> PathBuf {
        self.root.join("approvals").join(state).join(operation)
    }

    fn mission_index(&self, operation: &str, mission: &str) -> PathBuf {
        self.approvals_dir("missions", operation)
            .join(format!("{mission}.json"))
    }

    fn class_dir(&self, operation: &str) -> PathBuf {
        self.root.join("class-authorizations").join(operation)
    }

    fn class_authorizations_locked(&self, operation: &str) -> io::Result<Vec<ClassAuthorization>> {
        let mut records = Vec::new();
        for path in json_files(&self.class_dir(operation))? {
            let read = self.read_json::<ClassAuthorization>(&path);
            let key = newer::key_of(&path);
            if let Some(Some(record)) = newer::listed_as(Kind::ClassAuthorization, &key, read)
                && record.operation == operation
            {
                records.push(record);
            }
        }
        records.sort_by(|left, right| {
            left.created_at
                .total_cmp(&right.created_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(records)
    }

    /// The record of `id`, expiring a pending request at `now`; `now` of zero never expires.
    fn status_locked(
        &self,
        operation: &str,
        id: &str,
        now: f64,
    ) -> io::Result<Option<ApprovalStatus>> {
        let file = format!("{id}.json");
        if let Some(approval) =
            self.read_json::<Approval>(&self.approvals_dir("decided", operation).join(&file))?
        {
            return Ok(Some(ApprovalStatus::Decided(approval)));
        }
        let Some(request) = self
            .read_json::<ApprovalRequest>(&self.approvals_dir("pending", operation).join(&file))?
        else {
            return Ok(None);
        };
        if now > 0.0 && request.expires_at <= now {
            return self
                .expire_locked(&request)
                .map(|approval| Some(ApprovalStatus::Decided(approval)));
        }
        Ok(Some(ApprovalStatus::Pending(request)))
    }

    /// Overwrites the stored text of a request (`state` `pending`) or decision (`decided`), as a
    /// bad write or an older build would leave it.
    #[cfg(test)]
    pub(crate) fn corrupt_approval(&self, state: &str, operation: &str, id: &str, record: &str) {
        fs::write(
            self.approvals_dir(state, operation)
                .join(format!("{id}.json")),
            record,
        )
        .unwrap();
    }

    /// Every decision stored for the Operation; a file that does not decode is named.
    fn decided_reading_locked(&self, operation: &str) -> io::Result<Reading<Approval>> {
        let mut reading = Reading::default();
        for path in json_files(&self.approvals_dir("decided", operation))? {
            match self.read_json::<Approval>(&path) {
                Ok(Some(approval)) if approval.request.operation == operation => {
                    reading.rows.push(approval);
                }
                Ok(_) => {}
                Err(error) if is_unreadable(&error) => reading.unreadable.push(file_key(&path)),
                Err(error) => return Err(error),
            }
        }
        Ok(reading)
    }

    /// The Mission's requests with their decisions; a record that does not decode is named, not
    /// returned.
    fn mission_approvals_reading_locked(
        &self,
        operation: &str,
        mission: &str,
        now: f64,
    ) -> io::Result<Reading<ApprovalStatus>> {
        let ids = self
            .read_json::<Vec<String>>(&self.mission_index(operation, mission))?
            .unwrap_or_default();
        let mut reading = Reading::default();
        for id in ids {
            if validate_registry_key(&id).is_err() {
                continue;
            }
            match self.status_locked(operation, &id, now) {
                Ok(Some(status)) => reading.rows.push(status),
                Ok(None) => {}
                Err(error) if is_unreadable(&error) => reading.unreadable.push(id),
                Err(error) => return Err(error),
            }
        }
        Ok(reading)
    }

    /// As the reading, refusing when a record does not decode: a decision on a Mission's
    /// approvals must not pass over one it cannot read.
    fn mission_approvals_locked(
        &self,
        operation: &str,
        mission: &str,
        now: f64,
    ) -> io::Result<Vec<ApprovalStatus>> {
        let reading = self.mission_approvals_reading_locked(operation, mission, now)?;
        match reading.notice() {
            Some(notice) => Err(invalid_data(format!("green ink: {notice}"))),
            None => Ok(reading.rows),
        }
    }

    fn expire_locked(&self, request: &ApprovalRequest) -> io::Result<Approval> {
        let approval = expired(request);
        self.settle_locked(&approval)?;
        Ok(approval)
    }

    /// Writes the decision, then removes the pending request.
    fn settle_locked(&self, approval: &Approval) -> io::Result<()> {
        let operation = &approval.request.operation;
        let file = format!("{}.json", approval.request.id);
        self.write_json(
            &self.approvals_dir("decided", operation).join(&file),
            approval,
        )?;
        match fs::remove_file(self.approvals_dir("pending", operation).join(&file)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn index_locked(&self, request: &ApprovalRequest) -> io::Result<()> {
        let path = self.mission_index(&request.operation, request.mission.as_str());
        let mut ids = self.read_json::<Vec<String>>(&path)?.unwrap_or_default();
        if ids.contains(&request.id) {
            return Ok(());
        }
        let most = self.current_limits().approvals.mission_requests;
        if !most.allows(ids.len() + 1) {
            return Err(invalid_data(format!(
                "the Mission has made {most} green ink requests"
            )));
        }
        ids.push(request.id.clone());
        self.write_json(&path, &ids)
    }

    /// Removes every green ink request of `mission`, pending or decided, and its index, under
    /// the lock the caller holds. Returns how many requests there were.
    pub(super) fn purge_approvals_locked(&self, operation: &str, mission: &str) -> io::Result<u64> {
        validate_registry_key(operation)?;
        validate_registry_key(mission)?;
        let index = self.mission_index(operation, mission);
        let ids = self.read_json::<Vec<String>>(&index)?.unwrap_or_default();
        let mut removed = 0;
        for id in ids {
            if validate_registry_key(&id).is_err() {
                continue;
            }
            let file = format!("{id}.json");
            let decided = super::store::remove_existing(
                &self.approvals_dir("decided", operation).join(&file),
            )?;
            let pending = super::store::remove_existing(
                &self.approvals_dir("pending", operation).join(&file),
            )?;
            removed += u64::from(decided || pending);
        }
        super::store::remove_existing(&index)?;
        Ok(removed)
    }
}

/// The first open green ink request for a Mission, excluding questions.
pub(crate) fn first_open_decision(
    statuses: &[ApprovalStatus],
    waiting_for_person: bool,
) -> Option<&ApprovalRequest> {
    statuses
        .iter()
        .filter_map(|status| match status {
            ApprovalStatus::Pending(request)
                if !request.question
                    && (!waiting_for_person || request.awaiting == Awaiting::Person) =>
            {
                Some(request)
            }
            _ => None,
        })
        .min_by(|left, right| {
            left.requested_at
                .total_cmp(&right.requested_at)
                .then_with(|| left.id.cmp(&right.id))
        })
}

/// Why this Mission's route cannot start while its decision is with a person.
pub(crate) fn decision_pause(
    registry: &(impl ApprovalStore + ?Sized),
    operation: &str,
    mission: &str,
    now: f64,
) -> io::Result<Option<String>> {
    Ok(
        first_open_decision(&registry.mission_approvals(operation, mission, now)?, true)
            .map(|request| format!("paused: decision {} is open", request.id)),
    )
}

/// Green ink: approval requests, decisions and class authorisations.
pub trait ApprovalStore {
    /// Stores a request for green ink. Asking again with the same identity returns the
    /// record as it stands, pending or decided.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a request out of bounds or without times; `InvalidData` when the
    /// Operation already has 1,000 pending requests or the Mission 64 requests; I/O errors
    /// otherwise.
    fn request_approval(&self, request: &ApprovalRequest) -> io::Result<ApprovalStatus> {
        self.file_approval(request, false).map(|(status, _)| status)
    }

    /// Stores a request and reports whether it was newly filed. When `coalesce_incident`
    /// is set, checking for another open decision of this Mission and filing are atomic.
    /// Person questions are separate from green ink decisions.
    ///
    /// # Errors
    ///
    /// As [`ApprovalStore::request_approval`].
    fn file_approval(
        &self,
        request: &ApprovalRequest,
        coalesce_incident: bool,
    ) -> io::Result<(ApprovalStatus, bool)>;

    /// One request and its decision, if any; a pending request past its expiry is recorded
    /// as expired first.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an identity that is not a Registry key; I/O errors otherwise.
    fn approval(&self, operation: &str, id: &str, now: f64) -> io::Result<Option<ApprovalStatus>>;

    /// Every request of `kind` in the Operation, pending or decided, in no order. A pending
    /// request past its expiry is still listed pending: the caller reads `expires_at`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an Operation that is not a Registry key; I/O errors otherwise.
    /// Unreadable records are skipped.
    fn step_requests(&self, operation: &str, kind: &str) -> io::Result<Vec<ApprovalStatus>>;

    /// The Operation's requests waiting for a decision, oldest first. Requests past their
    /// expiry are recorded as expired and left out.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an Operation that is not a Registry key; I/O errors otherwise.
    /// Unreadable request files are skipped.
    fn pending_approvals(&self, operation: &str, now: f64) -> io::Result<Vec<ApprovalRequest>>;

    /// Every request a Mission's Agents made in the Operation, with its decision, in the order
    /// they were made. Requests past their expiry are recorded as expired first.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an identity that is not a Registry key; I/O errors otherwise.
    fn mission_approvals(
        &self,
        operation: &str,
        mission: &str,
        now: f64,
    ) -> io::Result<Vec<ApprovalStatus>>;

    /// As [`ApprovalStore::mission_approvals`], but a record that does not decode is named in
    /// [`Reading::unreadable`] and the rest are returned. Decisions use `mission_approvals`,
    /// which refuses on an unreadable record; a view uses this.
    ///
    /// # Errors
    ///
    /// As [`ApprovalStore::mission_approvals`], except for an undecodable record.
    fn mission_approvals_reading(
        &self,
        operation: &str,
        mission: &str,
        now: f64,
    ) -> io::Result<Reading<ApprovalStatus>>;

    /// As [`ApprovalStore::pending_approvals`], naming the request files that do not decode.
    ///
    /// # Errors
    ///
    /// As [`ApprovalStore::pending_approvals`].
    fn pending_approvals_reading(
        &self,
        operation: &str,
        now: f64,
    ) -> io::Result<Reading<ApprovalRequest>>;

    /// As [`ApprovalStore::expired_approvals`], naming the decisions that do not decode.
    ///
    /// # Errors
    ///
    /// As [`ApprovalStore::expired_approvals`].
    fn expired_approvals_reading(
        &self,
        operation: &str,
        since: f64,
        now: f64,
    ) -> io::Result<Reading<Approval>>;

    /// As [`ApprovalStore::rejected_approvals`], naming the decisions that do not decode.
    ///
    /// # Errors
    ///
    /// As [`ApprovalStore::rejected_approvals`].
    fn rejected_approvals_reading(
        &self,
        operation: &str,
        since: f64,
    ) -> io::Result<Reading<Approval>>;

    /// Rewrites, in place and in the Registry's own transaction or under its lock, every stored
    /// request and decision an earlier build wrote in a shape this one does not read, with no
    /// change to a record that already reads. The Registry runs it when it opens; running it
    /// again changes nothing. A SQL Registry has nothing to rewrite: it did as it moved the rows
    /// of that build into its tables.
    ///
    /// A record that still does not decode is left as it is, and its ID is in
    /// [`ApprovalMigration::unreadable`].
    ///
    /// # Errors
    ///
    /// The store's own error when it cannot be read or written.
    fn migrate_approvals(&self) -> io::Result<ApprovalMigration>;

    /// What [`migrate_approvals`](Self::migrate_approvals) would do, writing nothing: how many
    /// stored requests and decisions it would rewrite from an earlier shape, and the IDs of the
    /// ones that would still not decode, in every Operation.
    ///
    /// # Errors
    ///
    /// The store's own error when it cannot be read.
    fn check_approvals(&self) -> io::Result<ApprovalMigration>;

    /// The live approval that covers `scope` for a Mission, if one exists
    /// ([`ActionScope::covers`]).
    ///
    /// # Errors
    ///
    /// As [`ApprovalStore::mission_approvals`].
    fn live_approval(
        &self,
        operation: &str,
        mission: &str,
        scope: &ActionScope,
        now: f64,
    ) -> io::Result<Option<Approval>>;

    /// Decides a pending request. The same person repeating the same decision gets the record.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown request; `AlreadyExists` when somebody else decided it, it was
    /// decided otherwise, another revision waits, or it expired before `ruling.at`;
    /// `InvalidInput` for an approval without an expiry after `ruling.at`, a ruling that is not
    /// approve or reject, or an oversized note or signer.
    fn decide_approval(&self, operation: &str, id: &str, ruling: &Ruling) -> io::Result<Approval>;

    /// Withdraws an approval before it expires. Revoking again returns the record as it was
    /// first revoked.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown or undecided request; `AlreadyExists` when it was not
    /// approved; `InvalidInput` for an oversized note; I/O errors otherwise.
    fn revoke_approval(
        &self,
        operation: &str,
        id: &str,
        revocation: &Revocation,
    ) -> io::Result<Approval>;

    /// The Operation's requests that expired undecided at `since` or later, the newest first, up
    /// to `[registry.limits.approvals] expired_listed`. Requests past their expiry at `now` are
    /// recorded as expired first.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an Operation that is not a Registry key; I/O errors otherwise.
    /// Unreadable records are skipped.
    fn expired_approvals(&self, operation: &str, since: f64, now: f64)
    -> io::Result<Vec<Approval>>;

    /// The Operation's requests a person rejected at `since` or later, the newest first, up to
    /// `[registry.limits.approvals] expired_listed`. Reopening one takes it out of the list.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an Operation that is not a Registry key; I/O errors otherwise.
    fn rejected_approvals(&self, operation: &str, since: f64) -> io::Result<Vec<Approval>>;

    /// Re-opens a request that expired undecided or that a person rejected: it is pending again
    /// until `expires_at`, as the same request and waiting for a person, and the Mission's Station
    /// takes it up. [`EXPIRY_SIGNER`] re-opens only one that expired.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown request; `AlreadyExists` when it was decided otherwise or is
    /// still waiting; `InvalidInput` for an expiry not after `rearming.at` or an oversized note;
    /// `InvalidData` when the Operation already has its most pending requests; I/O errors
    /// otherwise.
    fn rearm_approval(
        &self,
        operation: &str,
        id: &str,
        rearming: &Rearming,
        expires_at: f64,
    ) -> io::Result<ApprovalRequest> {
        self.rearm_approval_said(operation, id, rearming, expires_at, None)
    }

    /// [`rearm_approval`](Self::rearm_approval) with its audit entry `said`, which is written with
    /// it: a request whose entry cannot be written stays as it is. A Registry in a database writes
    /// both in one transaction; one in files writes the entry first, and an entry already there
    /// under the same ID stands for this one.
    ///
    /// # Errors
    ///
    /// As [`rearm_approval`](Self::rearm_approval), and the ones of writing the entry.
    fn rearm_approval_said(
        &self,
        operation: &str,
        id: &str,
        rearming: &Rearming,
        expires_at: f64,
        said: Option<&AuditRecord>,
    ) -> io::Result<ApprovalRequest>;

    /// Resolves a request that expired undecided to its recommended option, as
    /// [`OnExpiry::EnactRecommendation`] asks: it becomes an approval of that option signed by
    /// [`EXPIRY_SIGNER`], covering the step until `expires_at`, and the Agent is told of it as of
    /// any decision. Never a person's ruling. Enacting again returns the record. Its audit entry
    /// `said` is written with it, as in [`rearm_approval_said`](Self::rearm_approval_said).
    ///
    /// The caller decides whether the request may be enacted; the Registry only checks that it
    /// asked to be.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown request; `AlreadyExists` when it is still waiting or was decided
    /// otherwise; `InvalidInput` when it did not ask to enact a recommendation, when a person's
    /// words on it went unanswered ([`ApprovalRequest::unanswered_words`]), for an expiry not
    /// after `at`, or when its form cannot be answered with no answers.
    fn enact_expired_approval(
        &self,
        operation: &str,
        id: &str,
        at: f64,
        expires_at: f64,
        said: &AuditRecord,
    ) -> io::Result<Approval>;

    /// Settles a request that expired undecided as `ruling` says, signed by [`EXPIRY_SIGNER`] and
    /// never as a person's: what a caller whose rules allow it enacts of a recommendation kept
    /// beside the request ([`ReferralStore`](super::referrals::ReferralStore)). The caller decides
    /// whether it may; the Registry checks that the request still stands expired, at the revision
    /// the ruling names.
    ///
    /// `Some` for the one call that settled it; `None` when it does not stand expired any more: a
    /// person asked it again or decided it, or another call settled it first. The audit entry
    /// `said` is written with it, as in [`rearm_approval_said`](Self::rearm_approval_said), and
    /// only by the call that settles it.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown request; `InvalidInput` for a ruling out of bounds or signed by
    /// another than [`EXPIRY_SIGNER`], and for a request on which a person's words went unanswered
    /// ([`ApprovalRequest::unanswered_words`]); I/O errors otherwise.
    fn settle_expired_approval(
        &self,
        operation: &str,
        id: &str,
        ruling: &Ruling,
        said: &AuditRecord,
    ) -> io::Result<Option<Approval>>;

    /// Changes a pending request: a person's notes or message, the Agent's answer or its next
    /// revision, or the mark that the Agent was told. The request stays pending, and its expiry
    /// is its own (a revision sets a new one). Returns the request as it now stands.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown request; `AlreadyExists` for one already decided or expired;
    /// `InvalidInput` for a message or revision out of bounds, or a revision of a request no
    /// one sent back.
    fn amend_approval(
        &self,
        operation: &str,
        id: &str,
        amendment: &Amendment,
        now: f64,
    ) -> io::Result<ApprovalRequest>;

    /// Records that the Mission's Station took up a re-armed request.
    ///
    /// # Errors
    ///
    /// `NotFound` for a request that is not pending; I/O errors otherwise.
    fn mark_rearming_told(&self, operation: &str, id: &str, at: f64) -> io::Result<()>;

    /// Records that the Agent was told of a decision.
    ///
    /// # Errors
    ///
    /// `NotFound` for a request without a decision; I/O errors otherwise.
    fn mark_approval_notified(&self, operation: &str, id: &str, at: f64) -> io::Result<()>;

    /// Records that a green ink credential was leased against an approval. `true` the first
    /// time; `false` when it was already spent, or is not a live approval at `at`, so a Station
    /// that loses the race gives its lease back.
    ///
    /// # Errors
    ///
    /// `NotFound` for a request without a decision; I/O errors otherwise.
    fn spend_approval(&self, operation: &str, id: &str, at: f64) -> io::Result<bool>;

    /// Records that a gate found the approval covering a step, the first time only.
    ///
    /// # Errors
    ///
    /// `NotFound` for a request without a decision; I/O errors otherwise.
    fn mark_approval_used(&self, operation: &str, id: &str, at: f64) -> io::Result<()>;

    /// Records that the Mission the approval was for was resolved by `run` without a step taken
    /// under it, the first time only. It is not a use: `used_at` stays unset.
    ///
    /// # Errors
    ///
    /// `NotFound` for a request without a decision; I/O errors otherwise.
    fn supersede_approval(&self, operation: &str, id: &str, run: &str) -> io::Result<()>;

    /// The Operation's approvals that lapsed in `(since, now]` with no step ever taken under
    /// them: approved, not revoked, never used, spent or superseded. Oldest first.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an Operation that is not a Registry key; I/O errors otherwise.
    /// Unreadable records are skipped.
    fn lapsed_approvals(&self, operation: &str, since: f64, now: f64) -> io::Result<Vec<Approval>>;

    /// The Operation's approvals that still cover their step at `now` and that nothing has taken
    /// up: approved, not revoked, not expired, never used, spent or superseded; questions are
    /// left out. Oldest decision first.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an Operation that is not a Registry key; I/O errors otherwise.
    /// Unreadable records are skipped.
    fn unused_approvals(&self, operation: &str, now: f64) -> io::Result<Vec<Approval>>;

    /// Approves a new request with the first live class authorisation that covers it, counting
    /// one use. `None` when none covers it, or when the request is already stored.
    ///
    /// `role` is the Mission's role and `clearance` the Agent's. The approval lasts as long as
    /// the class authorisation and counts as already told to the Agent.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a request out of bounds; I/O errors otherwise.
    fn approve_by_class(
        &self,
        request: &ApprovalRequest,
        role: Option<&str>,
        clearance: &str,
        now: f64,
    ) -> io::Result<Option<Approval>>;

    /// Stores a new class authorisation.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a record out of bounds; `AlreadyExists` when its identity is taken;
    /// `InvalidData` when the Operation already holds 1,000; I/O errors otherwise.
    fn put_class_authorization(&self, record: &ClassAuthorization) -> io::Result<()>;

    /// The Operation's class authorisations, oldest first, revoked and expired ones included.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an Operation that is not a Registry key; I/O errors otherwise.
    fn class_authorizations(&self, operation: &str) -> io::Result<Vec<ClassAuthorization>>;

    /// Withdraws a class authorisation. Revoking again returns the record.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown identity; I/O errors otherwise.
    fn revoke_class_authorization(
        &self,
        operation: &str,
        id: &str,
        by: &str,
        at: f64,
    ) -> io::Result<ClassAuthorization>;
}

impl ApprovalStore for FileRegistry {
    fn migrate_approvals(&self) -> io::Result<ApprovalMigration> {
        let mut migration = ApprovalMigration::default();
        let mut stale = Vec::new();
        for (decided, path) in self.approval_files()? {
            match self.earlier_in(decided, &path)? {
                Earlier::Current => {}
                Earlier::Rewritten(_) => stale.push((decided, path)),
                Earlier::Unreadable => migration.unreadable.push(file_key(&path)),
            }
        }
        if stale.is_empty() {
            return Ok(migration);
        }
        let _lock = self.lock()?;
        for (decided, path) in stale {
            match self.earlier_in(decided, &path)? {
                Earlier::Current => {}
                Earlier::Rewritten(text) => {
                    self.write_atomic(&path, text.as_bytes())?;
                    migration.rewritten += 1;
                }
                Earlier::Unreadable => migration.unreadable.push(file_key(&path)),
            }
        }
        Ok(migration)
    }

    fn check_approvals(&self) -> io::Result<ApprovalMigration> {
        let mut migration = ApprovalMigration::default();
        for (decided, path) in self.approval_files()? {
            match self.earlier_in(decided, &path)? {
                Earlier::Current => {}
                Earlier::Rewritten(_) => migration.rewritten += 1,
                Earlier::Unreadable => migration.unreadable.push(file_key(&path)),
            }
        }
        Ok(migration)
    }

    fn file_approval(
        &self,
        request: &ApprovalRequest,
        coalesce_incident: bool,
    ) -> io::Result<(ApprovalStatus, bool)> {
        request.validate(&self.current_limits().approvals)?;
        let _lock = self.lock()?;
        if let Some(status) = self.status_locked(&request.operation, &request.id, 0.0)? {
            return Ok((status, false));
        }
        if coalesce_incident && !request.question {
            let statuses = self.mission_approvals_locked(
                &request.operation,
                request.mission.as_str(),
                request.requested_at,
            )?;
            if let Some(first) = first_open_decision(&statuses, false) {
                return Ok((ApprovalStatus::Pending(first.clone()), false));
            }
        }
        let pending = self.approvals_dir("pending", &request.operation);
        let most = self.current_limits().approvals.pending;
        if !most.allows(count_json(&pending)? + 1) {
            return Err(invalid_data(format!(
                "the Operation has {most} requests waiting for green ink"
            )));
        }
        self.index_locked(request)?;
        self.write_json(&pending.join(format!("{}.json", request.id)), request)?;
        Ok((ApprovalStatus::Pending(request.clone()), true))
    }

    fn approval(&self, operation: &str, id: &str, now: f64) -> io::Result<Option<ApprovalStatus>> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        let _lock = self.lock()?;
        self.status_locked(operation, id, now)
    }

    fn pending_approvals(&self, operation: &str, now: f64) -> io::Result<Vec<ApprovalRequest>> {
        Ok(self.pending_approvals_reading(operation, now)?.rows)
    }

    fn pending_approvals_reading(
        &self,
        operation: &str,
        now: f64,
    ) -> io::Result<Reading<ApprovalRequest>> {
        validate_registry_key(operation)?;
        let _lock = self.lock()?;
        let mut waiting = Vec::new();
        let mut unreadable = Vec::new();
        for path in json_files(&self.approvals_dir("pending", operation))? {
            let request = match self.read_json::<ApprovalRequest>(&path) {
                Ok(Some(request)) => request,
                Ok(None) => continue,
                Err(error) if is_unreadable(&error) => {
                    unreadable.push(file_key(&path));
                    continue;
                }
                Err(error) => return Err(error),
            };
            if request.operation != operation {
                continue;
            }
            if request.expires_at <= now {
                self.expire_locked(&request)?;
            } else {
                waiting.push(request);
            }
        }
        waiting.sort_by(|left, right| {
            left.requested_at
                .total_cmp(&right.requested_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(Reading {
            rows: waiting,
            unreadable,
        })
    }

    fn step_requests(&self, operation: &str, kind: &str) -> io::Result<Vec<ApprovalStatus>> {
        validate_registry_key(operation)?;
        let _lock = self.lock()?;
        let mut found = Vec::new();
        for path in json_files(&self.approvals_dir("pending", operation))? {
            if let Ok(Some(request)) = self.read_json::<ApprovalRequest>(&path)
                && request.operation == operation
                && request.scope.kind == kind
            {
                found.push(ApprovalStatus::Pending(request));
            }
        }
        for path in json_files(&self.approvals_dir("decided", operation))? {
            if let Ok(Some(approval)) = self.read_json::<Approval>(&path)
                && approval.request.operation == operation
                && approval.request.scope.kind == kind
            {
                found.push(ApprovalStatus::Decided(approval));
            }
        }
        Ok(found)
    }

    fn mission_approvals(
        &self,
        operation: &str,
        mission: &str,
        now: f64,
    ) -> io::Result<Vec<ApprovalStatus>> {
        validate_registry_key(operation)?;
        validate_registry_key(mission)?;
        let _lock = self.lock()?;
        self.mission_approvals_locked(operation, mission, now)
    }

    fn mission_approvals_reading(
        &self,
        operation: &str,
        mission: &str,
        now: f64,
    ) -> io::Result<Reading<ApprovalStatus>> {
        validate_registry_key(operation)?;
        validate_registry_key(mission)?;
        let _lock = self.lock()?;
        self.mission_approvals_reading_locked(operation, mission, now)
    }

    fn live_approval(
        &self,
        operation: &str,
        mission: &str,
        scope: &ActionScope,
        now: f64,
    ) -> io::Result<Option<Approval>> {
        Ok(self
            .mission_approvals(operation, mission, now)?
            .into_iter()
            .find_map(|status| match status {
                ApprovalStatus::Decided(approval)
                    if !approval.request.question
                        && approval.request.scope.covers(scope)
                        && approval.is_live(now) =>
                {
                    Some(approval)
                }
                _ => None,
            }))
    }

    fn decide_approval(&self, operation: &str, id: &str, ruling: &Ruling) -> io::Result<Approval> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        validate_ruling(ruling, &self.current_limits().approvals)?;
        let _lock = self.lock()?;
        match self.status_locked(operation, id, ruling.at)? {
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no such green ink request",
            )),
            Some(ApprovalStatus::Decided(approval))
                if approval.decision == ruling.decision
                    && approval.signer == ruling.signer
                    && approval.request.revision == ruling.revision
                    && (ruling.option.is_none() || approval.option == ruling.option) =>
            {
                Ok(approval)
            }
            Some(ApprovalStatus::Decided(approval)) => {
                Err(already_decided(&approval, ruling.revision))
            }
            Some(ApprovalStatus::Pending(request)) => {
                check_read(&request, ruling.revision)?;
                let approval = ruled(request, ruling)?;
                self.settle_locked(&approval)?;
                Ok(approval)
            }
        }
    }

    fn revoke_approval(
        &self,
        operation: &str,
        id: &str,
        revocation: &Revocation,
    ) -> io::Result<Approval> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        validate_note(revocation.note.as_deref(), &self.current_limits().approvals)?;
        let _lock = self.lock()?;
        let path = self
            .approvals_dir("decided", operation)
            .join(format!("{id}.json"));
        let mut approval = self.read_json::<Approval>(&path)?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "no decided green ink request")
        })?;
        if approval.decision != Decision::Approved {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "only an approval can be revoked",
            ));
        }
        if approval.revoked.is_none() {
            approval.revoked = Some(revocation.clone());
            self.write_json(&path, &approval)?;
        }
        Ok(approval)
    }

    fn expired_approvals(
        &self,
        operation: &str,
        since: f64,
        now: f64,
    ) -> io::Result<Vec<Approval>> {
        Ok(self.expired_approvals_reading(operation, since, now)?.rows)
    }

    fn expired_approvals_reading(
        &self,
        operation: &str,
        since: f64,
        now: f64,
    ) -> io::Result<Reading<Approval>> {
        self.pending_approvals(operation, now)?;
        let _lock = self.lock()?;
        let decided = self.decided_reading_locked(operation)?;
        Ok(Reading {
            rows: newest_expired(
                decided.rows,
                since,
                self.current_limits().approvals.expired_listed,
            ),
            unreadable: decided.unreadable,
        })
    }

    fn rejected_approvals(&self, operation: &str, since: f64) -> io::Result<Vec<Approval>> {
        Ok(self.rejected_approvals_reading(operation, since)?.rows)
    }

    fn rejected_approvals_reading(
        &self,
        operation: &str,
        since: f64,
    ) -> io::Result<Reading<Approval>> {
        validate_registry_key(operation)?;
        let _lock = self.lock()?;
        let decided = self.decided_reading_locked(operation)?;
        Ok(Reading {
            rows: newest_rejected(
                decided.rows,
                since,
                self.current_limits().approvals.expired_listed,
            ),
            unreadable: decided.unreadable,
        })
    }

    fn rearm_approval_said(
        &self,
        operation: &str,
        id: &str,
        rearming: &Rearming,
        expires_at: f64,
        said: Option<&AuditRecord>,
    ) -> io::Result<ApprovalRequest> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        validate_rearming(rearming, expires_at, &self.current_limits().approvals)?;
        let _lock = self.lock()?;
        let status = self.status_locked(operation, id, rearming.at)?;
        let approval = expired_undecided(status, &rearming.by)?;
        let pending = self.approvals_dir("pending", operation);
        let most = self.current_limits().approvals.pending;
        if !most.allows(count_json(&pending)? + 1) {
            return Err(invalid_data(format!(
                "the Operation has {most} requests waiting for green ink"
            )));
        }
        let request = rearmed(approval.request, rearming, expires_at);
        if let Some(said) = said {
            self.say_locked(said)?;
        }
        // The pending record first: a request with both is read as decided, so a crash between
        // the two leaves it expired, to be re-armed again.
        let file = format!("{id}.json");
        self.write_json(&pending.join(&file), &request)?;
        fs::remove_file(self.approvals_dir("decided", operation).join(&file))?;
        Ok(request)
    }

    fn enact_expired_approval(
        &self,
        operation: &str,
        id: &str,
        at: f64,
        expires_at: f64,
        said: &AuditRecord,
    ) -> io::Result<Approval> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        let _lock = self.lock()?;
        let approval = match self.status_locked(operation, id, at)? {
            None => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "no such green ink request",
                ));
            }
            Some(ApprovalStatus::Pending(_)) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "the request is still waiting",
                ));
            }
            Some(ApprovalStatus::Decided(approval)) => approval,
        };
        let enacted = enacted(approval.clone(), at, expires_at)?;
        if enacted != approval {
            self.say_locked(said)?;
            self.write_json(
                &self
                    .approvals_dir("decided", operation)
                    .join(format!("{id}.json")),
                &enacted,
            )?;
        }
        Ok(enacted)
    }

    fn settle_expired_approval(
        &self,
        operation: &str,
        id: &str,
        ruling: &Ruling,
        said: &AuditRecord,
    ) -> io::Result<Option<Approval>> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        validate_expiry_ruling(ruling, &self.current_limits().approvals)?;
        let _lock = self.lock()?;
        let settled = settled_expired(self.status_locked(operation, id, ruling.at)?, ruling)?;
        if let Some(approval) = &settled {
            self.say_locked(said)?;
            self.write_json(
                &self
                    .approvals_dir("decided", operation)
                    .join(format!("{id}.json")),
                approval,
            )?;
        }
        Ok(settled)
    }

    fn amend_approval(
        &self,
        operation: &str,
        id: &str,
        amendment: &Amendment,
        now: f64,
    ) -> io::Result<ApprovalRequest> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        let _lock = self.lock()?;
        let request = pending_for_amendment(self.status_locked(operation, id, now)?)?;
        let request = amended(request, amendment, &self.current_limits().approvals)?;
        self.write_json(
            &self
                .approvals_dir("pending", operation)
                .join(format!("{id}.json")),
            &request,
        )?;
        Ok(request)
    }

    fn mark_rearming_told(&self, operation: &str, id: &str, at: f64) -> io::Result<()> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        let _lock = self.lock()?;
        let path = self
            .approvals_dir("pending", operation)
            .join(format!("{id}.json"));
        let mut request = self.read_json::<ApprovalRequest>(&path)?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "no pending green ink request")
        })?;
        if let Some(rearming) = request.rearmed.as_mut().filter(|r| r.told_at.is_none()) {
            rearming.told_at = Some(at);
            self.write_json(&path, &request)?;
        }
        Ok(())
    }

    fn spend_approval(&self, operation: &str, id: &str, at: f64) -> io::Result<bool> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        let _lock = self.lock()?;
        let path = self
            .approvals_dir("decided", operation)
            .join(format!("{id}.json"));
        let mut approval = self.read_json::<Approval>(&path)?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "no decided green ink request")
        })?;
        if approval.spent_at.is_some() || !approval.is_live(at) {
            return Ok(false);
        }
        approval.spent_at = Some(at);
        self.write_json(&path, &approval)?;
        Ok(true)
    }

    fn mark_approval_notified(&self, operation: &str, id: &str, at: f64) -> io::Result<()> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        let _lock = self.lock()?;
        let path = self
            .approvals_dir("decided", operation)
            .join(format!("{id}.json"));
        let mut approval = self.read_json::<Approval>(&path)?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "no decided green ink request")
        })?;
        if approval.notified_at.is_none() {
            approval.notified_at = Some(at);
            self.write_json(&path, &approval)?;
        }
        Ok(())
    }

    fn mark_approval_used(&self, operation: &str, id: &str, at: f64) -> io::Result<()> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        let _lock = self.lock()?;
        let path = self
            .approvals_dir("decided", operation)
            .join(format!("{id}.json"));
        let mut approval = self.read_json::<Approval>(&path)?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "no decided green ink request")
        })?;
        if approval.used_at.is_none() {
            approval.used_at = Some(at);
            self.write_json(&path, &approval)?;
        }
        Ok(())
    }

    fn supersede_approval(&self, operation: &str, id: &str, run: &str) -> io::Result<()> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        let _lock = self.lock()?;
        let path = self
            .approvals_dir("decided", operation)
            .join(format!("{id}.json"));
        let mut approval = self.read_json::<Approval>(&path)?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "no decided green ink request")
        })?;
        if approval.superseded_by.is_none() {
            approval.superseded_by = Some(run.to_owned());
            self.write_json(&path, &approval)?;
        }
        Ok(())
    }

    fn lapsed_approvals(&self, operation: &str, since: f64, now: f64) -> io::Result<Vec<Approval>> {
        validate_registry_key(operation)?;
        let _lock = self.lock()?;
        let mut found = Vec::new();
        for path in json_files(&self.approvals_dir("decided", operation))? {
            if let Ok(Some(approval)) = self.read_json::<Approval>(&path)
                && approval.request.operation == operation
            {
                found.push(approval);
            }
        }
        Ok(never_used(found, since, now))
    }

    fn unused_approvals(&self, operation: &str, now: f64) -> io::Result<Vec<Approval>> {
        validate_registry_key(operation)?;
        let _lock = self.lock()?;
        let mut found = Vec::new();
        for path in json_files(&self.approvals_dir("decided", operation))? {
            if let Ok(Some(approval)) = self.read_json::<Approval>(&path)
                && approval.request.operation == operation
            {
                found.push(approval);
            }
        }
        Ok(still_unused(found, now))
    }

    fn approve_by_class(
        &self,
        request: &ApprovalRequest,
        role: Option<&str>,
        clearance: &str,
        now: f64,
    ) -> io::Result<Option<Approval>> {
        request.validate(&self.current_limits().approvals)?;
        let _lock = self.lock()?;
        if self
            .status_locked(&request.operation, &request.id, 0.0)?
            .is_some()
        {
            return Ok(None);
        }
        let classes = self.class_authorizations_locked(&request.operation)?;
        let Some((class, approval)) = match_class_approval(classes, request, role, clearance, now)
        else {
            return Ok(None);
        };
        self.write_json(
            &self
                .class_dir(&request.operation)
                .join(format!("{}.json", class.id)),
            &class,
        )?;
        self.index_locked(&approval.request)?;
        self.write_json(
            &self
                .approvals_dir("decided", &request.operation)
                .join(format!("{}.json", request.id)),
            &approval,
        )?;
        Ok(Some(approval))
    }

    fn put_class_authorization(&self, record: &ClassAuthorization) -> io::Result<()> {
        record.validate(&self.current_limits().approvals)?;
        let _lock = self.lock()?;
        let directory = self.class_dir(&record.operation);
        let path = directory.join(format!("{}.json", record.id));
        if path.exists() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "the class authorisation identity is taken",
            ));
        }
        let most = self.current_limits().approvals.class_authorizations;
        if !most.allows(count_json(&directory)? + 1) {
            return Err(invalid_data(format!(
                "the Operation holds {most} class authorisations"
            )));
        }
        self.write_json(&path, record)
    }

    fn class_authorizations(&self, operation: &str) -> io::Result<Vec<ClassAuthorization>> {
        validate_registry_key(operation)?;
        self.class_authorizations_locked(operation)
    }

    fn revoke_class_authorization(
        &self,
        operation: &str,
        id: &str,
        by: &str,
        at: f64,
    ) -> io::Result<ClassAuthorization> {
        validate_registry_key(operation)?;
        validate_registry_key(id)?;
        let _lock = self.lock()?;
        let path = self.class_dir(operation).join(format!("{id}.json"));
        let mut record = self
            .read_json::<ClassAuthorization>(&path)?
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "no such class authorisation")
            })?;
        if record.revoked.is_none() {
            record.revoked = Some(Revocation::new(by, at, None));
            self.write_json(&path, &record)?;
        }
        Ok(record)
    }
}

/// The pending request in `status`, or why it cannot be amended.
pub(super) fn pending_for_amendment(status: Option<ApprovalStatus>) -> io::Result<ApprovalRequest> {
    match status {
        None => Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no such green ink request",
        )),
        Some(ApprovalStatus::Pending(request)) => Ok(request),
        Some(ApprovalStatus::Decided(approval)) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "the request was already {}",
                ai6_diptel::word_of(&approval.decision)
            ),
        )),
    }
}

/// `request` changed by `amendment`: what a pending request becomes when a person sends it back
/// or talks about it, or its Agent answers or asks again.
pub(super) fn amended(
    mut request: ApprovalRequest,
    amendment: &Amendment,
    limits: &ApprovalLimits,
) -> io::Result<ApprovalRequest> {
    match amendment {
        Amendment::Rework {
            by,
            revision,
            note,
            at,
        } => {
            read_revision(&request, *revision)?;
            request.say(ThreadKind::Rework, by, note, *at, limits)?;
            request.awaiting = Awaiting::Agent;
        }
        Amendment::Say {
            by,
            revision,
            text,
            at,
        } => {
            read_revision(&request, *revision)?;
            request.say(ThreadKind::Say, by, text, *at, limits)?;
            request.awaiting = Awaiting::Agent;
        }
        Amendment::Reply { by, text, at } => {
            request.say(ThreadKind::Reply, by, text, *at, limits)?;
            request.awaiting = Awaiting::Person;
        }
        Amendment::Told { at } => {
            for entry in request
                .thread
                .iter_mut()
                .filter(|entry| entry.kind != ThreadKind::Reply && entry.told_at.is_none())
            {
                entry.told_at = Some(*at);
            }
        }
        Amendment::Withdraw { at } => {
            // A request always expires after it was made.
            request.expires_at = at.max(request.requested_at + 0.001);
        }
        Amendment::Revise(revising) => {
            if !request.expects_agent() {
                return Err(invalid_input(
                    "the request was not sent back, so there is nothing to ask again",
                ));
            }
            let scope = ActionScope::try_new(&request.scope.kind, &revising.target)?;
            request.earlier.push(Revision {
                revision: request.revision,
                reason: std::mem::replace(&mut request.reason, revising.reason.clone()),
                target: std::mem::replace(&mut request.scope.target, scope.target),
                links: std::mem::replace(&mut request.links, revising.links.clone()),
                options: std::mem::replace(&mut request.options, revising.options.clone()),
                form: std::mem::replace(&mut request.form, revising.form.clone()),
                at: request.requested_at,
            });
            request.recommended = revising.recommended.clone();
            request.on_expiry = revising.on_expiry;
            request.revision += 1;
            request.run = revising.run.clone();
            request.requested_at = revising.at;
            request.expires_at = revising.expires_at;
            request.awaiting = Awaiting::Person;
            request.validate(limits)?;
        }
    }
    Ok(request)
}

/// That `revision` is the one `request` is at now.
fn read_revision(request: &ApprovalRequest, revision: u32) -> io::Result<()> {
    StaleRevision::unless_current(request, revision).map_err(StaleRevision::refused)
}

impl ApprovalRequest {
    /// The last words of a person on this revision that its Agent, or the charge that asked it,
    /// has not answered. While there are any the expiry enacts nothing of the request.
    pub fn unanswered_words(&self) -> Option<&ThreadEntry> {
        self.words_to_answer().last()
    }

    /// Every word of a person on this revision that waits for an answer, oldest first.
    pub fn words_to_answer(&self) -> &[ThreadEntry] {
        let waiting = self
            .thread
            .iter()
            .rev()
            .take_while(|entry| entry.kind != ThreadKind::Reply && entry.revision == self.revision)
            .count();
        &self.thread[self.thread.len() - waiting..]
    }

    /// Whether the Agent, or the charge that asked it, may answer or ask it again: a person's
    /// words wait for one, also after a person re-armed the request.
    pub fn expects_agent(&self) -> bool {
        self.awaiting == Awaiting::Agent || self.unanswered_words().is_some()
    }

    fn say(
        &mut self,
        kind: ThreadKind,
        by: &str,
        text: &str,
        at: f64,
        limits: &ApprovalLimits,
    ) -> io::Result<()> {
        if !valid_text(by, limits.signer_bytes, false) {
            return Err(invalid_input(&format!(
                "the speaker must be 1 to {} bytes",
                limits.signer_bytes
            )));
        }
        if !at.is_finite() || at <= 0.0 {
            return Err(invalid_input("a message needs a positive time"));
        }
        let said: usize = self.thread.iter().map(|entry| entry.text.len()).sum();
        if !valid_text(text, limits.thread_bytes, true)
            || !limits.thread_bytes.allows(said + text.len())
        {
            return Err(invalid_input(&format!(
                "a message must not be empty or hold control characters other than newlines, \
                 and a request's thread holds at most {} bytes (registry.limits.approvals \
                 thread_bytes)",
                limits.thread_bytes
            )));
        }
        self.thread.push(ThreadEntry {
            kind,
            by: by.to_owned(),
            at,
            text: text.to_owned(),
            revision: self.revision,
            told_at: None,
        });
        Ok(())
    }
}

/// What a request that expired undecided is once re-armed: a person's to decide, with whatever
/// was said on it.
pub(super) fn rearmed(
    mut request: ApprovalRequest,
    rearming: &Rearming,
    expires_at: f64,
) -> ApprovalRequest {
    request.expires_at = expires_at;
    request.awaiting = Awaiting::Person;
    if rearming.by == EXPIRY_SIGNER {
        request.re_asks = request.re_asks.saturating_add(1);
    }
    request.rearmed = Some(rearming.clone());
    request
}

/// Of the decided `approvals`, the live ones of a step that no gate, lease or other Run has
/// taken up, oldest decision first.
pub(super) fn still_unused(approvals: Vec<Approval>, now: f64) -> Vec<Approval> {
    let mut unused: Vec<Approval> = approvals
        .into_iter()
        .filter(|approval| {
            !approval.request.question
                && approval.is_live(now)
                && approval.spent_at.is_none()
                && approval.used_at.is_none()
                && approval.superseded_by.is_none()
        })
        .collect();
    unused.sort_by(|left, right| {
        left.at
            .partial_cmp(&right.at)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.request.id.cmp(&right.request.id))
    });
    unused
}

/// Of the decided `approvals`, those that lapsed in `(since, now]` unused, oldest first.
pub(super) fn never_used(approvals: Vec<Approval>, since: f64, now: f64) -> Vec<Approval> {
    let mut lapsed: Vec<Approval> = approvals
        .into_iter()
        .filter(|approval| {
            !approval.request.question
                && approval.decision == Decision::Approved
                && approval.revoked.is_none()
                && approval.spent_at.is_none()
                && approval.used_at.is_none()
                && approval.superseded_by.is_none()
                && approval
                    .expires_at
                    .is_some_and(|expires| expires > since && expires <= now)
        })
        .collect();
    lapsed.sort_by(|left, right| {
        left.expires_at
            .partial_cmp(&right.expires_at)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.request.id.cmp(&right.request.id))
    });
    lapsed
}

/// The record of a request `status` found expired undecided, or rejected, which `by` re-arms: the
/// expiry only what expired, a person both.
pub(super) fn expired_undecided(status: Option<ApprovalStatus>, by: &str) -> io::Result<Approval> {
    match status {
        None => Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no such green ink request",
        )),
        Some(ApprovalStatus::Decided(approval))
            if approval.decision == Decision::Expired
                || (approval.decision == Decision::Rejected && by != EXPIRY_SIGNER) =>
        {
            Ok(approval)
        }
        Some(ApprovalStatus::Decided(approval)) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "the request was {}",
                ai6_diptel::word_of(&approval.decision)
            ),
        )),
        Some(ApprovalStatus::Pending(_)) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the request is still waiting",
        )),
    }
}

/// Of the decided `approvals`, those that expired undecided at `since` or later, the newest
/// `most` first.
pub(super) fn newest_expired(approvals: Vec<Approval>, since: f64, most: Limit) -> Vec<Approval> {
    newest_decided(approvals, Decision::Expired, since, most)
}

/// Of the decided `approvals`, those a person rejected at `since` or later, the newest `most`
/// first.
pub(super) fn newest_rejected(approvals: Vec<Approval>, since: f64, most: Limit) -> Vec<Approval> {
    newest_decided(approvals, Decision::Rejected, since, most)
}

fn newest_decided(
    approvals: Vec<Approval>,
    decision: Decision,
    since: f64,
    most: Limit,
) -> Vec<Approval> {
    let mut expired: Vec<Approval> = approvals
        .into_iter()
        .filter(|approval| approval.decision == decision && approval.at >= since)
        .collect();
    expired.sort_by(|left, right| {
        right
            .at
            .total_cmp(&left.at)
            .then_with(|| left.request.id.cmp(&right.request.id))
    });
    expired.truncate(most.or_max());
    expired
}

pub(super) fn validate_note(note: Option<&str>, limits: &ApprovalLimits) -> io::Result<()> {
    if note.is_some_and(|note| !valid_text(note, limits.note_bytes, true)) {
        return Err(invalid_input(&format!(
            "the note must be 1 to {} bytes without control characters other than newlines",
            limits.note_bytes
        )));
    }
    Ok(())
}

pub(super) fn validate_rearming(
    rearming: &Rearming,
    expires_at: f64,
    limits: &ApprovalLimits,
) -> io::Result<()> {
    validate_note(rearming.note.as_deref(), limits)?;
    if !valid_text(&rearming.by, limits.signer_bytes, false) {
        return Err(invalid_input(&format!(
            "the person must be 1 to {} bytes",
            limits.signer_bytes
        )));
    }
    if !(rearming.at.is_finite()
        && rearming.at > 0.0
        && expires_at.is_finite()
        && expires_at > rearming.at)
    {
        return Err(invalid_input(
            "re-arming needs a positive time and an expiry after it",
        ));
    }
    Ok(())
}

/// The record of a request no one decided before it expired: refused, signed by
/// [`EXPIRY_SIGNER`] at its expiry.
pub(super) fn expired(request: &ApprovalRequest) -> Approval {
    Approval {
        request: request.clone(),
        decision: Decision::Expired,
        signer: EXPIRY_SIGNER.to_owned(),
        at: request.expires_at,
        expires_at: None,
        note: None,
        revoked: None,
        notified_at: None,
        spent_at: None,
        used_at: None,
        superseded_by: None,
        option: None,
        answers: None,
    }
}

/// Refuses to settle by its expiry a request on which a person's words went unanswered.
fn check_answered(request: &ApprovalRequest) -> io::Result<()> {
    match request.unanswered_words() {
        Some(words) => Err(invalid_input(&unanswered(words))),
        None => Ok(()),
    }
}

/// Why the expiry settles nothing of a request with unanswered `words`.
pub(super) fn unanswered(words: &ThreadEntry) -> String {
    format!("{} wrote on it and nobody answered", words.by)
}

/// What an expired request becomes when its recommended option is enacted at `at`: approved,
/// signed by [`EXPIRY_SIGNER`] and never by a person, until `expires_at`. Enacting twice returns
/// the record.
pub(super) fn enacted(approval: Approval, at: f64, expires_at: f64) -> io::Result<Approval> {
    if approval.enacted_on_expiry() {
        return Ok(approval);
    }
    if approval.decision != Decision::Expired {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "the request was {}",
                ai6_diptel::word_of(&approval.decision)
            ),
        ));
    }
    let request = approval.request;
    check_answered(&request)?;
    let (OnExpiry::EnactRecommendation, Some(option)) =
        (request.on_expiry, request.recommended.clone())
    else {
        return Err(invalid_input(
            "the request did not ask to enact its recommendation on expiry",
        ));
    };
    if !(at.is_finite() && expires_at.is_finite() && expires_at > at) {
        return Err(invalid_input(
            "enacting needs a time and an approval expiry after it",
        ));
    }
    let revision = request.revision;
    ruled(
        request,
        &Ruling::approve(EXPIRY_SIGNER, revision, at, expires_at)
            .option(option)
            .note("the request expired undecided; its recommendation was enacted"),
    )
}

/// What a request that `status` finds becomes when the expiry settles it as `ruling`: `None` when
/// it does not stand expired at the revision the ruling names.
pub(super) fn settled_expired(
    status: Option<ApprovalStatus>,
    ruling: &Ruling,
) -> io::Result<Option<Approval>> {
    match status {
        None => Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no such green ink request",
        )),
        Some(ApprovalStatus::Decided(approval))
            if approval.decision == Decision::Expired
                && approval.request.revision == ruling.revision =>
        {
            check_answered(&approval.request)?;
            ruled(approval.request, ruling).map(Some)
        }
        Some(_) => Ok(None),
    }
}

/// Refuses a ruling the expiry does not sign.
pub(super) fn validate_expiry_ruling(ruling: &Ruling, limits: &ApprovalLimits) -> io::Result<()> {
    if ruling.signer != EXPIRY_SIGNER {
        return Err(invalid_input("only the expiry settles an expired request"));
    }
    validate_ruling(ruling, limits)
}

/// The record of a person's ruling on a pending request.
pub(super) fn ruled(mut request: ApprovalRequest, ruling: &Ruling) -> io::Result<Approval> {
    let option = match (ruling.decision, ruling.option.as_deref()) {
        (Decision::Approved, Some(id)) if !request.options.is_empty() => {
            let picked = request
                .options
                .iter()
                .find(|opt| opt.id == id)
                .ok_or_else(|| invalid_input(&format!("the request has no option {id:?}")))?;
            request.scope.target = picked.target.clone();
            Some(picked.id.clone())
        }
        (Decision::Approved, None) if !request.options.is_empty() => {
            return Err(invalid_input("choose an option on the request to approve"));
        }
        (Decision::Approved, Some(_)) => {
            return Err(invalid_input("this request offers no options"));
        }
        (_, Some(_)) => {
            return Err(invalid_input("only an approval chooses an option"));
        }
        (_, None) => None,
    };
    let answers = match (ruling.decision, &request.form, &ruling.answers) {
        (Decision::Approved, Some(schema), Some(answers)) => {
            validate_form_answers(schema, answers)?;
            Some(answers.clone())
        }
        (Decision::Approved, Some(_), None) if request.question => {
            return Err(invalid_input("provide answers to the question's form"));
        }
        (Decision::Approved, Some(schema), None) => {
            validate_form_answers(schema, &ApprovalAnswers::default())?;
            None
        }
        (Decision::Approved, None, Some(_)) => {
            return Err(invalid_input("this request has no form to answer"));
        }
        (_, _, Some(_)) => {
            return Err(invalid_input(
                "only an approval or answer carries form answers",
            ));
        }
        (_, _, None) => None,
    };
    Ok(Approval {
        request,
        decision: ruling.decision,
        signer: ruling.signer.clone(),
        at: ruling.at,
        expires_at: ruling.expires_at,
        note: ruling.note.clone(),
        revoked: None,
        notified_at: None,
        spent_at: None,
        used_at: None,
        superseded_by: None,
        option,
        answers,
    })
}

/// The approval a class authorisation gives a request at `now`: it lasts as long as the
/// class and counts as already told to the Agent.
pub(super) fn class_approval(
    request: &ApprovalRequest,
    class: &ClassAuthorization,
    option: Option<String>,
    now: f64,
) -> Approval {
    Approval {
        request: request.clone(),
        decision: Decision::Approved,
        signer: format!("class:{}", class.id),
        at: now,
        expires_at: Some(class.expires_at),
        note: None,
        revoked: None,
        notified_at: Some(now),
        spent_at: None,
        used_at: None,
        superseded_by: None,
        option,
        answers: None,
    }
}

/// Finds the first live class authorisation covering `request` (or, when `request.options` is
/// non-empty, its first covered option) and returns the incremented class and approval.
pub(super) fn match_class_approval(
    classes: Vec<ClassAuthorization>,
    request: &ApprovalRequest,
    role: Option<&str>,
    clearance: &str,
    now: f64,
) -> Option<(ClassAuthorization, Approval)> {
    if request.question || request.form.is_some() {
        return None;
    }
    let matches = |class: &ClassAuthorization, scope: &ActionScope| {
        class.is_live(now)
            && class.covers(&request.agent, role, clearance, scope)
            && class.allows_proposed_role(request, role)
    };
    if request.options.is_empty() {
        let mut class = classes
            .into_iter()
            .find(|class| matches(class, &request.scope))?;
        class.uses += 1;
        let approval = class_approval(request, &class, None, now);
        return Some((class, approval));
    }
    for option in &request.options {
        let scope = ActionScope {
            kind: request.scope.kind.clone(),
            target: option.target.clone(),
        };
        if let Some(mut class) = classes.iter().find(|class| matches(class, &scope)).cloned() {
            class.uses += 1;
            let mut approved = request.clone();
            approved.scope.target = option.target.clone();
            let approval = class_approval(&approved, &class, Some(option.id.clone()), now);
            return Some((class, approval));
        }
    }
    None
}

pub(super) fn validate_ruling(ruling: &Ruling, limits: &ApprovalLimits) -> io::Result<()> {
    if !valid_text(&ruling.signer, limits.signer_bytes, false) {
        return Err(invalid_input(&format!(
            "the signer must be 1 to {} bytes",
            limits.signer_bytes
        )));
    }
    if !ruling.at.is_finite() || ruling.at <= 0.0 {
        return Err(invalid_input("a decision needs a positive time"));
    }
    if ruling
        .note
        .as_deref()
        .is_some_and(|note| !valid_text(note, limits.note_bytes, true))
    {
        return Err(invalid_input(&format!(
            "the note must be 1 to {} bytes without control characters other than newlines",
            limits.note_bytes
        )));
    }
    match (ruling.decision, ruling.expires_at) {
        (Decision::Approved, Some(expires)) if expires.is_finite() && expires > ruling.at => Ok(()),
        (Decision::Approved, _) => Err(invalid_input("an approval needs an expiry after it")),
        (Decision::Rejected, None) => Ok(()),
        (Decision::Rejected, Some(_)) => Err(invalid_input("a refusal has no expiry")),
        (Decision::Expired, _) => Err(invalid_input("expiry is recorded by the Registry")),
    }
}

fn valid_text(value: &str, max_bytes: Limit, multiline: bool) -> bool {
    !value.trim().is_empty()
        && max_bytes.allows(value.len())
        && !value
            .chars()
            .any(|character| character.is_control() && !(multiline && "\n\t".contains(character)))
}

fn invalid_input(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// Checks a `guatiao-intake` JSON Schema for a request's `form`: object with declared properties,
/// within `limits.form_fields`, and with no `x-sensitive` or `writeOnly` fields (those belong to
/// `secret_request`).
///
/// # Errors
///
/// `InvalidInput` naming the violation.
pub fn validate_form_schema(form: &ApprovalForm, limits: &ApprovalLimits) -> io::Result<()> {
    let schema_value = form.schema().to_value().map_err(form_error)?;
    let schema = SchemaRef::new(&schema_value)
        .ok_or_else(|| invalid_input("a form must be a JSON Schema object"))?;
    if let Some(kind) = form
        .schema()
        .extra(vocab::TYPE)
        .and_then(TryAsRef::<str>::try_as_ref)
        && kind != vocab::TYPE_OBJECT
    {
        return Err(invalid_input("a form schema's type must be \"object\""));
    }
    let Some(properties) = schema_properties(schema_map(schema)) else {
        return Err(invalid_input(
            "a form schema must declare its questions in properties",
        ));
    };
    if properties.is_empty() {
        return Err(invalid_input(
            "a form schema must declare at least one field in properties",
        ));
    }
    let mut field_count = 0usize;
    walk_form_schema(schema, 0, &mut field_count)?;
    if !limits.form_fields.allows(field_count) {
        return Err(invalid_input(&format!(
            "a form asks at most {} fields (registry.limits.approvals form_fields)",
            limits.form_fields
        )));
    }
    let generated =
        guatiao_intake::for_schema(schema, guatiao::Alloc::rust()).map_err(form_error)?;
    let form_ref = guatiao_intake::FormRef::new(&generated)
        .ok_or_else(|| invalid_input("the form schema could not be turned into a form"))?;
    guatiao_intake::check(schema, form_ref).map_err(form_error)?;
    Ok(())
}

fn schema_map(schema: SchemaRef<'_>) -> &Map {
    schema
        .as_value()
        .try_as_ref()
        .expect("a SchemaRef holds an object")
}

fn schema_properties(map: &Map) -> Option<&Map> {
    map.get(vocab::PROPERTIES)
        .and_then(TryAsRef::<Map>::try_as_ref)
}

fn form_error(error: impl std::fmt::Display) -> io::Error {
    invalid_input(&error.to_string())
}

fn walk_form_schema(
    schema: SchemaRef<'_>,
    depth: usize,
    field_count: &mut usize,
) -> io::Result<()> {
    let map = schema_map(schema);
    let field = FieldRef::new("", schema.as_value()).expect("a SchemaRef is a field schema");
    if field.is_sensitive() || bool_or(map.get(vocab::WRITE_ONLY), false) {
        return Err(invalid_input(
            "a form field marked x-sensitive or writeOnly is not accepted here; use \
             secret_request for secrets",
        ));
    }
    // Include every declared property in the bound, including a false boolean schema,
    // which the borrowed schema model omits from its iterable fields.
    if let Some(props) = schema_properties(map) {
        *field_count = field_count.saturating_add(props.len());
    }
    // The policy covers every nested schema, including those in combinators and extensions.
    for entry in map.entries() {
        walk_form_member(entry.value(), depth + 1, field_count)?;
    }
    Ok(())
}

fn walk_form_member(value: &Value, depth: usize, field_count: &mut usize) -> io::Result<()> {
    if depth >= guatiao::value::error::MAX_DEPTH as usize {
        return Err(invalid_input("the form schema is nested too deeply"));
    }
    if let Some(schema) = SchemaRef::new(value) {
        walk_form_schema(schema, depth, field_count)?;
    } else if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
        for child in items.iter() {
            walk_form_member(child, depth + 1, field_count)?;
        }
    }
    Ok(())
}

/// Checks `answers` against `schema` (`guatiao::schema`), refusing missing required fields,
/// wrong types/bounds, or undeclared keys unless `additionalProperties` allows them.
///
/// # Errors
///
/// `InvalidInput` naming the first field that does not fit.
pub fn validate_form_answers(form: &ApprovalForm, answers: &ApprovalAnswers) -> io::Result<()> {
    let schema_value = form.schema().to_value().map_err(form_error)?;
    let schema_ref = SchemaRef::new(&schema_value)
        .ok_or_else(|| invalid_input("the request's form is not a schema object"))?;
    guatiao::schema::validate::validate_map(schema_ref, &answers.0).map_err(form_error)?;
    let additional = form.schema().extra(vocab::ADDITIONAL_PROPERTIES);
    let open =
        additional.and_then(TryAsRef::<Map>::try_as_ref).is_some() || bool_or(additional, false);
    if !open {
        for entry in answers.as_map().entries() {
            let key = entry.key();
            if schema_ref.find(key).is_none() {
                let known: Vec<&str> = schema_ref.fields().map(|field| field.key()).collect();
                return Err(invalid_input(&format!(
                    "unknown field '{key}'; known fields are: {}",
                    known.join(", ")
                )));
            }
        }
    }
    Ok(())
}

/// The key a record file is stored under: its name without `.json`.
fn file_key(path: &Path) -> String {
    path.file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned())
}

fn json_files(directory: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_file()
            && path
                .extension()
                .is_some_and(|extension| extension == "json")
        {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

fn count_json(directory: &Path) -> io::Result<usize> {
    json_files(directory).map(|paths| paths.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::registry::suite::{self, Store, TestRegistry, backend_tests};

    backend_tests!(
        one_incident_files_one_request_on_concurrent_stations,
        an_approval_is_spent_once_and_only_while_live,
        stations_spending_one_approval_at_once_have_one_winner,
        a_request_is_approved_and_then_found_by_its_scope,
        expired_and_revoked_approvals_do_not_match,
        an_undecided_request_expires_as_refused,
        an_expired_request_with_park_is_parked_not_refused,
        an_expired_referral_with_enact_recommendation_resolves_to_its_recommendation,
        a_request_with_a_persons_unanswered_words_is_not_enacted_at_its_expiry,
        the_expiry_rearms_only_what_expired,
        a_class_authorisation_matches_by_kind_glob_and_agent_and_stops_at_max_uses,
        a_class_authorisation_covers_roles_and_stops_when_revoked_or_expired,
        requests_are_bounded,
        an_expired_request_lists_as_expired_and_not_pending,
        a_rearmed_request_is_pending_and_decidable,
        only_an_expired_undecided_request_is_rearmed,
        requests_are_listed_by_the_kind_of_step,
        a_revocation_keeps_its_note,
        an_unused_approval_is_listed_until_a_step_takes_it_up_or_it_lapses,
        a_request_with_links_round_trips,
        a_request_is_sent_back_talked_over_and_asked_again,
        a_request_with_options_picks_one_and_covers_only_it,
        a_request_form_validates_schema_answers_and_refuses_secrets,
        an_unreadable_approval_is_named_and_the_rest_are_read,
    );

    // A SQL Registry rewrites an earlier shape as it moves the rows, and is tested there.
    #[test]
    fn a_file_in_an_earlier_shape_reads_after_migration() {
        a_record_in_an_earlier_shape_reads_after_migration(&suite::FileStore::new());
    }

    #[test]
    fn a_history_with_one_unreadable_file_lists_the_rest_and_names_it() {
        a_history_with_one_unreadable_record_lists_the_rest_and_names_it(&suite::FileStore::new());
    }

    const NOW: f64 = 1_800_000_000.0;
    const HOUR: Duration = Duration::from_secs(3600);

    fn approval_json_compatibility(
        registry: &dyn ApprovalStore,
        stored: impl Fn(&str, &str) -> String,
    ) {
        // Deliberately submit keys out of order and cover a nested schema, an extension,
        // a boolean, a whole float and text that looks like a data URI.
        let form = serde_json::from_str(
            r#"{
            "type":"object",
            "x-display":"plain",
            "required":["zone","layout"],
            "properties":{
                "zone":{"type":"string","title":"Zone"},
                "layout":{"type":"object","properties":{
                    "wide":{"type":"boolean"},
                    "scale":{"type":"number"}
                },"required":["wide","scale"]}
            }
        }"#,
        )
        .unwrap();
        let asked = request("fixed-form", QUESTION_KIND, "Display settings")
            .asking_question("Display settings")
            .form(form);
        registry.request_approval(&asked).unwrap();
        let mut fixtures = include_str!("fixtures/approval_records.jsonl").lines();
        let pending = fixtures.next().unwrap();
        assert_eq!(stored("pending", &asked.id), pending);
        let read = registry.approval("G", &asked.id, 0.0).unwrap().unwrap();
        assert_eq!(serde_json::to_string(read.request()).unwrap(), pending);

        let answers = serde_json::from_str(
            r#"{"zone":"data:;base64,YQ==","layout":{"wide":true,"scale":2.0}}"#,
        )
        .unwrap();
        registry
            .decide_approval(
                "G",
                &asked.id,
                &Ruling::approve("ana", 1, NOW + 1.0, NOW + 60.0).answers(answers),
            )
            .unwrap();
        let decided = fixtures.next().unwrap();
        assert_eq!(stored("decided", &asked.id), decided);
        let Some(ApprovalStatus::Decided(read)) = registry.approval("G", &asked.id, 0.0).unwrap()
        else {
            panic!("the stored decision is readable");
        };
        assert_eq!(serde_json::to_string(&read).unwrap(), decided);
    }

    #[test]
    fn approval_json_compatibility_refuses_non_schema_form() {
        let pending = include_str!("fixtures/approval_records.jsonl")
            .lines()
            .next()
            .unwrap();
        let mut record: serde_json::Value = serde_json::from_str(pending).unwrap();
        for invalid in [
            serde_json::json!([]),
            serde_json::json!(17),
            serde_json::json!("wrong shape"),
        ] {
            record["form"] = invalid;
            let error = serde_json::from_value::<ApprovalRequest>(record.clone()).unwrap_err();
            assert!(
                error.to_string().contains("a schema is a map or a boolean"),
                "{error}"
            );
        }
    }

    #[test]
    fn a_reordered_form_matches_the_original_request() {
        let original = serde_json::from_str(
            r#"{"type":"object","properties":{"zone":{"type":"string","title":"Zone"}}}"#,
        )
        .unwrap();
        let reordered = serde_json::from_str(
            r#"{"properties":{"zone":{"title":"Zone","type":"string"}},"type":"object"}"#,
        )
        .unwrap();
        let asked = request("form-retry", QUESTION_KIND, "Display settings");
        assert_eq!(asked.clone().form(original), asked.form(reordered));
    }

    #[test]
    fn approval_json_compatibility_on_file() {
        let dir = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(dir.path());
        approval_json_compatibility(&registry, |state, id| {
            fs::read_to_string(
                registry
                    .approvals_dir(state, "G")
                    .join(format!("{id}.json")),
            )
            .unwrap()
        });
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn approval_json_compatibility_on_sqlite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("registry.db");
        let open = || super::super::sql::SqlRegistry::open(&format!("sqlite:{}", path.display()));
        let (registry, another) = (open().unwrap(), open().unwrap());
        // Its columns give back the record another reader writes as the file Registry does.
        approval_json_compatibility(&registry, |state, id| {
            let found = another.approval("G", id, 0.0).unwrap().unwrap();
            match (state, &found) {
                ("pending", ApprovalStatus::Pending(request)) => serde_json::to_string(request),
                ("decided", ApprovalStatus::Decided(approval)) => serde_json::to_string(approval),
                _ => panic!("{id} is not {state}"),
            }
            .unwrap()
        });
    }

    fn one_incident_files_one_request_on_concurrent_stations(store: &dyn Store) {
        let first = store.handle();
        let second = store.handle();
        let start = std::sync::Barrier::new(2);
        let result = std::thread::scope(|threads| {
            let push = threads.spawn(|| {
                let ask = request("first", "push", "main");
                start.wait();
                first.file_approval(&ask, true).unwrap()
            });
            let merge = threads.spawn(|| {
                let ask = request("later", "merge", "PR 7");
                start.wait();
                second.file_approval(&ask, true).unwrap()
            });
            [push.join().unwrap(), merge.join().unwrap()]
        });
        assert_eq!(result.iter().filter(|(_, filed)| *filed).count(), 1);
        assert_eq!(result[0].0.request().id, result[1].0.request().id);
        assert_eq!(
            decision_pause(first.as_ref(), "G", "mission-1", NOW).unwrap(),
            Some(format!(
                "paused: decision {} is open",
                result[0].0.request().id
            ))
        );
        assert!(
            decision_pause(first.as_ref(), "G", "mission-1", NOW + HOUR.as_secs_f64())
                .unwrap()
                .is_none()
        );
    }

    fn an_expired_request_lists_as_expired_and_not_pending(store: &dyn Store) {
        let registry = store.handle();
        let first = request("first", "push", "origin:refs/heads/main").expiring(NOW, HOUR);
        let second = request("second", "merge", "PR 7").expiring(NOW + 10.0, HOUR);
        let live = request("live", "merge", "PR 8").expiring(NOW + 7200.0, HOUR);
        for asked in [&first, &second, &live] {
            registry.request_approval(asked).unwrap();
        }
        let later = NOW + 7200.0;
        assert_eq!(
            registry.pending_approvals("G", later).unwrap(),
            vec![live.clone()]
        );
        let expired = registry.expired_approvals("G", 0.0, later).unwrap();
        assert_eq!(
            expired
                .iter()
                .map(|approval| (approval.request.id.as_str(), approval.decision))
                .collect::<Vec<_>>(),
            [
                (second.id.as_str(), Decision::Expired),
                (first.id.as_str(), Decision::Expired),
            ],
            "the newest first"
        );
        assert_eq!(expired[0].signer, EXPIRY_SIGNER);
        let since = registry
            .expired_approvals("G", first.expires_at + 1.0, later)
            .unwrap();
        assert_eq!(since.len(), 1);
        assert_eq!(since[0].request.id, second.id);
        assert!(
            registry
                .expired_approvals("L", 0.0, later)
                .unwrap()
                .is_empty()
        );

        // One a person refused is decided, not expired, and a sweep finds an expiry it has not
        // yet recorded.
        let refused = request("refused", "merge", "PR 9").expiring(later, HOUR);
        registry.request_approval(&refused).unwrap();
        registry
            .decide_approval("G", &refused.id, &Ruling::reject("p", 1, later + 1.0, None))
            .unwrap();
        let swept = registry
            .expired_approvals("G", 0.0, later + 2.0 * 3600.0)
            .unwrap();
        assert_eq!(swept[0].request.id, live.id, "{swept:?}");
        assert!(
            swept.iter().all(|a| a.request.id != refused.id),
            "{swept:?}"
        );
    }

    fn a_rearmed_request_is_pending_and_decidable(store: &dyn Store) {
        let registry = store.handle();
        let asked = request("rearm", "push", "origin:refs/heads/main").expiring(NOW, HOUR);
        registry.request_approval(&asked).unwrap();
        let later = NOW + 7200.0;
        assert!(registry.pending_approvals("G", later).unwrap().is_empty());
        assert_eq!(
            registry
                .decide_approval(
                    "G",
                    &asked.id,
                    &Ruling::approve("p", 1, later, later + 60.0)
                )
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists,
            "an expired request cannot be decided"
        );

        let rearming = Rearming::new("person-m", later, Some("back from leave".to_owned()));
        let reopened = registry
            .rearm_approval("G", &asked.id, &rearming, later + 3600.0)
            .unwrap();
        assert_eq!(reopened.id, asked.id);
        assert_eq!(reopened.requested_at, asked.requested_at);
        assert_eq!(reopened.expires_at, later + 3600.0);
        assert_eq!(reopened.rearmed.as_ref(), Some(&rearming));

        assert_eq!(
            registry.pending_approvals("G", later).unwrap(),
            vec![reopened.clone()]
        );
        assert!(
            registry
                .expired_approvals("G", 0.0, later)
                .unwrap()
                .is_empty()
        );
        let statuses = registry.mission_approvals("G", "mission-1", later).unwrap();
        assert!(matches!(statuses.as_slice(), [ApprovalStatus::Pending(_)]));

        registry
            .mark_rearming_told("G", &asked.id, later + 1.0)
            .unwrap();
        let told = registry.pending_approvals("G", later).unwrap();
        assert_eq!(told[0].rearmed.as_ref().unwrap().told_at, Some(later + 1.0));
        registry
            .mark_rearming_told("G", &asked.id, later + 2.0)
            .unwrap();
        assert_eq!(
            registry.pending_approvals("G", later).unwrap()[0]
                .rearmed
                .as_ref()
                .unwrap()
                .told_at,
            Some(later + 1.0),
            "the first time stands"
        );

        let decided = registry
            .decide_approval(
                "G",
                &asked.id,
                &Ruling::approve("signer", 1, later + 3.0, later + 60.0),
            )
            .unwrap();
        assert_eq!(decided.decision, Decision::Approved);
        assert_eq!(decided.notified_at, None, "the Agent is told again");
        assert!(decided.is_live(later + 4.0));
        assert_eq!(decided.request.rearmed.unwrap().by, "person-m");

        // Left undecided again, it expires again and may be re-armed again.
        let twice = request("twice", "merge", "PR 1").expiring(NOW, HOUR);
        registry.request_approval(&twice).unwrap();
        registry
            .rearm_approval(
                "G",
                &twice.id,
                &Rearming::new("p", later, None),
                later + 10.0,
            )
            .unwrap();
        let swept = registry.expired_approvals("G", 0.0, later + 20.0).unwrap();
        assert_eq!(swept[0].request.id, twice.id);
        assert_eq!(swept[0].at, later + 10.0);
        registry
            .rearm_approval(
                "G",
                &twice.id,
                &Rearming::new("p", later + 20.0, None),
                later + 30.0,
            )
            .unwrap();
    }

    fn only_an_expired_undecided_request_is_rearmed(store: &dyn Store) {
        let registry = store.handle();
        let at = NOW + 7200.0;
        let rearming = Rearming::new("p", at, None);
        let rearm = |id: &str| registry.rearm_approval("G", id, &rearming, at + 60.0);
        assert_eq!(
            rearm("green-ink-none").unwrap_err().kind(),
            io::ErrorKind::NotFound
        );

        let waiting = request("waiting", "push", "origin:refs/heads/main").expiring(at, HOUR);
        registry.request_approval(&waiting).unwrap();
        assert_eq!(
            rearm(&waiting.id).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );

        let approved = request("approved", "merge", "PR 2").expiring(at - 10.0, HOUR);
        registry.request_approval(&approved).unwrap();
        registry
            .decide_approval("G", &approved.id, &Ruling::approve("p", 1, at, at + 60.0))
            .unwrap();
        assert_eq!(
            rearm(&approved.id).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );

        // A rejection stands until a person reopens it, as the same request.
        let refused = request("refused", "merge", "PR 4").expiring(at - 10.0, HOUR);
        registry.request_approval(&refused).unwrap();
        registry
            .decide_approval("G", &refused.id, &Ruling::reject("p", 1, at, None))
            .unwrap();
        let reopened = rearm(&refused.id).unwrap();
        assert_eq!(reopened.id, refused.id);
        assert!(matches!(
            registry.approval("G", &refused.id, at).unwrap(),
            Some(ApprovalStatus::Pending(_))
        ));

        let lapsed = request("lapsed", "merge", "PR 3").expiring(NOW, HOUR);
        registry.request_approval(&lapsed).unwrap();
        for (bad, expires) in [
            (Rearming::new("p", at, None), at),
            (Rearming::new(" ", at, None), at + 60.0),
            (Rearming::new("p", 0.0, None), 60.0),
            (Rearming::new("p", at, Some(" ".to_owned())), at + 60.0),
        ] {
            assert_eq!(
                registry
                    .rearm_approval("G", &lapsed.id, &bad, expires)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidInput,
                "{bad:?}"
            );
        }
        assert_eq!(
            registry
                .mark_rearming_told("G", "green-ink-none", at)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
    }

    fn an_unreadable_approval_is_named_and_the_rest_are_read(store: &dyn Store) {
        let registry = store.handle();
        let mut id = std::collections::BTreeMap::new();
        for name in ["good", "decided", "bad-pending", "bad-decided"] {
            let asked = request(name, "release", name).expiring(NOW, HOUR);
            registry.request_approval(&asked).unwrap();
            id.insert(name, asked.id);
        }
        for name in ["decided", "bad-decided"] {
            registry
                .decide_approval("G", &id[name], &Ruling::reject("p", 1, NOW + 1.0, None))
                .unwrap();
        }
        // A record with a value in it that no notice may repeat.
        let planted = r#"{"secret":"hunter2"}"#;
        registry.corrupt_approval("pending", "G", &id["bad-pending"], planted);
        registry.corrupt_approval("decided", "G", &id["bad-decided"], planted);
        let sorted = |mut keys: Vec<String>| {
            keys.sort();
            keys
        };
        let both_bad = sorted(vec![id["bad-pending"].clone(), id["bad-decided"].clone()]);

        let history = registry
            .mission_approvals_reading("G", "mission-1", NOW)
            .unwrap();
        let mut read: Vec<_> = history
            .rows
            .iter()
            .map(|status| status.request().id.clone())
            .collect();
        read.sort();
        assert_eq!(
            read,
            sorted(vec![id["good"].clone(), id["decided"].clone()])
        );
        assert_eq!(sorted(history.unreadable.clone()), both_bad);
        let notice = history.notice().unwrap();
        assert!(notice.starts_with("2 records unreadable: "), "{notice}");
        assert!(!notice.contains("hunter2"), "{notice}");

        // A decision on the Mission's approvals refuses rather than pass over a record.
        let error = registry
            .mission_approvals("G", "mission-1", NOW)
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(
            error.to_string().contains("2 records unreadable"),
            "{error}"
        );
        assert!(!error.to_string().contains("hunter2"), "{error}");

        let pending = registry.pending_approvals_reading("G", NOW).unwrap();
        assert_eq!(pending.rows.len(), 1);
        assert_eq!(pending.rows[0].id, id["good"]);
        assert_eq!(pending.unreadable, vec![id["bad-pending"].clone()]);
        assert_eq!(registry.pending_approvals("G", NOW).unwrap().len(), 1);

        let rejected = registry.rejected_approvals_reading("G", 0.0).unwrap();
        assert_eq!(rejected.rows.len(), 1);
        assert_eq!(rejected.rows[0].request.id, id["decided"]);
        assert_eq!(rejected.unreadable, vec![id["bad-decided"].clone()]);

        let lapsed = registry
            .expired_approvals_reading("G", 0.0, NOW + 2.0 * 3600.0)
            .unwrap();
        // A database tells what was decided without reading the rest, and this one was rejected.
        let named = if registry.stores_indented_json() {
            vec![id["bad-decided"].clone()]
        } else {
            Vec::new()
        };
        assert_eq!(lapsed.unreadable, named);
        assert_eq!(lapsed.rows.len(), 1);
        assert_eq!(lapsed.rows[0].request.id, id["good"]);
    }

    /// The stored text of `value` as a build before 2026-11-13 wrote it: the Run that asked was a
    /// `session`.
    fn as_first_written(value: &impl Serialize) -> String {
        let text = serde_json::to_string(value).unwrap();
        let earlier = text.replacen("\"run\":", "\"session\":", 1);
        assert_ne!(earlier, text, "the record names its Run: {text}");
        earlier
    }

    fn ids(statuses: &[ApprovalStatus]) -> Vec<String> {
        let mut ids: Vec<String> = statuses
            .iter()
            .map(|status| status.request().id.clone())
            .collect();
        ids.sort();
        ids
    }

    fn a_record_in_an_earlier_shape_reads_after_migration(store: &dyn Store) {
        let registry = store.handle();
        let waiting = request("early-pending", "release", "tag v1");
        let decided = request("early-decided", "release", "tag v2");
        let current = request("current", "release", "tag v3");
        for asked in [&waiting, &decided, &current] {
            registry.request_approval(asked).unwrap();
        }
        let rejected = registry
            .decide_approval("G", &decided.id, &Ruling::reject("p", 1, NOW + 1.0, None))
            .unwrap();
        // The records as the first builds wrote them, put in as raw stored text.
        registry.corrupt_approval("pending", "G", &waiting.id, &as_first_written(&waiting));
        registry.corrupt_approval("decided", "G", &decided.id, &as_first_written(&rejected));
        let before = registry
            .mission_approvals_reading("G", "mission-1", NOW)
            .unwrap();
        let mut named = before.unreadable.clone();
        named.sort();
        let mut both = vec![waiting.id.clone(), decided.id.clone()];
        both.sort();
        assert_eq!(named, both, "the earlier shape does not read as it is");

        let migration = registry.migrate_approvals().unwrap();
        assert_eq!(migration.rewritten, 2, "{migration:?}");
        assert!(migration.unreadable.is_empty(), "{migration:?}");

        let after = registry
            .mission_approvals_reading("G", "mission-1", NOW)
            .unwrap();
        assert_eq!(after.notice(), None);
        let mut all = vec![waiting.id.clone(), decided.id.clone(), current.id.clone()];
        all.sort();
        assert_eq!(ids(&after.rows), all);
        assert_eq!(
            registry.approval("G", &waiting.id, NOW).unwrap(),
            Some(ApprovalStatus::Pending(waiting.clone())),
            "the request is as it was asked"
        );
        assert_eq!(
            registry.approval("G", &decided.id, NOW).unwrap(),
            Some(ApprovalStatus::Decided(rejected)),
            "the decision is as it was made"
        );
        assert_eq!(
            registry.check_approvals().unwrap(),
            ApprovalMigration::default()
        );

        // Run again: every record reads, so none is touched.
        assert_eq!(
            registry.migrate_approvals().unwrap(),
            ApprovalMigration::default()
        );
    }

    fn a_history_with_one_unreadable_record_lists_the_rest_and_names_it(store: &dyn Store) {
        let registry = store.handle();
        let good = request("good", "release", "tag v1");
        let early = request("early", "release", "tag v2");
        let hopeless = request("hopeless", "release", "tag v3");
        for asked in [&good, &early, &hopeless] {
            registry.request_approval(asked).unwrap();
        }
        registry.corrupt_approval("pending", "G", &early.id, &as_first_written(&early));
        // An earlier shape that also holds a field no build wrote, with a value no notice may
        // repeat: renaming its Run does not make it a record.
        let planted = as_first_written(&hopeless).replacen('{', "{\"secret\":\"hunter2\",", 1);
        registry.corrupt_approval("pending", "G", &hopeless.id, &planted);

        let migration = registry.migrate_approvals().unwrap();
        assert_eq!(migration.rewritten, 1, "{migration:?}");
        assert_eq!(migration.unreadable, vec![hopeless.id.clone()]);

        let history = registry
            .mission_approvals_reading("G", "mission-1", NOW)
            .unwrap();
        let mut rest = vec![good.id.clone(), early.id.clone()];
        rest.sort();
        assert_eq!(ids(&history.rows), rest, "the history lists the rest");
        assert_eq!(history.unreadable, vec![hopeless.id.clone()]);
        let notice = history.notice().unwrap();
        assert_eq!(notice, format!("1 record unreadable: {}", hopeless.id));
        assert!(!notice.contains("hunter2"), "{notice}");
        assert_eq!(
            registry.check_approvals().unwrap().unreadable,
            vec![hopeless.id.clone()]
        );
        let pending = registry.pending_approvals_reading("G", NOW).unwrap();
        assert_eq!(pending.rows.len(), 2);
        assert_eq!(pending.unreadable, vec![hopeless.id.clone()]);
        // The record stays as it was written, so a person can still find what it said.
        assert_eq!(
            registry.migrate_approvals().unwrap().unreadable,
            vec![hopeless.id]
        );
    }

    #[test]
    fn a_registry_opened_by_location_migrates_the_approvals_an_earlier_build_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let asked = request("by-location", "release", "tag v1");
        let file = FileRegistry::open(dir.path());
        file.request_approval(&asked).unwrap();
        file.corrupt_approval("pending", "G", &asked.id, &as_first_written(&asked));
        assert_eq!(file.check_approvals().unwrap().rewritten, 1);
        let opened =
            crate::directorates::registry::backend::open(dir.path().to_str().unwrap()).unwrap();
        assert_eq!(
            opened.check_approvals().unwrap(),
            ApprovalMigration::default()
        );
        assert_eq!(
            opened.approval("G", &asked.id, NOW).unwrap(),
            Some(ApprovalStatus::Pending(asked))
        );
    }

    fn requests_are_listed_by_the_kind_of_step(store: &dyn Store) {
        let registry = store.handle();
        let waiting = request("listed-a", "release", "tag v1").expiring(NOW, HOUR);
        let decided = request("listed-b", "release", "tag v2").expiring(NOW, HOUR);
        let other = request("listed-c", "merge", "PR 1").expiring(NOW, HOUR);
        for asked in [&waiting, &decided, &other] {
            registry.request_approval(asked).unwrap();
        }
        registry
            .decide_approval("G", &decided.id, &Ruling::reject("p", 1, NOW + 1.0, None))
            .unwrap();
        let mut found: Vec<(String, String)> = registry
            .step_requests("G", "release")
            .unwrap()
            .iter()
            .map(|status| (status.request().id.clone(), status.name()))
            .collect();
        found.sort();
        let mut expected = vec![
            (waiting.id.clone(), "pending".to_owned()),
            (decided.id.clone(), "rejected".to_owned()),
        ];
        expected.sort();
        assert_eq!(found, expected);
    }

    fn a_request_is_sent_back_talked_over_and_asked_again(store: &dyn Store) {
        let registry = store.handle();
        let asked = request("rework", "merge", "PR 42");
        registry.request_approval(&asked).unwrap();
        let again = |at: f64| {
            Amendment::Revise(Revising::new(
                RunId::try_new("provider-id-2").unwrap(),
                "Split as asked",
                "PR 43",
                Vec::new(),
                at,
                at + 3600.0,
            ))
        };
        // Nothing to ask again until a person sent it back.
        let early = registry
            .amend_approval("G", &asked.id, &again(NOW + 5.0), NOW + 5.0)
            .unwrap_err();
        assert_eq!(early.kind(), io::ErrorKind::InvalidInput);

        let sent = registry
            .amend_approval(
                "G",
                &asked.id,
                &Amendment::Rework {
                    by: "ana".into(),
                    revision: 1,
                    note: "split the pull request".into(),
                    at: NOW + 10.0,
                },
                NOW + 10.0,
            )
            .unwrap();
        assert_eq!(sent.awaiting, Awaiting::Agent);
        assert_eq!((sent.revision, sent.thread.len()), (1, 1));
        assert_eq!(sent.thread[0].kind, ThreadKind::Rework);
        assert_eq!(sent.thread[0].told_at, None);

        let told = registry
            .amend_approval(
                "G",
                &asked.id,
                &Amendment::Told { at: NOW + 11.0 },
                NOW + 11.0,
            )
            .unwrap();
        assert_eq!(told.thread[0].told_at, Some(NOW + 11.0));

        let replied = registry
            .amend_approval(
                "G",
                &asked.id,
                &Amendment::Reply {
                    by: "007".into(),
                    text: "which part first?".into(),
                    at: NOW + 20.0,
                },
                NOW + 20.0,
            )
            .unwrap();
        assert_eq!(replied.awaiting, Awaiting::Person);
        let said = registry
            .amend_approval(
                "G",
                &asked.id,
                &Amendment::Say {
                    by: "ana".into(),
                    revision: 1,
                    text: "the docs".into(),
                    at: NOW + 25.0,
                },
                NOW + 25.0,
            )
            .unwrap();
        assert_eq!(said.awaiting, Awaiting::Agent);

        let revised = registry
            .amend_approval("G", &asked.id, &again(NOW + 30.0), NOW + 30.0)
            .unwrap();
        assert_eq!(revised.id, asked.id);
        assert_eq!(revised.revision, 2);
        assert_eq!(revised.awaiting, Awaiting::Person);
        assert_eq!(revised.scope.target, "PR 43");
        assert_eq!(revised.reason, "Split as asked");
        assert_eq!(revised.expires_at, NOW + 30.0 + 3600.0);
        assert_eq!(revised.thread.len(), 3);
        assert_eq!(revised.earlier.len(), 1);
        assert_eq!(revised.earlier[0].revision, 1);
        assert_eq!(revised.earlier[0].target, "PR 42");
        assert_eq!(revised.earlier[0].reason, "the release is ready");
        let waiting = registry.pending_approvals("G", NOW + 31.0).unwrap();
        assert_eq!(waiting, std::slice::from_ref(&revised));

        // An approval after the thread signs the latest revision only.
        let decided = registry
            .decide_approval(
                "G",
                &asked.id,
                &Ruling::approve("ana", 2, NOW + 40.0, NOW + 400.0),
            )
            .unwrap();
        assert_eq!(decided.request.revision, 2);
        assert_eq!(decided.request.scope.target, "PR 43");
        let found = registry
            .live_approval(
                "G",
                "mission-1",
                &ActionScope::try_new("merge", "PR 42").unwrap(),
                NOW + 41.0,
            )
            .unwrap();
        assert!(found.is_none(), "revision 1's step is not covered");
        assert!(
            registry
                .live_approval("G", "mission-1", &decided.request.scope, NOW + 41.0)
                .unwrap()
                .is_some()
        );
        let late = registry
            .amend_approval(
                "G",
                &asked.id,
                &Amendment::Say {
                    by: "ana".into(),
                    revision: 1,
                    text: "too late".into(),
                    at: NOW + 50.0,
                },
                NOW + 50.0,
            )
            .unwrap_err();
        assert_eq!(late.kind(), io::ErrorKind::AlreadyExists);
        let unknown = registry
            .amend_approval("G", "green-ink-none", &Amendment::Told { at: NOW }, NOW)
            .unwrap_err();
        assert_eq!(unknown.kind(), io::ErrorKind::NotFound);

        // A thread has a bound, named by its setting.
        let chatty = request("chatty", "merge", "PR 44");
        registry.request_approval(&chatty).unwrap();
        let most = ApprovalLimits::default().thread_bytes.or_max();
        let refused = registry
            .amend_approval(
                "G",
                &chatty.id,
                &Amendment::Say {
                    by: "ana".into(),
                    revision: 1,
                    text: "w".repeat(most + 1),
                    at: NOW + 60.0,
                },
                NOW + 60.0,
            )
            .unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
        assert!(refused.to_string().contains("thread_bytes"), "{refused}");
        let fits = Amendment::Say {
            by: "ana".into(),
            revision: 1,
            text: "w".repeat(most),
            at: NOW + 61.0,
        };
        registry
            .amend_approval("G", &chatty.id, &fits, NOW + 61.0)
            .unwrap();
        assert!(
            registry
                .amend_approval("G", &chatty.id, &fits, NOW + 62.0)
                .is_err()
        );
    }

    fn a_request_with_links_round_trips(store: &dyn Store) {
        let registry = store.handle();
        let links = vec![
            ApprovalLink::new("PR 42", "https://github.com/o/n/pull/42"),
            ApprovalLink::new("Build", "https://ci.example/build/7?step=2#log"),
        ];
        let asked = request("linked", "merge", "PR 42")
            .links(links.clone())
            .expiring(NOW, HOUR);
        registry.request_approval(&asked).unwrap();
        assert_eq!(
            registry.pending_approvals("G", NOW).unwrap()[0].links,
            links
        );
        let decided = registry
            .decide_approval(
                "G",
                &asked.id,
                &Ruling::approve("p", 1, NOW + 1.0, NOW + 60.0),
            )
            .unwrap();
        assert_eq!(decided.request.links, links);

        // The largest request the default limits let through still fits its record.
        let limits = ApprovalLimits::default();
        let most = vec![
            ApprovalLink::new(
                "l".repeat(limits.link_label_bytes.or_max()),
                format!(
                    "https://h/{}",
                    "u".repeat(limits.link_url_bytes.or_max() - 10)
                ),
            );
            limits.links.or_max()
        ];
        let full = ApprovalRequest::try_new(
            "G",
            MissionId::try_new("mission-1").unwrap(),
            RunId::try_new("provider-id-1").unwrap(),
            "007",
            ActionScope::try_new("merge", "PR 43").unwrap(),
            "r".repeat(limits.reason_bytes.or_max()),
            "full",
            &limits,
        )
        .unwrap()
        .links(most)
        .expiring(NOW, HOUR);
        registry.request_approval(&full).unwrap();
        registry
            .decide_approval(
                "G",
                &full.id,
                &Ruling::approve("p", 1, NOW + 1.0, NOW + 60.0)
                    .note("n".repeat(limits.note_bytes.or_max())),
            )
            .unwrap();
    }

    #[test]
    fn links_are_checked() {
        let limits = ApprovalLimits::default();
        let with = |link: ApprovalLink| {
            request("link", "merge", "PR 1")
                .links(vec![link])
                .expiring(NOW, HOUR)
                .validate(&limits)
        };
        for url in [
            "https://a.example",
            "https://a.example/x?y=1#z",
            "https://a.example:8443/x",
        ] {
            assert!(with(ApprovalLink::new("ok", url)).is_ok(), "{url}");
        }
        for url in [
            "http://a.example/x",
            "HTTPS://a.example/x",
            "ftp://a.example/x",
            "javascript:alert(1)",
            "https://",
            "https:///x",
            "https://user:pw@a.example/x",
            "https://a.example@evil.example/x",
            "https://a.example\\@evil.example/x",
            "https://a.example/x y",
            "https://a.example/\nx",
            "/relative",
            "",
        ] {
            assert_eq!(
                with(ApprovalLink::new("bad", url)).unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{url}"
            );
        }
        for label in ["", " ", "a\nb"] {
            assert!(with(ApprovalLink::new(label, "https://a.example")).is_err());
        }
        let too_many = vec![ApprovalLink::new("l", "https://a.example"); 9];
        assert!(
            request("many", "merge", "PR 1")
                .links(too_many)
                .expiring(NOW, HOUR)
                .validate(&limits)
                .is_err()
        );
    }

    fn an_unused_approval_is_listed_until_a_step_takes_it_up_or_it_lapses(store: &dyn Store) {
        let registry = store.handle();
        let mut ids = std::collections::BTreeMap::new();
        for (key, target) in [
            ("unused-a", "tag a"),
            ("unused-b", "tag b"),
            ("unused-c", "tag c"),
            ("unused-d", "tag d"),
            ("unused-e", "tag e"),
        ] {
            let asked = request(key, "release", target);
            registry.request_approval(&asked).unwrap();
            ids.insert(key, asked.id);
        }
        let id = |key: &str| ids[key].clone();
        // Not decided yet: not listed.
        assert!(
            registry
                .unused_approvals("G", NOW + 1.0)
                .unwrap()
                .is_empty()
        );
        registry
            .decide_approval(
                "G",
                &id("unused-a"),
                &Ruling::approve("m", 1, NOW + 5.0, NOW + 600.0),
            )
            .unwrap();
        registry
            .decide_approval(
                "G",
                &id("unused-b"),
                &Ruling::approve("m", 1, NOW + 3.0, NOW + 600.0),
            )
            .unwrap();
        registry
            .decide_approval(
                "G",
                &id("unused-c"),
                &Ruling::approve("m", 1, NOW + 4.0, NOW + 600.0),
            )
            .unwrap();
        registry
            .decide_approval(
                "G",
                &id("unused-d"),
                &Ruling::approve("m", 1, NOW + 4.5, NOW + 20.0),
            )
            .unwrap();
        registry
            .decide_approval(
                "G",
                &id("unused-e"),
                &Ruling::approve("m", 1, NOW + 6.0, NOW + 600.0),
            )
            .unwrap();
        // One a step took up, one that lapsed and one a person revoked are not listed; the rest
        // come oldest decision first.
        assert!(
            registry
                .spend_approval("G", &id("unused-c"), NOW + 7.0)
                .unwrap()
        );
        registry
            .revoke_approval("G", &id("unused-e"), &Revocation::new("m", NOW + 8.0, None))
            .unwrap();
        let listed: Vec<String> = registry
            .unused_approvals("G", NOW + 30.0)
            .unwrap()
            .into_iter()
            .map(|approval| approval.request.id)
            .collect();
        assert_eq!(listed, vec![id("unused-b"), id("unused-a")]);
        assert!(
            registry
                .unused_approvals("other", NOW + 30.0)
                .unwrap()
                .is_empty(),
            "another Operation's approvals are not listed"
        );
    }

    fn a_revocation_keeps_its_note(store: &dyn Store) {
        let registry = store.handle();
        let asked = request("revoked", "push", "origin:refs/heads/main").expiring(NOW, HOUR);
        registry.request_approval(&asked).unwrap();
        registry
            .decide_approval(
                "G",
                &asked.id,
                &Ruling::approve("p", 1, NOW + 1.0, NOW + 60.0),
            )
            .unwrap();
        let first = Revocation::new("person-q", NOW + 2.0, Some("wrong branch".to_owned()));
        let revoked = registry.revoke_approval("G", &asked.id, &first).unwrap();
        assert_eq!(revoked.revoked.as_ref(), Some(&first));
        let again = registry
            .revoke_approval("G", &asked.id, &Revocation::new("other", NOW + 3.0, None))
            .unwrap();
        assert_eq!(again.revoked.as_ref(), Some(&first), "the first one stands");
        let bad = Revocation::new("p", NOW, Some("x".repeat(100_000)));
        assert_eq!(
            registry
                .revoke_approval("G", &asked.id, &bad)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
    }

    fn request(key: &str, kind: &str, target: &str) -> ApprovalRequest {
        ApprovalRequest::try_new(
            "G",
            MissionId::try_new("mission-1").unwrap(),
            RunId::try_new("provider-id-1").unwrap(),
            "007",
            ActionScope::try_new(kind, target).unwrap(),
            "the release is ready",
            key,
            &ApprovalLimits::default(),
        )
        .unwrap()
        .expiring(NOW, HOUR)
    }

    fn an_approval_is_spent_once_and_only_while_live(store: &dyn Store) {
        let registry = store.handle();
        let asked = request("release-1", "release", "tag v1");
        registry.request_approval(&asked).unwrap();
        assert!(
            registry.spend_approval("G", &asked.id, NOW).is_err(),
            "an undecided request cannot be spent"
        );
        registry
            .decide_approval("G", &asked.id, &Ruling::approve("m", 1, NOW, NOW + 60.0))
            .unwrap();
        assert!(
            !registry.spend_approval("G", &asked.id, NOW + 61.0).unwrap(),
            "expired"
        );
        assert!(registry.spend_approval("G", &asked.id, NOW + 1.0).unwrap());
        assert!(
            !registry.spend_approval("G", &asked.id, NOW + 2.0).unwrap(),
            "the second Station to spend it loses"
        );
        // Another handle on the same Registry, as after a restart, sees the use.
        let reopened = store.handle();
        let Some(ApprovalStatus::Decided(approval)) =
            reopened.approval("G", &asked.id, NOW + 3.0).unwrap()
        else {
            panic!("the request is decided");
        };
        assert_eq!(approval.spent_at, Some(NOW + 1.0));
        assert!(!reopened.spend_approval("G", &asked.id, NOW + 3.0).unwrap());
    }

    fn stations_spending_one_approval_at_once_have_one_winner(store: &dyn Store) {
        let registry = store.handle();
        let asked = request("release-2", "release", "tag v2");
        registry.request_approval(&asked).unwrap();
        registry
            .decide_approval("G", &asked.id, &Ruling::approve("m", 1, NOW, NOW + 60.0))
            .unwrap();
        let spenders = (0..4)
            .map(|_| {
                let station = store.handle();
                let id = asked.id.clone();
                std::thread::spawn(move || station.spend_approval("G", &id, NOW + 1.0).unwrap())
            })
            .collect::<Vec<_>>();
        let won = spenders
            .into_iter()
            .map(|spender| spender.join().unwrap())
            .filter(|won| *won)
            .count();
        assert_eq!(won, 1);
    }

    fn a_request_is_approved_and_then_found_by_its_scope(store: &dyn Store) {
        let registry = store.handle();
        let asked = request("push-1", "push", "origin:refs/heads/main");
        let status = registry.request_approval(&asked).unwrap();
        assert_eq!(status, ApprovalStatus::Pending(asked.clone()));
        assert_eq!(
            registry.request_approval(&asked).unwrap().name(),
            "pending",
            "asking again finds the same request"
        );
        assert_eq!(
            registry.pending_approvals("G", NOW).unwrap(),
            std::slice::from_ref(&asked)
        );
        let scope = asked.scope.clone();
        assert!(
            registry
                .live_approval("G", "mission-1", &scope, NOW)
                .unwrap()
                .is_none()
        );

        let approved = registry
            .decide_approval(
                "G",
                &asked.id,
                &Ruling::approve("operator-m", 1, NOW + 1.0, NOW + 600.0),
            )
            .unwrap();
        assert_eq!(approved.signer, "operator-m");
        assert!(
            registry
                .pending_approvals("G", NOW + 2.0)
                .unwrap()
                .is_empty()
        );
        let live = registry
            .live_approval("G", "mission-1", &scope, NOW + 2.0)
            .unwrap()
            .expect("the approval covers its scope");
        assert_eq!(live.request.id, asked.id);
        let other = ActionScope::try_new("push", "origin:refs/heads/develop").unwrap();
        assert!(
            registry
                .live_approval("G", "mission-1", &other, NOW + 2.0)
                .unwrap()
                .is_none()
        );
        assert!(
            registry
                .live_approval("L", "mission-1", &scope, NOW + 2.0)
                .unwrap()
                .is_none()
        );

        // The same decision again is harmless; the other one is refused.
        registry
            .decide_approval(
                "G",
                &asked.id,
                &Ruling::approve("operator-m", 1, NOW + 3.0, NOW + 600.0),
            )
            .unwrap();
        let refused = registry
            .decide_approval(
                "G",
                &asked.id,
                &Ruling::reject("operator-q", 1, NOW + 3.0, None),
            )
            .unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            registry.request_approval(&asked).unwrap().name(),
            "approved",
            "asking again after the decision returns it"
        );
    }

    fn expired_and_revoked_approvals_do_not_match(store: &dyn Store) {
        let registry = store.handle();
        let asked = request("push-2", "push", "main");
        registry.request_approval(&asked).unwrap();
        registry
            .decide_approval(
                "G",
                &asked.id,
                &Ruling::approve("operator-m", 1, NOW + 1.0, NOW + 60.0),
            )
            .unwrap();
        let scope = asked.scope.clone();
        assert!(
            registry
                .live_approval("G", "mission-1", &scope, NOW + 59.0)
                .unwrap()
                .is_some()
        );
        assert!(
            registry
                .live_approval("G", "mission-1", &scope, NOW + 60.0)
                .unwrap()
                .is_none(),
            "an approval past its expiry"
        );

        let again = request("push-3", "push", "main");
        registry.request_approval(&again).unwrap();
        registry
            .decide_approval(
                "G",
                &again.id,
                &Ruling::approve("operator-m", 1, NOW + 1.0, NOW + 600.0),
            )
            .unwrap();
        let after_first = NOW + 61.0;
        assert_eq!(
            registry
                .live_approval("G", "mission-1", &scope, after_first)
                .unwrap()
                .map(|approval| approval.request.id),
            Some(again.id.clone())
        );
        let revoked = registry
            .revoke_approval(
                "G",
                &again.id,
                &Revocation::new("operator-q", after_first, None),
            )
            .unwrap();
        assert_eq!(revoked.revoked.as_ref().unwrap().by, "operator-q");
        assert!(
            registry
                .live_approval("G", "mission-1", &scope, after_first + 1.0)
                .unwrap()
                .is_none()
        );
    }

    fn an_undecided_request_expires_as_refused(store: &dyn Store) {
        let registry = store.handle();
        let asked = request("delete-1", "delete", "origin:refs/heads/old");
        registry.request_approval(&asked).unwrap();
        let later = NOW + HOUR.as_secs_f64();
        assert!(registry.pending_approvals("G", later).unwrap().is_empty());
        let Some(ApprovalStatus::Decided(expired)) =
            registry.approval("G", &asked.id, later).unwrap()
        else {
            panic!("the request is decided by its expiry");
        };
        assert_eq!(
            (expired.decision, expired.signer.as_str()),
            (Decision::Expired, EXPIRY_SIGNER)
        );
        let late = registry
            .decide_approval(
                "G",
                &asked.id,
                &Ruling::approve("operator-m", 1, later + 1.0, later + 60.0),
            )
            .unwrap_err();
        assert_eq!(late.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            registry
                .mission_approvals("G", "mission-1", later)
                .unwrap()
                .len(),
            1
        );
        registry
            .mark_approval_notified("G", &asked.id, later)
            .unwrap();
        let Some(ApprovalStatus::Decided(told)) = registry.approval("G", &asked.id, later).unwrap()
        else {
            panic!("still decided");
        };
        assert_eq!(told.notified_at, Some(later));
    }

    fn two_options() -> Vec<ApprovalOption> {
        vec![
            ApprovalOption::new(
                "a",
                "Push main",
                "Push directly to **main**.",
                "origin:refs/heads/main",
            ),
            ApprovalOption::new(
                "b",
                "Push release",
                "Push to **release** instead.",
                "origin:refs/heads/release",
            ),
        ]
    }

    /// The audit entry of enacting `request` at its expiry.
    fn enacting(request: &ApprovalRequest) -> AuditRecord {
        AuditRecord::of_expiry(
            "approval.expired.enacted",
            "G",
            &request.id,
            request.expires_at,
            request.id.clone(),
            request.expires_at,
        )
    }

    fn a_request_with_a_persons_unanswered_words_is_not_enacted_at_its_expiry(store: &dyn Store) {
        let registry = store.handle();
        let later = NOW + HOUR.as_secs_f64();
        let file = |key: &str| {
            let asked = request(key, "push", "origin:refs/heads/main")
                .options(two_options())
                .recommending(Some("b".to_owned()), OnExpiry::EnactRecommendation);
            registry.request_approval(&asked).unwrap();
            asked
        };
        let amend = |id: &str, amendment: Amendment| {
            let now = NOW + 60.0;
            registry.amend_approval("G", id, &amendment, now).unwrap()
        };
        let say = |id: &str| {
            let said = Amendment::Say {
                by: "ana".to_owned(),
                revision: 1,
                text: "is b not the old branch?".to_owned(),
                at: NOW + 50.0,
            };
            amend(id, said)
        };
        let enact = |asked: &ApprovalRequest, at: f64| {
            registry.enact_expired_approval("G", &asked.id, at, at + 600.0, &enacting(asked))
        };
        let open = file("words-1");
        let said = say(&open.id);
        assert_eq!(said.unanswered_words().unwrap().by, "ana");
        let refused = enact(&open, later).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
        assert!(refused.to_string().contains("ana wrote"), "{refused}");
        let ruling = Ruling::approve(EXPIRY_SIGNER, 1, later, later + 9.0).option("b".to_owned());
        let settled = registry.settle_expired_approval("G", &open.id, &ruling, &enacting(&open));
        assert_eq!(settled.unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert!(registry.audit_records().unwrap().is_empty());

        // Re-armed, it waits for the person, and still says nothing for them at its next expiry.
        let again = Rearming::new("ana", later, None);
        let armed = registry
            .rearm_approval("G", &open.id, &again, later + 60.0)
            .unwrap();
        assert_eq!(armed.awaiting, Awaiting::Person);
        assert!(armed.expects_agent(), "the Agent may still answer");
        assert!(enact(&open, later + 61.0).is_err());

        // Answered, or asked again as the next revision, it is enacted as any other.
        let replied = file("words-2");
        say(&replied.id);
        let reply = Amendment::Reply {
            by: "007".to_owned(),
            text: "it is the new one".to_owned(),
            at: NOW + 60.0,
        };
        assert!(amend(&replied.id, reply).unanswered_words().is_none());
        assert!(enact(&replied, later).unwrap().enacted_on_expiry());
        let revised = file("words-3");
        say(&revised.id);
        let revising = Revising::new(
            revised.run.clone(),
            "asked better",
            revised.scope.target.clone(),
            Vec::new(),
            NOW + 60.0,
            later,
        )
        .options(two_options())
        .recommending(Some("b".to_owned()), OnExpiry::EnactRecommendation);
        assert!(
            amend(&revised.id, Amendment::Revise(revising))
                .unanswered_words()
                .is_none()
        );
        assert!(enact(&revised, later).unwrap().enacted_on_expiry());
    }

    fn the_expiry_rearms_only_what_expired(store: &dyn Store) {
        let registry = store.handle();
        let rejected = request("rearm-r", "delete", "origin:refs/heads/old");
        registry.request_approval(&rejected).unwrap();
        let no = Ruling::reject("ana", 1, NOW + 1.0, None);
        registry.decide_approval("G", &rejected.id, &no).unwrap();
        let by = |who: &str| {
            let rearming = Rearming::new(who, NOW + 2.0, None);
            registry.rearm_approval("G", &rejected.id, &rearming, NOW + 60.0)
        };
        let refused = by(EXPIRY_SIGNER).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
        assert!(by("ana").is_ok(), "a person takes back a rejection");
    }

    fn an_expired_request_with_park_is_parked_not_refused(store: &dyn Store) {
        let registry = store.handle();
        let parked = request("park-1", "delete", "origin:refs/heads/old");
        let asking_again = request("park-2", "delete", "origin:refs/heads/older")
            .options(two_options())
            .recommending(Some("a".to_owned()), OnExpiry::ReAsk);
        assert_eq!(parked.on_expiry, OnExpiry::Park, "park is the default");
        for asked in [&parked, &asking_again] {
            registry.request_approval(asked).unwrap();
        }
        let later = NOW + HOUR.as_secs_f64();
        let expired = |id: &str| match registry.approval("G", id, later).unwrap() {
            Some(ApprovalStatus::Decided(approval)) => approval,
            other => panic!("the request is decided by its expiry: {other:?}"),
        };
        let parked = expired(&parked.id);
        assert_eq!(parked.decision, Decision::Expired);
        assert!(parked.parked() && !parked.refused(), "{parked:?}");
        // A request that asked for another mode is not parked: the Station acts on its mode.
        let asking_again = expired(&asking_again.id);
        assert!(!asking_again.parked() && !asking_again.refused());
        // A person's refusal is the refusal.
        let rejected = request("park-3", "delete", "origin:refs/heads/oldest");
        registry.request_approval(&rejected).unwrap();
        let rejected = registry
            .decide_approval(
                "G",
                &rejected.id,
                &Ruling::reject("ana", 1, NOW + 1.0, None),
            )
            .unwrap();
        assert!(rejected.refused() && !rejected.parked());
        // Parked, it can be re-armed like any expired request.
        registry
            .rearm_approval(
                "G",
                &parked.request.id,
                &Rearming::new("ana", later + 1.0, None),
                later + 600.0,
            )
            .unwrap();
    }

    fn an_expired_referral_with_enact_recommendation_resolves_to_its_recommendation(
        store: &dyn Store,
    ) {
        let registry = store.handle();
        let asked = request("enact-1", "push", "origin:refs/heads/main")
            .options(two_options())
            .recommending(Some("b".to_owned()), OnExpiry::EnactRecommendation);
        let parking = request("enact-2", "push", "origin:refs/heads/main")
            .options(two_options())
            .recommending(Some("b".to_owned()), OnExpiry::Park);
        for filed in [&asked, &parking] {
            registry.request_approval(filed).unwrap();
        }
        // Still waiting: nothing to enact.
        assert_eq!(
            registry
                .enact_expired_approval("G", &asked.id, NOW + 1.0, NOW + 600.0, &enacting(&asked))
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        let later = NOW + HOUR.as_secs_f64();
        // A request that did not ask for it is not enacted.
        assert_eq!(
            registry
                .enact_expired_approval("G", &parking.id, later, later + 600.0, &enacting(&parking))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        let actions = |registry: &dyn TestRegistry| {
            let said = registry.audit_records().unwrap().into_iter();
            said.map(|entry| (entry.actor, entry.action))
                .collect::<Vec<_>>()
        };
        assert!(actions(registry.as_ref()).is_empty(), "nothing was enacted");
        // Nothing is enacted whose entry cannot be written.
        let mut bad = enacting(&asked);
        bad.actor = String::new();
        let refused = registry.enact_expired_approval("G", &asked.id, later, later + 600.0, &bad);
        assert!(refused.is_err());
        let enacted = registry
            .enact_expired_approval("G", &asked.id, later, later + 600.0, &enacting(&asked))
            .unwrap();
        let said = ("expiry".to_owned(), "approval.expired.enacted".to_owned());
        assert_eq!(actions(registry.as_ref()), std::slice::from_ref(&said));
        assert_eq!(enacted.decision, Decision::Approved);
        assert_eq!(enacted.option.as_deref(), Some("b"));
        assert_eq!(enacted.signer, EXPIRY_SIGNER, "never a person's signature");
        assert!(enacted.enacted_on_expiry() && !enacted.refused() && !enacted.parked());
        assert_eq!(enacted.request.scope.target, "origin:refs/heads/release");
        assert_eq!(enacted.notified_at, None, "the Agent is still to be told");
        let covers = ActionScope::try_new("push", "origin:refs/heads/release").unwrap();
        assert_eq!(
            registry
                .live_approval("G", "mission-1", &covers, later + 1.0)
                .unwrap()
                .map(|approval| approval.request.id),
            Some(asked.id.clone())
        );
        // Enacting again returns the record, and a person cannot decide it afterwards.
        assert_eq!(
            registry
                .enact_expired_approval(
                    "G",
                    &asked.id,
                    later + 5.0,
                    later + 900.0,
                    &enacting(&asked)
                )
                .unwrap(),
            enacted
        );
        assert_eq!(actions(registry.as_ref()), [said], "said once");
        assert_eq!(
            registry
                .decide_approval("G", &asked.id, &Ruling::reject("ana", 1, later + 6.0, None))
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
    }

    #[test]
    fn a_recommendation_names_an_option_the_request_offers() {
        let limits = ApprovalLimits::default();
        let asked = request("recommend-1", "push", "origin:refs/heads/main");
        let no_options = asked
            .clone()
            .recommending(Some("a".to_owned()), OnExpiry::Park);
        assert_eq!(
            no_options.validate(&limits).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        let unknown = asked
            .clone()
            .options(two_options())
            .recommending(Some("z".to_owned()), OnExpiry::Park);
        assert_eq!(
            unknown.validate(&limits).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        let nothing_to_enact = asked
            .clone()
            .options(two_options())
            .recommending(None, OnExpiry::EnactRecommendation);
        assert_eq!(
            nothing_to_enact.validate(&limits).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        let json = serde_json::to_value(&asked).unwrap();
        assert!(
            json.get("on_expiry").is_none() && json.get("recommended").is_none(),
            "a request with no recommendation keeps its stored shape: {json}"
        );
        let recommended = asked
            .options(two_options())
            .recommending(Some("b".to_owned()), OnExpiry::EnactRecommendation);
        recommended.validate(&limits).unwrap();
        let json = serde_json::to_value(&recommended).unwrap();
        assert_eq!(json["recommended"], "b");
        assert_eq!(json["on_expiry"], "enact_recommendation");
        assert_eq!(
            serde_json::from_value::<ApprovalRequest>(json).unwrap(),
            recommended
        );
    }

    fn a_class_authorisation_matches_by_kind_glob_and_agent_and_stops_at_max_uses(
        store: &dyn Store,
    ) {
        let registry = store.handle();
        let class = ClassAuthorization::new(
            "G",
            vec!["push".to_owned()],
            "origin:refs/heads/ai6/*",
            "operator-m",
            NOW,
            NOW + 3600.0,
        )
        .for_agents(vec!["007".to_owned()])
        .max_uses(2);
        registry.put_class_authorization(&class).unwrap();

        let wrong_kind = request("merge-1", "merge", "origin:refs/heads/ai6/one");
        assert!(
            registry
                .approve_by_class(&wrong_kind, None, "field", NOW)
                .unwrap()
                .is_none()
        );
        let wrong_target = request("push-main", "push", "origin:refs/heads/main");
        assert!(
            registry
                .approve_by_class(&wrong_target, None, "field", NOW)
                .unwrap()
                .is_none()
        );
        let mut other_agent = request("push-008", "push", "origin:refs/heads/ai6/one");
        other_agent.agent = "008".to_owned();
        assert!(
            registry
                .approve_by_class(&other_agent, None, "field", NOW)
                .unwrap()
                .is_none()
        );
        let first = request("push-a", "push", "origin:refs/heads/ai6/one");
        assert!(
            registry
                .approve_by_class(&first, None, "desk", NOW)
                .unwrap()
                .is_none(),
            "below the class authorisation's clearance"
        );

        let approved = registry
            .approve_by_class(&first, None, "field", NOW)
            .unwrap()
            .expect("covered by the class authorisation");
        assert_eq!(approved.signer, format!("class:{}", class.id));
        assert!(approved.is_live(NOW + 1.0));
        assert!(
            registry
                .approve_by_class(&first, None, "field", NOW)
                .unwrap()
                .is_none(),
            "a request already stored is not counted twice"
        );
        let second = request("push-b", "push", "origin:refs/heads/ai6/two/deep");
        assert!(
            registry
                .approve_by_class(&second, None, "00", NOW)
                .unwrap()
                .is_some()
        );
        let third = request("push-c", "push", "origin:refs/heads/ai6/three");
        assert!(
            registry
                .approve_by_class(&third, None, "field", NOW)
                .unwrap()
                .is_none(),
            "max_uses is spent"
        );
        assert_eq!(registry.class_authorizations("G").unwrap()[0].uses, 2);
    }

    fn a_class_authorisation_covers_roles_and_stops_when_revoked_or_expired(store: &dyn Store) {
        let registry = store.handle();
        let class = ClassAuthorization::new(
            "G",
            vec!["merge".to_owned()],
            "PR *",
            "operator-m",
            NOW,
            NOW + 100.0,
        )
        .for_roles(vec!["reviewer".to_owned()]);
        registry.put_class_authorization(&class).unwrap();
        let asked = request("merge-1", "merge", "PR 42");
        assert!(
            registry
                .approve_by_class(&asked, None, "field", NOW)
                .unwrap()
                .is_none()
        );
        assert!(
            registry
                .approve_by_class(&asked, Some("reviewer"), "field", NOW + 100.0)
                .unwrap()
                .is_none(),
            "expired"
        );
        registry
            .revoke_class_authorization("G", &class.id, "operator-q", NOW + 1.0)
            .unwrap();
        assert!(
            registry
                .approve_by_class(&asked, Some("reviewer"), "field", NOW + 2.0)
                .unwrap()
                .is_none(),
            "revoked"
        );

        for bad in [
            ClassAuthorization::new("G", vec![], "*", "m", NOW, NOW + 1.0)
                .for_agents(vec!["*".to_owned()]),
            ClassAuthorization::new("G", vec!["push".to_owned()], "*", "m", NOW, NOW + 1.0),
            ClassAuthorization::new("G", vec!["push".to_owned()], "[", "m", NOW, NOW + 1.0)
                .for_agents(vec!["*".to_owned()]),
            ClassAuthorization::new("G", vec!["push".to_owned()], "*", "m", NOW, NOW)
                .for_agents(vec!["*".to_owned()]),
            ClassAuthorization::new("G", vec!["push".to_owned()], "*", "m", NOW, NOW + 1.0)
                .for_agents(vec!["*".to_owned()])
                .clearance_min("root"),
        ] {
            assert_eq!(
                registry.put_class_authorization(&bad).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }

    fn requests_are_bounded(store: &dyn Store) {
        let mission = MissionId::try_new("mission-1").unwrap();
        let run = RunId::try_new("provider-id-1").unwrap();
        let scope = ActionScope::try_new("push", "main").unwrap();
        let attempt = |agent: &str, reason: &str, key: &str| {
            ApprovalRequest::try_new(
                "G",
                mission.clone(),
                run.clone(),
                agent,
                scope.clone(),
                reason,
                key,
                &ApprovalLimits::default(),
            )
        };
        assert!(attempt("007", "line one\nline two", "key").is_ok());
        assert!(attempt("007", " ", "key").is_err());
        assert!(attempt("007", "reason", "").is_err());
        assert!(attempt("../007", "reason", "key").is_err());
        assert!(attempt("007", &"x".repeat(2_048 + 1), "key").is_err());
        let registry = store.handle();
        let untimed = attempt("007", "reason", "key").unwrap();
        assert_eq!(
            registry.request_approval(&untimed).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    fn a_request_with_options_picks_one_and_covers_only_it(store: &dyn Store) {
        let registry = store.handle();
        let options = vec![
            ApprovalOption::new(
                "a",
                "Push main",
                "Push directly to **main**.",
                "origin:refs/heads/main",
            ),
            ApprovalOption::new(
                "b",
                "Push release",
                "Push to **release** instead.",
                "origin:refs/heads/release",
            ),
        ];
        let asked = request("opts-1", "push", "origin:refs/heads/main")
            .options(options.clone())
            .expiring(NOW, HOUR);
        registry.request_approval(&asked).unwrap();
        let pending = registry.pending_approvals("G", NOW + 1.0).unwrap();
        assert_eq!(pending[0].options, options);

        // Approving without picking or picking an unknown option is refused.
        assert_eq!(
            registry
                .decide_approval(
                    "G",
                    &asked.id,
                    &Ruling::approve("ana", 1, NOW + 2.0, NOW + 60.0)
                )
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(
            registry
                .decide_approval(
                    "G",
                    &asked.id,
                    &Ruling::approve("ana", 1, NOW + 2.0, NOW + 60.0).option("z"),
                )
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );

        let decided = registry
            .decide_approval(
                "G",
                &asked.id,
                &Ruling::approve("ana", 1, NOW + 3.0, NOW + 600.0).option("b"),
            )
            .unwrap();
        assert_eq!(decided.option.as_deref(), Some("b"));
        assert_eq!(decided.request.scope.target, "origin:refs/heads/release");
        assert!(
            registry
                .live_approval(
                    "G",
                    "mission-1",
                    &ActionScope::try_new("push", "origin:refs/heads/main").unwrap(),
                    NOW + 4.0
                )
                .unwrap()
                .is_none()
        );
        assert!(
            registry
                .live_approval(
                    "G",
                    "mission-1",
                    &ActionScope::try_new("push", "origin:refs/heads/release").unwrap(),
                    NOW + 4.0
                )
                .unwrap()
                .is_some()
        );

        // A class authorisation covering only option b approves only option b.
        let class = ClassAuthorization::new(
            "G",
            vec!["push".to_owned()],
            "origin:refs/heads/ai6/*",
            "ana",
            NOW,
            NOW + 600.0,
        )
        .for_agents(vec!["007".to_owned()]);
        registry.put_class_authorization(&class).unwrap();
        let class_asked = request("opts-class", "push", "origin:refs/heads/main")
            .options(vec![
                ApprovalOption::new("a", "Main", "", "origin:refs/heads/main"),
                ApprovalOption::new("b", "Docs", "", "origin:refs/heads/ai6/docs"),
            ])
            .expiring(NOW, HOUR);
        let auto = registry
            .approve_by_class(&class_asked, None, "field", NOW + 5.0)
            .unwrap()
            .expect("option b matches the class authorisation");
        assert_eq!(auto.option.as_deref(), Some("b"));
        assert_eq!(auto.request.scope.target, "origin:refs/heads/ai6/docs");

        // More than `options` limit is refused naming the setting.
        let most = ApprovalLimits::default().options.or_max();
        let too_many: Vec<ApprovalOption> = (0..=most)
            .map(|i| {
                ApprovalOption::new(
                    format!("o{i}"),
                    format!("Plan {i}"),
                    "",
                    format!("origin:refs/heads/b{i}"),
                )
            })
            .collect();
        let err = ApprovalRequest::try_new(
            "G",
            MissionId::try_new("mission-1").unwrap(),
            RunId::try_new("run-1").unwrap(),
            "007",
            ActionScope::try_new("push", "origin:refs/heads/b0").unwrap(),
            "choose",
            "opts-too-many",
            &ApprovalLimits::default(),
        )
        .unwrap()
        .options(too_many)
        .expiring(NOW, HOUR)
        .validate(&ApprovalLimits::default())
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(err.to_string().contains("options"), "{err}");
    }

    fn a_request_form_validates_schema_answers_and_refuses_secrets(store: &dyn Store) {
        let registry = store.handle();
        let schema = serde_json::from_value(serde_json::json!({
            "type": "object",
            "properties": {
                "target_env": {
                    "type": "string",
                    "title": "Environment",
                    "enum": ["staging", "production"]
                },
                "replicas": {
                    "type": "integer",
                    "title": "Replicas",
                    "minimum": 1,
                    "maximum": 10
                }
            },
            "required": ["target_env", "replicas"]
        }))
        .unwrap();
        let asked = request("form-1", QUESTION_KIND, "Deploy parameters")
            .asking_question("Deploy parameters")
            .form(schema)
            .expiring(NOW, HOUR);
        registry.request_approval(&asked).unwrap();
        let pending = registry.pending_approvals("G", NOW + 1.0).unwrap();
        assert!(pending[0].question);
        assert_eq!(pending[0].title.as_deref(), Some("Deploy parameters"));

        // Missing or wrong-typed answers are refused.
        for bad in [
            serde_json::json!({ "target_env": "staging" }),
            serde_json::json!({ "target_env": "staging", "replicas": "three" }),
            serde_json::json!({ "target_env": "invalid", "replicas": 2 }),
            serde_json::json!({ "target_env": "staging", "replicas": 2, "extra": true }),
        ] {
            let answers = serde_json::from_value(bad.clone()).unwrap();
            assert_eq!(
                registry
                    .decide_approval(
                        "G",
                        &asked.id,
                        &Ruling::approve("ana", 1, NOW + 2.0, NOW + 60.0).answers(answers),
                    )
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidInput,
                "{bad}"
            );
        }

        let good: ApprovalAnswers = serde_json::from_value(
            serde_json::json!({ "target_env": "production", "replicas": 3 }),
        )
        .unwrap();
        let decided = registry
            .decide_approval(
                "G",
                &asked.id,
                &Ruling::approve("ana", 1, NOW + 3.0, NOW + 600.0).answers(good.clone()),
            )
            .unwrap();
        assert_eq!(decided.answers.as_ref(), Some(&good));
        // A question is not green ink: `live_approval` and `lapsed_approvals` ignore it.
        assert!(
            registry
                .live_approval(
                    "G",
                    "mission-1",
                    &ActionScope::try_new(QUESTION_KIND, "Deploy parameters").unwrap(),
                    NOW + 4.0,
                )
                .unwrap()
                .is_none()
        );
        assert!(
            registry
                .lapsed_approvals("G", 0.0, NOW + 700.0)
                .unwrap()
                .is_empty()
        );

        // Sensitive fields (`x-sensitive` and `writeOnly`) are refused pointing to `secret_request`.
        for key in ["x-sensitive", "writeOnly"] {
            let sensitive = serde_json::from_value(serde_json::json!({
                "type": "object",
                "properties": {
                    "token": { "type": "string", key: true }
                }
            }))
            .unwrap();
            let err = validate_form_schema(&sensitive, &ApprovalLimits::default()).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
            assert!(err.to_string().contains("secret_request"), "{err}");
        }

        // More than `form_fields` fields is refused naming the setting.
        let most = ApprovalLimits::default().form_fields.or_max();
        let mut props = serde_json::Map::new();
        for i in 0..=most {
            props.insert(format!("f{i}"), serde_json::json!({ "type": "string" }));
        }
        let too_many =
            serde_json::from_value(serde_json::json!({ "type": "object", "properties": props }))
                .unwrap();
        let err = validate_form_schema(&too_many, &ApprovalLimits::default()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(err.to_string().contains("form_fields"), "{err}");
    }
}

#[cfg(test)]
mod vocabulary_tests {
    use super::*;
    use ai6_diptel::{from_word, word_of};

    #[test]
    fn on_expiry_vocabulary() {
        for (variant, word) in [
            (OnExpiry::Park, "park"),
            (OnExpiry::ReAsk, "re_ask"),
            (OnExpiry::EnactRecommendation, "enact_recommendation"),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<OnExpiry>(word), Some(variant));
            assert_eq!(
                serde_json::to_string(&variant).unwrap(),
                format!("\"{word}\"")
            );
        }
        assert_eq!(from_word::<OnExpiry>("unknown-word"), None);
    }

    #[test]
    fn awaiting_vocabulary() {
        for (variant, word) in [(Awaiting::Person, "person"), (Awaiting::Agent, "agent")] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<Awaiting>(word), Some(variant));
        }
        assert_eq!(from_word::<Awaiting>("unknown-word"), None);
    }

    #[test]
    fn decision_vocabulary() {
        for (variant, word) in [
            (Decision::Approved, "approved"),
            (Decision::Rejected, "rejected"),
            (Decision::Expired, "expired"),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<Decision>(word), Some(variant));
        }
        assert_eq!(from_word::<Decision>("unknown-word"), None);
    }
}
