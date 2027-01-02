//! What a write to the roster is judged against: findings, the families of record and the policy refusals.

use super::*;

/// The line an Operation write carries when the roster could not be read to tell what it changes.
pub(super) const UNREADABLE: &str = "the roster could not be read to tell what this changes";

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
    /// The credentials the edit moved out of the record into Registry secrets, each with the request to read the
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
    pub(super) changed: String,
}

/// An apply named a record's revision the record no longer has (HTTP 409); nothing of it is stored.
#[derive(Serialize)]
pub(super) struct StaleRecord {
    /// The record, as `kind/key`.
    pub(super) stale: String,
    /// Its revision now; `0` when it is gone.
    pub(super) changed: String,
}

/// A kind of record the routes serve, and what a person needs to read or change it.
#[derive(Clone)]
pub(super) struct Family {
    pub(super) record: ConfigRecord,
    /// The resource the actions are held on.
    pub(super) resource: String,
    pub(super) read: &'static str,
    pub(super) manage: &'static str,
}

pub(crate) use ai6::wire::vocabularies::{CONFIG_KINDS, ROSTER_KINDS};

/// The family a route kind names, in the family's name or its plural (`charge`, `charges`).
pub(super) fn family_of(kind: &str) -> Result<Family, ApiError> {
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

/// Whether `person` may read the records of `record`; no for a family no route serves.
pub(crate) async fn may_read(
    gateway: &Gateway,
    person: &Person,
    record: ConfigRecord,
) -> Result<bool, ApiError> {
    let Ok(family) = family_of(record.name()) else {
        return Ok(false);
    };
    resource_action_allowed(gateway, person.clone(), family.resource, family.read).await
}

/// Refuses a person who does not hold `action` on the family's resource, naming the family.
pub(super) async fn require(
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
pub(crate) fn target_of(record: ConfigRecord, scope: &ai6::ConfigScope, key: &str) -> String {
    match scope {
        ai6::ConfigScope::Global => format!("{} {key}", record.name()),
        scope => format!("{} {key} ({scope})", record.name()),
    }
}

/// The Station a request names, for a family that may have records of its own per Station.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Scoped {
    pub(super) station: Option<String>,
    /// For a removal: go ahead though another record names this one.
    #[serde(default)]
    pub(super) force: bool,
    /// For a write: store a record of a trust-root family though it has a finding the stored one
    /// does not.
    #[serde(default)]
    pub(super) confirm: bool,
    /// For a write that was held because it says yes to what stood there before: the `approves` it was answered. The
    /// `confirm` counts for that alone.
    #[serde(default)]
    pub(super) approves: Option<String>,
}

pub(super) fn scope_of(
    record: ConfigRecord,
    scoped: &Scoped,
) -> Result<ai6::ConfigScope, ApiError> {
    match scoped.station.as_deref() {
        None => Ok(ai6::ConfigScope::Global),
        Some(id) if record.station_scoped() && ai6::ConfigScope::is_plain(id) => {
            Ok(ai6::ConfigScope::Station(id.to_owned()))
        }
        Some(_) => Err(ApiError::bad_request()),
    }
}

pub(super) fn checked_key(key: &str, bytes: ai6::Limit) -> Result<(), ApiError> {
    if key.trim().is_empty() || !bytes.allows(key.len()) || key.chars().any(char::is_control) {
        Err(ApiError::bad_request())
    } else {
        Ok(())
    }
}

pub(super) fn source(
    gateway: &Gateway,
) -> Result<std::sync::Arc<dyn ai6::ConfigProvider>, ApiError> {
    gateway.roster.clone().ok_or_else(ApiError::unavailable)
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
pub(super) async fn mark_refusal(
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
pub(super) async fn policy_refusal(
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
pub(super) async fn charge_gaps(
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
pub(super) async fn refused_for_gap(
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
/// hosts report, or why it holds a secret a record does not take; `None` when it is fine, or when the family has no
/// form to judge it by.
pub(super) async fn provider_refusal(
    gateway: &Gateway,
    record: ConfigRecord,
    definition: &StoredRecord,
) -> Result<Option<String>, ApiError> {
    if let Some(refused) = crate::config_secrets::inline_refusal(record, definition) {
        return Ok(Some(refused));
    }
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
pub(super) fn placeholder_refusal(definition: &StoredRecord) -> Option<String> {
    crate::config_secrets::placeholder_at(definition).map(|path| {
        format!(
            "{path} holds the text <redacted>, which stands for a credential that is not stored here; write the credential or a reference to it"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use crate::controls::tests::{Served, served_with_roster};
    use ai6::directorates::registry::backend::*;
    use axum::http::StatusCode;
    use serde_json::json;
    use std::sync::Arc;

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
    async fn a_save_that_leaves_an_agent_no_account_it_may_use_says_so_once() {
        use ai6::{ConfigProvider, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let roles = format!(
            r#"{ROLES}
            [role.keepers]
            actions = ["config.read", "config.manage"]

            [[rule]]
            subject = "person:operator-007"
            scope = "config:pool"
            role = "keepers"

            [[rule]]
            subject = "person:operator-007"
            scope = "config:charge"
            role = "keepers"
            "#
        );
        let served = served_with_roster(&roles, Some(source as Arc<dyn ConfigProvider>)).await;
        let save = async |path: &str, definition: serde_json::Value| -> serde_json::Value {
            let answer = call(
                &served,
                &served.operator,
                reqwest::Method::PUT,
                path,
                Some(definition),
            )
            .await;
            let status = answer.status();
            let answer = answer.text().await.unwrap();
            assert_eq!(status, StatusCode::OK, "{path}: {answer}");
            serde_json::from_str(&answer).unwrap()
        };
        let grok = json!({
            "handler": "acp",
            "operations": ["boriken"],
            "account": {"one": {"kind": "harness-login", "files": [".grok/auth.json"]}},
        });
        save("roster/pools/grok", grok.clone()).await;
        let keeper = json!({"roles": ["charge"], "handler": "acp", "pool": "grok"});
        let saved = save("roster/agents/keeper", keeper.clone()).await;
        assert!(
            saved.get("changes").is_none(),
            "it has no work yet: {saved}"
        );
        let told = save("roster/charges/m", json!({"agent": "keeper"})).await;
        assert!(
            told["changes"][0].as_str().unwrap().starts_with(
                "Agent keeper has no account it may use for the charge m: pinned pool \"grok\""
            ),
            "{told}"
        );
        let again = save("roster/agents/keeper", keeper).await;
        assert!(again.get("changes").is_none(), "told already: {again}");
        let mut open = grok.clone();
        open["outside_operations"] = json!(true);
        let served_now = save("roster/pools/grok", open).await;
        assert!(served_now.get("changes").is_none(), "{served_now}");
        let shut = save("roster/pools/grok", grok).await;
        assert_eq!(shut["changes"].as_array().map(Vec::len), Some(1), "{shut}");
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

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn an_apply_that_drops_sources_is_refused_and_names_them() {
        use ai6::{ConfigProvider, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let (source, location) = sql_source(&directory);
        let station = SqlProvider::open(&location).unwrap();
        let roles = format!("{ROLES}{CONFIG_ROLES}{SECRET_ROLES}");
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
        let roles = format!("{ROLES}{CONFIG_ROLES}{SECRET_ROLES}");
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
        let roles = format!("{ROLES}{CONFIG_ROLES}{SECRET_ROLES}");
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
    async fn a_shorter_memory_or_a_rarer_sign_waits_for_confirmation() {
        use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};

        for (family, definition, wanted) in [
            (
                "unex",
                json!({
                    "gateway": {"link_key_kept": 86_400},
                    "relay": {"failure_log_interval": 3_600}
                }),
                &["gateway.link_key_kept", "relay.failure_log_interval"][..],
            ),
            (
                "station",
                json!({"charges": {"unanswered_window": 60}}),
                &["charges.unanswered_window"][..],
            ),
        ] {
            let roles = CONFIG_ROLES.replace("config:charge", &format!("config:{family}"));
            let directory = crate::controls::tests::CaseDir::new();
            let location = format!("sqlite:{}", directory.path().join("roster.db").display());
            let source = Arc::new(SqlProvider::open(&location).unwrap());
            let served = served_with_roster(&roles, Some(source.clone())).await;
            let record = ConfigRecord::from_name(family).unwrap();
            let route = format!("roster/{family}/settings");
            for (route, stored) in [
                (route.clone(), false),
                (format!("{route}?confirm=true"), true),
            ] {
                let answer = call(
                    &served,
                    &served.operator,
                    reqwest::Method::PUT,
                    &route,
                    Some(definition.clone()),
                )
                .await;
                assert_eq!(answer.status(), StatusCode::OK);
                let answer: serde_json::Value = answer.json().await.unwrap();
                let mut keys: Vec<&str> = answer["findings"]
                    .as_array()
                    .unwrap_or_else(|| panic!("no findings: {answer}"))
                    .iter()
                    .map(|finding| finding["key"].as_str().unwrap())
                    .collect();
                keys.sort_unstable();
                assert_eq!(keys, wanted, "{answer}");
                let held = source.definitions(record, &ConfigScope::Global).unwrap();
                assert_eq!(!held.records.is_empty(), stored, "{answer}");
            }
        }
    }

    #[cfg(feature = "cli")]
    #[tokio::test]
    async fn naming_a_secret_field_hides_it_in_the_versions_kept_before() {
        use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};

        // The record names a stored secret, which takes the right to it.
        let roles = format!(
            "{}\n[[rule]]\nsubject = \"person:operator-007\"\nscope = \"config:secret\"\nrole = \"config-managers\"\n",
            CONFIG_ROLES.replace("config:charge", "config:unex")
        );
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
        let roles = format!("{ROLES}{CONFIG_ROLES}{SECRET_ROLES}");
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
    async fn an_apply_of_an_assistant_outside_policy_waits_for_confirmation() {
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

        let outside_policy = json!({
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
            Some(outside_policy.clone()),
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
            Some(outside_policy),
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
}
