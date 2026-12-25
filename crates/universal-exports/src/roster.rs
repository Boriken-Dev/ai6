//! Roster administration: the Operations, Agents, Agent roles, cover policies and Moneypenny's
//! settings every Station reads, edited through a roster source that takes changes (a SQL
//! roster).
//!
//! Every Station polls the same source, so an accepted change reaches each without a restart.
//! The source checks the whole roster before it keeps a change: a refused edit changes
//! nothing, and is audited as an accepted one is. The routes need `roster.read` or
//! `roster.manage` on the resource `config:roster`. A write may name the revision of the record
//! it read in `If-Match`, so an edit made meanwhile is not overwritten.

use ai6::{
    AssistantSettings, AuditRecord, ConfigRecord, Person, RosterError, RosterErrorKind,
    StoredRecord,
};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::access_admin::token;
use crate::inline_seal::Moved;
use crate::{
    ApiError, Gateway, GatewayError, bearer, resolve_user, resource_action_allowed, unix_timestamp,
};

/// The authorization resource of the roster.
pub(crate) const ROSTER_RESOURCE: &str = "config:roster";
/// One roster record as its source holds it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RosterRecord {
    /// The Operation key, Agent codename, role ID, cover name, or `assistant`.
    pub key: String,
    /// The keys of the record's table in the configuration files.
    pub definition: StoredRecord,
    /// A digest of the stored record, for `If-Match` on a write.
    pub revision: String,
    /// Effective settings that differ from their defaults.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub settings_differ: Vec<String>,
}

/// The records of one kind.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RosterRecords {
    /// `operations`, `agents`, `roles`, `covers` or `assistant` (at most one record, keyed
    /// `settings`).
    pub kind: String,
    /// The roster revision they were read at, in decimal; Stations report the revision they
    /// run at check-in.
    pub revision: String,
    /// Whether the source takes edits.
    pub writable: bool,
    /// The records, by key.
    pub records: Vec<RosterRecord>,
}

/// One Operation as its Stations resolve it: its definition with its ancestors' keys layered
/// in, and which Operation wrote each key.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EffectiveOperation {
    /// Operation codename.
    pub operation_id: String,
    /// The Station the view was asked for; its `[ops]` mapping and base are applied to
    /// `checkout`. Absent when none was asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub station: Option<String>,
    /// The checkout path that Station reads: the Operation's `path` after its `[ops] paths`
    /// and `base`. Absent when no Station was asked for or the Operation has no `path`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkout: Option<String>,
    /// The Operations it is subordinate to, nearest first.
    pub lineage: Vec<String>,
    /// Whether it takes policy from its ancestors.
    pub inherit: bool,
    /// The keys of its `[operation.<id>]` table with its ancestors' layered in, before
    /// presets and defaults; a key no Operation wrote has its default and is absent.
    pub definition: StoredRecord,
    /// Each written key, dotted (`green_ink.kinds`), and the Operation that wrote it.
    pub origins: std::collections::BTreeMap<String, String>,
    /// What binds an Operation placed under this one: for each locked key, the tightest
    /// ceiling among this Operation and its ancestors.
    pub locks_below: Vec<EffectiveCeiling>,
    /// The roster revision it was read at, in decimal.
    pub revision: String,
    /// The restrictions an exposed Run of the Operation is held to, once its exposure preset and
    /// its own `restrict` list are applied, in a stable order: what `definition` alone does not
    /// say for a preset.
    pub exposure_restrictions: Vec<ai6::Restriction>,
}

/// One locked key's ceiling for an Operation placed under another.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EffectiveCeiling {
    /// The locked key, as `locked` lists it (`clearance`, `budget.mission_cost_usd`).
    pub key: String,
    /// The Operation whose value is the ceiling.
    pub ancestor: String,
    /// The ceiling as a person reads it.
    pub shown: String,
    /// The values a child may hold.
    pub bound: EffectiveBound,
}

/// The values a child may hold under an [`EffectiveCeiling`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EffectiveBound {
    /// A number no higher than `most`, in micro-dollars when `usd`.
    AtMost {
        /// The highest value.
        most: u64,
        /// Whether `most` is micro-dollars.
        usd: bool,
    },
    /// One of these names.
    OneOf {
        /// The names a child may hold.
        allowed: Vec<String>,
    },
    /// Only on.
    On,
}

impl From<ai6::directorates::m::locks::Bound> for EffectiveBound {
    fn from(bound: ai6::directorates::m::locks::Bound) -> Self {
        use ai6::directorates::m::locks::Bound;
        match bound {
            Bound::AtMost { most, usd } => Self::AtMost { most, usd },
            Bound::OneOf(allowed) => Self::OneOf { allowed },
            Bound::On => Self::On,
        }
    }
}

/// The line an Operation write carries when the roster could not be read to tell what it changes.
const UNREADABLE: &str = "the roster could not be read to tell what this changes";

/// The resolved roster, or `None` when the source cannot be read.
fn roster_of(source: &dyn ai6::ConfigProvider) -> Option<ai6::Roster> {
    source.load("").ok().map(|snapshot| snapshot.roster)
}

/// What the write that took the roster from `before` to `after` does to a parent's ceilings: a
/// subtree cap raised or lifted, a key dropped from `locked`, a locked value raised, an
/// Operation removed with a cap or a lock.
fn ceiling_changes(before: Option<ai6::Roster>, after: Option<ai6::Roster>) -> Vec<String> {
    match (before, after) {
        (Some(before), Some(after)) => {
            ai6::directorates::m::locks::ceiling_changes(&before, &after)
        }
        _ => vec![UNREADABLE.to_owned()],
    }
}

/// Audits what an accepted Operation write did to the ceilings, once, after its own audit row.
async fn audit_ceilings(
    gateway: &Gateway,
    person: &Person,
    resource: &str,
    target: &str,
    lines: &[String],
) -> Result<(), ApiError> {
    if lines.is_empty() {
        return Ok(());
    }
    audit(
        gateway,
        person,
        resource,
        "roster.bounds_changed",
        &format!("{target}: {}", lines.join("; ")),
    )
    .await
}

/// A finding as the routes answer it.
pub(crate) type WireFinding = ai6_diptel::station::SettingFinding;

/// An accepted edit.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RosterChange {
    /// The roster revision the edit moved to, in decimal.
    pub revision: String,
    /// What the stored records are outside the policy in force that the records they replace were
    /// not; omitted when there is nothing.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<WireFinding>,
    /// What else the edit changes: what the stored `assistant` record redirects against the
    /// settings in force before it ([`AssistantSettings::redirects_from`]), and what a stored
    /// Operation does to the ceilings of those under it (a subtree cap raised, a lock dropped or
    /// raised, a capped or locking Operation removed); omitted when there is nothing.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<String>,
    /// The credentials the edit moved out of a pool record into Registry secrets, each with the request to read the
    /// answer of; omitted when there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sealed: Vec<crate::SealedCredential>,
}

/// What a write would leave of the stored records outside the policy in force.
#[derive(Debug, Default)]
pub(crate) struct Leaves {
    /// Findings the written records have that the stored ones did not.
    pub(crate) new: Vec<ai6::directorates::m::policies::SettingFinding>,
    /// Findings whose rule refuses, in the records the write would leave.
    pub(crate) refused: Vec<ai6::directorates::m::policies::SettingFinding>,
    /// Whether a record of a trust-root family has a finding the stored one did not, so the
    /// write waits for `confirm`.
    pub(crate) holds: bool,
    /// As `holds`, for the apply of many records: the `assistant` record's new findings wait for
    /// `confirm` there too.
    pub(crate) holds_apply: bool,
    /// Why a record could not be judged: it does not read the way a Station would read it.
    pub(crate) unreadable: Option<String>,
}

impl Leaves {
    /// The new findings as the routes answer them.
    pub(crate) fn wire(&self) -> Vec<WireFinding> {
        self.new.iter().map(|finding| finding.to_wire()).collect()
    }

    /// The reason the write is refused, naming each rule's layer; `None` when nothing refuses.
    pub(crate) fn refusal(&self) -> Option<String> {
        let mut reasons: Vec<String> = self
            .refused
            .iter()
            .map(ai6::directorates::m::policies::SettingFinding::refusal_line)
            .collect();
        reasons.extend(self.unreadable.clone());
        (!reasons.is_empty()).then(|| reasons.join(" "))
    }
}

/// The findings of the record `key` as `definition`, and of the family's records `family` when
/// it is judged whole.
///
/// # Errors
///
/// A sentence when the record does not read the way a Station following it would read it.
fn findings_of(
    policy: &ai6::directorates::m::policies::EffectivePolicy,
    source: &dyn ai6::ConfigProvider,
    record: ConfigRecord,
    scope: &ai6::ConfigScope,
    key: &str,
    definition: &StoredRecord,
    family: Option<&[(String, StoredRecord)]>,
) -> Result<Vec<ai6::directorates::m::policies::SettingFinding>, String> {
    let station = match scope {
        ai6::ConfigScope::Station(id) => Some(id.as_str()),
        _ => None,
    };
    let mut found: Vec<ai6::directorates::m::policies::SettingFinding> = Vec::new();
    match record {
        ConfigRecord::Assistant => {
            if let Ok(settings) = definition.read::<AssistantSettings>() {
                found.extend(policy.judge_assistant(&settings)?.found);
            }
        }
        ConfigRecord::Operation
        | ConfigRecord::Theater
        | ConfigRecord::Registry
        | ConfigRecord::Roster => {
            found.extend(
                policy
                    .judge_record(record, key, station, definition.value())?
                    .found,
            );
        }
        ConfigRecord::Agent => {
            // A route is judged as its Runs would build the handler: over the `[providers.<id>]`
            // tables of the Station's own record.
            let providers = source
                .definitions(ConfigRecord::Station, &ai6::ConfigScope::Global)
                .ok()
                .and_then(|held| held.records.into_iter().next())
                .and_then(|(_, stored)| stored.read::<ai6::StationRuntime>().ok())
                .map(|runtime| runtime.limits().providers)
                .unwrap_or_default();
            let judged_with: Vec<(String, StoredRecord)> = match family {
                Some(family) => family.to_vec(),
                None => vec![(key.to_owned(), definition.clone())],
            };
            found.extend(policy.judge_stored_agents(&judged_with, &providers)?.found);
        }
        ConfigRecord::Secret | ConfigRecord::SecretProvider => {
            // The facts of the secrets are read of the two families together, with this record
            // laid over what is stored.
            let stored = |record| {
                source
                    .definitions(record, scope)
                    .map(|held| held.records)
                    .map_err(|error| error.to_string())
            };
            let mut secrets = stored(ConfigRecord::Secret)?;
            let mut providers = stored(ConfigRecord::SecretProvider)?;
            let held = if record == ConfigRecord::Secret {
                &mut secrets
            } else {
                &mut providers
            };
            match held.iter_mut().find(|(found, _)| found == key) {
                Some(entry) => entry.1 = definition.clone(),
                None => held.push((key.to_owned(), definition.clone())),
            }
            found.extend(policy.judge_secret_records(&secrets, &providers)?.found);
        }
        _ => {}
    }
    if matches!(
        record,
        ConfigRecord::Pool
            | ConfigRecord::Cables
            | ConfigRecord::Plugin
            | ConfigRecord::Unex
            | ConfigRecord::Station
            | ConfigRecord::Tls
            | ConfigRecord::Review
            | ConfigRecord::Compartment
    ) {
        let judged_with: Vec<(String, StoredRecord)> = match family {
            Some(family) => family.to_vec(),
            None => vec![(key.to_owned(), definition.clone())],
        };
        for finding in policy
            .judge_stored_records(record, station, &judged_with)?
            .found
        {
            if !found.iter().any(|held| held.line() == finding.line()) {
                found.push(finding);
            }
        }
    }
    Ok(found)
}

/// Judges what storing `records` would leave against `policy`: the findings the written
/// records have that the stored ones did not, those that refuse, and whether a trust-root
/// family's record has a new one.
pub(crate) fn judge_write(
    policy: &ai6::directorates::m::policies::EffectivePolicy,
    source: &dyn ai6::ConfigProvider,
    scope: &ai6::ConfigScope,
    records: &[(ConfigRecord, String, StoredRecord)],
) -> Result<Leaves, RosterError> {
    let mut leaves = Leaves::default();
    for (record, key, definition) in records {
        if *record == ConfigRecord::Policies {
            continue;
        }
        let current: Option<Vec<(String, StoredRecord)>> = source
            .definitions(*record, scope)
            .ok()
            .map(|found| found.records);
        // The plugin family is judged whole, since its pins are read together.
        let family_before: Option<Vec<(String, StoredRecord)>> =
            (*record == ConfigRecord::Plugin).then(|| current.clone().unwrap_or_default());
        let family_after = family_before.as_ref().map(|before| {
            let mut after = before.clone();
            for (changed, key, definition) in records {
                if changed != record {
                    continue;
                }
                match after.iter_mut().find(|(found, _)| found == key) {
                    Some(held) => held.1 = definition.clone(),
                    None => after.push((key.clone(), definition.clone())),
                }
            }
            after
        });
        // What is stored and cannot be judged is no baseline: nothing of it is known.
        let before = match current
            .as_ref()
            .and_then(|held| held.iter().find(|(found, _)| found == key))
        {
            Some((_, held)) => findings_of(
                policy,
                source,
                *record,
                scope,
                key,
                held,
                family_before.as_deref(),
            )
            .unwrap_or_default(),
            None => Vec::new(),
        };
        let after = match findings_of(
            policy,
            source,
            *record,
            scope,
            key,
            definition,
            family_after.as_deref(),
        ) {
            Ok(after) => after,
            Err(reason) => {
                // The record does not read as a Station would read it: it is refused, with why.
                leaves.unreadable.get_or_insert(reason);
                continue;
            }
        };
        for finding in after {
            if finding.response == ai6::directorates::m::policies::OnUnmet::Refuse
                && !leaves
                    .refused
                    .iter()
                    .any(|held| held.line() == finding.line())
            {
                leaves.refused.push(finding.clone());
            }
            let known = before.iter().any(|held| held.line() == finding.line());
            if !known && !leaves.new.iter().any(|held| held.line() == finding.line()) {
                if ai6::directorates::m::config::TRUST_ROOT.contains(record) {
                    leaves.holds = true;
                    leaves.holds_apply = true;
                } else if *record == ConfigRecord::Assistant {
                    leaves.holds_apply = true;
                }
                leaves.new.push(finding);
            }
        }
    }
    Ok(leaves)
}

/// Why the source refused an edit (HTTP 422).
#[derive(Serialize)]
pub(crate) struct Refused {
    pub(crate) refused: String,
}

/// Why the policy in force refuses an edit (HTTP 422): the reason names each rule's layer, and
/// `findings` carries them as data.
#[derive(Serialize)]
pub(crate) struct RefusedByPolicy {
    pub(crate) refused: String,
    pub(crate) findings: Vec<WireFinding>,
}

/// An edit named a revision the record no longer has (HTTP 409).
#[derive(Serialize)]
pub(crate) struct Changed {
    /// The record's revision now; `0` when it is gone.
    changed: String,
}

/// An apply named a record's revision the record no longer has (HTTP 409); nothing of it is stored.
#[derive(Serialize)]
struct StaleRecord {
    /// The record, as `kind/key`.
    stale: String,
    /// Its revision now; `0` when it is gone.
    changed: String,
}

/// A kind of record the routes serve, and what a person needs to read or change it.
#[derive(Clone)]
struct Family {
    record: ConfigRecord,
    /// The resource the actions are held on.
    resource: String,
    read: &'static str,
    manage: &'static str,
}

/// The route kinds gated by `config.read` and `config.manage` on `config:<family>`, and the
/// family each names.
pub(crate) const CONFIG_KINDS: [(&str, ConfigRecord); 17] = [
    ("station", ConfigRecord::Station),
    ("plugins", ConfigRecord::Plugin),
    ("tls", ConfigRecord::Tls),
    ("cables", ConfigRecord::Cables),
    ("unex", ConfigRecord::Unex),
    ("charges", ConfigRecord::Charge),
    ("registry", ConfigRecord::Registry),
    ("cache", ConfigRecord::Cache),
    ("theaters", ConfigRecord::Theater),
    ("loadouts", ConfigRecord::Loadout),
    ("sandboxes", ConfigRecord::Sandbox),
    ("mcps", ConfigRecord::Mcp),
    ("overlays", ConfigRecord::Overlay),
    ("secrets", ConfigRecord::Secret),
    ("secret_providers", ConfigRecord::SecretProvider),
    ("pools", ConfigRecord::Pool),
    ("policies", ConfigRecord::Policies),
];

/// The route kinds gated by `roster.read` and `roster.manage` on `config:roster`.
const ROSTER_KINDS: [(&str, ConfigRecord); 8] = [
    ("operations", ConfigRecord::Operation),
    ("agents", ConfigRecord::Agent),
    ("roles", ConfigRecord::Role),
    ("fragments", ConfigRecord::Fragment),
    ("covers", ConfigRecord::Cover),
    ("reviews", ConfigRecord::Review),
    ("assistant", ConfigRecord::Assistant),
    ("roster", ConfigRecord::Roster),
];

/// The family a route kind names, in the family's name or its plural (`charge`, `charges`).
fn family_of(kind: &str) -> Result<Family, ApiError> {
    let record =
        ai6::directorates::m::config::family_of_kind(kind).ok_or_else(ApiError::not_found)?;
    if CONFIG_KINDS.iter().any(|(_, served)| *served == record) {
        return Ok(Family {
            record,
            resource: format!("config:{}", record.name()),
            read: "config.read",
            manage: "config.manage",
        });
    }
    if ROSTER_KINDS.iter().any(|(_, served)| *served == record) {
        return Ok(Family {
            record,
            resource: ROSTER_RESOURCE.to_owned(),
            read: "roster.read",
            manage: "roster.manage",
        });
    }
    Err(ApiError::not_found())
}

/// Refuses a person who does not hold `action` on the family's resource, naming the family.
async fn require(
    gateway: &Gateway,
    person: &Person,
    family: &Family,
    action: &'static str,
) -> Result<(), ApiError> {
    // What code every Station loads is decided by the `plugin` family, so changing it takes
    // `plugin.manage` as well, whichever route it comes through.
    if family.record == ConfigRecord::Plugin && action == family.manage {
        crate::libraries::require_manage(gateway, person, "a write to the plugin family").await?;
    }
    if resource_action_allowed(gateway, person.clone(), family.resource.clone(), action).await? {
        Ok(())
    } else {
        Err(ApiError::refused(
            StatusCode::FORBIDDEN,
            format!(
                "the {} family needs {action} on {}",
                family.record.name(),
                family.resource
            ),
        ))
    }
}

/// The audit target of a record: `charge operation:G`, or with a Station's own `loadout 007 (station:x)`.
fn target_of(record: ConfigRecord, scope: &ai6::ConfigScope, key: &str) -> String {
    match scope {
        ai6::ConfigScope::Global => format!("{} {key}", record.name()),
        scope => format!("{} {key} ({scope})", record.name()),
    }
}

/// The Station a request names, for a family that may have records of its own per Station.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Scoped {
    station: Option<String>,
    /// For a removal: go ahead though another record names this one.
    #[serde(default)]
    force: bool,
    /// For a write: store a record of a trust-root family though it has a finding the stored one
    /// does not.
    #[serde(default)]
    confirm: bool,
}

fn scope_of(record: ConfigRecord, scoped: &Scoped) -> Result<ai6::ConfigScope, ApiError> {
    match scoped.station.as_deref() {
        None => Ok(ai6::ConfigScope::Global),
        Some(id) if record.station_scoped() && ai6::ConfigScope::is_plain(id) => {
            Ok(ai6::ConfigScope::Station(id.to_owned()))
        }
        Some(_) => Err(ApiError::bad_request()),
    }
}

fn checked_key(key: &str, bytes: ai6::Limit) -> Result<(), ApiError> {
    if key.trim().is_empty() || !bytes.allows(key.len()) || key.chars().any(char::is_control) {
        Err(ApiError::bad_request())
    } else {
        Ok(())
    }
}

fn source(gateway: &Gateway) -> Result<std::sync::Arc<dyn ai6::ConfigProvider>, ApiError> {
    gateway.roster.clone().ok_or_else(ApiError::unavailable)
}

/// `text` on one line, cut to the audit target's bound at a character boundary.
pub(crate) fn bounded(text: &str, bytes: ai6::Limit) -> String {
    let mut line = text
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect::<String>();
    if !bytes.allows(line.len()) {
        let mut end = bytes.or_max().saturating_sub('…'.len_utf8());
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        line.truncate(end);
        line.push('…');
    }
    line
}

pub(crate) async fn audit(
    gateway: &Gateway,
    person: &Person,
    resource: &str,
    action: &str,
    target: &str,
) -> Result<(), ApiError> {
    audit_actor(gateway, &crate::actor_of(person), resource, action, target).await
}

/// [`audit`] for an actor that is no person: the gateway's own sweep.
pub(crate) async fn audit_actor(
    gateway: &Gateway,
    actor: &str,
    resource: &str,
    action: &str,
    target: &str,
) -> Result<(), ApiError> {
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let record = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: actor.to_owned(),
        action: action.to_owned(),
        operation: String::new(),
        resource: Some(resource.to_owned()),
        target: bounded(target, gateway.config.unex().text.roster_target_bytes),
        at: unix_timestamp()?,
    };
    tokio::task::spawn_blocking(move || registry.record_audit(&record))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())
}

/// A record as the history keeps it: as a read of it shows it, a credential as `<redacted>`, so no kept
/// definition holds a secret the live record has since lost. A pool's kinds are not asked of the hosts here, so
/// every text of an account's settings is taken for a credential.
pub(crate) fn shown_in_history(
    record: ConfigRecord,
    live: Option<&StoredRecord>,
    definition: &mut StoredRecord,
) {
    match record {
        ConfigRecord::Unex => crate::config_secrets::redact_unex_as(definition, live),
        ConfigRecord::Pool => crate::config_secrets::redact_pool(definition, &[]),
        other => crate::config_secrets::redact_family(other, definition),
    }
}

/// One definition of a record the store kept.
#[derive(Serialize)]
pub(crate) struct KeptVersion {
    /// The configuration revision it was stored at, in decimal; `0` for what the record held before
    /// versions were kept.
    revision: String,
    /// When it was stored, in Unix seconds; `0` when that is not known.
    at: i64,
    /// Who stored it; empty when not known.
    person: String,
    /// The definition as a read of the record shows it: a credential is `<redacted>`.
    definition: StoredRecord,
}

/// The versions kept of one record, newest first.
#[derive(Serialize)]
pub(crate) struct KeptVersions {
    pub(crate) versions: Vec<KeptVersion>,
}

/// `GET /v1/user/resources/{kind}/{key}/history`: the last definitions the store kept of one
/// record, newest first. Needs the family's read action.
pub(crate) async fn history(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((kind, key)): Path<(String, String)>,
    Query(scoped): Query<Scoped>,
) -> Result<Json<KeptVersions>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let family = family_of(&kind)?;
    let scope = scope_of(family.record, &scoped)?;
    require(&gateway, &person, &family, family.read).await?;
    checked_key(&key, gateway.config.unex().text.roster_key_bytes)?;
    let source = source(&gateway)?;
    let record = family.record;
    let reports = match record {
        // Kept with every text that may be a credential hidden.
        ConfigRecord::Unex | ConfigRecord::Pool => Vec::new(),
        _ => crate::providers::every_host(&gateway).await?,
    };
    let kept = tokio::task::spawn_blocking(move || source.versions(record, &scope, &key))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|error| match error.kind() {
            RosterErrorKind::ReadOnly => ApiError::from(GatewayError::Conflict),
            _ => ApiError::unavailable(),
        })?;
    Ok(Json(KeptVersions {
        versions: kept
            .into_iter()
            .map(|mut version| {
                crate::config_secrets::redact_reported(record, &mut version.definition, &reports);
                KeptVersion {
                    revision: version.revision.to_string(),
                    at: version.at,
                    person: version.person,
                    definition: version.definition,
                }
            })
            .collect(),
    }))
}

/// `GET /v1/user/roster/{kind}`: needs `roster.read`.
pub(crate) async fn records(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(kind): Path<String>,
    Query(scoped): Query<Scoped>,
) -> Result<Json<RosterRecords>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let family = family_of(&kind)?;
    let scope = scope_of(family.record, &scoped)?;
    require(&gateway, &person, &family, family.read).await?;
    let source = source(&gateway)?;
    let record = family.record;
    // What a provider's settings mark as a credential is what the hosts report; with none reporting, a text is taken for one.
    let reports = if record == ConfigRecord::Unex {
        Vec::new()
    } else {
        crate::providers::every_host(&gateway)
            .await
            .unwrap_or_default()
    };
    // The policy in force, to say which settings of the assistant record differ from it.
    let policy = if record == ConfigRecord::Assistant {
        let gateway = gateway.clone();
        tokio::task::spawn_blocking(move || gateway.effective_policy().ok())
            .await
            .map_err(|_| ApiError::internal())?
    } else {
        None
    };
    let definitions = tokio::task::spawn_blocking(move || source.definitions(record, &scope))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|error| match error.kind() {
            RosterErrorKind::ReadOnly => ApiError::from(GatewayError::Conflict),
            _ => ApiError::unavailable(),
        })?;
    Ok(Json(RosterRecords {
        kind,
        revision: definitions.revision.get().to_string(),
        writable: definitions.writable,
        records: definitions
            .records
            .into_iter()
            .map(|(key, mut definition)| RosterRecord {
                // The revision is of what is stored; what is shown holds no credential.
                revision: token(Some(&definition)),
                settings_differ: match (&policy, record == ConfigRecord::Assistant) {
                    (Some(policy), true) => definition
                        .read::<AssistantSettings>()
                        .map(|settings| {
                            policy
                                .judge_assistant(&settings)
                                .unwrap_or_default()
                                .into_iter()
                                .map(|finding| finding.line())
                                .collect()
                        })
                        .unwrap_or_default(),
                    _ => Vec::new(),
                },
                key,
                definition: {
                    match record {
                        ConfigRecord::Unex => {
                            crate::config_secrets::redact_unex(&mut definition);
                        }
                        ConfigRecord::Pool => {
                            crate::config_secrets::redact_pool(&mut definition, &reports);
                        }
                        other => {
                            crate::config_secrets::redact_settings(other, &mut definition, &reports)
                        }
                    }
                    definition
                },
            })
            .collect(),
    }))
}

/// `GET /v1/user/roster/{kind}/schema`: needs `roster.read`. The record's schema, the form that
/// shows it and how its key is asked for, as its type declares them.
pub(crate) async fn form(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(kind): Path<String>,
) -> Result<Json<ai6::RecordForm>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let family = family_of(&kind)?;
    require(&gateway, &person, &family, family.read).await?;
    match family.record.form() {
        Ok(Some(form)) => Ok(Json(form)),
        Ok(None) => Err(ApiError::not_found()),
        Err(_) => Err(ApiError::internal()),
    }
}

/// The revision a write names in `If-Match`, when it names one.
fn expected_revision(headers: &HeaderMap) -> Option<String> {
    headers
        .get("if-match")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.trim().trim_matches('"').to_owned())
}

/// Stores `definition` under `key`. With `expected`, only while the stored record has that
/// revision (`0`: there is none); otherwise whatever is there is replaced.
pub(crate) fn store(
    source: &dyn ai6::ConfigProvider,
    record: ConfigRecord,
    scope: &ai6::ConfigScope,
    key: &str,
    expected: Option<&str>,
    definition: &StoredRecord,
) -> Result<Result<ai6::ConfigRevision, Changed>, ai6::RosterError> {
    let Some(expected) = expected else {
        return source.put(record, scope, key, definition).map(Ok);
    };
    let stored = stored_record(source, record, scope, key)?;
    let now = token(stored.as_ref());
    if now != expected {
        return Ok(Err(Changed { changed: now }));
    }
    match source.put_if(record, scope, key, stored.as_ref(), definition) {
        Err(error) if error.kind() == RosterErrorKind::Conflict => {
            let now = stored_record(source, record, scope, key)?;
            Ok(Err(Changed {
                changed: token(now.as_ref()),
            }))
        }
        outcome => outcome.map(Ok),
    }
}

/// Stores `definition` (a pool) and the `secrets` made for it in one change, only while the pool is `current`, what the
/// writer read, and each secret is new. With `expected` (`If-Match`) the pool must also have that revision.
pub(crate) fn store_moved(
    source: &dyn ai6::ConfigProvider,
    (scope, key): (&ai6::ConfigScope, &str),
    expected: Option<&str>,
    current: Option<&StoredRecord>,
    (definition, secrets): (&StoredRecord, &[(String, StoredRecord)]),
) -> Result<Result<ai6::ConfigRevision, Changed>, ai6::RosterError> {
    let now = token(current);
    if expected.is_some_and(|expected| now != expected) {
        return Ok(Err(Changed { changed: now }));
    }
    let mut records: Vec<(ConfigRecord, String, StoredRecord)> = secrets
        .iter()
        .map(|(name, secret)| (ConfigRecord::Secret, name.clone(), secret.clone()))
        .collect();
    records.push((ConfigRecord::Pool, key.to_owned(), definition.clone()));
    let mut held: Vec<(ConfigRecord, String, Option<StoredRecord>)> = secrets
        .iter()
        .map(|(name, secret)| {
            (
                ConfigRecord::Secret,
                name.clone(),
                Some(secret.clone().with("retired", true)),
            )
        })
        .collect();
    held.push((ConfigRecord::Pool, key.to_owned(), current.cloned()));
    match source.put_all_if(scope, &records, &held) {
        Ok(Some(revision)) => Ok(Ok(revision)),
        Ok(None) => source.revision("").map(Ok),
        Err(error) if error.kind() == RosterErrorKind::Conflict => {
            let now = stored_record(source, ConfigRecord::Pool, scope, key)?;
            Ok(Err(Changed {
                changed: token(now.as_ref()),
            }))
        }
        Err(error) => Err(error),
    }
}

/// `definition` with the credentials a read showed as `<redacted>` put back from the stored record of the same key,
/// whatever the family: a record read and written back must not store the placeholder in place of a credential.
async fn restore_redacted(
    gateway: &Gateway,
    source: &std::sync::Arc<dyn ai6::ConfigProvider>,
    record: ConfigRecord,
    scope: &ai6::ConfigScope,
    key: &str,
    mut definition: StoredRecord,
) -> Result<StoredRecord, ApiError> {
    if crate::config_secrets::placeholder_at(&definition).is_none() {
        return Ok(definition);
    }
    let reports = if matches!(record, ConfigRecord::Unex | ConfigRecord::Pool) {
        Vec::new()
    } else {
        crate::providers::every_host(gateway).await?
    };
    let (source, scope, key) = (source.clone(), scope.clone(), key.to_owned());
    tokio::task::spawn_blocking(move || {
        if let Some(stored) = stored_record(source.as_ref(), record, &scope, &key)? {
            use crate::config_secrets as held;
            match record {
                ConfigRecord::Unex => held::keep_redacted_unex(&mut definition, &stored),
                ConfigRecord::Pool => held::keep_redacted_pool(&mut definition, &stored),
                other => held::keep_redacted_settings(other, &mut definition, &stored, &reports),
            }
        }
        Ok::<StoredRecord, ai6::RosterError>(definition)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::unavailable())
}

pub(crate) fn stored_record(
    source: &dyn ai6::ConfigProvider,
    record: ConfigRecord,
    scope: &ai6::ConfigScope,
    key: &str,
) -> Result<Option<StoredRecord>, ai6::RosterError> {
    Ok(source
        .definitions(record, scope)?
        .records
        .into_iter()
        .find(|(stored, _)| stored == key)
        .map(|(_, definition)| definition))
}

pub(crate) fn changed_response(changed: Changed) -> Response {
    (StatusCode::CONFLICT, Json(changed)).into_response()
}

/// `PUT` on the path the schema route holds: a record may be keyed `schema`.
pub(crate) async fn put_record_keyed_schema(
    state: State<Gateway>,
    headers: HeaderMap,
    Path(kind): Path<String>,
    scoped: Query<Scoped>,
    definition: Json<StoredRecord>,
) -> Result<Response, ApiError> {
    put_record(
        state,
        headers,
        Path((kind, "schema".to_owned())),
        scoped,
        definition,
    )
    .await
}

/// `DELETE` on the path the schema route holds: a record may be keyed `schema`.
pub(crate) async fn remove_record_keyed_schema(
    state: State<Gateway>,
    headers: HeaderMap,
    Path(kind): Path<String>,
    scoped: Query<Scoped>,
) -> Result<Response, ApiError> {
    remove_record(state, headers, Path((kind, "schema".to_owned())), scoped).await
}

/// `GET /v1/user/roster/operation/{id}/effective`: needs `roster.read`.
pub(crate) async fn effective(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(scoped): Query<Scoped>,
) -> Result<Json<EffectiveOperation>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    checked_key(&id, gateway.config.unex().text.roster_key_bytes)?;
    if !resource_action_allowed(&gateway, person, ROSTER_RESOURCE.to_owned(), "roster.read").await?
    {
        return Err(ApiError::forbidden());
    }
    let station = scoped.station.filter(|station| !station.is_empty());
    if let Some(station) = &station {
        checked_key(station, gateway.config.unex().text.roster_key_bytes)?;
    }
    let source = source(&gateway)?;
    let reports = crate::providers::every_host(&gateway)
        .await
        .unwrap_or_default();
    let scope = station.clone().unwrap_or_default();
    let snapshot = tokio::task::spawn_blocking(move || source.load(&scope))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::unavailable())?;
    let operation = snapshot
        .roster
        .operation(&id)
        .map_err(|_| ApiError::not_found())?;
    let mut definition =
        StoredRecord::from_value(&guatiao::Value::from(operation.definition().clone()))
            .unwrap_or_default();
    crate::config_secrets::redact_settings(ConfigRecord::Operation, &mut definition, &reports);
    Ok(Json(EffectiveOperation {
        checkout: station
            .as_ref()
            .and(operation.path.as_ref())
            .map(|path| path.to_string_lossy().into_owned()),
        station,
        operation_id: operation.id.clone(),
        lineage: snapshot
            .roster
            .lineage(&operation.id)
            .into_iter()
            .map(str::to_owned)
            .collect(),
        inherit: operation.inherit,
        definition,
        origins: operation.origins().clone(),
        locks_below: ai6::directorates::m::locks::ceilings_below(&snapshot.roster, &operation.id)
            .into_iter()
            .map(|ceiling| EffectiveCeiling {
                key: ceiling.key,
                ancestor: ceiling.ancestor,
                shown: ceiling.shown,
                bound: ceiling.bound.into(),
            })
            .collect(),
        revision: snapshot.revision.get().to_string(),
        exposure_restrictions: operation.exposure.restrictions().collect(),
    }))
}

/// What an edit came to: accepted at a revision, refused with a reason, or a failure.
/// `findings` and `changes` are what an accepted edit leaves outside the policy and what else it
/// changes.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn settle(
    gateway: &Gateway,
    person: &Person,
    resource: &str,
    target: String,
    outcome: Result<Option<ai6::ConfigRevision>, ai6::RosterError>,
    accepted: &str,
    findings: Vec<WireFinding>,
    changes: Vec<String>,
    sealed: Vec<crate::SealedCredential>,
) -> Result<Response, ApiError> {
    match outcome {
        Ok(Some(revision)) => {
            audit(gateway, person, resource, accepted, &target).await?;
            Ok(Json(RosterChange {
                revision: revision.get().to_string(),
                findings,
                changes,
                sealed,
            })
            .into_response())
        }
        Ok(None) => Err(ApiError::not_found()),
        Err(error) => match error.kind() {
            RosterErrorKind::Invalid => {
                let reason = error.to_string();
                audit(
                    gateway,
                    person,
                    resource,
                    "roster.refused",
                    &format!("{target}: {reason}"),
                )
                .await?;
                Ok((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(Refused { refused: reason }),
                )
                    .into_response())
            }
            RosterErrorKind::ReadOnly => Err(ApiError::from(GatewayError::Conflict)),
            _ => Err(ApiError::unavailable()),
        },
    }
}

/// Why a person's write of the `[secret]` record `definition` is refused: it changes a field only the gateway sets.
async fn mark_refusal(
    source: &std::sync::Arc<dyn ai6::ConfigProvider>,
    (scope, key): (&ai6::ConfigScope, &str),
    definition: &StoredRecord,
) -> Result<Option<String>, ApiError> {
    let (source, scope, key) = (source.clone(), scope.clone(), key.to_owned());
    let stored = tokio::task::spawn_blocking(move || {
        stored_record(source.as_ref(), ConfigRecord::Secret, &scope, &key)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::unavailable())?;
    Ok(crate::inline_seal::mark_change(definition, stored.as_ref()))
}

/// Why the policy in force or the system file's limits refuse `definition` as the stored `policies`
/// record; `None` for any other family, or when it stands.
async fn policy_refusal(
    gateway: &Gateway,
    record: ConfigRecord,
    definition: &StoredRecord,
) -> Option<String> {
    if record != ConfigRecord::Policies {
        return None;
    }
    let next = match definition.read::<ai6::directorates::m::policies::PoliciesRecord>() {
        Ok(next) => next,
        Err(reason) => return Some(format!("policies: {reason}")),
    };
    let policy = gateway.policies().clone();
    tokio::task::spawn_blocking(move || policy.check_record(&next).err())
        .await
        .ok()
        .flatten()
        .map(|error| format!("policies: {error}"))
}

/// What storing `records` would leave of the stored records outside the effective policy.
pub(crate) async fn judged(
    gateway: &Gateway,
    source: &std::sync::Arc<dyn ai6::ConfigProvider>,
    scope: &ai6::ConfigScope,
    records: Vec<(ConfigRecord, String, StoredRecord)>,
) -> Result<Leaves, ApiError> {
    judged_under(gateway, source, scope, records, None).await
}

/// [`judged`] under the policy `candidate` would make as the stored `policies` record, when the
/// write holds one: the records written with it are judged against the policy they arrive with,
/// and what is stored is judged against it too, so a policy that would refuse anything stored is
/// refused before it is.
pub(crate) async fn judged_under(
    gateway: &Gateway,
    source: &std::sync::Arc<dyn ai6::ConfigProvider>,
    scope: &ai6::ConfigScope,
    records: Vec<(ConfigRecord, String, StoredRecord)>,
    candidate: Option<ai6::directorates::m::policies::PoliciesRecord>,
) -> Result<Leaves, ApiError> {
    let (gateway, source, scope) = (gateway.clone(), source.clone(), scope.clone());
    tokio::task::spawn_blocking(move || {
        let policy = match &candidate {
            Some(next) => gateway
                .policies()
                .effective_with(next)
                .map_err(|_| ApiError::unavailable())?,
            None => gateway
                .effective_policy()
                .map_err(|_| ApiError::unavailable())?,
        };
        let mut leaves = judge_write(&policy, source.as_ref(), &scope, &records)
            .map_err(|_| ApiError::unavailable())?;
        if let Some(next) = &candidate {
            let stored = gateway
                .policies()
                .stored_under(next, source.as_ref())
                .map_err(|_| ApiError::unavailable())?;
            // A record written in the same change replaces the stored one, and was judged above.
            let written: Vec<String> = records
                .iter()
                .map(|(record, key, _)| {
                    if record.is_singleton() {
                        record.name().to_owned()
                    } else {
                        format!("{}:{key}", record.name())
                    }
                })
                .collect();
            for finding in stored
                .refused()
                .filter(|finding| !written.contains(&finding.section))
            {
                if !leaves
                    .refused
                    .iter()
                    .any(|held| held.line() == finding.line())
                {
                    leaves.refused.push(finding.clone());
                }
            }
        }
        Ok(leaves)
    })
    .await
    .map_err(|_| ApiError::internal())?
}

/// What the stored configuration would refuse if `next` were the stored `policies` record: the
/// findings that refuse, for a removal of the record (which leaves the default) to be judged.
pub(crate) async fn refused_by_stored(
    gateway: &Gateway,
    source: &std::sync::Arc<dyn ai6::ConfigProvider>,
    next: ai6::directorates::m::policies::PoliciesRecord,
) -> Result<Leaves, ApiError> {
    let (gateway, source) = (gateway.clone(), source.clone());
    tokio::task::spawn_blocking(move || {
        let stored = gateway
            .policies()
            .stored_under(&next, source.as_ref())
            .map_err(|_| ApiError::unavailable())?;
        Ok(Leaves {
            refused: stored.refused().cloned().collect(),
            ..Leaves::default()
        })
    })
    .await
    .map_err(|_| ApiError::internal())?
}

/// The scopes the charge records would leave uncovered once `removing` are gone and `adding` are
/// stored, of those that must stay covered: `m` and each Station the Registry knows. With `whole` false
/// only a gap the stored records did not have counts, so a roster that was already short is not
/// held against the change that removes an Operation's charge; with `whole` true, any gap does.
/// The rule is structural: neither `force` nor a policy lifts it.
async fn charge_gaps(
    gateway: &Gateway,
    source: &std::sync::Arc<dyn ai6::ConfigProvider>,
    removing: Vec<String>,
    adding: Vec<String>,
    whole: bool,
) -> Result<Vec<String>, ApiError> {
    let registry = gateway.registry.clone();
    let source = source.clone();
    tokio::task::spawn_blocking(move || -> Result<Vec<String>, ApiError> {
        let Some(roster) = roster_of(source.as_ref()) else {
            return Ok(Vec::new());
        };
        let stations: Vec<String> = match registry {
            Some(registry) => registry
                .stations(std::time::Duration::MAX)
                .map_err(|_| ApiError::unavailable())?
                .iter()
                .map(|record| record.station().to_owned())
                .collect(),
            None => Vec::new(),
        };
        let stored: Vec<String> = roster.charges().keys().cloned().collect();
        let before = ai6::directorates::m::charges::coverage_gaps(&stored, &stations);
        let candidate: Vec<String> = stored
            .into_iter()
            .filter(|scope| !removing.contains(scope))
            .chain(adding)
            .collect();
        let after = ai6::directorates::m::charges::coverage_gaps(&candidate, &stations);
        Ok(after
            .into_iter()
            .filter(|scope| whole || !before.contains(scope))
            .collect())
    })
    .await
    .map_err(|_| ApiError::internal())?
}

/// The 422 for a write that would leave `m` or a Station without a charge, audited. `force` does
/// not lift it.
async fn refused_for_gap(
    gateway: &Gateway,
    person: &Person,
    resource: &str,
    target: &str,
    gaps: &[String],
) -> Result<Response, ApiError> {
    let refused = format!(
        "M and every Station must have a charge: {}",
        gaps.join(", ")
    );
    audit(
        gateway,
        person,
        resource,
        "roster.refused",
        &format!("{target}: {refused}"),
    )
    .await?;
    Ok((StatusCode::UNPROCESSABLE_ENTITY, Json(Refused { refused })).into_response())
}

/// The 422 for a write the policy in force refuses, audited, naming each rule's layer.
pub(crate) async fn refused_by_policy(
    gateway: &Gateway,
    person: &Person,
    resource: &str,
    target: &str,
    leaves: &Leaves,
    reason: String,
) -> Result<Response, ApiError> {
    audit(
        gateway,
        person,
        resource,
        "roster.refused",
        &format!("{target}: {reason}"),
    )
    .await?;
    Ok((
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(RefusedByPolicy {
            refused: reason,
            findings: leaves
                .refused
                .iter()
                .map(ai6::directorates::m::policies::SettingFinding::to_wire)
                .collect(),
        }),
    )
        .into_response())
}

/// Why `definition` names settings that are not those of the provider it chose, against what the
/// hosts report; `None` when it is fine, or when the family has no form to judge it by.
async fn provider_refusal(
    gateway: &Gateway,
    record: ConfigRecord,
    definition: &StoredRecord,
) -> Result<Option<String>, ApiError> {
    // Kept once made: a form reads its record's type many times over, and an apply judges many records.
    let schema = crate::config_secrets::family_schema(record);
    let Some(schema) = Option::as_ref(&schema) else {
        return Ok(None);
    };
    let reports = crate::providers::every_host(gateway).await?;
    if let Err(refused) = ai6::providers::check_provider_settings(schema, definition, &reports) {
        return Ok(Some(refused));
    }
    if record == ConfigRecord::Pool {
        return Ok(ai6::directorates::q::check_pool_acceptance(definition, &reports).err());
    }
    Ok(None)
}

/// The reason a definition cannot be stored while it still holds the text `<redacted>`: the history shows a
/// credential so, and a version put back as it was shown would store the placeholder in its place.
fn placeholder_refusal(definition: &StoredRecord) -> Option<String> {
    crate::config_secrets::placeholder_at(definition).map(|path| {
        format!(
            "{path} holds the text <redacted>, which stands for a credential that is not stored here; write the credential or a reference to it"
        )
    })
}

/// `PUT /v1/user/roster/{kind}/{key}` with the record's definition as a JSON object: needs
/// `roster.manage`. 200 with the new revision, what the stored record is outside the policy in
/// force that the one it replaces was not (`findings`) and, for the `assistant` record, what it
/// redirects against the settings in force (`changes`); a trust-root record with a new finding is
/// held until `confirm=true` (`applied: false`);
/// 422 with the reason when the policy in force or the roster it would leave does not accept it
/// (`refused`, with the rule's layer, and `findings`); 409 when the source
/// takes no edits, or with `changed` when `If-Match` names a revision the record no longer has.
pub(crate) async fn put_record(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((kind, key)): Path<(String, String)>,
    Query(scoped): Query<Scoped>,
    Json(definition): Json<StoredRecord>,
) -> Result<Response, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let family = family_of(&kind)?;
    let record = family.record;
    let scope = scope_of(record, &scoped)?;
    checked_key(&key, gateway.config.unex().text.roster_key_bytes)?;
    if !definition.is_object() {
        return Err(ApiError::bad_request());
    }
    require(&gateway, &person, &family, family.manage).await?;
    let source = source(&gateway)?;
    let target = target_of(record, &scope, &key);
    let mut definition =
        restore_redacted(&gateway, &source, record, &scope, &key, definition).await?;
    // A new Operation that names no charge is given one, kept by an Agent that holds 00 on it; that
    // needs the Operation's clearance ceiling to allow 00, which a root Operation that says nothing
    // of it is given. A child that says nothing takes its parent's ceiling, which may be locked, so
    // it is never raised: it is seeded only when that ceiling is 00. One that sets a lower ceiling
    // keeps it, and is told it has no charge.
    let mut seeding_notes = Vec::new();
    let mut seeds_charge = false;
    if record == ConfigRecord::Operation && matches!(scope, ai6::ConfigScope::Global) {
        let parent = definition.get_str("parent").map(str::to_owned);
        let (probe, probe_key, probe_parent) = (source.clone(), key.clone(), parent.clone());
        let (wanted, inherited) = tokio::task::spawn_blocking(move || {
            let new = stored_record(
                probe.as_ref(),
                ConfigRecord::Operation,
                &ai6::ConfigScope::Global,
                &probe_key,
            )?
            .is_none();
            let wanted = new
                && ai6::directorates::m::seeding::operation_charge_wanted(
                    probe.as_ref(),
                    &probe_key,
                )?;
            let inherited = probe_parent.filter(|_| wanted).and_then(|parent| {
                roster_of(probe.as_ref())?
                    .operation(&parent)
                    .ok()
                    .map(|operation| operation.clearance.clone())
            });
            Ok::<_, ai6::RosterError>((wanted, inherited))
        })
        .await
        .map_err(|_| ApiError::internal())?
        .unwrap_or((false, None));
        seeds_charge = wanted;
        let inherits = definition
            .get("inherit")
            .and_then(|inherit| bool::try_from(inherit).ok())
            != Some(false);
        if seeds_charge {
            let taken = inherited.filter(|_| inherits);
            match (definition.get_str("clearance"), &parent) {
                (Some("00"), _) => {}
                (None, None) => {
                    definition.insert("clearance", "00");
                    seeding_notes.push(
                        "the Operation's clearance ceiling is 00, so the keeper of its charge can hold it"
                            .to_owned(),
                    );
                }
                (None, Some(_)) if taken.as_deref() == Some("00") => {}
                (None, Some(parent)) => {
                    seeds_charge = false;
                    seeding_notes.push(match taken {
                        Some(ceiling) => format!(
                            "no charge was seeded: the Operation takes the clearance ceiling {ceiling} from Operation {parent}, and the keeper of its charge must hold 00"
                        ),
                        None => format!(
                            "no charge was seeded: the Operation takes no clearance ceiling of 00 from Operation {parent}, and the keeper of its charge must hold 00"
                        ),
                    });
                }
                (Some(ceiling), _) => {
                    seeds_charge = false;
                    seeding_notes.push(format!(
                        "no charge was seeded: the Operation's clearance ceiling is {ceiling}, and the keeper of its charge must hold 00"
                    ));
                }
            }
        }
    }
    if let Some(refused) = placeholder_refusal(&definition) {
        audit(
            &gateway,
            &person,
            &family.resource,
            "roster.refused",
            &format!("{target}: {refused}"),
        )
        .await?;
        return Ok((StatusCode::UNPROCESSABLE_ENTITY, Json(Refused { refused })).into_response());
    }
    if let Some(refused) = provider_refusal(&gateway, record, &definition).await? {
        audit(
            &gateway,
            &person,
            &family.resource,
            "roster.refused",
            &format!("{target}: {refused}"),
        )
        .await?;
        return Ok((StatusCode::UNPROCESSABLE_ENTITY, Json(Refused { refused })).into_response());
    }
    if record == ConfigRecord::Secret
        && let Some(refused) = mark_refusal(&source, (&scope, &key), &definition).await?
    {
        audit(
            &gateway,
            &person,
            &family.resource,
            "roster.refused",
            &format!("{target}: {refused}"),
        )
        .await?;
        return Ok((StatusCode::UNPROCESSABLE_ENTITY, Json(Refused { refused })).into_response());
    }
    if let Some(refused) = policy_refusal(&gateway, record, &definition).await {
        audit(
            &gateway,
            &person,
            &family.resource,
            "roster.refused",
            &format!("{target}: {refused}"),
        )
        .await?;
        return Ok((StatusCode::UNPROCESSABLE_ENTITY, Json(Refused { refused })).into_response());
    }
    // What the policy in force says of the records this would leave, before anything is asked of a
    // Station or stored: a refusing rule answers 422, and a record of a trust-root family with a new
    // finding waits for `confirm`. A `policies` record is also judged against everything stored.
    let candidate = (record == ConfigRecord::Policies)
        .then(|| {
            definition
                .read::<ai6::directorates::m::policies::PoliciesRecord>()
                .ok()
        })
        .flatten();
    let leaves = judged_under(
        &gateway,
        &source,
        &scope,
        vec![(record, key.clone(), definition.clone())],
        candidate,
    )
    .await?;
    if let Some(reason) = leaves.refusal() {
        return refused_by_policy(
            &gateway,
            &person,
            &family.resource,
            &target,
            &leaves,
            reason,
        )
        .await;
    }
    if leaves.holds && !scoped.confirm {
        return Ok(Json(Held {
            applied: false,
            findings: leaves.wire(),
            changes: Vec::new(),
        })
        .into_response());
    }
    // A Theater on another Station's host is reached through that host's node, which grants the Stations
    // that manage the Theater what they need there: the person must be able to make that grant, and the
    // policy in force must not refuse it, before anything is stored.
    let wanted = if record == ConfigRecord::Theater {
        let wanted =
            crate::node_grants::theater_wants(&gateway, &scope, &key, Some(&definition)).await?;
        crate::node_grants::may_grant_theater(&gateway, &person, &wanted).await?;
        wanted
    } else {
        Vec::new()
    };
    // A credential a pool allows written in its record is moved into a Registry secret: the Stations are asked
    // before anything is stored, and a write nobody can be asked for is refused.
    let mut moved = None;
    if record == ConfigRecord::Pool && crate::inline_seal::allows(&definition) {
        match crate::inline_seal::prepare(
            &gateway,
            &person,
            &key,
            definition.clone(),
            (&source, &scope),
            false,
        )
        .await?
        {
            Ok(found) => moved = found,
            Err(refused) => {
                audit(
                    &gateway,
                    &person,
                    &family.resource,
                    "roster.refused",
                    &format!("{target}: {refused}"),
                )
                .await?;
                return Ok(
                    (StatusCode::UNPROCESSABLE_ENTITY, Json(Refused { refused })).into_response(),
                );
            }
        }
    }
    let (definition, secrets, sealed) = match &moved {
        Some(found) => (
            found.definition.clone(),
            found.secrets.clone(),
            found.sealed.clone(),
        ),
        None => (definition, Vec::new(), Vec::new()),
    };
    let notes = moved
        .as_ref()
        .map(|found| found.notes.clone())
        .unwrap_or_default();
    let (reverting, reverting_scope) = (source.clone(), scope.clone());
    let expected = expected_revision(&headers);
    let pool_key = key.clone();
    let theater_key = key.clone();
    let actor = crate::actor_of(&person);
    let outcome = tokio::task::spawn_blocking(move || {
        let _acting = ai6::acting_as(&actor);
        let before = (record == ConfigRecord::Operation).then(|| roster_of(source.as_ref()));
        // What an `assistant` record redirects is told against the settings in force just
        // before it, and only for an accepted edit, whose definition the source parsed the
        // same way.
        let current = (record == ConfigRecord::Assistant)
            .then(|| source.load(""))
            .transpose()?
            .map(|snapshot| snapshot.roster.assistant().clone());
        let held_pool = (record == ConfigRecord::Pool)
            .then(|| stored_record(source.as_ref(), record, &scope, &key))
            .transpose()?
            .flatten();
        // A move stores the pool and its secret records in one change that holds only while the pool is what was
        // read: the request's `If-Match`, else the record read just now. Of two writers of one account one is kept.
        let stored = if secrets.is_empty() {
            store(
                source.as_ref(),
                record,
                &scope,
                &key,
                expected.as_deref(),
                &definition,
            )?
        } else {
            store_moved(
                source.as_ref(),
                (&scope, &key),
                expected.as_deref(),
                held_pool.as_ref(),
                (&definition, &secrets),
            )?
        };
        let revision = match stored {
            Ok(revision) => revision,
            Err(changed) => return Ok(Err(changed)),
        };
        let mut changes = current
            .zip(definition.read::<AssistantSettings>().ok())
            .map(|(current, settings)| settings.redirects_from(&current))
            .unwrap_or_default();
        // The Operation is stored; a charge that cannot be seeded fails nothing.
        let seeded = if seeds_charge {
            ai6::directorates::m::seeding::seed_operation_charge(source.as_ref(), &key)
                .map_err(|error| {
                    eprintln!(
                        "universal-exports: the charge of Operation {key:?} was not seeded: {error}"
                    );
                })
                .unwrap_or_default()
        } else {
            ai6::directorates::m::seeding::Seeded::default()
        };
        if !seeded.is_empty() {
            changes.push(format!("seeded {}", seeded.target()));
        }
        let ceilings = before
            .map(|before| ceiling_changes(before, roster_of(source.as_ref())))
            .unwrap_or_default();
        changes.extend(ceilings.iter().cloned());
        Ok(Ok((revision, changes, ceilings, seeded)))
    })
    .await
    .map_err(|_| ApiError::internal())?;
    let (outcome, changes, ceilings, seeded) = match outcome {
        Ok(Ok((revision, changes, ceilings, seeded))) => {
            (Ok(Some(revision)), changes, ceilings, seeded)
        }
        Ok(Err(changed)) => {
            crate::inline_seal::revert(
                &gateway,
                &person,
                moved.as_ref(),
                &reverting,
                &reverting_scope,
            )
            .await?;
            return Ok(changed_response(changed));
        }
        Err(error) => {
            crate::inline_seal::revert(
                &gateway,
                &person,
                moved.as_ref(),
                &reverting,
                &reverting_scope,
            )
            .await?;
            (
                Err(error),
                Vec::new(),
                Vec::new(),
                ai6::directorates::m::seeding::Seeded::default(),
            )
        }
    };
    let changes = if outcome.is_ok() {
        // The record is stored: nothing below may fail the answer. The moved secrets are audited, and the ones this
        // write no longer names are retired.
        for credential in &sealed {
            let secret_target =
                target_of(ConfigRecord::Secret, &reverting_scope, &credential.secret);
            if let Err(error) = audit(
                &gateway,
                &person,
                "config:secret",
                "roster.update",
                &secret_target,
            )
            .await
            {
                eprintln!(
                    "universal-exports: the audit row of the moved secret {:?} could not be written: {}",
                    credential.secret, error.message
                );
            }
        }
        if record == ConfigRecord::Pool {
            crate::inline_seal::after_write(&reverting, &reverting_scope, &pool_key).await;
        }
        let mut changes = changes;
        changes.extend(notes);
        changes.extend(seeding_notes);
        if record == ConfigRecord::Theater {
            changes.extend(
                crate::node_grants::reconcile_theater(
                    &gateway,
                    &person,
                    &reverting_scope,
                    &theater_key,
                    &wanted,
                )
                .await,
            );
        }
        changes
    } else {
        changes
    };
    // The audit row names the person who set it (its actor) and what the pool now differs by.
    let target = if record == ConfigRecord::Pool && !leaves.new.is_empty() {
        format!(
            "{target}, outside policy: {}",
            leaves
                .new
                .iter()
                .map(ai6::directorates::m::policies::SettingFinding::line)
                .collect::<Vec<_>>()
                .join("; ")
        )
    } else {
        target
    };
    let audited_target = target.clone();
    let response = settle(
        &gateway,
        &person,
        &family.resource,
        target,
        outcome,
        "roster.update",
        leaves.wire(),
        changes,
        sealed,
    )
    .await?;
    audit_ceilings(
        &gateway,
        &person,
        &family.resource,
        &audited_target,
        &ceilings,
    )
    .await?;
    if !seeded.is_empty() {
        audit(
            &gateway,
            &person,
            ai6::directorates::m::seeding::SEEDED_RESOURCE,
            ai6::directorates::m::seeding::SEEDED_ACTION,
            &seeded.target(),
        )
        .await?;
    }
    Ok(response)
}

/// `DELETE /v1/user/roster/{kind}/{key}`: needs `roster.manage`. 200 with the new revision;
/// 404 when there is no such record; 422 when the roster left would not be acceptable (an
/// Agent another extends, say); 409 with `changed` as for `PUT`.
pub(crate) async fn remove_record(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((kind, key)): Path<(String, String)>,
    Query(scoped): Query<Scoped>,
) -> Result<Response, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let family = family_of(&kind)?;
    let record = family.record;
    let scope = scope_of(record, &scoped)?;
    checked_key(&key, gateway.config.unex().text.roster_key_bytes)?;
    require(&gateway, &person, &family, family.manage).await?;
    let source = source(&gateway)?;
    let target = target_of(record, &scope, &key);
    let expected = expected_revision(&headers);
    let force = scoped.force;
    // Nothing leaves `m` or a known Station without a charge; `force` does not lift it.
    if record == ConfigRecord::Charge {
        let gaps = charge_gaps(&gateway, &source, vec![key.clone()], Vec::new(), false).await?;
        if !gaps.is_empty() {
            return refused_for_gap(&gateway, &person, &family.resource, &target, &gaps).await;
        }
    }
    // Without its record the policy is the shipped `default`: what that would refuse of what is
    // stored is refused before the record is removed.
    if record == ConfigRecord::Policies {
        let leaves = refused_by_stored(
            &gateway,
            &source,
            ai6::directorates::m::policies::PoliciesRecord::default(),
        )
        .await?;
        if let Some(reason) = leaves.refusal() {
            return refused_by_policy(
                &gateway,
                &person,
                &family.resource,
                &target,
                &leaves,
                reason,
            )
            .await;
        }
    }
    let (retiring, retiring_scope, retiring_key) = (source.clone(), scope.clone(), key.clone());
    let actor = crate::actor_of(&person);
    let outcome = tokio::task::spawn_blocking(move || -> Result<Removal, RosterError> {
        let _acting = ai6::acting_as(&actor);
        if let Some(expected) = expected {
            let now = token(stored_record(source.as_ref(), record, &scope, &key)?.as_ref());
            if now != expected {
                return Ok(Removal::Stale(Changed { changed: now }));
            }
        }
        let names = match ai6::directorates::m::config::references_to(
            source.as_ref(),
            record,
            &scope,
            &key,
        ) {
            Ok(names) => names,
            Err(error) if error.kind() == RosterErrorKind::Invalid => return Ok(Removal::Gone),
            Err(error) => return Err(error),
        };
        let names: Vec<String> = names.iter().map(ToString::to_string).collect();
        if !names.is_empty() && !force {
            return Ok(Removal::Named(names));
        }
        let before = (record == ConfigRecord::Operation).then(|| roster_of(source.as_ref()));
        Ok(match source.remove(record, &scope, &key)? {
            Some(revision) => {
                let ceilings = before
                    .map(|before| ceiling_changes(before, roster_of(source.as_ref())))
                    .unwrap_or_default();
                Removal::Removed(revision, names, ceilings)
            }
            None => Removal::Gone,
        })
    })
    .await
    .map_err(|_| ApiError::internal())?;
    match outcome {
        Ok(Removal::Stale(changed)) => Ok(changed_response(changed)),
        Ok(Removal::Gone) => Err(ApiError::not_found()),
        Ok(Removal::Named(names)) => {
            let reason = format!("still named by {}; change those first", names.join(", "));
            audit(
                &gateway,
                &person,
                &family.resource,
                "roster.refused",
                &format!("{target}: {reason}"),
            )
            .await?;
            Ok((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(Refused { refused: reason }),
            )
                .into_response())
        }
        Ok(Removal::Removed(revision, names, ceilings)) => {
            if record == ConfigRecord::Pool {
                crate::inline_seal::after_write(&retiring, &retiring_scope, &retiring_key).await;
            }
            let mut changes = ceilings.clone();
            if record == ConfigRecord::Theater {
                changes.extend(
                    crate::node_grants::reconcile_theater(
                        &gateway,
                        &person,
                        &retiring_scope,
                        &retiring_key,
                        &[],
                    )
                    .await,
                );
            }
            let ceilings_target = target.clone();
            let target = if names.is_empty() {
                target
            } else {
                format!("{target}, forced: still named by {}", names.join(", "))
            };
            let response = settle(
                &gateway,
                &person,
                &family.resource,
                target,
                Ok(Some(revision)),
                "roster.remove",
                Vec::new(),
                changes,
                Vec::new(),
            )
            .await?;
            audit_ceilings(
                &gateway,
                &person,
                &family.resource,
                &ceilings_target,
                &ceilings,
            )
            .await?;
            Ok(response)
        }
        Err(error) => {
            settle(
                &gateway,
                &person,
                &family.resource,
                target,
                Err(error),
                "roster.remove",
                Vec::new(),
                Vec::new(),
                Vec::new(),
            )
            .await
        }
    }
}

/// What a removal came to.
enum Removal {
    /// The record has another revision than `If-Match` named.
    Stale(Changed),
    /// There is no such record.
    Gone,
    /// Other records name it, and the request did not force.
    Named(Vec<String>),
    /// Removed, what still named it, and what the removal does to the ceilings under it.
    Removed(ai6::ConfigRevision, Vec<String>, Vec<String>),
}

/// An edit held back because a record of a trust-root family has a finding the stored one does not;
/// repeat it with `confirm=true`.
#[derive(Serialize)]
struct Held {
    applied: bool,
    findings: Vec<WireFinding>,
    changes: Vec<String>,
}

/// A request to store records of any served families together.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ApplyRequest {
    /// A Station's own records, for the families that have them; absent: the global ones.
    station: Option<String>,
    /// Check and report; store nothing.
    #[serde(default)]
    dry_run: bool,
    /// Store though a record of a trust-root family has a finding the stored one does not.
    #[serde(default)]
    confirm: bool,
    /// The records, as `kind/key`, an apply may replace whole: one that removes fields the stored
    /// record holds is refused unless it is named here.
    #[serde(default)]
    replace: Vec<String>,
    /// What to do with a Station's own `plugin` record that pins another digest than a global one
    /// this writes: `keep` (the default) lists it, `replace` rewrites it where that Station
    /// reported the new library.
    #[serde(default)]
    station_pins: StationPins,
    records: Vec<ApplyRecord>,
}

/// What an apply of global `plugin` records does with Station records that shadow them.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StationPins {
    /// List them, change none.
    #[default]
    Keep,
    /// Rewrite each where that Station reported the new library's digest.
    Replace,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyRecord {
    /// The family's name or its plural.
    kind: String,
    key: String,
    definition: StoredRecord,
    /// The revision the document was read at (`0`: there was none); the apply stores nothing
    /// when the stored record has another by then.
    #[serde(default)]
    revision: Option<String>,
}

/// One record of an apply, and what it came to.
#[derive(Serialize)]
struct AppliedRecord {
    kind: String,
    key: String,
    /// `created`, `changed` or `unchanged`.
    change: &'static str,
    /// The record's revision once stored.
    revision: String,
    /// The fields it removes and changes, and what an Operation loses with them.
    #[serde(flatten)]
    fields: crate::apply_diff::FieldDiff,
}

/// What an apply came to.
#[derive(Serialize)]
struct Applied {
    /// Whether the records are stored: false for a dry run, and for records with a new finding in a
    /// trust-root family until the request is repeated with `confirm`.
    applied: bool,
    /// The configuration revision stored at; absent when nothing was stored.
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<String>,
    records: Vec<AppliedRecord>,
    /// What the records leave outside the policy in force that the stored ones were not.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    findings: Vec<WireFinding>,
    /// What else the records change: what the `assistant` record redirects, what a stored
    /// Operation does to the ceilings under it (a subtree cap raised, a lock dropped or raised),
    /// and what a dry run would seal.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    changes: Vec<String>,
    /// The credentials moved out of pool records into Registry secrets, each with the request to read the answer of.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sealed: Vec<crate::SealedCredential>,
    /// Pins the stored records leave unable to take what they are pinned to (a sleeper's Agent
    /// that lost the role it asks for); the records are stored all the same.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
}

/// The lines about the Stations whose own `plugin` record pins another digest than `plugins`, the
/// global records an apply writes: listed, and under `replace` rewritten where the Station reported
/// the new library. A Station that reported nothing keeps its record. The second is the records
/// rewritten, as an audit row names each.
async fn station_pin_lines(
    gateway: &Gateway,
    person: &Person,
    source: &std::sync::Arc<dyn ai6::ConfigProvider>,
    plugins: &[(String, StoredRecord)],
    mode: StationPins,
) -> Result<(Vec<String>, Vec<String>), ApiError> {
    if plugins.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let actor = crate::actor_of(person);
    let registry = gateway.registry.clone();
    let (source, plugins) = (source.clone(), plugins.to_vec());
    tokio::task::spawn_blocking(move || -> Result<(Vec<String>, Vec<String>), ApiError> {
        let _acting = ai6::acting_as(&actor);
        let conflicts = ai6::station_pin_conflicts(source.as_ref(), &plugins)
            .map_err(|_| ApiError::unavailable())?;
        if conflicts.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let (replaced, left) = match (mode, registry) {
            (StationPins::Replace, Some(registry)) => {
                let reports =
                    ai6::reported_libraries(registry.as_ref()).map_err(|_| ApiError::internal())?;
                ai6::replace_station_pins(source.as_ref(), conflicts, &plugins, &reports)
                    .map_err(|_| ApiError::unavailable())?
            }
            _ => (Vec::new(), conflicts),
        };
        let mut lines: Vec<String> = replaced
            .iter()
            .map(|pin| format!("replaced {pin}"))
            .collect();
        lines.extend(left.iter().map(|pin| {
            format!("kept {pin}: the Station's own record keeps overriding the global one")
        }));
        let rewritten = replaced
            .iter()
            .map(|pin| {
                let scope = ai6::ConfigScope::Station(pin.station.clone());
                target_of(ConfigRecord::Plugin, &scope, &pin.file)
            })
            .collect();
        Ok((lines, rewritten))
    })
    .await
    .map_err(|_| ApiError::internal())?
}

/// `POST /v1/user/resources/apply`: stores records of any served families in one transaction,
/// all or none. Needs the family's manage action for each family named, and audits each record
/// stored or refused. 200 with what each came to; 422 with the reason when the configuration it
/// would leave is not acceptable; 409 when the source takes no edits.
pub(crate) async fn apply(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Json(request): Json<ApplyRequest>,
) -> Result<Response, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    if request.records.is_empty() {
        return Err(ApiError::invalid("the request holds no records".to_owned()));
    }
    let key_bytes = gateway.config.unex().text.roster_key_bytes;
    let mut records: Vec<(Family, String, StoredRecord)> = Vec::new();
    // The revision each record says it was read at.
    let mut named: Vec<(ConfigRecord, String, String)> = Vec::new();
    for entry in request.records {
        let family = family_of(&entry.kind)
            .map_err(|_| ApiError::invalid(format!("no kind {:?} is managed here", entry.kind)))?;
        checked_key(&entry.key, key_bytes)?;
        if !entry.definition.is_object() {
            return Err(ApiError::invalid(format!(
                "{} {}: a record is a table",
                family.record, entry.key
            )));
        }
        if records
            .iter()
            .any(|(other, key, _)| other.record == family.record && *key == entry.key)
        {
            return Err(ApiError::invalid(format!(
                "{} {} is given twice",
                family.record, entry.key
            )));
        }
        if let Some(revision) = entry.revision {
            named.push((family.record, entry.key.clone(), revision));
        }
        records.push((family, entry.key, entry.definition));
    }
    let scoped = Scoped {
        station: request.station,
        force: false,
        confirm: false,
    };
    let mut seen = Vec::new();
    for (family, _, _) in &records {
        if !seen.contains(&family.record) {
            seen.push(family.record);
            require(&gateway, &person, family, family.manage).await?;
            scope_of(family.record, &scoped).map_err(|_| {
                ApiError::invalid(format!(
                    "{} has no records of a Station's own",
                    family.record
                ))
            })?;
        }
    }
    let scope = match scoped.station.as_deref() {
        Some(id) => ai6::ConfigScope::Station(id.to_owned()),
        None => ai6::ConfigScope::Global,
    };
    let source = source(&gateway)?;
    // An apply that states M's charge or a Station's is a statement about coverage: it leaves none of `m`
    // and the known Stations without a charge. An Operation's charge alone is judged as a put is.
    let charge_keys: Vec<String> = records
        .iter()
        .filter(|(family, key, _)| {
            family.record == ConfigRecord::Charge && (key == "m" || key.starts_with("station:"))
        })
        .map(|(_, key, _)| key.clone())
        .collect();
    if !charge_keys.is_empty() {
        let gaps = charge_gaps(&gateway, &source, Vec::new(), charge_keys, true).await?;
        if !gaps.is_empty() {
            return refused_for_gap(&gateway, &person, "config:charge", "charges", &gaps).await;
        }
    }
    // A record read and written back sends `<redacted>` where a credential was: that leaves the stored one as it was.
    for (family, key, definition) in &mut records {
        *definition = restore_redacted(
            &gateway,
            &source,
            family.record,
            &scope,
            key,
            definition.clone(),
        )
        .await?;
    }
    for (family, key, definition) in &records {
        if let Some(refused) = placeholder_refusal(definition) {
            let target = format!("{} {key}", family.record.name());
            audit(
                &gateway,
                &person,
                &family.resource,
                "roster.refused",
                &format!("{target}: {refused}"),
            )
            .await?;
            return Ok((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(Refused {
                    refused: format!("{target}: {refused}"),
                }),
            )
                .into_response());
        }
        if let Some(refused) = provider_refusal(&gateway, family.record, definition).await? {
            let target = format!("{} {key}", family.record.name());
            audit(
                &gateway,
                &person,
                &family.resource,
                "roster.refused",
                &format!("{target}: {refused}"),
            )
            .await?;
            return Ok((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(Refused {
                    refused: format!("{target}: {refused}"),
                }),
            )
                .into_response());
        }
    }
    for (family, key, definition) in &records {
        if family.record == ConfigRecord::Secret
            && let Some(refused) = mark_refusal(&source, (&scope, key), definition).await?
        {
            let target = format!("{} {key}", family.record.name());
            audit(
                &gateway,
                &person,
                &family.resource,
                "roster.refused",
                &format!("{target}: {refused}"),
            )
            .await?;
            return Ok((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(Refused {
                    refused: format!("{target}: {refused}"),
                }),
            )
                .into_response());
        }
    }
    for (family, key, definition) in &records {
        if let Some(refused) = policy_refusal(&gateway, family.record, definition).await {
            let target = format!("{} {key}", family.record.name());
            audit(
                &gateway,
                &person,
                &family.resource,
                "roster.refused",
                &format!("{target}: {refused}"),
            )
            .await?;
            return Ok((
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(Refused {
                    refused: format!("{target}: {refused}"),
                }),
            )
                .into_response());
        }
    }
    let (dry_run, confirm) = (request.dry_run, request.confirm);
    let mut replace: Vec<(ConfigRecord, String)> = Vec::new();
    for entry in &request.replace {
        let (kind, key) = entry
            .split_once('/')
            .ok_or_else(|| ApiError::invalid(format!("replace {entry:?}: write it as kind/key")))?;
        let family = family_of(kind)
            .map_err(|_| ApiError::invalid(format!("replace {entry:?}: no such kind")))?;
        replace.push((family.record, key.to_owned()));
    }
    let registry = gateway.registry.clone();
    let station_pins = request.station_pins;
    let plugins: Vec<(String, StoredRecord)> = if scope == ai6::ConfigScope::Global {
        records
            .iter()
            .filter(|(family, _, _)| family.record == ConfigRecord::Plugin)
            .map(|(_, key, definition)| (key.clone(), definition.clone()))
            .collect()
    } else {
        Vec::new()
    };
    // What the policy in force says of the records this would leave, read before anything is asked of a Station:
    // a refusing rule answers 422 (a dry run included), and records held for `confirm` ask nothing. When the
    // apply holds a `policies` record, the others are judged against the policy it makes, and everything stored
    // is judged against it too.
    let candidate = records
        .iter()
        .find(|(family, _, _)| family.record == ConfigRecord::Policies)
        .and_then(|(_, _, definition)| {
            definition
                .read::<ai6::directorates::m::policies::PoliciesRecord>()
                .ok()
        });
    let leaves = judged_under(
        &gateway,
        &source,
        &scope,
        records
            .iter()
            .map(|(family, key, definition)| (family.record, key.clone(), definition.clone()))
            .collect(),
        candidate,
    )
    .await?;
    if let Some(reason) = leaves.refusal() {
        for (family, key, _) in &records {
            audit(
                &gateway,
                &person,
                &family.resource,
                "roster.refused",
                &format!("{} {key}: {reason}", family.record.name()),
            )
            .await?;
        }
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(RefusedByPolicy {
                refused: reason,
                findings: leaves
                    .refused
                    .iter()
                    .map(ai6::directorates::m::policies::SettingFinding::to_wire)
                    .collect(),
            }),
        )
            .into_response());
    }
    let hold = leaves.holds_apply && !confirm && !dry_run;
    let findings = leaves.wire();
    // The pools as they are stored, for the values a write replaces, and the credentials the pools given here move
    // into Registry secrets: asked of the Stations before anything is stored (nothing is asked for a dry run, and the
    // asks are taken back when the records are held for `confirm` or refused).
    let olds: Vec<(String, StoredRecord)> = {
        let (source, scope, keys) = (
            source.clone(),
            scope.clone(),
            records
                .iter()
                .filter(|(family, _, _)| family.record == ConfigRecord::Pool)
                .map(|(_, key, _)| key.clone())
                .collect::<Vec<_>>(),
        );
        tokio::task::spawn_blocking(move || {
            keys.into_iter()
                .filter_map(|key| {
                    stored_record(source.as_ref(), ConfigRecord::Pool, &scope, &key)
                        .ok()
                        .flatten()
                        .map(|old| (key, old))
                })
                .collect()
        })
        .await
        .map_err(|_| ApiError::internal())?
    };
    let mut moves: Vec<Moved> = Vec::new();
    let mut would: Vec<String> = Vec::new();
    let mut sealed: Vec<crate::SealedCredential> = Vec::new();
    let mut moved_secrets: Vec<(Family, String, StoredRecord)> = Vec::new();
    // What the stored records must still be for the move to hold: each moved pool as it was read, each secret new.
    let mut expected: Vec<(ConfigRecord, String, Option<StoredRecord>)> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for (family, key, definition) in &mut records {
        if family.record != ConfigRecord::Pool || !crate::inline_seal::allows(definition) {
            continue;
        }
        let ask = !dry_run && !hold;
        let found = match crate::inline_seal::prepare(
            &gateway,
            &person,
            key,
            definition.clone(),
            (&source, &scope),
            !ask,
        )
        .await
        {
            Ok(Ok(found)) => found,
            Ok(Err(refused)) => {
                let target = format!("{} {key}", family.record.name());
                crate::inline_seal::revert_all(&gateway, &person, &moves, &source, &scope).await?;
                audit(
                    &gateway,
                    &person,
                    &family.resource,
                    "roster.refused",
                    &format!("{target}: {refused}"),
                )
                .await?;
                return Ok((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(Refused {
                        refused: format!("{target}: {refused}"),
                    }),
                )
                    .into_response());
            }
            Err(error) => {
                crate::inline_seal::revert_all(&gateway, &person, &moves, &source, &scope).await?;
                return Err(error);
            }
        };
        let Some(found) = found else {
            continue;
        };
        would.extend(found.would.iter().cloned());
        if ask {
            *definition = found.definition.clone();
            sealed.extend(found.sealed.iter().cloned());
            notes.extend(found.notes.iter().cloned());
            expected.push((
                ConfigRecord::Pool,
                key.clone(),
                olds.iter()
                    .find(|(held, _)| held == key)
                    .map(|(_, old)| old.clone()),
            ));
            for (name, record) in &found.secrets {
                // The record was written retired, before the value was asked, and is stored live with the pool.
                expected.push((
                    ConfigRecord::Secret,
                    name.clone(),
                    Some(record.clone().with("retired", true)),
                ));
                moved_secrets.push((family_of("secrets")?, name.clone(), record.clone()));
            }
            moves.push(found);
        }
    }
    records.extend(moved_secrets);
    let held: Vec<(ConfigRecord, String, StoredRecord)> = records
        .iter()
        .map(|(family, key, definition)| (family.record, key.clone(), definition.clone()))
        .collect();
    let read_scope = scope.clone();
    let (stored_source, stored_scope) = (source.clone(), scope.clone());
    // What was found before anything was asked decides: the store step does not decide again on what it
    // finds then, which another writer may have changed in between.
    // Backstop: a pool that allows credentials in its record is never stored with one still in it.
    let reports = if dry_run {
        Vec::new()
    } else {
        crate::providers::every_host(&gateway).await?
    };
    #[cfg(test)]
    {
        let keys: Vec<String> = held.iter().map(|(_, key, _)| key.clone()).collect();
        let between = tests_between()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(between) = between {
            between(source.as_ref(), &keys);
        }
    }
    let actor = crate::actor_of(&person);
    let (diffs, outcome) = tokio::task::spawn_blocking(move || {
        let _acting = ai6::acting_as(&actor);
        let mut diffs: Vec<(ConfigRecord, String, crate::apply_diff::FieldDiff)> = Vec::new();
        let outcome = (|| -> Result<Applying, RosterError> {
        let mut changes = Vec::new();
        let mut stored = Vec::new();
        // The exposure an Operation record leads to is read off the records the roster would hold
        // with the document laid over them, by the code that enforces it.
        let proposed_operations: Vec<(String, StoredRecord)> = held
            .iter()
            .filter(|(record, _, _)| *record == ConfigRecord::Operation)
            .map(|(_, key, definition)| (key.clone(), definition.clone()))
            .collect();
        let stored_operations = if proposed_operations.is_empty() {
            None
        } else {
            let operations = source
                .definitions(ConfigRecord::Operation, &read_scope)
                .map(|found| found.records);
            let settings = source
                .definitions(ConfigRecord::Roster, &read_scope)
                .ok()
                .and_then(|found| found.records.into_iter().next())
                .map(|(_, definition)| definition);
            operations.ok().map(|operations| (operations, settings))
        };
        let proposed_settings = held
            .iter()
            .find(|(record, _, _)| *record == ConfigRecord::Roster)
            .map(|(_, _, definition)| definition.clone());
        for (record, key, definition) in &held {
            let now = stored_record(source.as_ref(), *record, &read_scope, key)?;
            let change = match &now {
                None => "created",
                Some(now) if now == definition => "unchanged",
                Some(_) => "changed",
            };
            changes.push((*record, key.clone(), change, token(Some(definition))));
            if change != "unchanged" {
                stored.push((*record, key.clone(), definition.clone()));
            }
            // A secret this apply sealed is stored retired until its pool is: storing it live drops
            // that mark, which no document wrote.
            let sealed_here = *record == ConfigRecord::Secret
                && expected.iter().any(|(kind, held, _)| kind == record && held == key);
            let was = now
                .as_ref()
                .filter(|_| change == "changed" && !sealed_here);
            let mut fields = match was {
                Some(was) => crate::apply_diff::diff(was, definition),
                None => crate::apply_diff::FieldDiff::default(),
            };
            if *record == ConfigRecord::Operation && change != "unchanged" {
                if let Some(was) = was {
                    let (sources, sleepers) = crate::apply_diff::lost_by(was, definition);
                    let missions = standing_missions(registry.as_deref(), key, &sleepers);
                    fields.loses = crate::apply_diff::loss_lines(&sources, &sleepers, &missions);
                }
                if let Some((operations, settings)) = &stored_operations {
                    fields.exposure = crate::apply_diff::exposure_change(
                        operations,
                        &proposed_operations,
                        (settings.as_ref(), proposed_settings.as_ref().or(settings.as_ref())),
                        key,
                    );
                }
            }
            if was.is_some() || fields.exposure.is_some() {
                diffs.push((*record, key.clone(), fields));
            }
        }
        // A record read at a revision is stored only while it is still at it.
        let mut checks = expected.clone();
        for (record, key, revision) in &named {
            let now = stored_record(source.as_ref(), *record, &read_scope, key)?;
            let current = token(now.as_ref());
            if current != *revision {
                return Ok(Applying::Stale(*record, key.clone(), current));
            }
            checks.push((*record, key.clone(), now));
        }
        // A record that removes what the stored one holds is stored only when the apply names it.
        let unreplaced: Vec<String> = diffs
            .iter()
            .filter(|(record, key, fields)| {
                !fields.removed.is_empty()
                    && !replace.iter().any(|(r, k)| r == record && k == key)
            })
            .map(|(record, key, fields)| {
                format!(
                    "{} {key} would lose {}: add the fields to the document, or repeat with --replace {}/{key}",
                    record.name(),
                    fields.removed.join(", "),
                    record.name()
                )
            })
            .collect();
        if !unreplaced.is_empty() && !dry_run {
            return Ok(Applying::Removes(unreplaced));
        }
        // What an `assistant` record redirects is told against the settings in force just before it.
        let mut said: Vec<String> = unreplaced
            .into_iter()
            .map(|line| format!("would be refused: {line}"))
            .collect();
        for (record, _, definition) in &stored {
            if *record == ConfigRecord::Assistant
                && let Ok(settings) = definition.read::<AssistantSettings>()
            {
                let current = source.load("")?.roster.assistant().clone();
                said.extend(settings.redirects_from(&current));
            }
        }
        if stored.is_empty() {
            return Ok(Applying::Done(changes, None, said, Vec::new(), Vec::new(), Vec::new()));
        }
        if dry_run || hold {
            source.check_all(&read_scope, &stored)?;
            return Ok(Applying::Held(changes, said));
        }
        for (record, key, definition) in &stored {
            if *record == ConfigRecord::Pool
                && crate::inline_seal::allows(definition)
                && !matches!(
                    ai6::directorates::q::inline_seal::inline_credentials(definition, &reports),
                    Ok(left) if left.is_empty()
                )
            {
                return Ok(Applying::Unmoved(key.clone()));
            }
        }
        if !said.is_empty() && !confirm {
            source.check_all(&read_scope, &stored)?;
            return Ok(Applying::Held(changes, said));
        }
        let now = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs()),
        )
        .unwrap_or(0);
        let lines = |roster: &ai6::Roster| -> Vec<String> {
            roster
                .pin_problems(now)
                .iter()
                .map(ai6::PinProblem::line)
                .collect()
        };
        let before_roster = stored
            .iter()
            .any(|(record, _, _)| *record == ConfigRecord::Operation)
            .then(|| roster_of(source.as_ref()));
        let before = source
            .load("")
            .map(|held| lines(&held.roster))
            .unwrap_or_default();
        // A new global Operation is given its charge as the record route gives one: once, and only
        // where the Operation has none and the roster has an Agent to keep it.
        let mut new_operations = Vec::new();
        if read_scope == ai6::ConfigScope::Global {
            for (record, key, change, _) in &changes {
                if *record == ConfigRecord::Operation
                    && *change == "created"
                    && ai6::directorates::m::seeding::operation_charge_wanted(source.as_ref(), key)?
                {
                    new_operations.push(key.clone());
                }
            }
        }
        // A move holds only while each pool is what it was read as, and each secret is new.
        let revision = if checks.is_empty() {
            source.put_all(&read_scope, &stored)?
        } else {
            source.put_all_if(&read_scope, &stored, &checks)?
        };
        let mut seeded_targets = Vec::new();
        for key in &new_operations {
            // The keeper holds 00 on the Operation alone, which its ceiling must allow. An apply
            // writes only what its document says, so a ceiling it leaves out is not raised.
            let ceiling = roster_of(source.as_ref())
                .and_then(|roster| roster.operation(key).ok().map(|op| op.clearance.clone()));
            if ceiling.as_deref() != Some("00") {
                said.push(format!(
                    "no charge was seeded for Operation {key}: its clearance ceiling is {}, and the keeper of its charge must hold 00; write `clearance = \"00\"` in the record or add its charge",
                    ceiling.as_deref().unwrap_or("not known"),
                ));
                continue;
            }
            // The Operation is stored; a charge that cannot be seeded fails nothing.
            match ai6::directorates::m::seeding::seed_operation_charge(source.as_ref(), key) {
                Ok(seeded) if !seeded.is_empty() => {
                    said.push(format!("seeded {}", seeded.target()));
                    seeded_targets.push(seeded.target());
                }
                Ok(_) => {}
                Err(error) => eprintln!(
                    "universal-exports: the charge of Operation {key:?} was not seeded: {error}"
                ),
            }
        }
        let ceilings = before_roster
            .map(|before| ceiling_changes(before, roster_of(source.as_ref())))
            .unwrap_or_default();
        said.extend(ceilings.iter().cloned());
        let warnings = source
            .load("")
            .map(|held| lines(&held.roster))
            .unwrap_or_default()
            .into_iter()
            .filter(|line| !before.contains(line))
            .collect();
        Ok(Applying::Done(changes, revision, said, warnings, ceilings, seeded_targets))
        })();
        (diffs, outcome)
    })
    .await
    .map_err(|_| ApiError::internal())?;
    let targets: Vec<(String, String)> = records
        .iter()
        .map(|(family, key, _)| {
            (
                family.resource.clone(),
                target_of(family.record, &scope, key),
            )
        })
        .collect();
    let view = |changes: Vec<(ConfigRecord, String, &'static str, String)>| {
        changes
            .into_iter()
            .map(|(record, key, change, revision)| AppliedRecord {
                kind: record.name().to_owned(),
                fields: diffs
                    .iter()
                    .find(|(kind, held, _)| *kind == record && *held == key)
                    .map(|(_, _, fields)| fields.clone())
                    .unwrap_or_default(),
                key,
                change,
                revision,
            })
            .collect::<Vec<_>>()
    };
    match outcome {
        Ok(Applying::Stale(record, key, changed)) => {
            crate::inline_seal::revert_all(
                &gateway,
                &person,
                &moves,
                &stored_source,
                &stored_scope,
            )
            .await?;
            let target = format!("{} {key}", record.name());
            audit(
                &gateway,
                &person,
                &format!("config:{}", record.name()),
                "roster.refused",
                &format!("{target}: read at a revision it no longer has"),
            )
            .await?;
            Ok((
                StatusCode::CONFLICT,
                Json(StaleRecord {
                    stale: format!("{}/{key}", record.name()),
                    changed,
                }),
            )
                .into_response())
        }
        Ok(Applying::Removes(lines)) => {
            crate::inline_seal::revert_all(
                &gateway,
                &person,
                &moves,
                &stored_source,
                &stored_scope,
            )
            .await?;
            let refused = lines.join("; ");
            for (resource, target) in &targets {
                audit(
                    &gateway,
                    &person,
                    resource,
                    "roster.refused",
                    &format!("{target}: {refused}"),
                )
                .await?;
            }
            Ok((StatusCode::UNPROCESSABLE_ENTITY, Json(Refused { refused })).into_response())
        }
        Ok(Applying::Unmoved(key)) => {
            crate::inline_seal::revert_all(
                &gateway,
                &person,
                &moves,
                &stored_source,
                &stored_scope,
            )
            .await?;
            let refused = format!(
                "pool {key}: a credential written in the record was not moved into a Registry secret, and nothing is stored with one in it"
            );
            audit(
                &gateway,
                &person,
                "config:pool",
                "roster.refused",
                &format!("pool {key}: {refused}"),
            )
            .await?;
            Ok((StatusCode::UNPROCESSABLE_ENTITY, Json(Refused { refused })).into_response())
        }
        Ok(Applying::Held(changes, mut said)) => {
            crate::inline_seal::revert_all(
                &gateway,
                &person,
                &moves,
                &stored_source,
                &stored_scope,
            )
            .await?;
            let (shadowed, _) = station_pin_lines(
                &gateway,
                &person,
                &stored_source,
                &plugins,
                StationPins::Keep,
            )
            .await?;
            said.extend(would);
            Ok(Json(Applied {
                applied: false,
                revision: None,
                records: view(changes),
                findings,
                changes: said,
                sealed: Vec::new(),
                warnings: shadowed,
            })
            .into_response())
        }
        Ok(Applying::Done(changes, revision, said, warnings, ceilings, seeded_targets)) => {
            for target in &seeded_targets {
                if let Err(error) = audit(
                    &gateway,
                    &person,
                    ai6::directorates::m::seeding::SEEDED_RESOURCE,
                    ai6::directorates::m::seeding::SEEDED_ACTION,
                    target,
                )
                .await
                {
                    eprintln!(
                        "universal-exports: the audit row of the seeding of {target} could not be written: {}",
                        error.message
                    );
                }
            }
            // The records are stored: nothing below may fail the answer.
            for ((resource, target), (_, _, change, _)) in targets.iter().zip(&changes) {
                if *change != "unchanged"
                    && let Err(error) =
                        audit(&gateway, &person, resource, "roster.update", target).await
                {
                    eprintln!(
                        "universal-exports: the audit row of {target} could not be written: {}",
                        error.message
                    );
                }
            }
            let mut warnings = warnings;
            match station_pin_lines(&gateway, &person, &stored_source, &plugins, station_pins).await
            {
                Ok((lines, rewritten)) => {
                    warnings.extend(lines);
                    for target in &rewritten {
                        if let Err(error) =
                            audit(&gateway, &person, "config:plugin", "roster.update", target).await
                        {
                            eprintln!(
                                "universal-exports: the audit row of {target} could not be written: {}",
                                error.message
                            );
                        }
                    }
                }
                Err(_) => warnings.push(
                    "the Stations' own plugin records could not be read, or not all rewritten: \
                     apply this again to see which override it"
                        .to_owned(),
                ),
            }
            let first = targets
                .iter()
                .zip(&changes)
                .find(|(_, (record, _, change, _))| {
                    *record == ConfigRecord::Operation && *change != "unchanged"
                });
            if let Some(((resource, target), _)) = first
                && let Err(error) =
                    audit_ceilings(&gateway, &person, resource, target, &ceilings).await
            {
                eprintln!(
                    "universal-exports: the audit row of {target} could not be written: {}",
                    error.message
                );
            }
            for (family, key, _) in &records {
                if family.record == ConfigRecord::Pool {
                    crate::inline_seal::after_write(&stored_source, &stored_scope, key).await;
                }
            }
            let mut said = said;
            said.extend(notes);
            Ok(Json(Applied {
                applied: true,
                revision: revision.map(|revision| revision.get().to_string()),
                records: view(changes),
                findings,
                changes: said,
                sealed,
                warnings,
            })
            .into_response())
        }
        Err(error) => {
            crate::inline_seal::revert_all(
                &gateway,
                &person,
                &moves,
                &stored_source,
                &stored_scope,
            )
            .await?;
            match error.kind() {
                RosterErrorKind::Invalid => {
                    let reason = error.to_string();
                    for (resource, target) in &targets {
                        audit(
                            &gateway,
                            &person,
                            resource,
                            "roster.refused",
                            &format!("{target}: {reason}"),
                        )
                        .await?;
                    }
                    Ok((
                        StatusCode::UNPROCESSABLE_ENTITY,
                        Json(Refused { refused: reason }),
                    )
                        .into_response())
                }
                RosterErrorKind::ReadOnly | RosterErrorKind::Conflict => {
                    Err(ApiError::from(GatewayError::Conflict))
                }
                _ => Err(ApiError::unavailable()),
            }
        }
    }
}

/// What a test does between an apply reading what its records leave outside the policy and storing them.
#[cfg(test)]
type Between = std::sync::Arc<dyn Fn(&dyn ai6::ConfigProvider, &[String]) + Send + Sync>;

#[cfg(test)]
pub(crate) fn tests_between() -> &'static std::sync::Mutex<Option<Between>> {
    static BETWEEN: std::sync::Mutex<Option<Between>> = std::sync::Mutex::new(None);
    &BETWEEN
}

/// The open standing Missions of `operation` that each of its Sleepers `names` feeds, as the
/// Sleeper's name and the Mission's handle or id; none when the Registry cannot be read.
fn standing_missions(
    registry: Option<&dyn ai6::directorates::registry::backend::RegistryBackend>,
    operation: &str,
    names: &[String],
) -> Vec<(String, String)> {
    let Some(registry) = registry.filter(|_| !names.is_empty()) else {
        return Vec::new();
    };
    let Ok(filed) = registry.filed_briefs(operation, usize::MAX) else {
        return Vec::new();
    };
    filed
        .iter()
        .filter(|filed| filed.brief.source == ai6::SLEEPER_BRIEF_SOURCE)
        .filter(|filed| !matches!(filed.state.as_str(), "done" | "failed"))
        .filter_map(|filed| {
            let origin = filed.brief.data.sleeper.as_ref()?;
            (origin.standing && names.contains(&origin.name))
                .then(|| (origin.name.clone(), filed.brief.shown_handle()))
        })
        .collect()
}

/// What an apply did before it answered.
enum Applying {
    /// Checked, and not stored: a dry run, or records held for `confirm`.
    Held(
        Vec<(ConfigRecord, String, &'static str, String)>,
        Vec<String>,
    ),
    /// Refused: the pool still holds a credential written in its record that was not moved.
    Unmoved(String),
    /// Refused: a record removes fields the stored one holds and the apply does not name it in
    /// `replace`; one line for each.
    Removes(Vec<String>),
    /// Refused: a record was read at a revision it no longer has; its kind, key and revision now.
    Stale(ConfigRecord, String, String),
    /// Stored at a revision (none when nothing differed).
    Done(
        Vec<(ConfigRecord, String, &'static str, String)>,
        Option<ai6::ConfigRevision>,
        Vec<String>,
        Vec<String>,
        Vec<String>,
        Vec<String>,
    ),
}

/// One kind the routes serve.
#[derive(Serialize)]
pub(crate) struct Resource {
    /// The family's name: what a document's table and a command's kind are called.
    kind: &'static str,
    /// The kind in a route (`/v1/user/roster/{route}`).
    route: &'static str,
    /// The resource the actions are held on.
    resource: String,
    read: &'static str,
    manage: &'static str,
    /// Which of the two the person holds.
    allowed: Vec<&'static str>,
    /// Whether a Station may have records of its own (`?station=`).
    station_scoped: bool,
    /// Whether the family has one record, keyed `settings`.
    singleton: bool,
    /// Whether a running Station applies a change without a restart.
    live: bool,
}

/// `GET /v1/user/resources`: the kinds of record this gateway manages, the action each needs
/// and which the person holds.
pub(crate) async fn resources(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Json<Vec<Resource>>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let mut listed = Vec::new();
    for (route, record) in ROSTER_KINDS.into_iter().chain(CONFIG_KINDS) {
        let family = family_of(route)?;
        let mut allowed = Vec::new();
        for action in [family.read, family.manage] {
            if resource_action_allowed(&gateway, person.clone(), family.resource.clone(), action)
                .await?
                && (record != ConfigRecord::Plugin
                    || action != family.manage
                    || resource_action_allowed(
                        &gateway,
                        person.clone(),
                        crate::libraries::RESOURCE.to_owned(),
                        "plugin.manage",
                    )
                    .await?)
            {
                allowed.push(action);
            }
        }
        listed.push(Resource {
            kind: record.name(),
            route,
            resource: family.resource,
            read: family.read,
            manage: family.manage,
            allowed,
            station_scoped: record.station_scoped(),
            singleton: record.is_singleton(),
            live: record.applies_live(),
        });
    }
    Ok(Json(listed))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ai6::directorates::registry::backend::*;
    use axum::http::StatusCode;
    use serde_json::json;

    use crate::controls::tests::{Served, served_with_roster};

    const ROLES: &str = r#"
        [role.roster-readers]
        actions = ["roster.read"]

        [[rule]]
        subject = "person:viewer-007"
        scope = "config:roster"
        role = "roster-readers"

        [role.roster-managers]
        actions = ["roster.read", "roster.manage", "audit.read"]

        [[rule]]
        subject = "person:operator-007"
        scope = "config:roster"
        role = "roster-managers"
    "#;

    async fn call(
        served: &Served,
        token: &str,
        method: reqwest::Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> reqwest::Response {
        let request = reqwest::Client::new()
            .request(method, format!("{}/v1/user/{path}", served.base))
            .bearer_auth(token);
        match body {
            Some(body) => request.json(&body),
            None => request,
        }
        .send()
        .await
        .unwrap()
    }

    fn audits(served: &Served, action: &str) -> Vec<ai6::AuditRecord> {
        served
            .registry
            .list_audit(100)
            .unwrap()
            .into_iter()
            .filter(|record| record.action == action)
            .collect()
    }

    #[tokio::test]
    async fn without_a_roster_source_the_routes_are_unavailable() {
        let served = served_with_roster(ROLES, None).await;
        let response = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "roster/agents",
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    const SETTINGS_ROLES: &str = r#"
        [role.readers]
        actions = ["roster.read", "config.read"]

        [[rule]]
        subject = "person:viewer-007"
        scope = "config:roster"
        role = "readers"

        [[rule]]
        subject = "person:viewer-007"
        scope = "config:theater"
        role = "readers"
    "#;

    #[tokio::test]
    async fn fixed_json_provider_settings_in_theater_and_source_records_are_served_as_stored() {
        let directory = crate::controls::tests::CaseDir::new();
        std::fs::write(
            directory.path().join("theaters.toml"),
            "[theater.lab]\naccess = { transport = { provider = \"mock-box\", config = { zeta = \"last\", alpha = 1, big = 9007199254740993, ratio = 1.5, whole = 2.0, on = true, list = [1, \"two\", { k = [] }], nested = { z = 1, a = { y = \"x\" } }, text = \"caf\u{e9}\" } } }\n\
             [theater.maker]\naccess = { ephemeral = { provider = \"container\", config = { image = \"fedora:44\", limit = 4096 }, keep_failed = 2 } }\n",
        )
        .unwrap();
        std::fs::write(
            directory.path().join("operations.toml"),
            "[operation.G]\npath = \"/srv/g\"\n\
             [operation.G.sources]\njira = \"GUA\"\n\
             [operation.G.sources.board]\nprovider = \"github\"\nrepo = \"o/board\"\nzeta = \"last\"\nalpha = 1\nratio = 1.5\nwhole = 2.0\non = true\nlabels = [\"ai6:ready\", \"triage\"]\nnested = { z = 1, a = { y = \"x\" } }\ninterval_secs = 120\nretakes = 2\n",
        )
        .unwrap();
        let source = Arc::new(ai6::FileProvider::new(directory.path()));
        let served = served_with_roster(SETTINGS_ROLES, Some(source)).await;
        // Reported, with a schema that marks no credential: of one no host reports a text is held back.
        let entry = |id: &str, kind: &str| {
            provider(id, kind, Some(json!({"type": "object", "properties": {}})))
        };
        served
            .registry
            .check_in(
                "worker",
                serde_json::from_value(json!({"providers": [
                    entry("mock-box", "host_exec"),
                    entry("container", "ai6_theater_provider"),
                    entry("github", "ai6_source"),
                ]}))
                .unwrap(),
            )
            .unwrap();
        let get = |path: &'static str| {
            let served = &served;
            async move {
                let response = call(served, &served.viewer, reqwest::Method::GET, path, None).await;
                assert_eq!(response.status(), StatusCode::OK, "{path}");
                response.json::<serde_json::Value>().await.unwrap()
            }
        };
        let theaters = get("roster/theaters").await;
        let operations = get("roster/operations").await;
        let effective = get("roster/operation/G/effective").await;
        let form = get("roster/theaters/schema").await;
        let operation_form = get("roster/operations/schema").await;
        let pick = |value: &serde_json::Value, key: &str| value[key].clone();
        assert_eq!(
            serde_json::json!({
                "theaters": theaters["records"],
                "operations": operations["records"],
                "effective": pick(&effective, "definition"),
                "origins": pick(&effective, "origins"),
            }),
            serde_json::json!({
                "theaters": [
                    {
                        "key": "lab",
                        "definition": {"access": {"transport": {
                            "provider": "mock-box",
                            "config": {
                                "zeta": "last", "alpha": 1, "big": 9_007_199_254_740_993_i64,
                                "ratio": 1.5, "whole": 2.0, "on": true,
                                "list": [1, "two", {"k": []}],
                                "nested": {"z": 1, "a": {"y": "x"}},
                                "text": "caf\u{e9}"
                            }
                        }}},
                        "revision": "2c73de8cad9369c3a6dd4f5b"
                    },
                    {
                        "key": "maker",
                        "definition": {"access": {"ephemeral": {
                            "provider": "container",
                            "config": {"image": "fedora:44", "limit": 4096},
                            "keep_failed": 2
                        }}},
                        "revision": "7e97ed5d91e0dad61fa53d1c"
                    }
                ],
                "operations": [{
                    "key": "G",
                    "definition": {"path": "/srv/g", "sources": {
                        "jira": "GUA",
                        "board": {
                            "provider": "github", "repo": "o/board", "zeta": "last", "alpha": 1,
                            "ratio": 1.5, "whole": 2.0, "on": true,
                            "labels": ["ai6:ready", "triage"],
                            "nested": {"z": 1, "a": {"y": "x"}},
                            "interval_secs": 120, "retakes": 2
                        }
                    }},
                    "revision": "0484686e05975648ca587dad"
                }],
                "effective": {"path": "/srv/g", "sources": {
                    "jira": "GUA",
                    "board": {
                        "provider": "github", "repo": "o/board", "zeta": "last", "alpha": 1,
                        "ratio": 1.5, "whole": 2.0, "on": true,
                        "labels": ["ai6:ready", "triage"],
                        "nested": {"z": 1, "a": {"y": "x"}},
                        "interval_secs": 120, "retakes": 2
                    }
                }},
                "origins": {
                    "path": "G",
                    "sources.board.alpha": "G", "sources.board.interval_secs": "G",
                    "sources.board.labels": "G", "sources.board.nested.a.y": "G",
                    "sources.board.nested.z": "G", "sources.board.on": "G",
                    "sources.board.provider": "G", "sources.board.ratio": "G",
                    "sources.board.repo": "G", "sources.board.retakes": "G",
                    "sources.board.whole": "G", "sources.board.zeta": "G",
                    "sources.jira": "G"
                }
            })
        );
        // The forms the routes serve are the ones the app ships, which a stale copy fails to match.
        let shipped: serde_json::Value = serde_json::from_str(include_str!(
            "../../../clients/outer-office/assets/record_forms.json"
        ))
        .unwrap();
        assert_eq!(form, shipped["theaters"]);
        assert_eq!(operation_form, shipped["operations"]);
    }

    #[tokio::test]
    async fn a_configuration_directory_is_listed_but_takes_no_edits() {
        let directory = crate::controls::tests::CaseDir::new();
        std::fs::write(
            directory.path().join("agents.toml"),
            "[agent.007]\nhandler = \"mock-agent\"\n",
        )
        .unwrap();
        let source = Arc::new(ai6::FileProvider::new(directory.path()));
        let served = served_with_roster(ROLES, Some(source)).await;
        let listed: serde_json::Value = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "roster/agents",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(listed["writable"], false);
        assert_eq!(listed["records"][0]["key"], "007");
        assert_eq!(listed["records"][0]["definition"]["handler"], "mock-agent");
        let refused = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/agents/007",
            Some(json!({"handler": "mock-agent", "priority": 2})),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::CONFLICT);
        assert!(audits(&served, "roster.update").is_empty());
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn registering_an_operation_seeds_its_charge_with_a_keeper_that_holds_00_on_it_alone() {
        use ai6::{ConfigProvider, ConfigRecord, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        // A first start has seeded the Agent that keeps M and the Stations.
        let seeded = ai6::directorates::m::seeding::seed_first_start(
            source.as_ref(),
            &["mock-agent".to_owned()],
        )
        .unwrap();
        assert_eq!(seeded.agents, ["007"]);
        let served = served_with_roster(ROLES, Some(source.clone())).await;

        let register = |key: &'static str, body: serde_json::Value| {
            let path = format!("roster/operations/{key}");
            let served = &served;
            async move {
                call(
                    served,
                    &served.operator,
                    reqwest::Method::PUT,
                    &path,
                    Some(body),
                )
                .await
            }
        };
        let created = register("G", json!({})).await;
        assert_eq!(created.status(), StatusCode::OK);
        let created: serde_json::Value = created.json().await.unwrap();
        assert!(
            created["changes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|change| change.as_str().unwrap().starts_with("seeded agents 007-G")),
            "{created}"
        );
        let roster = source.load("").unwrap().roster;
        assert_eq!(roster.charges()["operation:G"].settings.agent, "007-G");
        assert_eq!(roster.agent(Some("G"), "007-G").unwrap().clearance, "00");
        assert!(roster.agent(None, "007").unwrap().clearance != "00");
        assert_eq!(
            source
                .definitions(ConfigRecord::Operation, &ai6::ConfigScope::Global)
                .unwrap()
                .records[0]
                .1
                .get_str("clearance"),
            Some("00"),
            "an Operation that says nothing of its ceiling is given 00, which its keeper needs"
        );
        let seeded_rows = audits(&served, "config.seeded");
        assert_eq!(seeded_rows.len(), 1, "{seeded_rows:?}");
        assert_eq!(seeded_rows[0].target, "agents 007-G; charges operation:G");

        // An Operation that names a lower ceiling keeps it and is told it has no charge.
        let capped = register("H", json!({"clearance": "field"})).await;
        assert_eq!(capped.status(), StatusCode::OK);
        let capped: serde_json::Value = capped.json().await.unwrap();
        assert!(
            capped["changes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|change| change.as_str().unwrap().contains("no charge was seeded")),
            "{capped}"
        );
        let roster = source.load("").unwrap().roster;
        assert!(!roster.charges().contains_key("operation:H"));
        assert!(roster.agent(Some("H"), "007-G").is_err());

        // Editing the Operation again seeds nothing: only a registration does.
        let edited = register("G", json!({"description": "again"})).await;
        assert_eq!(edited.status(), StatusCode::OK);
        assert_eq!(audits(&served, "config.seeded").len(), 1);

        // Deleting the charge is the way to go without one: it is not seeded back.
        source
            .remove(
                ConfigRecord::Charge,
                &ai6::ConfigScope::Global,
                "operation:G",
            )
            .unwrap();
        let again = register("G", json!({"description": "once more"})).await;
        assert_eq!(again.status(), StatusCode::OK);
        assert_eq!(audits(&served, "config.seeded").len(), 1);
        assert!(
            !source
                .load("")
                .unwrap()
                .roster
                .charges()
                .contains_key("operation:G")
        );
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn applying_an_operation_seeds_its_charge_once_and_a_repeated_apply_seeds_nothing() {
        use ai6::{ConfigProvider, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        ai6::directorates::m::seeding::seed_first_start(
            source.as_ref(),
            &["mock-agent".to_owned()],
        )
        .unwrap();
        let served = served_with_roster(ROLES, Some(source.clone())).await;
        let apply = |operations: serde_json::Value| {
            let served = &served;
            async move {
                let response = call(
                    served,
                    &served.operator,
                    reqwest::Method::POST,
                    "resources/apply",
                    Some(json!({"records": operations})),
                )
                .await;
                let status = response.status();
                let body = response.text().await.unwrap();
                assert_eq!(status, StatusCode::OK, "{body}");
                serde_json::from_str::<serde_json::Value>(&body).unwrap()
            }
        };
        let says = |response: &serde_json::Value, words: &str| {
            response["changes"].as_array().is_some_and(|changes| {
                changes
                    .iter()
                    .any(|change| change.as_str().unwrap().contains(words))
            })
        };
        let document = json!([
            {"kind": "operations", "key": "G", "definition": {"clearance": "00"}},
            {"kind": "operations", "key": "H", "definition": {"clearance": "field"}},
        ]);
        let applied = apply(document.clone()).await;
        assert!(says(&applied, "seeded agents 007-G"), "{applied}");
        assert!(
            says(&applied, "no charge was seeded for Operation H"),
            "{applied}"
        );
        let roster = source.load("").unwrap().roster;
        assert_eq!(roster.charges()["operation:G"].settings.agent, "007-G");
        assert_eq!(roster.agent(Some("G"), "007-G").unwrap().clearance, "00");
        assert!(!roster.charges().contains_key("operation:H"));
        assert_eq!(audits(&served, "config.seeded").len(), 1);

        // The same document again changes nothing and seeds nothing, and a charge a person
        // deleted is not put back by it.
        let again = apply(document.clone()).await;
        assert!(!says(&again, "seeded"), "{again}");
        source
            .remove(
                ai6::ConfigRecord::Charge,
                &ai6::ConfigScope::Global,
                "operation:G",
            )
            .unwrap();
        let once_more = apply(document).await;
        assert!(!says(&once_more, "seeded"), "{once_more}");
        assert_eq!(audits(&served, "config.seeded").len(), 1);
        assert!(
            !source
                .load("")
                .unwrap()
                .roster
                .charges()
                .contains_key("operation:G")
        );
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_child_operation_keeps_its_parents_ceiling_and_is_seeded_only_where_that_is_00() {
        use ai6::{ConfigProvider, ConfigRecord, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        ai6::directorates::m::seeding::seed_first_start(
            source.as_ref(),
            &["mock-agent".to_owned()],
        )
        .unwrap();
        let served = served_with_roster(ROLES, Some(source.clone())).await;
        let register = |key: &'static str, body: serde_json::Value| {
            let path = format!("roster/operations/{key}");
            let served = &served;
            async move {
                let response = call(
                    served,
                    &served.operator,
                    reqwest::Method::PUT,
                    &path,
                    Some(body),
                )
                .await;
                let status = response.status();
                let body = response.text().await.unwrap();
                assert_eq!(status, StatusCode::OK, "{key}: {body}");
                serde_json::from_str::<serde_json::Value>(&body).unwrap()
            }
        };
        let says = |response: &serde_json::Value, words: &str| {
            response["changes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|change| change.as_str().unwrap().contains(words))
        };
        let stored_clearance = |key: &str| {
            source
                .definitions(ConfigRecord::Operation, &ai6::ConfigScope::Global)
                .unwrap()
                .records
                .into_iter()
                .find(|(held, _)| held == key)
                .unwrap()
                .1
                .get_str("clearance")
                .map(str::to_owned)
        };

        // A parent that locks its ceiling below 00: its child that names none is registered under
        // it, keeps it, and is told it has no charge.
        register("P", json!({"clearance": "field", "locked": ["clearance"]})).await;
        let child = register("C", json!({"parent": "P"})).await;
        assert!(
            says(&child, "takes the clearance ceiling field from Operation P"),
            "{child}"
        );
        assert_eq!(stored_clearance("C"), None);
        let roster = source.load("").unwrap().roster;
        assert_eq!(roster.operation("C").unwrap().clearance, "field");
        assert!(!roster.charges().contains_key("operation:C"));

        // A root registered with no ceiling is given 00; its child takes that and is seeded with
        // no ceiling of its own written.
        register("G", json!({})).await;
        let child = register("G1", json!({"parent": "G"})).await;
        assert!(says(&child, "seeded agents 007-G1"), "{child}");
        assert_eq!(stored_clearance("G1"), None);
        let roster = source.load("").unwrap().roster;
        assert_eq!(roster.charges()["operation:G1"].settings.agent, "007-G1");
        assert_eq!(roster.agent(Some("G1"), "007-G1").unwrap().clearance, "00");
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn an_edit_writes_through_the_source_and_a_bad_one_is_refused_and_audited() {
        use ai6::{ConfigProvider, ConfigRecord, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        source
            .put(
                ConfigRecord::Operation,
                &ai6::ConfigScope::Global,
                "G",
                &crate::rec(json!({"roster": ["007"]})),
            )
            .unwrap();
        source
            .put(
                ConfigRecord::Agent,
                &ai6::ConfigScope::Global,
                "007",
                &crate::rec(json!({"handler": "mock-agent", "priority": 1})),
            )
            .unwrap();
        let served = served_with_roster(ROLES, Some(source.clone())).await;

        let profile: serde_json::Value = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "profile",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(
            profile["roster"],
            json!(["roster.read", "roster.manage", "audit.read"])
        );

        let listed: serde_json::Value = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "roster/agents",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(listed["kind"], "agents");
        assert_eq!(listed["writable"], true);
        assert_eq!(
            listed["records"],
            json!([{
                "key": "007",
                "definition": {"handler": "mock-agent", "priority": 1},
                "revision": listed["records"][0]["revision"].clone(),
            }])
        );
        let viewer_edit = call(
            &served,
            &served.viewer,
            reqwest::Method::PUT,
            "roster/agents/007",
            Some(json!({"handler": "mock-agent", "priority": 9})),
        )
        .await;
        assert_eq!(viewer_edit.status(), StatusCode::FORBIDDEN);

        let edited = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/agents/007",
            Some(json!({"handler": "mock-agent", "priority": 9})),
        )
        .await;
        assert_eq!(edited.status(), StatusCode::OK);
        let edited: serde_json::Value = edited.json().await.unwrap();
        let revision = source.revision("").unwrap();
        assert_eq!(edited["revision"], revision.get().to_string());
        assert_eq!(
            source
                .load("")
                .unwrap()
                .roster
                .agent(Some("G"), "007")
                .unwrap()
                .priority,
            9
        );
        let updates = audits(&served, "roster.update");
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].actor, "operator-007");
        assert_eq!(updates[0].resource.as_deref(), Some("config:roster"));
        assert_eq!(updates[0].target, "agent 007");

        let refused = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/agents/009",
            Some(json!({"clearance": "root"})),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let refused: serde_json::Value = refused.json().await.unwrap();
        assert!(
            refused["refused"].as_str().unwrap().contains("clearance"),
            "{refused}"
        );
        assert_eq!(source.revision("").unwrap(), revision, "nothing changed");
        let refusals = audits(&served, "roster.refused");
        assert_eq!(refusals.len(), 1);
        assert!(
            refusals[0].target.starts_with("agent 009: "),
            "{refusals:?}"
        );

        let audit: serde_json::Value = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "audit",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        let actions = audit
            .as_array()
            .unwrap()
            .iter()
            .map(|record| record["action"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert!(actions.contains(&"roster.refused"), "{actions:?}");

        let missing = call(
            &served,
            &served.operator,
            reqwest::Method::DELETE,
            "roster/roles/nobody",
            None,
        )
        .await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        let unknown = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "roster/compartments",
            None,
        )
        .await;
        assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn the_form_of_each_kind_is_served_to_a_person_who_may_read_the_roster() {
        let directory = crate::controls::tests::CaseDir::new();
        let source = Arc::new(ai6::FileProvider::new(directory.path()));
        let served = served_with_roster(ROLES, Some(source)).await;
        for kind in [
            "operations",
            "agents",
            "roles",
            "covers",
            "reviews",
            "assistant",
            "roster",
        ] {
            let path = format!("roster/{kind}/schema");
            let answer = call(&served, &served.viewer, reqwest::Method::GET, &path, None).await;
            assert_eq!(answer.status(), StatusCode::OK, "{kind}");
            let answer: serde_json::Value = answer.json().await.unwrap();
            assert_eq!(answer["schema"]["type"], "object", "{kind}: {answer}");
            assert!(answer["form"].is_object(), "{kind}: {answer}");
            assert!(answer["key"]["title"].is_string(), "{kind}: {answer}");
        }
        let agent: serde_json::Value = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "roster/agents/schema",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(agent["schema"]["properties"]["handler"]["title"], "Handler");

        let unknown = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "roster/compartments/schema",
            None,
        )
        .await;
        assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn the_form_is_refused_without_roster_read() {
        let directory = crate::controls::tests::CaseDir::new();
        let source = Arc::new(ai6::FileProvider::new(directory.path()));
        let served = served_with_roster("", Some(source)).await;
        let refused = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "roster/agents/schema",
            None,
        )
        .await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_write_that_names_a_stale_revision_changes_nothing() {
        use ai6::{ConfigProvider, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let served = served_with_roster(ROLES, Some(source.clone())).await;
        let put = |path: &'static str, revision: Option<String>, body: serde_json::Value| {
            let served = &served;
            async move {
                let mut request = reqwest::Client::new()
                    .put(format!("{}/v1/user/{path}", served.base))
                    .bearer_auth(&served.operator)
                    .json(&body);
                if let Some(revision) = revision {
                    request = request.header("if-match", format!("\"{revision}\""));
                }
                request.send().await.unwrap()
            }
        };

        // `0` adds: it refuses a record that is there.
        let added = put(
            "roster/agents/007",
            Some("0".to_owned()),
            json!({"handler": "mock-agent", "priority": 1}),
        )
        .await;
        assert_eq!(added.status(), StatusCode::OK);
        let again = put(
            "roster/agents/007",
            Some("0".to_owned()),
            json!({"handler": "mock-agent", "priority": 9}),
        )
        .await;
        assert_eq!(again.status(), StatusCode::CONFLICT);

        let listed: serde_json::Value = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "roster/agents",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        let read = listed["records"][0]["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        let first = put(
            "roster/agents/007",
            Some(read.clone()),
            json!({"handler": "mock-agent", "priority": 2}),
        )
        .await;
        assert_eq!(first.status(), StatusCode::OK);
        let stale = put(
            "roster/agents/007",
            Some(read.clone()),
            json!({"handler": "mock-agent", "priority": 3}),
        )
        .await;
        assert_eq!(stale.status(), StatusCode::CONFLICT);
        let stale: serde_json::Value = stale.json().await.unwrap();
        assert_ne!(stale["changed"], read, "{stale}");
        assert_eq!(
            source
                .load("")
                .unwrap()
                .roster
                .agent(None, "007")
                .unwrap()
                .priority,
            2
        );

        let stale_remove = reqwest::Client::new()
            .delete(format!("{}/v1/user/roster/agents/007", served.base))
            .bearer_auth(&served.operator)
            .header("if-match", format!("\"{read}\""))
            .send()
            .await
            .unwrap();
        assert_eq!(stale_remove.status(), StatusCode::CONFLICT);
        assert!(source.load("").unwrap().roster.agent(None, "007").is_ok());

        // Named or not, a person who holds it can still write without one.
        let unconditional = put(
            "roster/agents/007",
            None,
            json!({"handler": "mock-agent", "priority": 4}),
        )
        .await;
        assert_eq!(unconditional.status(), StatusCode::OK);
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_record_keyed_schema_is_edited_and_removed_like_any_other() {
        use ai6::SqlProvider;

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let served = served_with_roster(ROLES, Some(source)).await;
        let edited = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/agents/schema",
            Some(json!({"handler": "mock-agent"})),
        )
        .await;
        assert_eq!(edited.status(), StatusCode::OK);
        let removed = call(
            &served,
            &served.operator,
            reqwest::Method::DELETE,
            "roster/agents/schema",
            None,
        )
        .await;
        assert_eq!(removed.status(), StatusCode::OK);
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn the_assistant_record_is_edited_like_any_other_and_tells_what_it_changes() {
        use ai6::{ConfigProvider, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let served = served_with_roster(ROLES, Some(source.clone())).await;

        let listed: serde_json::Value = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "roster/assistant",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(listed["kind"], "assistant");
        assert_eq!(listed["writable"], true);
        assert_eq!(listed["records"], json!([]));

        let viewer_edit = call(
            &served,
            &served.viewer,
            reqwest::Method::PUT,
            "roster/assistant/settings",
            Some(json!({"allow_elevated": true})),
        )
        .await;
        assert_eq!(viewer_edit.status(), StatusCode::FORBIDDEN);

        let strict = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/assistant/settings",
            Some(json!({"personal_repo": "/srv/mp/{person_digest}.git"})),
        )
        .await;
        assert_eq!(strict.status(), StatusCode::OK);
        let strict: serde_json::Value = strict.json().await.unwrap();
        // Outside no rule of the policy, but it moves where people's memory goes.
        assert!(strict.get("findings").is_none(), "{strict}");
        assert_eq!(
            strict["changes"].as_array().map(Vec::len),
            Some(1),
            "{strict}"
        );
        assert!(
            strict["changes"][0]
                .as_str()
                .unwrap()
                .starts_with("assistant.personal_repo changes"),
            "{strict}"
        );

        let loose = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/assistant/settings",
            Some(json!({"allow_elevated": true, "org": {"repo": "/srv/org.git", "write": true}})),
        )
        .await;
        assert_eq!(loose.status(), StatusCode::OK);
        let loose: serde_json::Value = loose.json().await.unwrap();
        let findings = loose["findings"].as_array().unwrap();
        assert_eq!(findings.len(), 2, "{loose}");
        assert_eq!(findings[0]["key"], "allow_elevated", "{loose}");
        assert_eq!(findings[0]["response"], "report", "{loose}");
        assert_eq!(
            loose["changes"].as_array().map(Vec::len),
            Some(2),
            "{loose}"
        );
        // The same record again changes nothing in force, so nothing is reported.
        let again = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/assistant/settings",
            Some(json!({"allow_elevated": true, "org": {"repo": "/srv/org.git", "write": true}})),
        )
        .await;
        assert_eq!(again.status(), StatusCode::OK);
        let again: serde_json::Value = again.json().await.unwrap();
        assert!(again.get("findings").is_none(), "{again}");
        assert!(again.get("changes").is_none(), "{again}");
        let settings = source.load("").unwrap().roster.assistant().clone();
        assert!(settings.allow_elevated());
        assert_eq!(
            settings.personal_repo(),
            None,
            "the record is replaced whole"
        );
        let revision = source.revision("").unwrap();

        for (key, definition, reason) in [
            ("moneypenny", json!({}), "\"settings\""),
            (
                "settings",
                json!({"personal_repo": "ext::sh"}),
                "assistant.personal_repo",
            ),
        ] {
            let refused = call(
                &served,
                &served.operator,
                reqwest::Method::PUT,
                &format!("roster/assistant/{key}"),
                Some(definition),
            )
            .await;
            assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
            let refused: serde_json::Value = refused.json().await.unwrap();
            assert!(
                refused["refused"].as_str().unwrap().contains(reason),
                "{refused}"
            );
        }
        assert_eq!(source.revision("").unwrap(), revision, "nothing changed");
        assert_eq!(audits(&served, "roster.refused").len(), 2);
        assert_eq!(
            audits(&served, "roster.update")[0].target,
            "assistant settings"
        );

        let removed = call(
            &served,
            &served.operator,
            reqwest::Method::DELETE,
            "roster/assistant/settings",
            None,
        )
        .await;
        assert_eq!(removed.status(), StatusCode::OK);
        assert_eq!(
            source.load("").unwrap().roster.assistant(),
            &ai6::AssistantSettings::default()
        );
    }

    const CONFIG_ROLES: &str = r#"
        [role.config-readers]
        actions = ["config.read"]

        [[rule]]
        subject = "person:viewer-007"
        scope = "config:charge"
        role = "config-readers"

        [role.config-managers]
        actions = ["config.read", "config.manage"]

        [[rule]]
        subject = "person:operator-007"
        scope = "config:charge"
        role = "config-managers"
    "#;

    async fn with_header(
        served: &Served,
        token: &str,
        method: reqwest::Method,
        path: &str,
        revision: &str,
    ) -> reqwest::Response {
        reqwest::Client::new()
            .request(method, format!("{}/v1/user/{path}", served.base))
            .bearer_auth(token)
            .header("if-match", format!("\"{revision}\""))
            .send()
            .await
            .unwrap()
    }

    /// A gateway whose roster holds Operation `G`, Agent `007` and a charge at each of `scopes`;
    /// its Registry knows Stations `hq` and `worker`.
    async fn charged(
        scopes: &[&str],
    ) -> (
        Served,
        Arc<ai6::SqlProvider>,
        crate::controls::tests::CaseDir,
    ) {
        use ai6::{ConfigProvider, ConfigRecord};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(ai6::SqlProvider::open(&location).unwrap());
        let global = ai6::ConfigScope::Global;
        source
            .put(
                ConfigRecord::Operation,
                &global,
                "G",
                &crate::rec(json!({"roster": ["007"]})),
            )
            .unwrap();
        source
            .put(
                ConfigRecord::Agent,
                &global,
                "007",
                &crate::rec(json!({"handler": "mock-agent", "clearance": "00"})),
            )
            .unwrap();
        for scope in scopes {
            source
                .put(
                    ConfigRecord::Charge,
                    &global,
                    scope,
                    &crate::rec(json!({"agent": "007"})),
                )
                .unwrap();
        }
        let served = served_with_roster(CONFIG_ROLES, Some(source.clone())).await;
        (served, source, directory)
    }

    fn held_charges(source: &ai6::SqlProvider) -> Vec<String> {
        use ai6::ConfigProvider;
        source
            .load("")
            .unwrap()
            .roster
            .charges()
            .keys()
            .cloned()
            .collect()
    }

    #[tokio::test]
    async fn removing_m_is_refused_audited_and_force_does_not_lift_it() {
        let (served, source, _directory) = charged(&["m", "station:hq", "station:worker"]).await;
        for path in ["roster/charges/m", "roster/charges/m?force=true"] {
            let refused = call(
                &served,
                &served.operator,
                reqwest::Method::DELETE,
                path,
                None,
            )
            .await;
            assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY, "{path}");
            let body: serde_json::Value = refused.json().await.unwrap();
            assert_eq!(
                body["refused"], "M and every Station must have a charge: m",
                "{path}"
            );
        }
        assert!(held_charges(&source).contains(&"m".to_owned()));
        let refusals = audits(&served, "roster.refused");
        assert_eq!(refusals.len(), 2);
        assert_eq!(refusals[0].resource.as_deref(), Some("config:charge"));
        assert!(
            refusals[0]
                .target
                .starts_with("charge m: M and every Station")
        );
        assert!(audits(&served, "roster.remove").is_empty());
    }

    #[tokio::test]
    async fn removing_the_last_cover_of_a_known_station_is_refused_naming_it() {
        let (served, source, _directory) =
            charged(&["m", "station:hq", "station:worker", "operation:G"]).await;
        let refused = call(
            &served,
            &served.operator,
            reqwest::Method::DELETE,
            "roster/charges/station:worker?force=true",
            None,
        )
        .await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body: serde_json::Value = refused.json().await.unwrap();
        assert_eq!(
            body["refused"],
            "M and every Station must have a charge: station:worker"
        );
        assert!(held_charges(&source).contains(&"station:worker".to_owned()));

        // An Operation's charge stays optional.
        let removed = call(
            &served,
            &served.operator,
            reqwest::Method::DELETE,
            "roster/charges/operation:G",
            None,
        )
        .await;
        assert_eq!(removed.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn removing_station_star_while_a_station_relies_on_it_is_refused() {
        let (served, source, _directory) = charged(&["m", "station:hq", "station:*"]).await;
        let refused = call(
            &served,
            &served.operator,
            reqwest::Method::DELETE,
            "roster/charges/station:*",
            None,
        )
        .await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body: serde_json::Value = refused.json().await.unwrap();
        assert_eq!(
            body["refused"],
            "M and every Station must have a charge: station:worker"
        );
        assert!(held_charges(&source).contains(&"station:*".to_owned()));

        // Once the Station has a record of its own the template may go.
        let own = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/charges/station:worker",
            Some(json!({"agent": "007"})),
        )
        .await;
        assert_eq!(own.status(), StatusCode::OK);
        let removed = call(
            &served,
            &served.operator,
            reqwest::Method::DELETE,
            "roster/charges/station:*",
            None,
        )
        .await;
        assert_eq!(removed.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn an_apply_that_leaves_a_station_uncovered_stores_nothing() {
        use ai6::ConfigProvider;

        let (served, source, _directory) = charged(&["m", "station:hq"]).await;
        let before = source.revision("").unwrap();
        let apply = |records: serde_json::Value| {
            call(
                &served,
                &served.operator,
                reqwest::Method::POST,
                "resources/apply",
                Some(json!({ "records": records })),
            )
        };
        let refused = apply(json!([
            {"kind": "charge", "key": "station:hq", "definition": {"agent": "007"}}
        ]))
        .await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body: serde_json::Value = refused.json().await.unwrap();
        assert_eq!(
            body["refused"],
            "M and every Station must have a charge: station:worker"
        );
        assert_eq!(source.revision("").unwrap(), before);

        let stored = apply(json!([
            {"kind": "charge", "key": "station:hq", "definition": {"agent": "007"}},
            {"kind": "charge", "key": "station:worker", "definition": {"agent": "007"}}
        ]))
        .await;
        assert_eq!(stored.status(), StatusCode::OK);
        assert!(held_charges(&source).contains(&"station:worker".to_owned()));
    }

    #[cfg(feature = "cli")]
    /// The `unex` record's credentials are shown as `<redacted>` wherever it is read, a reference
    /// as it is, and a record read and written back keeps what it stored.
    #[tokio::test]
    async fn a_unex_record_is_shown_without_its_credentials_and_written_back_keeps_them() {
        use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};

        let roles = CONFIG_ROLES.replace("config:charge", "config:unex");
        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let served = served_with_roster(&roles, Some(source.clone())).await;
        let planted = "hunter2-planted";
        let stored = json!({
            "secret_fields": ["bind_password"],
            "directory_config": {"url": "ldaps://dc", "bind_password": planted},
            "authorizer_config": {"bind_password": {"provider": "file", "key": "ldap-bind"}},
        });
        let set = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/unex/settings?confirm=true",
            Some(stored.clone()),
        )
        .await;
        assert_eq!(
            set.status(),
            StatusCode::OK,
            "{}",
            set.text().await.unwrap()
        );
        let shown: serde_json::Value = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "roster/unex",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        let definition = shown["records"][0]["definition"].clone();
        assert!(!shown.to_string().contains(planted), "{shown}");
        assert_eq!(
            definition["directory_config"]["bind_password"], "<redacted>",
            "{shown}"
        );
        assert_eq!(definition["directory_config"]["url"], "ldaps://dc");
        assert_eq!(
            definition["authorizer_config"]["bind_password"],
            stored["authorizer_config"]["bind_password"]
        );

        // The person changes the URL and writes the record back as shown.
        let mut edited = definition;
        edited["directory_config"]["url"] = json!("ldaps://other");
        let set = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/unex/settings?confirm=true",
            Some(edited),
        )
        .await;
        assert_eq!(
            set.status(),
            StatusCode::OK,
            "{}",
            set.text().await.unwrap()
        );
        let held = source
            .definitions(ConfigRecord::Unex, &ConfigScope::Global)
            .unwrap()
            .records
            .remove(0)
            .1;
        let held = serde_json::to_value(held).unwrap();
        assert_eq!(held["directory_config"]["bind_password"], planted);
        assert_eq!(held["directory_config"]["url"], "ldaps://other");
    }

    #[tokio::test]
    async fn the_registry_record_is_listed_set_and_audited_under_its_own_action() {
        use ai6::{ConfigProvider, SqlProvider};

        let roles = CONFIG_ROLES.replace("config:charge", "config:registry");
        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        // A Station reads the same database through a handle of its own.
        let station = SqlProvider::open(&location).unwrap();
        let served = served_with_roster(&roles, Some(source.clone())).await;

        for (token, held) in [
            (&served.operator, json!(["config.read", "config.manage"])),
            (&served.viewer, json!(["config.read"])),
        ] {
            let profile: serde_json::Value =
                call(&served, token, reqwest::Method::GET, "profile", None)
                    .await
                    .json()
                    .await
                    .unwrap();
            assert_eq!(profile["config"]["registry"], held);
        }
        let form: serde_json::Value = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "roster/registry/schema",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        assert!(form["schema"]["properties"]["limits"].is_object(), "{form}");
        assert_eq!(form["key"]["fixed"], "settings");

        let before = station.revision("").unwrap();
        let denied = call(
            &served,
            &served.viewer,
            reqwest::Method::PUT,
            "roster/registry/settings",
            Some(json!({"limits": {"runs": {"records": 50}}})),
        )
        .await;
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        let denied = denied.text().await.unwrap();
        assert!(
            denied.contains("registry family needs config.manage"),
            "{denied}"
        );
        assert_eq!(station.revision("").unwrap(), before, "nothing was stored");

        let set = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/registry/settings",
            Some(json!({"limits": {"runs": {"records": 50}}, "provider": {"replace_retry": 5}})),
        )
        .await;
        assert_eq!(set.status(), StatusCode::OK);
        let set: serde_json::Value = set.json().await.unwrap();
        assert_eq!(
            set["revision"],
            station.revision("").unwrap().get().to_string()
        );
        let record = station.load("").unwrap().settings.registry;
        assert_eq!(record.limits.runs.records, ai6::Limit::at(50));
        assert_eq!(record.provider.replace_retry, ai6::TimeLimit::secs(5));

        let listed: serde_json::Value = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "roster/registry",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(listed["kind"], "registry");
        assert_eq!(listed["records"][0]["key"], "settings");
        assert_eq!(
            listed["records"][0]["definition"]["limits"]["runs"]["records"],
            50
        );
        let updates = audits(&served, "roster.update");
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].resource.as_deref(), Some("config:registry"));
        assert_eq!(updates[0].target, "registry settings");

        let refused = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/registry/settings",
            Some(json!({"limits": {"runs": {"recordz": 1}}})),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(audits(&served, "roster.refused").len(), 1);
        assert_eq!(
            station
                .load("")
                .unwrap()
                .settings
                .registry
                .limits
                .runs
                .records,
            ai6::Limit::at(50),
            "a refused record changes nothing"
        );
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_charge_is_listed_set_and_removed_under_its_own_action_and_audited() {
        use ai6::{ConfigProvider, ConfigRecord, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let global = ai6::ConfigScope::Global;
        source
            .put(
                ConfigRecord::Operation,
                &global,
                "G",
                &crate::rec(json!({"roster": ["007"]})),
            )
            .unwrap();
        source
            .put(
                ConfigRecord::Agent,
                &global,
                "007",
                &crate::rec(json!({"handler": "mock-agent", "clearance": "00"})),
            )
            .unwrap();
        // A Station reads the same database through a handle of its own.
        let station = SqlProvider::open(&location).unwrap();
        let served = served_with_roster(CONFIG_ROLES, Some(source.clone())).await;

        for (token, held) in [
            (&served.operator, json!(["config.read", "config.manage"])),
            (&served.viewer, json!(["config.read"])),
        ] {
            let profile: serde_json::Value =
                call(&served, token, reqwest::Method::GET, "profile", None)
                    .await
                    .json()
                    .await
                    .unwrap();
            assert_eq!(profile["config"]["charges"], held);
        }

        let form = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "roster/charges/schema",
            None,
        )
        .await;
        assert_eq!(form.status(), StatusCode::OK);
        let form: serde_json::Value = form.json().await.unwrap();
        assert!(form["schema"]["properties"]["agent"].is_object(), "{form}");
        assert_eq!(form["key"]["title"], "Scope");

        let before = station.revision("").unwrap();
        let denied = call(
            &served,
            &served.viewer,
            reqwest::Method::PUT,
            "roster/charges/operation:G",
            Some(json!({"agent": "007"})),
        )
        .await;
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        let other_family = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "roster/agents",
            None,
        )
        .await;
        assert_eq!(
            other_family.status(),
            StatusCode::FORBIDDEN,
            "config.manage on config:charge opens no other family"
        );
        assert_eq!(station.revision("").unwrap(), before);

        let set = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/charges/operation:G",
            Some(json!({"agent": "007", "max_turns_per_hour": 4})),
        )
        .await;
        assert_eq!(set.status(), StatusCode::OK);
        let set: serde_json::Value = set.json().await.unwrap();
        assert_ne!(station.revision("").unwrap(), before);
        assert_eq!(
            set["revision"],
            station.revision("").unwrap().get().to_string()
        );
        let held = station.load("").unwrap();
        let charge = &held.roster.charges()["operation:G"];
        assert_eq!(charge.settings.agent, "007");
        assert_eq!(charge.settings.max_turns_per_hour, ai6::Limit::at(4));

        let listed: serde_json::Value = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "roster/charges",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(listed["kind"], "charges");
        assert_eq!(listed["writable"], true);
        assert_eq!(listed["records"][0]["key"], "operation:G");
        let revision = listed["records"][0]["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        let updates = audits(&served, "roster.update");
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].resource.as_deref(), Some("config:charge"));
        assert_eq!(updates[0].target, "charge operation:G");

        let refused = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/charges/operation:G",
            Some(json!({"agent": "no-such-agent"})),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(audits(&served, "roster.refused").len(), 1);
        assert_eq!(
            station.load("").unwrap().roster.charges()["operation:G"]
                .settings
                .agent,
            "007"
        );

        let stale = with_header(
            &served,
            &served.operator,
            reqwest::Method::DELETE,
            "roster/charges/operation:G",
            "0",
        )
        .await;
        assert_eq!(stale.status(), StatusCode::CONFLICT);
        let removed = with_header(
            &served,
            &served.operator,
            reqwest::Method::DELETE,
            "roster/charges/operation:G",
            &revision,
        )
        .await;
        assert_eq!(removed.status(), StatusCode::OK);
        assert!(station.load("").unwrap().roster.charges().is_empty());
        let removals = audits(&served, "roster.remove");
        assert_eq!(removals[0].resource.as_deref(), Some("config:charge"));
        assert_eq!(removals[0].target, "charge operation:G");
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn the_usage_settings_are_served_with_the_roster_record_and_apply_what_is_set() {
        use ai6::{ConfigProvider, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let station = SqlProvider::open(&location).unwrap();
        let served = served_with_roster(ROLES, Some(source)).await;

        let form = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "roster/roster/schema",
            None,
        )
        .await;
        assert_eq!(form.status(), StatusCode::OK);
        let form: serde_json::Value = form.json().await.unwrap();
        let usage = &form["schema"]["properties"]["usage"]["properties"]["keep"];
        assert_eq!(
            usage["title"], "Keep a reading of an account's usage for",
            "{form}"
        );

        let set = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/roster/settings",
            Some(json!({"usage": {"keep": 45}})),
        )
        .await;
        assert_eq!(set.status(), StatusCode::OK);
        let usage = station.load("").unwrap().roster.settings().usage.clone();
        assert_eq!(usage.keep.0.as_secs(), 45);
        let refused = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/roster/settings",
            Some(json!({"usage": {"keep": -1}})),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn the_model_check_interval_is_served_with_the_roster_record_and_takes_zero() {
        use ai6::{ConfigProvider, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let station = SqlProvider::open(&location).unwrap();
        let served = served_with_roster(ROLES, Some(source)).await;

        let form = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "roster/roster/schema",
            None,
        )
        .await;
        let form: serde_json::Value = form.json().await.unwrap();
        assert_eq!(
            form["schema"]["properties"]["model_check"]["properties"]["every"]["title"],
            "Keep a model check's answer for",
            "{form}"
        );

        for every in [0, 300] {
            let set = call(
                &served,
                &served.operator,
                reqwest::Method::PUT,
                "roster/roster/settings",
                Some(json!({"model_check": {"every": every}})),
            )
            .await;
            assert_eq!(set.status(), StatusCode::OK, "{every}");
            let settings = station.load("").unwrap().roster.settings().clone();
            assert_eq!(settings.model_check.every.0.as_secs(), every);
        }
        let refused = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/roster/settings",
            Some(json!({"model_check": {"every": -1}})),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[cfg(feature = "cli")]
    fn sql_source(directory: &crate::controls::tests::CaseDir) -> (Arc<ai6::SqlProvider>, String) {
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        (
            Arc::new(ai6::SqlProvider::open(&location).unwrap()),
            location,
        )
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn an_apply_stores_records_of_several_families_together_or_not_at_all() {
        use ai6::{ConfigProvider, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let (source, location) = sql_source(&directory);
        let station = SqlProvider::open(&location).unwrap();
        let roles = format!("{ROLES}{CONFIG_ROLES}");
        let served = served_with_roster(&roles, Some(source.clone())).await;
        let apply = |token: String, body: serde_json::Value| {
            let served = &served;
            async move {
                call(
                    served,
                    &token,
                    reqwest::Method::POST,
                    "resources/apply",
                    Some(body),
                )
                .await
            }
        };
        let documents = json!({"records": [
            {"kind": "charges", "key": "operation:G", "definition": {"agent": "007"}},
            {"kind": "agent", "key": "007", "definition": {"handler": "mock-agent", "clearance": "00"}},
            {"kind": "operations", "key": "G", "definition": {"roster": ["007"]}},
        ]});

        let before = station.revision("").unwrap();
        let denied = apply(served.viewer.clone(), documents.clone()).await;
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        let reason = denied.text().await.unwrap();
        assert!(
            reason.contains("family needs") && reason.contains("on config:"),
            "the family is named: {reason}"
        );
        assert_eq!(station.revision("").unwrap(), before);

        let dry = apply(
            served.operator.clone(),
            json!({"dry_run": true, "records": documents["records"]}),
        )
        .await;
        assert_eq!(dry.status(), StatusCode::OK);
        let dry: serde_json::Value = dry.json().await.unwrap();
        assert_eq!(dry["applied"], false);
        assert_eq!(dry["records"][0]["change"], "created");
        assert_eq!(station.revision("").unwrap(), before);
        assert!(audits(&served, "roster.update").is_empty());

        // One record the roster cannot hold keeps the others out, and each is audited refused.
        let bad = json!({"records": [
            {"kind": "operations", "key": "G", "definition": {"roster": ["007"]}},
            {"kind": "agents", "key": "007", "definition": {"handler": "mock-agent", "extends": "absent"}},
        ]});
        let refused = apply(served.operator.clone(), bad).await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(refused.json::<serde_json::Value>().await.unwrap()["refused"].is_string());
        assert_eq!(station.revision("").unwrap(), before);
        assert_eq!(audits(&served, "roster.refused").len(), 2);

        let applied = apply(served.operator.clone(), documents.clone()).await;
        assert_eq!(applied.status(), StatusCode::OK);
        let applied: serde_json::Value = applied.json().await.unwrap();
        assert_eq!(applied["applied"], true);
        assert_eq!(
            applied["revision"],
            station.revision("").unwrap().get().to_string()
        );
        assert_eq!(
            station.load("").unwrap().roster.charges()["operation:G"]
                .settings
                .agent,
            "007"
        );
        let updates = audits(&served, "roster.update");
        assert_eq!(updates.len(), 3);
        let resources: Vec<_> = updates
            .iter()
            .map(|record| record.resource.clone().unwrap())
            .collect();
        assert!(resources.contains(&"config:charge".to_owned()));
        assert!(resources.contains(&"config:roster".to_owned()));

        let same = apply(served.operator.clone(), documents).await;
        let same: serde_json::Value = same.json().await.unwrap();
        assert_eq!(same["records"][0]["change"], "unchanged");
        assert!(same.get("revision").is_none(), "nothing stored: {same}");
        assert_eq!(audits(&served, "roster.update").len(), 3);

        for body in [
            json!({"records": []}),
            json!({"records": [{"kind": "access", "key": "settings", "definition": {}}]}),
            json!({"station": "x", "records": [{"kind": "agent", "key": "007", "definition": {}}]}),
            json!({"records": [
                {"kind": "agent", "key": "007", "definition": {}},
                {"kind": "agents", "key": "007", "definition": {}},
            ]}),
        ] {
            let bad = apply(served.operator.clone(), body.clone()).await;
            assert_eq!(bad.status(), StatusCode::BAD_REQUEST, "{body}");
        }
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn an_apply_that_removes_a_pinned_agents_role_answers_a_warning_and_still_applies() {
        use ai6::{ConfigProvider, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let (source, location) = sql_source(&directory);
        let station = SqlProvider::open(&location).unwrap();
        let roles = format!("{ROLES}{CONFIG_ROLES}");
        let served = served_with_roster(&roles, Some(source)).await;
        let apply = |body: serde_json::Value| {
            let served = &served;
            async move {
                call(
                    served,
                    &served.operator,
                    reqwest::Method::POST,
                    "resources/apply",
                    Some(body),
                )
                .await
                .json::<serde_json::Value>()
                .await
                .unwrap()
            }
        };
        let agent = |roles: &[&str]| {
            json!({"kind": "agent", "key": "007", "definition":
                {"handler": "mock-agent", "roles": roles}})
        };
        let first = apply(json!({"records": [
            {"kind": "role", "key": "intake", "definition": {"purpose": "Take in.", "policy": "Report."}},
            {"kind": "role", "key": "review", "definition": {"purpose": "Review.", "policy": "Report."}},
            agent(&["intake"]),
            {"kind": "operations", "key": "G", "definition": {"roster": ["007"], "sleepers": {
                "nightly": {"schedule": "0 3 * * *", "title": "Night", "agent": "007", "role": "intake"}}}},
        ]}))
        .await;
        assert_eq!(first["applied"], true, "{first}");
        assert!(first.get("warnings").is_none(), "{first}");

        let second = apply(json!({"records": [agent(&["review"])]})).await;
        assert_eq!(second["applied"], true, "the records are applied: {second}");
        let warning = second["warnings"][0].as_str().unwrap();
        assert!(
            warning.contains("Agent 007")
                && warning.contains("role intake")
                && warning.contains("sleeper nightly of G"),
            "{warning}"
        );
        assert!(
            station
                .load("")
                .unwrap()
                .roster
                .agent(None, "007")
                .unwrap()
                .has_role("review"),
            "stored all the same"
        );
        // Said once: the same pin is not news the next time.
        let third = apply(json!({"records": [agent(&["review"])]})).await;
        assert!(third.get("warnings").is_none(), "{third}");
    }

    #[cfg(feature = "cli")]
    /// One apply, answered with its status and body.
    async fn post_apply(
        served: &Served,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let response = call(
            served,
            &served.operator,
            reqwest::Method::POST,
            "resources/apply",
            Some(body),
        )
        .await;
        (response.status(), response.json().await.unwrap())
    }

    #[cfg(feature = "cli")]
    /// An Operation with a Source and a standing Sleeper, applied.
    async fn with_sleepers(served: &Served) {
        let (status, first) = post_apply(
            served,
            json!({"records": [
                {"kind": "role", "key": "intake", "definition": {"purpose": "Take in.", "policy": "Report."}},
                {"kind": "agent", "key": "007", "definition": {"handler": "mock-agent", "roles": ["intake"]}},
                {"kind": "operations", "key": "G", "definition": {"roster": ["007"],
                    "sources": {"board": {"provider": "github", "repo": "o/board"}},
                    "sleepers": {"nightly": {"schedule": "0 3 * * *", "title": "Night",
                        "agent": "007", "role": "intake", "standing": true}}}},
            ]}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{first}");
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn an_apply_that_drops_sources_is_refused_and_names_them() {
        use ai6::{ConfigProvider, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let (source, location) = sql_source(&directory);
        let station = SqlProvider::open(&location).unwrap();
        let roles = format!("{ROLES}{CONFIG_ROLES}");
        let served = served_with_roster(&roles, Some(source)).await;
        with_sleepers(&served).await;
        let before = station.revision("").unwrap();
        let overlay = json!({"records": [
            {"kind": "operations", "key": "G", "definition": {"roster": ["007"], "path": "/srv/g"}},
        ]});

        let (status, answer) = post_apply(&served, overlay.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        let refused = answer["refused"].as_str().unwrap();
        assert!(
            refused.contains("sources") && refused.contains("sleepers"),
            "names the fields: {refused}"
        );
        assert!(refused.contains("--replace"), "says what to do: {refused}");
        assert_eq!(station.revision("").unwrap(), before, "nothing stored");

        // A dry run shows the same and stores nothing.
        let mut dry = overlay.clone();
        dry["dry_run"] = json!(true);
        let (status, answer) = post_apply(&served, dry).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(
            answer["records"][0]["removed"],
            json!(["sources", "sleepers"])
        );
        assert!(
            answer["records"][0]["loses"][0]
                .as_str()
                .unwrap()
                .contains("board")
        );

        // Adding and changing fields needs nothing new.
        let (status, answer) = post_apply(
            &served,
            json!({"records": [{"kind": "operations", "key": "G", "definition": {
                "roster": ["007"], "path": "/srv/g",
                "sources": {"board": {"provider": "github", "repo": "o/board"}},
                "sleepers": {"nightly": {"schedule": "0 4 * * *", "title": "Night",
                    "agent": "007", "role": "intake", "standing": true}}}}]}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(
            answer["records"][0]["changed"],
            json!(["sleepers.nightly.schedule"])
        );

        // Named in `replace`, it is stored.
        let mut replace = overlay;
        replace["replace"] = json!(["operation/G"]);
        let (status, answer) = post_apply(&served, replace).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(answer["applied"], true);
        let roster = station.load("").unwrap().roster;
        let operation = roster.operation("G").unwrap();
        assert!(operation.sources.is_empty() && operation.sleepers.is_empty());
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_stale_revision_stores_nothing() {
        use ai6::{ConfigProvider, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let (source, location) = sql_source(&directory);
        let station = SqlProvider::open(&location).unwrap();
        let roles = format!("{ROLES}{CONFIG_ROLES}");
        let served = served_with_roster(&roles, Some(source)).await;
        with_sleepers(&served).await;
        let listed: serde_json::Value = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "roster/operations",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        let read = listed["records"][0]["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        let definition = json!({"roster": ["007"], "path": "/srv/g",
            "sources": {"board": {"provider": "github", "repo": "o/board"}},
            "sleepers": {"nightly": {"schedule": "0 3 * * *", "title": "Night",
                "agent": "007", "role": "intake", "standing": true}}});
        let body = |revision: &str| {
            json!({"records": [
                {"kind": "operations", "key": "G", "revision": revision, "definition": definition},
                {"kind": "role", "key": "extra", "definition": {"purpose": "Extra.", "policy": "Report."}},
            ]})
        };
        // Someone else changes the Operation after it was read.
        let (status, answer) = post_apply(
            &served,
            json!({"records": [{"kind": "operations", "key": "G", "definition": {
                "roster": ["007"], "path": "/srv/elsewhere",
                "sources": {"board": {"provider": "github", "repo": "o/board"}},
                "sleepers": {"nightly": {"schedule": "0 3 * * *", "title": "Night",
                    "agent": "007", "role": "intake", "standing": true}}}}]}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let before = station.revision("").unwrap();

        let (status, answer) = post_apply(&served, body(&read)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
        assert_eq!(answer["stale"], "operation/G");
        assert_ne!(answer["changed"], json!(read));
        assert_eq!(station.revision("").unwrap(), before, "nothing stored");
        assert!(
            station.load("").unwrap().roster.role("extra").is_err(),
            "the other record of the apply is not stored either"
        );

        let now = answer["changed"].as_str().unwrap().to_owned();
        let (status, answer) = post_apply(&served, body(&now)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(station.load("").unwrap().roster.role("extra").is_ok());
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_restored_operation_has_its_sleepers_again() {
        use ai6::{ConfigProvider, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let (source, location) = sql_source(&directory);
        let station = SqlProvider::open(&location).unwrap();
        let roles = format!("{ROLES}{CONFIG_ROLES}");
        let served = served_with_roster(&roles, Some(source)).await;
        with_sleepers(&served).await;
        let (status, answer) = post_apply(
            &served,
            json!({"replace": ["operation/G"], "records": [
                {"kind": "operations", "key": "G", "definition": {"roster": ["007"]}},
            ]}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(
            station
                .load("")
                .unwrap()
                .roster
                .operation("G")
                .unwrap()
                .sleepers
                .is_empty()
        );

        let kept: serde_json::Value = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "resources/operations/G/history",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        let versions = kept["versions"].as_array().unwrap();
        assert_eq!(versions.len(), 2, "{kept}");
        assert!(
            versions[0]["person"].as_str().unwrap().contains("operator"),
            "{kept}"
        );
        assert!(versions[0]["definition"].get("sleepers").is_none());
        let earlier = versions[1]["definition"].clone();
        assert!(earlier["sleepers"]["nightly"].is_object(), "{kept}");

        // An ordinary apply of the old definition, replacing the one stored.
        let listed: serde_json::Value = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "roster/operations",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        let read = listed["records"][0]["revision"].clone();
        let (status, answer) = post_apply(
            &served,
            json!({"replace": ["operation/G"], "records": [
                {"kind": "operations", "key": "G", "revision": read, "definition": earlier},
            ]}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let roster = station.load("").unwrap().roster;
        let operation = roster.operation("G").unwrap();
        assert!(
            operation.sleepers.contains_key("nightly") && operation.sources.contains_key("board")
        );
        assert!(
            audits(&served, "roster.update").len() >= 5,
            "the restore is audited as an apply is"
        );
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_history_holds_no_secret_the_live_record_has_lost() {
        use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};

        let roles = CONFIG_ROLES.replace("config:charge", "config:unex");
        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let served = served_with_roster(&roles, Some(source.clone())).await;
        let (first, second) = ("hunter2-planted", "correct-horse-planted");
        for (url, password) in [("ldaps://dc", first), ("ldaps://other", second)] {
            let set = call(
                &served,
                &served.operator,
                reqwest::Method::PUT,
                "roster/unex/settings?confirm=true",
                Some(json!({
                    "secret_fields": ["bind_password"],
                    "directory_config": {"url": url, "bind_password": password},
                })),
            )
            .await;
            assert_eq!(
                set.status(),
                StatusCode::OK,
                "{}",
                set.text().await.unwrap()
            );
        }
        // The live record holds the second only; no kept version holds either.
        let live = source
            .definitions(ConfigRecord::Unex, &ConfigScope::Global)
            .unwrap();
        assert!(live.records[0].1.text().contains(second));
        let versions = source
            .versions(ConfigRecord::Unex, &ConfigScope::Global, "settings")
            .unwrap();
        assert_eq!(versions.len(), 2);
        for version in &versions {
            let text = version.definition.text();
            assert!(!text.contains(first) && !text.contains(second), "{text}");
            assert!(text.contains("<redacted>"), "{text}");
        }
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn naming_a_secret_field_hides_it_in_the_versions_kept_before() {
        use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};

        let roles = CONFIG_ROLES.replace("config:charge", "config:unex");
        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let served = served_with_roster(&roles, Some(source.clone())).await;
        let planted = "hunter2-planted";
        // First written with no field named a secret, then with it named and the literal gone.
        for definition in [
            json!({"directory_config": {"url": "ldaps://dc", "bind_password": planted}}),
            json!({"secret_fields": ["bind_password"],
                "directory_config": {"url": "ldaps://dc", "bind_password":
                    {"provider": "file", "key": "ldap-bind"}}}),
        ] {
            let set = call(
                &served,
                &served.operator,
                reqwest::Method::PUT,
                "roster/unex/settings?confirm=true",
                Some(definition),
            )
            .await;
            assert_eq!(
                set.status(),
                StatusCode::OK,
                "{}",
                set.text().await.unwrap()
            );
        }
        let versions = source
            .versions(ConfigRecord::Unex, &ConfigScope::Global, "settings")
            .unwrap();
        assert!(versions.len() >= 2);
        for version in &versions {
            let text = version.definition.text();
            assert!(!text.contains(planted), "{text}");
        }
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_credential_in_any_family_is_not_kept_and_a_shown_version_is_not_put_back() {
        use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let (source, location) = sql_source(&directory);
        let station = SqlProvider::open(&location).unwrap();
        let served = served_with_roster(&format!("{ROLES}{CONFIG_ROLES}"), Some(source)).await;
        let planted = format!("ghp_{}", "A1b2C3d4E5f6G7h8I9j0K1l2");
        for policy in [
            format!("Report. Use {planted} to push."),
            "Report.".to_owned(),
        ] {
            let (status, answer) = post_apply(
                &served,
                json!({"records": [{"kind": "role", "key": "r", "definition":
                    {"purpose": "Keep.", "policy": policy}}]}),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{answer}");
        }
        let versions = station
            .versions(ConfigRecord::Role, &ConfigScope::Global, "r")
            .unwrap();
        assert!(versions.len() >= 2);
        let mut shown = None;
        for version in &versions {
            let text = version.definition.text();
            assert!(!text.contains(&planted), "{text}");
            if text.contains("<redacted>") {
                shown = Some(serde_json::to_value(&version.definition).unwrap());
            }
        }
        // Put back as it was shown, it would store the placeholder: refused, naming the field.
        let put = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/role/r",
            Some(shown.expect("a version shows the credential as redacted")),
        )
        .await;
        assert_eq!(put.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let answer = put.text().await.unwrap();
        assert!(
            answer.contains("policy") && answer.contains("<redacted>"),
            "{answer}"
        );
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_secret_providers_own_credential_is_never_read_back_and_a_save_keeps_it() {
        use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let (source, location) = sql_source(&directory);
        let store = SqlProvider::open(&location).unwrap();
        let roles = CONFIG_ROLES.replace("config:charge", "config:secret_provider");
        let served = served_with_roster(&format!("{ROLES}{roles}"), Some(source)).await;
        let planted = "hunter2-planted";
        let put = async |path: &str, definition: serde_json::Value| {
            let answer = call(
                &served,
                &served.operator,
                reqwest::Method::PUT,
                path,
                Some(definition),
            )
            .await;
            (answer.status(), answer.text().await.unwrap())
        };
        let path = "roster/secret_providers/vault";
        let (status, answer) = put(
            path,
            json!({"provider": "bitwarden", "session": planted, "server": "https://a.example"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(!answer.contains(planted), "{answer}");

        let mut read = Vec::new();
        for path in [
            "roster/secret_providers",
            "resources/secret_providers/vault/history",
        ] {
            let answer = call(&served, &served.operator, reqwest::Method::GET, path, None).await;
            assert_eq!(answer.status(), StatusCode::OK, "{path}");
            read.push(answer.text().await.unwrap());
            assert!(!read.last().unwrap().contains(planted), "{path}: {read:?}");
        }
        let shown: serde_json::Value = serde_json::from_str(&read[0]).unwrap();
        let mut shown = shown["records"][0]["definition"].clone();
        assert_eq!(shown["session"], "<redacted>");
        shown["server"] = json!("https://b.example");
        let (status, answer) = put(path, shown.clone()).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let stored = store
            .definitions(ConfigRecord::SecretProvider, &ConfigScope::Global)
            .unwrap();
        let stored = serde_json::to_value(&stored.records[0].1).unwrap();
        assert_eq!(stored["session"], planted);
        assert_eq!(stored["server"], "https://b.example");

        // Neither another provider nor another record is given it.
        let mut switched = shown.clone();
        switched["provider"] = json!("other");
        for (path, sent) in [(path, switched), ("roster/secret_providers/second", shown)] {
            let (status, answer) = put(path, sent).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{path}: {answer}");
            assert!(answer.contains("<redacted>"), "{answer}");
        }
    }

    /// By the provider's schema, since the setting's name does not say it holds one.
    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_providers_credential_shows_in_no_history_and_in_no_effective_operation() {
        let directory = crate::controls::tests::CaseDir::new();
        let (source, _) = sql_source(&directory);
        let served = served_with_roster(&format!("{ROLES}{CONFIG_ROLES}"), Some(source)).await;
        let check_in = |id: &str| {
            let provider = json!({
                "id": id, "name": id, "version": "0", "kinds": ["ai6_source"], "digest": "",
                "schema": {"type": "object", "properties": {
                    "unlock": {"type": "string", "x-sensitive": true, "x-section": "agent"},
                    "board": {"type": "string", "x-section": "agent"},
                }},
            });
            serde_json::from_value(json!({"providers": [provider]})).unwrap()
        };
        served.registry.check_in("hq", check_in("tracker")).unwrap();
        let planted = "hunter2-planted";
        for board in ["first", "second"] {
            let (status, answer) = post_apply(
                &served,
                json!({"records": [{"kind": "operations", "key": "G", "definition": {
                    "path": "/srv/g", "sources": {"desk": {
                        "provider": "tracker", "unlock": planted, "board": board
                    }}
                }}]}),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{answer}");
        }
        let read = async |path: &str| {
            let answer = call(&served, &served.operator, reqwest::Method::GET, path, None).await;
            assert_eq!(answer.status(), StatusCode::OK, "{path}");
            answer.json::<serde_json::Value>().await.unwrap()
        };
        let history = read("resources/operations/G/history").await;
        let versions = history["versions"].as_array().unwrap();
        assert!(versions.len() >= 2, "{history}");
        for (version, board) in versions.iter().zip(["second", "first"]) {
            let desk = &version["definition"]["sources"]["desk"];
            assert_eq!(desk["unlock"], "<redacted>", "{version}");
            assert_eq!(desk["board"], board, "{version}");
        }
        let effective = "roster/operation/G/effective";
        let shown = read(effective).await;
        let desk = &shown["definition"]["sources"]["desk"];
        assert_eq!(desk["unlock"], "<redacted>", "{shown}");
        assert_eq!(desk["board"], "second", "{shown}");

        // With no host to say which of its settings are credentials, no text of it is shown.
        served.registry.check_in("hq", check_in("other")).unwrap();
        let shown = read(effective).await;
        let desk = &shown["definition"]["sources"]["desk"];
        assert_eq!(desk["unlock"], "<redacted>", "{shown}");
        assert_eq!(desk["board"], "<redacted>", "{shown}");
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn the_store_keeps_only_the_last_versions_it_is_set_to() {
        use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let (source, location) = sql_source(&directory);
        let station = SqlProvider::open(&location).unwrap();
        let served = served_with_roster(&format!("{ROLES}{CONFIG_ROLES}"), Some(source)).await;
        for round in 0..15 {
            let (status, answer) = post_apply(
                &served,
                json!({"records": [{"kind": "role", "key": "r", "definition":
                    {"purpose": format!("Round {round}."), "policy": "Report."}}]}),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{answer}");
        }
        let versions = station
            .versions(ConfigRecord::Role, &ConfigScope::Global, "r")
            .unwrap();
        assert_eq!(versions.len(), 10, "the default depth");
        assert!(versions[0].definition.text().contains("Round 14"));
        assert!(versions[9].definition.text().contains("Round 5"));
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_replace_says_which_standing_missions_lose_their_sleeper() {
        use ai6::{ConfigProvider, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let (source, location) = sql_source(&directory);
        let station = SqlProvider::open(&location).unwrap();
        let roles = format!("{ROLES}{CONFIG_ROLES}");
        let served = served_with_roster(&roles, Some(source)).await;
        with_sleepers(&served).await;
        let roster = station.load("").unwrap().roster;
        let sleeper = roster.operation("G").unwrap().sleepers["nightly"].clone();
        served
            .registry
            .authorize_sleeper("G", "nightly", &sleeper, "operator", 1)
            .unwrap();
        served
            .registry
            .fire_sleeper("G", "nightly", &sleeper, 1_792_897_200, "hq")
            .unwrap();
        let mission = served.registry.list_new().unwrap().remove(0).shown_handle();

        let (status, answer) = post_apply(
            &served,
            json!({"dry_run": true, "replace": ["operations/G"], "records": [
                {"kind": "operations", "key": "G", "definition": {"roster": ["007"]}},
            ]}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let loses = answer["records"][0]["loses"].to_string();
        assert!(
            loses.contains("Sleeper nightly") && loses.contains(&mission),
            "names the Sleeper and the Mission it feeds: {loses}"
        );
        assert!(loses.contains("Source board"), "{loses}");
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn an_apply_previews_the_exposure_it_leads_to() {
        let directory = crate::controls::tests::CaseDir::new();
        let (source, _) = sql_source(&directory);
        let roles = format!("{ROLES}{CONFIG_ROLES}");
        let served = served_with_roster(&roles, Some(source)).await;
        with_sleepers(&served).await;
        let strict = json!(["proposals", "approvals", "cables", "secrets", "issues"]);
        async fn effective(served: &Served) -> serde_json::Value {
            let answer = call(
                served,
                &served.operator,
                reqwest::Method::GET,
                "roster/operation/G/effective",
                None,
            )
            .await;
            answer.json::<serde_json::Value>().await.unwrap()["exposure_restrictions"].clone()
        }
        assert_eq!(effective(&served).await, strict, "strict until configured");

        // A dry run says what an exposed Run would be held to, before and after.
        let overlay = |preset: &str| {
            json!({"dry_run": true, "replace": ["operations/G"], "records": [
                {"kind": "operations", "key": "G", "definition":
                    {"roster": ["007"], "exposure": {"preset": preset}}},
            ]})
        };
        let (status, answer) = post_apply(&served, overlay("strict-except-secrets")).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let shown = answer["records"][0]["exposure"].clone();
        assert_eq!(shown["before"], strict, "{answer}");
        let after = json!(["proposals", "approvals", "cables", "issues"]);
        assert_eq!(shown["after"], after, "{answer}");
        assert_eq!(effective(&served).await, strict, "a dry run stores nothing");

        // What it shows is what the roster then enforces.
        let mut stored = overlay("strict-except-secrets");
        stored["dry_run"] = json!(false);
        let (status, answer) = post_apply(&served, stored).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(effective(&served).await, shown["after"]);

        // A new Operation under it shows the exposure it inherits and nothing before it.
        let (status, answer) = post_apply(
            &served,
            json!({"dry_run": true, "records": [
                {"kind": "operations", "key": "H", "definition": {"parent": "G", "roster": ["007"]}},
                {"kind": "operations", "key": "J", "definition":
                    {"parent": "G", "roster": ["007"], "exposure": {"preset": "observe"}}},
            ]}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let records = answer["records"].as_array().unwrap();
        let of = |key: &str| {
            records.iter().find(|record| record["key"] == key).unwrap()["exposure"].clone()
        };
        assert_eq!(of("H"), json!({"after": after}), "inherited from G");
        assert_eq!(of("J"), json!({"after": []}), "its own preset replaces it");
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn an_apply_of_a_looser_assistant_waits_for_confirmation() {
        use ai6::{ConfigProvider, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let (source, location) = sql_source(&directory);
        let station = SqlProvider::open(&location).unwrap();
        let served = served_with_roster(ROLES, Some(source)).await;
        let body = |confirm: bool| {
            json!({"confirm": confirm, "records": [
                {"kind": "assistant", "key": "settings", "definition": {"allow_elevated": true}},
            ]})
        };
        let before = station.revision("").unwrap();
        let held: serde_json::Value = call(
            &served,
            &served.operator,
            reqwest::Method::POST,
            "resources/apply",
            Some(body(false)),
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(held["applied"], false);
        assert_eq!(held["findings"][0]["key"], "allow_elevated", "{held}");
        assert_eq!(station.revision("").unwrap(), before);
        assert!(audits(&served, "roster.update").is_empty());

        let done: serde_json::Value = call(
            &served,
            &served.operator,
            reqwest::Method::POST,
            "resources/apply",
            Some(body(true)),
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(done["applied"], true);
        assert!(
            done["findings"]
                .as_array()
                .is_some_and(|findings| !findings.is_empty())
        );
        assert!(
            station
                .load("")
                .unwrap()
                .roster
                .assistant()
                .allow_elevated()
        );
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_record_another_names_is_not_removed_and_the_kinds_are_listed_with_what_is_held() {
        use ai6::{ConfigProvider, ConfigRecord, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let (source, location) = sql_source(&directory);
        let station = SqlProvider::open(&location).unwrap();
        let global = ai6::ConfigScope::Global;
        source
            .put(
                ConfigRecord::Operation,
                &global,
                "G",
                &crate::rec(json!({"roster": ["007"]})),
            )
            .unwrap();
        source
            .put(
                ConfigRecord::Agent,
                &global,
                "007",
                &crate::rec(json!({"handler": "mock-agent", "clearance": "00"})),
            )
            .unwrap();
        source
            .put(
                ConfigRecord::Cover,
                &global,
                "house",
                &crate::rec(json!({"description": "House style."})),
            )
            .unwrap();
        let roles = format!("{ROLES}{CONFIG_ROLES}");
        let served = served_with_roster(&roles, Some(source)).await;

        let listed: serde_json::Value = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "resources",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        let kind = |name: &str| {
            listed
                .as_array()
                .unwrap()
                .iter()
                .find(|kind| kind["kind"] == name)
                .unwrap()
                .clone()
        };
        assert_eq!(kind("charge")["route"], "charges");
        assert_eq!(kind("charge")["allowed"], json!(["config.read"]));
        assert_eq!(kind("charge")["resource"], "config:charge");
        assert_eq!(kind("agent")["allowed"], json!(["roster.read"]));
        // The Station record is served like the other station-scoped families.
        assert_eq!(kind("station")["route"], "station");
        assert_eq!(kind("station")["station_scoped"], true);
        assert_eq!(kind("station")["singleton"], true);

        // The singular name routes like the plural.
        let by_name = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "roster/agent",
            None,
        )
        .await;
        assert_eq!(by_name.status(), StatusCode::OK);

        let refused = call(
            &served,
            &served.operator,
            reqwest::Method::DELETE,
            "roster/agents/007",
            None,
        )
        .await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let reason = refused.json::<serde_json::Value>().await.unwrap()["refused"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(reason.contains("operation G"), "{reason}");
        assert_eq!(audits(&served, "roster.refused").len(), 1);
        assert!(
            station
                .load("")
                .unwrap()
                .roster
                .agent_ids()
                .any(|id| id == "007")
        );

        let forced = call(
            &served,
            &served.operator,
            reqwest::Method::DELETE,
            "roster/covers/house",
            None,
        )
        .await;
        assert_eq!(forced.status(), StatusCode::OK);
        let gone = call(
            &served,
            &served.operator,
            reqwest::Method::DELETE,
            "roster/covers/house",
            None,
        )
        .await;
        assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    }

    const PROVIDER_ROLES: &str = r#"
        [role.roster-managers]
        actions = ["roster.read", "roster.manage", "audit.read"]

        [[rule]]
        subject = "person:operator-007"
        scope = "config:roster"
        role = "roster-managers"

        [role.station-readers]
        actions = ["station.read"]

        [[rule]]
        subject = "person:operator-007"
        scope = "station:worker"
        role = "station-readers"

        [role.roster-readers]
        actions = ["roster.read"]

        [[rule]]
        subject = "person:viewer-007"
        scope = "config:roster"
        role = "roster-readers"
    "#;

    fn provider(id: &str, kind: &str, schema: Option<serde_json::Value>) -> serde_json::Value {
        let mut entry = json!({
            "id": id, "name": id, "version": "1", "kinds": [kind],
            "digest": format!("sha256:{id}")
        });
        if let Some(schema) = schema {
            entry["schema"] = schema;
            entry["form"] = json!({"fields": {}});
        }
        entry
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_hosts_providers_are_reported_and_a_record_holding_another_providers_settings_is_refused()
     {
        use ai6::{ConfigProvider, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let served = served_with_roster(PROVIDER_ROLES, Some(source.clone())).await;
        served
            .registry
            .check_in(
                "worker",
                serde_json::from_value(serde_json::json!({
                    "providers": [
                        provider(
                            "claude",
                            "ai6_agent_handler",
                            Some(json!({"type": "object", "properties": {
                                            "allowed_tools": {"x-section": "agent"},
                                            "program": {"x-section": "station"}
                            }}))
                        ),
                        provider(
                            "git",
                            "ai6_safehouse",
                            Some(json!({"type": "object", "properties": {"base": {}}}))
                        ),
                        provider("copy", "ai6_safehouse", None),
                    ]
                }))
                .unwrap(),
            )
            .unwrap();

        // The Station's providers, with the schema and form of each one's configuration.
        let reported: serde_json::Value = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "stations/worker/providers",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(reported["host"], "worker");
        let ids: Vec<&str> = reported["providers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["claude", "git", "copy"]);
        assert_eq!(
            reported["providers"][1]["schema"]["properties"]["base"],
            json!({})
        );
        assert_eq!(reported["providers"][1]["form"], json!({"fields": {}}));

        // Merged across the hosts the person may read, narrowed to a kind.
        let merged: serde_json::Value = call(
            &served,
            &served.operator,
            reqwest::Method::GET,
            "providers?kind=ai6_safehouse",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        let ids: Vec<&str> = merged["providers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["copy", "git"]);
        assert_eq!(merged["providers"][1]["hosts"], json!(["worker"]));

        // A person who may not read the Station reads none of its providers.
        let hidden = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "stations/worker/providers",
            None,
        )
        .await;
        assert_eq!(hidden.status(), StatusCode::FORBIDDEN);

        // An Agent's settings must be the chosen handler's, and only those an Agent may set.
        let put = |key: &'static str, body: serde_json::Value| {
            let served = &served;
            async move {
                call(
                    served,
                    &served.operator,
                    reqwest::Method::PUT,
                    &format!("roster/agents/{key}"),
                    Some(body),
                )
                .await
            }
        };
        let ok = put(
            "007",
            json!({"handler": "claude", "handler_settings": {"allowed_tools": ["Read"]}}),
        )
        .await;
        assert_eq!(ok.status(), StatusCode::OK);
        let refused = put(
            "008",
            json!({"handler": "claude", "handler_settings": {"program": "/bin/sh"}}),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let reason: serde_json::Value = refused.json().await.unwrap();
        let reason = reason["refused"].as_str().unwrap();
        assert!(
            reason.contains("\"claude\"") && reason.contains("\"program\""),
            "{reason}"
        );
        let unknown = put("009", json!({"handler": "codex-typo"})).await;
        assert_eq!(unknown.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            unknown.text().await.unwrap().contains("codex-typo"),
            "names the provider it does not find"
        );

        // An Operation's safe house is one the hosts report.
        let copy = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/operations/G",
            Some(json!({"roster": ["007"], "workspace": {"provider": "worktree"}})),
        )
        .await;
        assert_eq!(copy.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(copy.text().await.unwrap().contains("worktree"));
        assert_eq!(audits(&served, "roster.refused").len(), 3);
        assert!(
            source
                .load("")
                .unwrap()
                .roster
                .agent_ids()
                .any(|id| id == "007")
        );
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn the_station_record_pairing_options_are_edited_through_the_gateway_with_confirmation_of_new_findings()
     {
        use ai6::{ConfigProvider, SqlProvider};

        let roles = CONFIG_ROLES.replace("config:charge", "config:station");
        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let served = served_with_roster(&roles, Some(source.clone())).await;

        let looser = json!({
            "peers": {
                "pin": true,
                "pin_attempts": 3,
                "pin_ttl": null,
                "device_ttl": 1200,
                "invitation": false,
                "device": false,
                "max_connections": 64,
                "handshake_timeout": 5
            }
        });
        let held = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/station/settings",
            Some(looser.clone()),
        )
        .await;
        assert_eq!(held.status(), StatusCode::OK);
        let held: serde_json::Value = held.json().await.unwrap();
        assert_eq!(held["applied"], false, "{held}");
        let findings = held["findings"].as_array().unwrap();
        let text = serde_json::to_string(findings).unwrap();
        for expected in [
            "peers.pin",
            "peers.pin_attempts",
            "peers.pin_ttl",
            "peers.device_ttl",
        ] {
            assert!(text.contains(expected), "{expected}: {held}");
        }
        assert_eq!(
            source.load("").unwrap().settings.station.peers,
            ai6::station::limits::PeerLimits::default(),
            "held until confirmed"
        );

        let confirmed = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/station/settings?confirm=true",
            Some(looser),
        )
        .await;
        assert_eq!(confirmed.status(), StatusCode::OK);
        let confirmed: serde_json::Value = confirmed.json().await.unwrap();
        assert!(confirmed["revision"].is_string(), "{confirmed}");
        assert_eq!(audits(&served, "roster.update").len(), 1);
        let loaded = source.load("").unwrap().settings.station.peers;
        assert!(loaded.pin && !loaded.invitation && !loaded.device);
        assert_eq!(loaded.pin_attempts, 3);
        assert_eq!(loaded.pin_ttl.get(), None);
        assert_eq!(
            loaded.device_ttl.get(),
            Some(std::time::Duration::from_secs(1200))
        );
        assert_eq!(loaded.max_connections, 64);
        assert_eq!(
            loaded.handshake_timeout.0,
            std::time::Duration::from_secs(5)
        );

        // Tightening back to defaults needs no confirmation.
        let strict = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/station/settings",
            Some(json!({"peers": {"invitation": false, "handshake_timeout": 3}})),
        )
        .await;
        assert_eq!(strict.status(), StatusCode::OK);
        let strict: serde_json::Value = strict.json().await.unwrap();
        assert!(strict["revision"].is_string(), "{strict}");
        assert!(!source.load("").unwrap().settings.station.peers.pin);
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_pool_that_opens_moneypenny_s_network_is_told_and_audited_with_who_set_it() {
        use ai6::SqlProvider;

        const POOL_ROLES: &str = r#"
            [role.pool-managers]
            actions = ["config.read", "config.manage"]

            [[rule]]
            subject = "person:operator-007"
            scope = "config:pool"
            role = "pool-managers"
        "#;
        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let served = served_with_roster(POOL_ROLES, Some(source.clone())).await;
        let put = |body: serde_json::Value| {
            call(
                &served,
                &served.operator,
                reqwest::Method::PUT,
                "roster/pools/team",
                Some(body),
            )
        };

        // A pool that leaves the network to the `assistant` record is outside no rule.
        let plain: serde_json::Value =
            put(json!({"handler": "claude", "account": {"work": {"kind": "harness-login"}}}))
                .await
                .json()
                .await
                .unwrap();
        assert!(
            plain["findings"].as_array().is_none_or(Vec::is_empty),
            "{plain}"
        );

        // `open` is outside the policy in force: the person who set it is told, and the audit row names it.
        let opened = put(json!({"handler": "claude", "assistant_network": "open", "account": {"work": {"kind": "harness-login"}}})).await;
        assert_eq!(opened.status(), StatusCode::OK);
        let opened: serde_json::Value = opened.json().await.unwrap();
        let lines = opened["findings"].as_array().unwrap();
        assert_eq!(lines.len(), 1, "{opened}");
        assert!(
            lines[0]["section"] == "pool:team" && lines[0]["key"] == "assistant_network",
            "{opened}"
        );
        let updates = audits(&served, "roster.update");
        assert_eq!(updates.len(), 2, "{updates:?}");
        let last = updates
            .iter()
            .find(|row| row.target.contains("outside policy:"))
            .expect("the audit row of the finding");
        assert!(last.actor.contains("operator-007"), "{}", last.actor);
        assert!(
            last.target.contains("pool:team assistant_network"),
            "{}",
            last.target
        );

        // Saving the same value again is not new.
        let again: serde_json::Value =
            put(json!({"handler": "claude", "assistant_network": "open", "account": {"work": {"kind": "harness-login"}}}))
                .await
                .json()
                .await
                .unwrap();
        assert!(
            again["findings"].as_array().is_none_or(Vec::is_empty),
            "{again}"
        );
    }

    /// A gateway over a SQLite roster holding `P`, which caps and locks, and a capped `Q`.
    #[cfg(feature = "cli")]
    async fn capped_roster() -> (Served, crate::controls::tests::CaseDir) {
        use ai6::{ConfigProvider, ConfigRecord, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        for (key, definition) in [
            ("P", parent_definition(&["clearance", "max_concurrent"], 2)),
            ("Q", json!({"subtree": {"cost_usd_per_day": 20}})),
        ] {
            source
                .put(
                    ConfigRecord::Operation,
                    &ai6::ConfigScope::Global,
                    key,
                    &crate::rec(definition),
                )
                .unwrap();
        }
        (served_with_roster(ROLES, Some(source)).await, directory)
    }

    #[cfg(feature = "cli")]
    fn parent_definition(locked: &[&str], cap: u64) -> serde_json::Value {
        json!({
            "locked": locked,
            "clearance": "field",
            "max_concurrent": 4,
            "subtree": {"max_concurrent": cap}
        })
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn an_operation_write_that_changes_a_cap_or_a_lock_is_told_and_audited() {
        let (served, _directory) = capped_roster().await;
        let put = |definition: serde_json::Value| {
            let served = &served;
            async move {
                let response = call(
                    served,
                    &served.operator,
                    reqwest::Method::PUT,
                    "roster/operations/P",
                    Some(definition),
                )
                .await;
                assert_eq!(response.status(), StatusCode::OK);
                response.json::<serde_json::Value>().await.unwrap()
            }
        };

        // Tightening the cap says nothing.
        let lowered = put(parent_definition(&["clearance", "max_concurrent"], 1)).await;
        assert!(lowered.get("changes").is_none(), "{lowered}");
        assert!(audits(&served, "roster.bounds_changed").is_empty());

        // Raising it is told and audited once.
        let raised = put(parent_definition(&["clearance", "max_concurrent"], 5)).await;
        let lines = raised["changes"].as_array().unwrap();
        assert_eq!(lines.len(), 1, "{raised}");
        let line = lines[0].as_str().unwrap();
        assert!(
            line.contains("\"P\"") && line.contains("max_concurrent"),
            "{line}"
        );
        let rows = audits(&served, "roster.bounds_changed");
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(
            rows[0].target.contains("P") && rows[0].target.contains("max_concurrent raised"),
            "{}",
            rows[0].target
        );

        // Dropping a key from `locked` is one line and one more row.
        let dropped = put(parent_definition(&["max_concurrent"], 5)).await;
        let lines = dropped["changes"].as_array().unwrap();
        assert_eq!(lines.len(), 1, "{dropped}");
        assert!(
            lines[0]
                .as_str()
                .unwrap()
                .contains("no longer locks clearance"),
            "{dropped}"
        );
        assert_eq!(audits(&served, "roster.bounds_changed").len(), 2);
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn removing_a_capped_operation_and_applying_a_dropped_lock_are_told_and_audited() {
        let (served, _directory) = capped_roster().await;

        let removed = call(
            &served,
            &served.operator,
            reqwest::Method::DELETE,
            "roster/operations/Q",
            None,
        )
        .await;
        assert_eq!(removed.status(), StatusCode::OK);
        let removed: serde_json::Value = removed.json().await.unwrap();
        let lines = removed["changes"].as_array().unwrap();
        assert_eq!(lines.len(), 1, "{removed}");
        assert!(
            lines[0].as_str().unwrap().contains("\"Q\"")
                && lines[0].as_str().unwrap().contains("subtree cap"),
            "{removed}"
        );
        assert_eq!(audits(&served, "roster.bounds_changed").len(), 1);

        let applied = call(
            &served,
            &served.operator,
            reqwest::Method::POST,
            "resources/apply",
            Some(json!({"records": [{
                "kind": "operation",
                "key": "P",
                "definition": parent_definition(&["max_concurrent"], 2)
            }]})),
        )
        .await;
        assert_eq!(applied.status(), StatusCode::OK);
        let applied: serde_json::Value = applied.json().await.unwrap();
        assert_eq!(applied["applied"], true, "{applied}");
        let lines = applied["changes"].as_array().unwrap();
        assert_eq!(lines.len(), 1, "{applied}");
        assert!(
            lines[0]
                .as_str()
                .unwrap()
                .contains("no longer locks clearance"),
            "{applied}"
        );
        let rows = audits(&served, "roster.bounds_changed");
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(
            rows.iter()
                .any(|row| row.target.contains("no longer locks clearance")),
            "{rows:?}"
        );
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn the_effective_view_carries_the_ceilings_that_bind_an_operation_placed_under_it() {
        use ai6::{ConfigProvider, ConfigRecord, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        for (key, definition) in [
            (
                "P",
                json!({"locked": ["clearance", "max_concurrent"], "clearance": "field", "max_concurrent": 4}),
            ),
            (
                "C",
                json!({"parent": "P", "locked": ["max_concurrent"], "max_concurrent": 3}),
            ),
        ] {
            source
                .put(
                    ConfigRecord::Operation,
                    &ai6::ConfigScope::Global,
                    key,
                    &crate::rec(definition),
                )
                .unwrap();
        }
        let served = served_with_roster(ROLES, Some(source)).await;
        let answer = call(
            &served,
            &served.viewer,
            reqwest::Method::GET,
            "roster/operation/C/effective",
            None,
        )
        .await;
        assert_eq!(answer.status(), StatusCode::OK);
        let answer: serde_json::Value = answer.json().await.unwrap();
        assert_eq!(
            answer["locks_below"],
            json!([
                {"key": "clearance", "ancestor": "P", "shown": "field",
                 "bound": {"kind": "one_of", "allowed": ["desk", "field"]}},
                {"key": "max_concurrent", "ancestor": "C", "shown": "3",
                 "bound": {"kind": "at_most", "most": 3, "usd": false}},
            ]),
            "{answer}"
        );
    }

    /// What the tests below read and write: the `station` and `policies` records, as the operator.
    const POLICY_ROLES: &str = r#"
        [role.policy-managers]
        actions = ["config.read", "config.manage"]

        [[rule]]
        subject = "person:operator-007"
        scope = "config:station"
        role = "policy-managers"

        [[rule]]
        subject = "person:operator-007"
        scope = "config:policies"
        role = "policy-managers"
    "#;

    /// A `policies` record that uses `lab`, which refuses a PIN.
    fn lab_refusing_a_pin() -> serde_json::Value {
        json!({
            "use": "lab",
            "policy": {"lab": {
                "from": "default",
                "rules": {"station": {"peers.pin": {
                    "expect": "equal", "value": "false", "on_unmet": "refuse",
                    "note": "a PIN is a short secret",
                }}},
            }},
        })
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_write_with_a_refused_finding_is_422_and_stores_nothing() {
        use ai6::ConfigProvider;

        let directory = crate::controls::tests::CaseDir::new();
        let (source, _) = sql_source(&directory);
        let served = served_with_roster(POLICY_ROLES, Some(source.clone())).await;
        let stored = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/policies/settings",
            Some(lab_refusing_a_pin()),
        )
        .await;
        assert_eq!(stored.status(), StatusCode::OK, "{:?}", stored.text().await);
        let before = source.revision("").unwrap();

        let pin = json!({"peers": {"pin": true}});
        let refused = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/station/settings?confirm=true",
            Some(pin.clone()),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let refused: serde_json::Value = refused.json().await.unwrap();
        let reason = refused["refused"].as_str().unwrap();
        assert!(
            reason.contains("refused by policy \"lab\": ")
                && reason.contains("Set in the record layer")
                && reason.contains("peers.pin"),
            "{refused}"
        );
        assert_eq!(refused["findings"][0]["response"], "refuse", "{refused}");
        assert_eq!(refused["findings"][0]["layer"], "record", "{refused}");
        assert_eq!(source.revision("").unwrap(), before, "nothing was stored");
        assert!(
            source
                .definitions(ai6::ConfigRecord::Station, &ai6::ConfigScope::Global)
                .unwrap()
                .records
                .is_empty()
        );
        assert_eq!(audits(&served, "roster.refused").len(), 1);

        // The same records through an apply, a dry run included, are refused alike.
        for dry_run in [false, true] {
            let applied = call(
                &served,
                &served.operator,
                reqwest::Method::POST,
                "resources/apply",
                Some(json!({"dry_run": dry_run, "confirm": true, "records": [
                    {"kind": "station", "key": "settings", "definition": pin.clone()},
                ]})),
            )
            .await;
            assert_eq!(applied.status(), StatusCode::UNPROCESSABLE_ENTITY);
            let applied: serde_json::Value = applied.json().await.unwrap();
            assert!(
                applied["refused"]
                    .as_str()
                    .unwrap()
                    .contains("refused by policy \"lab\": "),
                "{applied}"
            );
        }
        assert_eq!(source.revision("").unwrap(), before, "nothing was stored");

        // A value the rule accepts is stored.
        let accepted = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/station/settings",
            Some(json!({"peers": {"pin": false}})),
        )
        .await;
        assert_eq!(accepted.status(), StatusCode::OK);
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_policies_write_is_live_at_the_next_revision() {
        use ai6::ConfigProvider;

        let directory = crate::controls::tests::CaseDir::new();
        let (source, _) = sql_source(&directory);
        let served = served_with_roster(POLICY_ROLES, Some(source.clone())).await;
        let pin = |confirm: &str| {
            call(
                &served,
                &served.operator,
                reqwest::Method::PUT,
                if confirm.is_empty() {
                    "roster/station/settings"
                } else {
                    "roster/station/settings?confirm=true"
                },
                Some(json!({"peers": {"pin": true}})),
            )
        };
        // Under the shipped `default` a PIN is reported, and a trust-root record waits for a person to confirm.
        let held: serde_json::Value = pin("").await.json().await.unwrap();
        assert_eq!(held["applied"], false, "{held}");
        assert_eq!(held["findings"][0]["response"], "report", "{held}");
        assert_eq!(pin("yes").await.status(), StatusCode::OK);

        let effective = |served: &Served| {
            let (base, token) = (served.base.clone(), served.operator.clone());
            async move {
                reqwest::Client::new()
                    .get(format!("{base}/v1/user/policies/effective"))
                    .bearer_auth(token)
                    .send()
                    .await
                    .unwrap()
                    .json::<serde_json::Value>()
                    .await
                    .unwrap()
            }
        };
        assert_eq!(effective(&served).await["policy"], "default");

        // A policy that refuses a PIN is refused while one is stored, and in force once there is
        // none, at the next write, with no restart.
        let held = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/policies/settings",
            Some(lab_refusing_a_pin()),
        )
        .await;
        assert_eq!(held.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let unset = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/station/settings?confirm=true",
            Some(json!({"peers": {"pin": false}})),
        )
        .await;
        assert_eq!(unset.status(), StatusCode::OK);
        let revision = source.revision("").unwrap();
        let lab = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/policies/settings",
            Some(lab_refusing_a_pin()),
        )
        .await;
        assert_eq!(lab.status(), StatusCode::OK);
        assert_ne!(source.revision("").unwrap(), revision);
        assert_eq!(effective(&served).await["policy"], "lab");
        assert_eq!(pin("yes").await.status(), StatusCode::UNPROCESSABLE_ENTITY);

        // `open` holds no rules: the same write is stored, with nothing outside the policy.
        let open = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/policies/settings",
            Some(json!({"use": "open"})),
        )
        .await;
        assert_eq!(open.status(), StatusCode::OK);
        assert_eq!(effective(&served).await["policy"], "open");
        let stored: serde_json::Value = pin("").await.json().await.unwrap();
        assert!(stored["revision"].is_string(), "{stored}");
        assert!(stored.get("findings").is_none(), "{stored}");
    }

    /// A packager's `default` that refuses a PIN, and an `open` that asks for nothing.
    const DEFAULT_REFUSING_A_PIN: &str = "[rules.station]\n\"peers.pin\" = { expect = \"equal\", value = \"false\", on_unmet = \"refuse\" }\n";

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_policies_write_that_would_refuse_what_is_stored_answers_422_and_changes_nothing() {
        use ai6::ConfigProvider;
        use ai6::directorates::m::policies::Install;

        let directory = crate::controls::tests::CaseDir::new();
        let (source, _) = sql_source(&directory);
        let install = Install::read(
            DEFAULT_REFUSING_A_PIN,
            "description = \"no rules\"\n",
            "description = \"no rules\"\n",
            "# no limits\n",
        )
        .unwrap();
        let served = crate::controls::tests::served_configured(
            POLICY_ROLES,
            Some(source.clone()),
            None,
            |gateway| gateway.policy(Arc::new(crate::GatewayPolicy::with_install(install, None))),
        )
        .await;
        let send =
            |method: reqwest::Method, path: &'static str, body: Option<serde_json::Value>| {
                call(&served, &served.operator, method, path, body)
            };

        // Under `open` a PIN is stored.
        let open = send(
            reqwest::Method::PUT,
            "roster/policies/settings",
            Some(json!({"use": "open"})),
        )
        .await;
        assert_eq!(open.status(), StatusCode::OK, "{:?}", open.text().await);
        let pin = send(
            reqwest::Method::PUT,
            "roster/station/settings?confirm=true",
            Some(json!({"peers": {"pin": true}})),
        )
        .await;
        assert_eq!(pin.status(), StatusCode::OK, "{:?}", pin.text().await);
        let before = source.revision("").unwrap();

        // A policy that refuses what is stored is refused, naming the rule and its layer.
        let put = send(
            reqwest::Method::PUT,
            "roster/policies/settings",
            Some(json!({"use": "default"})),
        )
        .await;
        assert_eq!(put.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let put: serde_json::Value = put.json().await.unwrap();
        assert!(
            put["refused"]
                .as_str()
                .unwrap()
                .contains("refused by policy \"default\": ")
                && put["refused"].as_str().unwrap().contains("peers.pin"),
            "{put}"
        );
        assert_eq!(put["findings"][0]["response"], "refuse", "{put}");

        // So is the removal of the record, which would leave the `default`.
        let removed = send(reqwest::Method::DELETE, "roster/policies/settings", None).await;
        assert_eq!(removed.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(source.revision("").unwrap(), before, "nothing was changed");
        assert_eq!(
            source
                .definitions(ai6::ConfigRecord::Policies, &ai6::ConfigScope::Global)
                .unwrap()
                .records
                .len(),
            1
        );
        assert_eq!(audits(&served, "roster.refused").len(), 2);

        // An apply is judged as a whole: the other records against the policy it brings, and what
        // is stored against it too. One that keeps the PIN is refused, one that drops it is stored.
        let apply = |pin: bool| {
            send(
                reqwest::Method::POST,
                "resources/apply",
                Some(json!({"confirm": true, "records": [
                    {"kind": "policies", "key": "settings", "definition": {"use": "default"}},
                    {"kind": "station", "key": "settings", "definition": {"peers": {"pin": pin}}},
                ]})),
            )
        };
        let kept = apply(true).await;
        assert_eq!(kept.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(source.revision("").unwrap(), before);
        let dropped = apply(false).await;
        assert_eq!(
            dropped.status(),
            StatusCode::OK,
            "{:?}",
            dropped.text().await
        );
        assert_ne!(source.revision("").unwrap(), before);
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn a_policy_rule_at_a_system_held_key_is_refused_at_write() {
        use ai6::ConfigProvider;
        use ai6::directorates::m::policies::SystemFile;

        let directory = crate::controls::tests::CaseDir::new();
        let (source, _) = sql_source(&directory);
        let file = directory.path().join("policies.cfg");
        std::fs::write(
            &file,
            "[limits.station.\"peers.pin\"]\nexpect = \"equal\"\nvalue = \"false\"\non_unmet = \"refuse\"\nnote = \"this machine takes no PIN\"\n",
        )
        .unwrap();
        let system = SystemFile::read(&file).unwrap();
        let served = crate::controls::tests::served_configured(
            POLICY_ROLES,
            Some(source.clone()),
            None,
            |gateway| gateway.policy(Arc::new(crate::GatewayPolicy::new(Some(system)))),
        )
        .await;

        // A rule of the record at the held key is refused, naming the layer that holds it.
        let refused = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/policies/settings",
            Some(lab_refusing_a_pin()),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let refused: serde_json::Value = refused.json().await.unwrap();
        let reason = refused["refused"].as_str().unwrap();
        assert!(
            reason.contains("peers.pin") && reason.contains("held by the system file's limits"),
            "{refused}"
        );
        // Nothing of it was stored, and a rule at another key is.
        assert!(
            source
                .definitions(ai6::ConfigRecord::Policies, &ai6::ConfigScope::Global)
                .unwrap()
                .records
                .is_empty()
        );
        let other = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/policies/settings",
            Some(
                json!({"use": "lab", "policy": {"lab": {"from": "default", "rules": {
                    "station": {"peers.pin_attempts": {"expect": "at_least", "value": "3"}}
                }}}}),
            ),
        )
        .await;
        assert_eq!(other.status(), StatusCode::OK, "{:?}", other.text().await);

        // And the machine's own limit refuses the write it covers, under the shipped policy.
        let pin = call(
            &served,
            &served.operator,
            reqwest::Method::PUT,
            "roster/station/settings?confirm=true",
            Some(json!({"peers": {"pin": true}})),
        )
        .await;
        assert_eq!(pin.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let pin: serde_json::Value = pin.json().await.unwrap();
        assert!(
            pin["refused"]
                .as_str()
                .unwrap()
                .contains("in the system layer"),
            "{pin}"
        );
    }
}
