//! Reading, storing and removing roster records.

use super::*;
use ai6::{AccountRef, ConfigProvider, ConfigScope, RegistryBackend};
use guatiao::{Map, TryAsRef};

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
    // The policy in force, to say which settings of the assistant record differ from it, and which of a provider's hold
    // a credential as a value.
    let provides = matches!(
        record,
        ConfigRecord::SecretProvider
            | ConfigRecord::Operation
            | ConfigRecord::Theater
            | ConfigRecord::Agent
    );
    let policy = if provides || matches!(record, ConfigRecord::Assistant | ConfigRecord::Pool) {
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
                settings_differ: match &policy {
                    Some(policy) if provides => {
                        written_credentials(policy, (record, &key), &definition, &reports)
                    }
                    Some(policy) if record == ConfigRecord::Pool => {
                        hidden_settings(policy, &key, &definition, &reports)
                    }
                    Some(policy) => definition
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
                    None => Vec::new(),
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

/// What `policy` says of the credentials the settings of `record`'s `key` hold written as a value: the settings are
/// named, never the texts.
fn written_credentials(
    policy: &ai6::directorates::m::policies::EffectivePolicy,
    (record, key): (ConfigRecord, &str),
    definition: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> Vec<String> {
    let written = crate::config_secrets::credential_places(record, definition, reports)
        .into_iter()
        .map(|place| format!("{}.{key}.{place}", record.name()))
        .collect();
    let facts =
        ai6::directorates::m::policies::StationFacts::default().with_written_credentials(written);
    let findings = policy.judge_facts(&facts).unwrap_or_default();
    findings
        .into_iter()
        .filter(|finding| finding.key == "records.inline_credentials")
        .map(|finding| finding.line())
        .collect()
}

/// What `policy` says of the settings of the accounts of the pool `key` that are shown as `<redacted>` though their
/// kind's schema marks no secret there: its declaration leads nowhere.
fn hidden_settings(
    policy: &ai6::directorates::m::policies::EffectivePolicy,
    key: &str,
    definition: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> Vec<String> {
    let hidden: Vec<String> = crate::config_secrets::nowhere_in_pool(definition, reports)
        .into_iter()
        .map(|place| format!("{key}.{place}"))
        .collect();
    if hidden.is_empty() {
        return Vec::new();
    }
    let facts = ai6::directorates::m::policies::StationFacts::default()
        .with_inline_pool_credentials(hidden);
    policy
        .judge_facts(&facts)
        .unwrap_or_default()
        .into_iter()
        .filter(|finding| finding.key == "pools.inline_credentials")
        .map(|finding| finding.line())
        .collect()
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

/// A record as it must still be when another is stored; `None` while there is none.
pub(crate) type AsRead = (ConfigRecord, String, Option<StoredRecord>);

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
    store_beside(
        source,
        (record, scope, key),
        expected,
        definition,
        (Vec::new(), &[]),
    )
}

/// [`store`], only while each record of `beside` and each of `families` is what it says as well.
pub(crate) fn store_beside(
    source: &dyn ai6::ConfigProvider,
    (record, scope, key): (ConfigRecord, &ai6::ConfigScope, &str),
    expected: Option<&str>,
    definition: &StoredRecord,
    (mut beside, families): (Vec<AsRead>, &[ai6::FamilyAsRead]),
) -> Result<Result<ai6::ConfigRevision, Changed>, ai6::RosterError> {
    let conditional = !beside.is_empty() || !families.is_empty();
    let stored = match expected {
        Some(_) => stored_record(source, record, scope, key)?,
        None if conditional => None,
        None => return source.put(record, scope, key, definition).map(Ok),
    };
    if let Some(expected) = expected {
        let now = token(stored.as_ref());
        if now != expected {
            return Ok(Err(Changed { changed: now }));
        }
    }
    if conditional {
        if expected.is_some() {
            beside.push((record, key.to_owned(), stored));
        }
        let written = [(record, key.to_owned(), Some(definition.clone()))];
        return match source.change_if(scope, &written, &beside, families) {
            Ok(Some(revision)) => Ok(Ok(revision)),
            Ok(None) => source.revision("").map(Ok),
            Err(error) if error.kind() == RosterErrorKind::Conflict => {
                let now = stored_record(source, record, scope, key)?;
                Ok(Err(Changed {
                    changed: token(now.as_ref()),
                }))
            }
            Err(error) => Err(error),
        };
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

/// Stores `definition` and the `secrets` made for it in one change, only while the record is `current`, what the
/// writer read, and each secret is stored as it is given here but retired. With `expected` (`If-Match`) the record must also have
/// that revision.
pub(crate) fn store_moved(
    source: &dyn ai6::ConfigProvider,
    (record, scope, key): (ConfigRecord, &ai6::ConfigScope, &str),
    expected: Option<&str>,
    current: Option<&StoredRecord>,
    (definition, secrets): (&StoredRecord, &[(String, StoredRecord)]),
    (beside, families): (Vec<AsRead>, &[ai6::FamilyAsRead]),
) -> Result<Result<ai6::ConfigRevision, Changed>, ai6::RosterError> {
    let now = token(current);
    if expected.is_some_and(|expected| now != expected) {
        return Ok(Err(Changed { changed: now }));
    }
    let mut records: Vec<AsRead> = secrets
        .iter()
        .map(|(name, secret)| (ConfigRecord::Secret, name.clone(), Some(secret.clone())))
        .collect();
    records.push((record, key.to_owned(), Some(definition.clone())));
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
    held.push((record, key.to_owned(), current.cloned()));
    held.extend(beside);
    match source.change_if(scope, &records, &held, families) {
        Ok(Some(revision)) => Ok(Ok(revision)),
        Ok(None) => source.revision("").map(Ok),
        Err(error) if error.kind() == RosterErrorKind::Conflict => {
            let now = stored_record(source, record, scope, key)?;
            Ok(Err(Changed {
                changed: token(now.as_ref()),
            }))
        }
        Err(error) => Err(error),
    }
}

/// A record with the credentials it keeps put back.
pub(super) struct Restored {
    pub(super) definition: StoredRecord,
    /// Where it types a credential beside one it keeps ([`crate::config_secrets::typed_secrets`]); empty when it
    /// keeps none.
    pub(super) typed: Vec<String>,
}

/// `definition` with the credentials a read showed as `<redacted>` put back from the stored record of the same key,
/// whatever the family: a record read and written back must not store the placeholder in place of a credential.
/// The inner `Err` is why the write is refused: it would keep a stored credential while changing something that may
/// say where the credential is sent ([`crate::config_secrets::Diverted`]).
pub(super) async fn restore_redacted(
    gateway: &Gateway,
    source: &std::sync::Arc<dyn ai6::ConfigProvider>,
    record: ConfigRecord,
    scope: &ai6::ConfigScope,
    key: &str,
    mut definition: StoredRecord,
) -> Result<Result<Restored, String>, ApiError> {
    let held = crate::config_secrets::placeholder_at(&definition).is_some();
    // A pool keeps a stored credential by the reference to the secret it was moved into as well.
    let renamed = if record == ConfigRecord::Pool {
        let (source, scope) = (source.clone(), scope.clone());
        tokio::task::spawn_blocking(move || {
            crate::inline_seal::renamed_secrets(source.as_ref(), &scope)
        })
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::unavailable())?
    } else {
        Default::default()
    };
    let moved = record == ConfigRecord::Pool
        && !ai6::directorates::q::inline_seal::moved_secrets(&definition, key, &renamed).is_empty();
    // An Operation under another one takes its safe house settings, whatever it sends itself.
    let under = record == ConfigRecord::Operation && definition.get("parent").is_some();
    if !held && !moved && !under {
        return Ok(Ok(Restored {
            definition,
            typed: Vec::new(),
        }));
    }
    let reports = match record {
        ConfigRecord::Unex => Vec::new(),
        ConfigRecord::Operation if !held => crate::providers::every_host(gateway)
            .await
            .unwrap_or_default(),
        // With no host to ask, every text of an account counts as one that may be a credential or an address.
        ConfigRecord::Pool => crate::providers::every_host(gateway)
            .await
            .unwrap_or_default(),
        _ => crate::providers::every_host(gateway).await?,
    };
    let (source, scope, key) = (source.clone(), scope.clone(), key.to_owned());
    tokio::task::spawn_blocking(move || {
        let mut typed = Vec::new();
        use crate::config_secrets as held;
        if under {
            let operations = source.definitions(record, &scope)?.records;
            let operations = operations.into_iter().collect();
            if let Err(diverted) = held::keep_inherited(&key, &definition, &operations, &reports) {
                return Ok(Err(diverted.refusal()));
            }
        }
        if let Some(stored) = stored_record(source.as_ref(), record, &scope, &key)? {
            typed = held::typed_secrets(record, &definition, &stored, &reports);
            let kept = match record {
                ConfigRecord::Unex => held::keep_redacted_unex(&mut definition, &stored),
                ConfigRecord::Pool => {
                    held::keep_redacted_pool(&mut definition, &key, &stored, &reports, &renamed)
                }
                other => held::keep_redacted_settings(other, &mut definition, &stored, &reports),
            };
            if let Err(diverted) = kept {
                return Ok(Err(diverted.refusal()));
            }
        }
        Ok::<Result<Restored, String>, ai6::RosterError>(Ok(Restored { definition, typed }))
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

/// `PUT /v1/user/roster/{kind}/{key}` with the record's definition as a JSON object: needs
/// `roster.manage`. 200 with the new revision, what the stored record is outside the policy in
/// force that the one it replaces was not (`findings`) and, for the `assistant` record, what it
/// redirects against the settings in force (`changes`); a trust-root record with a new finding is
/// held until `confirm=true` (`applied: false`), and one that approves what stood there before until
/// the `approves` of that answer comes with it;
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
        match restore_redacted(&gateway, &source, record, &scope, &key, definition).await? {
            Ok(restored) => restored.definition,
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
        };
    let mut named = crate::naming::check(
        &gateway,
        &person,
        |_| family.resource.clone(),
        (&source, &scope),
        vec![(record, key.clone(), definition.clone())],
    )
    .await?;
    named.note_reviewed((record, &scope, &key), &mut definition);
    let asks = named.asks(&gateway);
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
    // So does one that says yes to what stood in the record and that the person did not write.
    if (leaves.holds && !scoped.confirm)
        || !asks.answered(scoped.confirm, scoped.approves.as_deref())
    {
        return Ok(Json(Held {
            applied: false,
            findings: leaves.wire(),
            changes: asks.lines,
            approves: asks.approves,
        })
        .into_response());
    }
    // A Theater on another Station's host is reached through that host's node, which grants the Stations
    // that manage the Theater what they need there: the person must be able to make that grant, and the
    // policy in force must not refuse it, before anything is stored.
    let wanted = if record == ConfigRecord::Theater {
        let written = [(key.clone(), definition.clone())];
        crate::node_grants::may_store_theaters(&gateway, &person, &source, &scope, &written)
            .await?;
        crate::node_grants::theater_wants(&gateway, &scope, &key, Some(&definition)).await?
    } else {
        Vec::new()
    };
    // An older version put back names a secret its replacement retired: it is live again with the record, or the write
    // is refused where the value is gone.
    let again = match crate::inline_seal::named_again(&source, &scope, (record, &key), &definition)
        .await?
    {
        Ok(again) => again,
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
    };
    // A credential written in a provider's settings, or in a pool that allows it, is moved into a Registry secret: the
    // Stations are asked before anything is stored, and a write nobody can be asked for is refused.
    let mut moved = None;
    if crate::inline_seal::moves(record, &definition) {
        match crate::inline_seal::prepare(
            &gateway,
            &person,
            (record, &key),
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
    let (definition, mut secrets, sealed) = match &moved {
        Some(found) => (
            found.definition.clone(),
            found.secrets.clone(),
            found.sealed.clone(),
        ),
        None => (definition, Vec::new(), Vec::new()),
    };
    // Every secret this write makes live, for the audit.
    let made_live: Vec<String> = sealed
        .iter()
        .map(|credential| credential.secret.clone())
        .chain(again.iter().map(|(name, _)| name.clone()))
        .collect();
    secrets.extend(again);
    let notes = moved
        .as_ref()
        .map(|found| found.notes.clone())
        .unwrap_or_default();
    let (reverting, reverting_scope) = (source.clone(), scope.clone());
    // What was judged is what is stored, whoever writes: only while the record and those read with it are as they were.
    let (own, beside): (Vec<AsRead>, Vec<AsRead>) = std::mem::take(&mut named.kept)
        .into_iter()
        .partition(|(held, at, _)| (*held, at) == (record, &key));
    let families = std::mem::take(&mut named.families);
    let expected = expected_revision(&headers)
        .or_else(|| own.first().map(|(_, _, stored)| token(stored.as_ref())));
    let moved_key = key.clone();
    let theater_key = key.clone();
    let actor = crate::actor_of(&person);
    let assistant = gateway.assistant_agent();
    let outcome = tokio::task::spawn_blocking(move || {
        let _acting = ai6::acting_as(&actor);
        let before = (record == ConfigRecord::Operation).then(|| roster_of(source.as_ref()));
        let unserved =
            decides_accounts(record).then(|| unserved_of(source.as_ref(), assistant.as_deref()));
        // What an `assistant` record redirects is told against the settings in force just
        // before it, and only for an accepted edit, whose definition the source parsed the
        // same way.
        let current = (record == ConfigRecord::Assistant)
            .then(|| source.load(""))
            .transpose()?
            .map(|snapshot| snapshot.roster.assistant().clone());
        let held_now = (!secrets.is_empty())
            .then(|| stored_record(source.as_ref(), record, &scope, &key))
            .transpose()?
            .flatten();
        // A move stores the record and its secrets' in one change that holds only while the record is what was read: the
        // request's `If-Match`, else the record read just now. Of two writers of one credential one is kept.
        let stored = if secrets.is_empty() {
            store_beside(
                source.as_ref(),
                (record, &scope, &key),
                expected.as_deref(),
                &definition,
                (beside, &families),
            )?
        } else {
            store_moved(
                source.as_ref(),
                (record, &scope, &key),
                expected.as_deref(),
                held_now.as_ref(),
                (&definition, &secrets),
                (beside, &families),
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
        if let Some(before) = unserved {
            changes.extend(
                unserved_of(source.as_ref(), assistant.as_deref())
                    .into_iter()
                    .filter(|line| !before.contains(line)),
            );
        }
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
        // The record is stored: nothing below may fail the answer. The secrets made live are audited, and the ones this
        // write no longer names are retired.
        for secret in &made_live {
            let secret_target = target_of(ConfigRecord::Secret, &reverting_scope, secret);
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
                    secret, error.message
                );
            }
        }
        crate::inline_seal::after_write(&reverting, &reverting_scope, (record, &moved_key)).await;
        let mut changes = changes;
        changes.extend(notes);
        changes.extend(seeding_notes);
        changes.extend(crate::naming::mark(&gateway, &person, &reverting, named).await);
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
    let judged = crate::naming::check_removal(
        &gateway,
        &person,
        &family.resource,
        (&source, &scope),
        (record, &key),
    )
    .await?;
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
    let registry = gateway.registry.clone();
    let now = unix_timestamp()?;
    let outcome = tokio::task::spawn_blocking(move || -> Result<Removal, RosterError> {
        let _acting = ai6::acting_as(&actor);
        let mut kept = judged.kept;
        if let Some(expected) = expected {
            let stored = stored_record(source.as_ref(), record, &scope, &key)?;
            let now = token(stored.as_ref());
            if now != expected {
                return Ok(Removal::Stale(Changed { changed: now }));
            }
            kept.push((record, key.clone(), stored));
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
        let mut accounts = Vec::new();
        if record == ConfigRecord::Pool
            && let Some(registry) = &registry
        {
            // `force` does not lift this: a Run's login is not taken from under it.
            match held_logins(registry.as_ref(), &scope, &key, now) {
                Ok(held) if held.is_empty() => {}
                Ok(held) => return Ok(Removal::Held(held)),
                Err(error) => {
                    tracing::error!(%error, "the Runs using a pool could not be read");
                    return Ok(Removal::Unread);
                }
            }
            accounts = account_names_of(stored_record(source.as_ref(), record, &scope, &key)?);
        }
        let before = (record == ConfigRecord::Operation).then(|| roster_of(source.as_ref()));
        let removed = [(record, key.clone(), None)];
        let removed = match source.change_if(&scope, &removed, &kept, &judged.families) {
            Err(error) if error.kind() == RosterErrorKind::Conflict => {
                let now = stored_record(source.as_ref(), record, &scope, &key)?;
                return Ok(Removal::Stale(Changed {
                    changed: token(now.as_ref()),
                }));
            }
            outcome => outcome?,
        };
        Ok(match removed {
            Some(revision) => {
                let ceilings = before
                    .map(|before| ceiling_changes(before, roster_of(source.as_ref())))
                    .unwrap_or_default();
                let forgotten = match &registry {
                    Some(registry) if !accounts.is_empty() => {
                        forget_logins(source.as_ref(), registry.as_ref(), &key, accounts)?
                    }
                    _ => Vec::new(),
                };
                Removal::Removed(revision, names, ceilings, forgotten)
            }
            None => Removal::Gone,
        })
    })
    .await
    .map_err(|_| ApiError::internal())?;
    match outcome {
        Ok(Removal::Stale(changed)) => Ok(changed_response(changed)),
        Ok(Removal::Gone) => Err(ApiError::not_found()),
        Ok(Removal::Unread) => Err(ApiError::unavailable()),
        Ok(refused @ (Removal::Named(_) | Removal::Held(_))) => {
            let reason = match refused {
                Removal::Held(held) => format!("in use now: {}", held.join(", ")),
                Removal::Named(names) => {
                    format!("still named by {}; change those first", names.join(", "))
                }
                _ => return Err(ApiError::internal()),
            };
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
        Ok(Removal::Removed(revision, names, ceilings, forgotten)) => {
            crate::inline_seal::after_write(&retiring, &retiring_scope, (record, &retiring_key))
                .await;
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
            let target = if forgotten.is_empty() {
                target
            } else {
                format!("{target}, logins forgotten: {}", forgotten.join(", "))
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
    /// Runs use logins of the pool now.
    Held(Vec<String>),
    /// Whether Runs use them could not be read.
    Unread,
    /// Removed, what still named it, what the removal does to the ceilings under it, and the
    /// logins forgotten with it.
    Removed(ai6::ConfigRevision, Vec<String>, Vec<String>, Vec<String>),
}

/// The Runs using a login of the pool `pool` now, each as `account by Mission on Station`; a
/// Station's own record counts that Station's alone.
fn held_logins(
    registry: &dyn RegistryBackend,
    scope: &ConfigScope,
    pool: &str,
    now: f64,
) -> std::io::Result<Vec<String>> {
    let book = registry.account_book(now)?;
    let mut held = Vec::new();
    for state in book
        .accounts
        .iter()
        .filter(|each| each.account.pool == pool)
    {
        for claim in state.active.iter().filter(|each| each.expires >= book.now) {
            if matches!(scope, ConfigScope::Station(station) if *station != claim.station) {
                continue;
            }
            held.push(format!(
                "{} by {} on {}",
                state.account, claim.mission, claim.station
            ));
        }
    }
    Ok(held)
}

/// The names of a pool record's accounts.
fn account_names_of(record: Option<StoredRecord>) -> Vec<String> {
    record
        .as_ref()
        .and_then(|record| record.get("account"))
        .and_then(TryAsRef::<Map>::try_as_ref)
        .map(|accounts| {
            accounts
                .iter()
                .map(|entry| entry.key().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// Forgets the logins of the removed pool's `accounts`, unless another scope still declares the
/// pool; the ones that held a login.
fn forget_logins(
    source: &dyn ConfigProvider,
    registry: &dyn RegistryBackend,
    pool: &str,
    accounts: Vec<String>,
) -> Result<Vec<String>, RosterError> {
    for scope in source.scopes()? {
        if stored_record(source, ConfigRecord::Pool, &scope, pool)?.is_some() {
            return Ok(Vec::new());
        }
    }
    let mut forgotten = Vec::new();
    for name in accounts {
        let account = AccountRef::new(pool, &name);
        match ai6::directorates::q::login_standing::forget(registry, &account) {
            Ok(true) => forgotten.push(name),
            Ok(false) => {}
            // The record is gone either way; the login is left for `ai6ctl` to forget.
            Err(error) => tracing::error!(%error, %account, "a login could not be forgotten"),
        }
    }
    Ok(forgotten)
}

/// An edit held back because a record of a trust-root family has a finding the stored one does not;
/// repeat it with `confirm=true`, and with the `approves` it is answered, if any.
#[derive(Serialize)]
struct Held {
    applied: bool,
    findings: Vec<WireFinding>,
    changes: Vec<String>,
    /// The digest of what `changes` says the save approves; the yes counts for that alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    approves: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use crate::controls::tests::{Served, served_with_roster};
    use axum::http::StatusCode;
    use serde_json::json;
    use std::sync::Arc;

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

    #[cfg(feature = "cli")]
    /// The `unex` record's credentials are shown as `<redacted>` wherever it is read, a reference
    /// as it is, and a record read and written back keeps what it stored.
    #[tokio::test]
    async fn a_unex_record_is_shown_without_its_credentials_and_written_back_keeps_them() {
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

        // The person changes a number and writes the record back as shown.
        let mut edited = definition;
        edited["login_tries_per_address"] = json!(4);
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
        assert_eq!(held["login_tries_per_address"], 4);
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
    async fn a_secret_providers_own_credential_is_never_read_back_nor_sent_on() {
        use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};

        let directory = crate::controls::tests::CaseDir::new();
        let (source, location) = sql_source(&directory);
        let store = SqlProvider::open(&location).unwrap();
        let roles = CONFIG_ROLES.replace("config:charge", "config:secret_provider");
        // The viewer holds the right to the secrets as well, the operator to the providers alone. The first rule that
        // matches decides.
        let both = ["config:secret_provider", "config:secret"].map(|scope| {
            format!(
                "[[rule]]\nsubject = \"person:viewer-007\"\nscope = \"{scope}\"\nrole = \"config-managers\"\n"
            )
        });
        let roles = format!("{}{ROLES}{roles}", both.concat());
        let served = served_with_roster(&roles, Some(source.clone())).await;
        let planted = "hunter2-planted";
        let put_as = async |token: &str, path: &str, definition: serde_json::Value| {
            let answer = call(&served, token, reqwest::Method::PUT, path, Some(definition)).await;
            (answer.status(), answer.text().await.unwrap())
        };
        let put = async |path: &str, definition: serde_json::Value| {
            put_as(&served.operator, path, definition).await
        };
        let path = "roster/secret_providers/vault";
        let written =
            json!({"provider": "bitwarden", "session": planted, "server": "https://a.example"});
        // One typed is moved into a stored secret, which takes a right this person has not.
        let (status, answer) = put(path, written.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        assert!(!answer.contains(planted), "{answer}");
        // A record from before holds one.
        source
            .put(
                ConfigRecord::SecretProvider,
                &ConfigScope::Global,
                "vault",
                &crate::rec(written),
            )
            .unwrap();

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
        let shown = shown["records"][0]["definition"].clone();
        assert_eq!(shown["session"], "<redacted>");
        let (status, answer) = put(path, shown.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        let mut moved = shown.clone();
        moved["server"] = json!("https://b.example");
        let (status, answer) = put(path, moved).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert!(answer.contains("server"), "{answer}");
        let stored = store
            .definitions(ConfigRecord::SecretProvider, &ConfigScope::Global)
            .unwrap();
        let stored = serde_json::to_value(&stored.records[0].1).unwrap();
        assert_eq!(stored["session"], planted);
        assert_eq!(stored["server"], "https://a.example");

        // Neither another provider nor another record is given it.
        let mut switched = shown.clone();
        switched["provider"] = json!("other");
        let second = "roster/secret_providers/second";
        // A new one says who is asked, which takes the right to the secrets.
        let (status, answer) = put(second, shown.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        for (token, path, sent, said) in [
            (&served.operator, path, switched, "the provider"),
            (&served.viewer, second, shown, "<redacted>"),
        ] {
            let (status, answer) = put_as(token, path, sent).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{path}: {answer}");
            assert!(answer.contains(said), "{answer}");
        }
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
