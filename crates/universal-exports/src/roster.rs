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

pub use self::effective::*;
pub use self::findings::*;
pub(crate) use self::history::*;
pub(crate) use self::write::*;
mod write;
mod history;
mod findings;
mod effective;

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

/// The resolved roster, or `None` when the source cannot be read.
fn roster_of(source: &dyn ai6::ConfigProvider) -> Option<ai6::Roster> {
    source.load("").ok().map(|snapshot| snapshot.roster)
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
}
