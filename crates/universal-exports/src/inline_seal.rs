//! A credential written in a pool's accounts, or in the settings of a secret provider, an Operation's Source, a Theater's
//! transport or an Agent's handler, moved into a Registry secret as the record is written.
//!
//! The gateway holds no sealing key, so it asks the Stations that hold the scope's key to put each
//! value (`SecretRequest::Put`, as `POST /v1/user/secrets/requests` does), then stores the record
//! with `{ secret = "<name>" }` where the value was, beside a `[secret.<name>]` record naming the
//! `registry` provider and the scope, in one conditional change. The value is in a sealed request and
//! nowhere else: never in the configuration store, a log line, an error, an audit row or an answer.
//! With no Station to ask the write is refused, so nothing is stored unsealed.
//!
//! A moved secret is marked with the place it came from (`moved_from`, a [`SecretPlace`]; `put_request`). One that a
//! write no longer references, or whose record is removed, is retired (`retired = true`), never deleted at
//! once: [`Gateway::sweep_moved_credentials`] asks its value removed only when the request that put the
//! value and the one that put its replacement report `Done`, and deletes the record when the removal does.
//! The sweep is idempotent and every gateway replica may run it. A write that names a retired one again, an older version
//! of its record put back, makes it live once more ([`named_again`]).
//!
//! Nothing here is per process: the requests, their answers and the records are in the Registry and the
//! configuration store, so any gateway replica can take a write or sweep.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ai6::directorates::m::provider_secrets::Zeroizing;
use ai6::directorates::q::inline_seal as pieces;
use ai6::directorates::q::sealing::{self, RequestStatus, SecretRequest};
use ai6::directorates::q::secret_use::SecretPlace;
use ai6::{ConfigRecord, ConfigScope, Person, StoredRecord};
use axum::http::StatusCode;
use serde::Serialize;

use crate::{ApiError, Gateway, resource_action_allowed, unix_timestamp};

/// The authorization resource of the secret routes, which a value is asked through, and of the `[secret]` records
/// the move writes; moving needs `config.manage` on both.
const SECRETS: &str = "config:secrets";
const SECRET_RECORDS: &str = "config:secret";
const MANAGE: &str = "config.manage";

/// What a sweep reports.
const SWEEP_ACTOR: &str = "gateway sweep";

/// A credential moved into a Registry secret by a write.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SealedCredential {
    /// The record that held it, `<family>/<key>`.
    pub record: String,
    /// The account of a pool that held it, by its key in the record; left out of the answer for another record.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub account: String,
    /// The setting that held it.
    pub key: String,
    /// The Registry secret now named in its place.
    pub secret: String,
    /// The request to read the answer of, at `GET /v1/user/secrets/requests/{request}`.
    pub request: String,
}

/// What a sweep did and what it is waiting for.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SweepReport {
    /// Marked secrets it retired: no record names them any more.
    pub retired: Vec<String>,
    /// Retired secrets whose value is removed and whose record it deleted.
    pub removed: Vec<String>,
    /// Retired secrets it cannot finish yet, with why: a request is pending, a replacement is not stored.
    pub waiting: Vec<String>,
    /// Marked secrets whose record is gone, or whose mark it cannot read.
    pub orphans: Vec<String>,
}

/// A request left in the Registry, as the audit says it.
pub(crate) struct Asked {
    /// `put <scope> <name>`, `remove <scope> <name>` or `withdraw <scope> <name>`.
    target: String,
}

/// What a write moves, once every value is asked.
pub(crate) struct Moved {
    /// The record with each credential written as `{ secret = ... }`.
    pub(crate) definition: StoredRecord,
    /// The `[secret.<name>]` records that read the moved values.
    pub(crate) secrets: Vec<(String, StoredRecord)>,
    /// What moved, for the answer.
    pub(crate) sealed: Vec<SealedCredential>,
    /// The scope the values are in.
    scope: String,
    /// What asked them, to take them back.
    sealer: Sealer,
    /// What a dry run says would move (`pool.<id>.account.<name>.<key> would be sealed under scope <scope>`, or
    /// `<family>.<key>.<setting> ...`).
    pub(crate) would: Vec<String>,
    /// What the answer reports of the secrets made: each that lists no Operation.
    pub(crate) notes: Vec<String>,
}

/// The Registry and the keys the gateway asks Stations with, owned so a blocking task can hold them.
#[derive(Clone)]
pub(crate) struct Sealer {
    registry: Arc<dyn ai6::RegistryBackend>,
    trust: sealing::Trust,
    requester: Option<(sealing::Signer, f64)>,
}

/// How a `put` request that is no longer wanted came to an end.
enum TakenBack {
    /// No Station had it: it is gone, and the value is never written.
    Withdrawn(Asked),
    /// A Station has it or did it: the value is, or will be, there, and is retired for the sweep to remove.
    Claimed,
}

impl Sealer {
    pub(crate) fn of(gateway: &Gateway) -> Result<Self, ApiError> {
        Ok(Self {
            registry: gateway.registry.clone().ok_or_else(ApiError::unavailable)?,
            trust: gateway.secret_trust.clone(),
            requester: gateway.secret_requester.clone(),
        })
    }

    /// Who would be asked for `request`, and its audit target.
    fn plan(
        &self,
        request: &SecretRequest,
        now: f64,
    ) -> Result<(Vec<sealing::Recipient>, String), String> {
        crate::secrets::plan(self.registry.as_ref(), &self.trust, request, now)
    }

    /// Leaves `request` in the Registry as `id` for the Stations of its scope; its audit target.
    fn ask_as(&self, id: &str, request: &SecretRequest, now: f64) -> Result<String, String> {
        let (recipients, target) = self.plan(request, now)?;
        sealing::ask(
            self.registry.as_ref(),
            &self.trust,
            id,
            request,
            &recipients,
            self.requester
                .as_ref()
                .map(|(signer, lifetime)| (signer, *lifetime)),
            now,
        )
        .map_err(|error| format!("no Station could be asked: {error}"))?;
        Ok(target)
    }

    /// Leaves a `put` of `value` as `id`, and wipes the copy of the value the request held.
    fn put(
        &self,
        id: &str,
        name: &str,
        scope: &str,
        value: &str,
        now: f64,
    ) -> Result<String, String> {
        let mut request = SecretRequest::Put {
            name: name.to_owned(),
            scope: Some(scope.to_owned()),
            value: value.to_owned(),
            expect: None,
            operation: None,
            stations: Vec::new(),
            pins: BTreeMap::new(),
        };
        let asked = self.ask_as(id, &request, now);
        if let SecretRequest::Put { value, .. } = &mut request {
            pieces::wipe(value);
        }
        asked
    }

    /// Asks the Stations of `scope` to remove the value `name`, as request `id`.
    fn remove_as(&self, id: &str, name: &str, scope: &str, now: f64) -> Result<Asked, String> {
        let request = SecretRequest::Remove {
            name: name.to_owned(),
            scope: scope.to_owned(),
        };
        self.ask_as(id, &request, now)
            .map(|target| Asked { target })
    }

    /// Undoes the `put` request `id` of `name`: the request is taken back when no Station has it. Otherwise nothing is
    /// asked of the value, which a Remove would ask against `value:none` while the Put is pending: it is left for the
    /// sweep to retire and remove once the Put is done.
    fn take_back(&self, name: &str, id: &str, scope: &str, now: f64) -> TakenBack {
        match sealing::withdraw(self.registry.as_ref(), id, now) {
            Ok(true) => TakenBack::Withdrawn(Asked {
                target: format!("withdraw {scope} {name}"),
            }),
            _ => TakenBack::Claimed,
        }
    }

    /// Where request `id` stands; `None` when there is no such request (taken back, or answered and cleared).
    fn status(&self, id: &str, now: f64) -> Option<RequestStatus> {
        sealing::status(self.registry.as_ref(), &self.trust, id, now).ok()
    }

    /// The values the Registry holds.
    fn value_infos(&self) -> Result<Vec<sealing::ValueInfo>, String> {
        sealing::list_values(self.registry.as_ref()).map_err(|error| error.to_string())
    }

    /// The names of the values the Registry holds.
    fn values(&self) -> Result<BTreeSet<String>, String> {
        sealing::list_values(self.registry.as_ref())
            .map(|values| values.into_iter().map(|value| value.name).collect())
            .map_err(|error| error.to_string())
    }
}

/// Writes one `secret.request` audit row for each of `asked`.
pub(crate) async fn audit_asked(
    gateway: &Gateway,
    person: &Person,
    asked: &[Asked],
) -> Result<(), ApiError> {
    for request in asked {
        crate::roster::audit(gateway, person, SECRETS, "secret.request", &request.target).await?;
    }
    Ok(())
}

/// The families whose credentials a write moves.
const MOVING: [ConfigRecord; 5] = [
    ConfigRecord::Pool,
    ConfigRecord::SecretProvider,
    ConfigRecord::Operation,
    ConfigRecord::Theater,
    ConfigRecord::Agent,
];

/// How a write of `definition`, a record of `record`, moves the credentials written in it: `None` when it moves none.
/// Those of a provider's settings are read by the Station itself, for no Run, so they are sealed under the `global` key.
fn moving(record: ConfigRecord, definition: &StoredRecord) -> Option<pieces::PoolSealing> {
    match record {
        ConfigRecord::Pool => pieces::pool_sealing(definition).filter(|pool| pool.allowed),
        record if MOVING.contains(&record) => Some(pieces::PoolSealing {
            allowed: true,
            scope: "global".to_owned(),
            operations: Vec::new(),
            outside_operations: false,
        }),
        _ => None,
    }
}

/// Whether a write of `definition`, a record of `record`, may move a credential written in it.
pub(crate) fn moves(record: ConfigRecord, definition: &StoredRecord) -> bool {
    moving(record, definition).is_some()
}

/// A credential written in a record.
struct Written {
    place: SecretPlace,
    /// The keys and list positions that lead to it in the record.
    path: Vec<String>,
    value: Zeroizing<String>,
    /// Whether it counts as one only because its setting's declaration leads nowhere: it is sealed where it can be, and
    /// refused nowhere.
    nowhere: bool,
}

/// The credentials written in `definition`, the record `key` of `record` in `scope`. The `Err` is why a pool's cannot be
/// told ([`pieces::inline_credentials`]).
fn written(
    (record, key): (ConfigRecord, &str),
    scope: &ConfigScope,
    definition: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> Result<Vec<Written>, String> {
    let scope = scope_label(scope);
    let nowhere = match record {
        ConfigRecord::Pool => Vec::new(),
        _ => crate::config_secrets::nowhere_places(record, definition, reports, true),
    };
    Ok(match record {
        ConfigRecord::Pool => pieces::inline_credentials(definition, reports)?
            .into_iter()
            .map(|found| Written {
                place: SecretPlace::of_account(&scope, key, &found.account, &found.key),
                path: found.path,
                value: found.value,
                nowhere: false,
            })
            .collect(),
        _ => crate::config_secrets::written_credentials(record, definition, reports)
            .into_iter()
            .map(|(path, value)| Written {
                place: SecretPlace {
                    record,
                    scope: scope.clone(),
                    key: key.to_owned(),
                    steps: path.clone(),
                },
                nowhere: nowhere.contains(&path),
                path,
                value,
            })
            .collect(),
    })
}

/// Whether a credential is still written in `definition`, a record a write moves them out of, or that cannot be told. A
/// value that could not be sealed and that only a declaration that leads nowhere makes one is none.
pub(crate) fn still_written(
    record: ConfigRecord,
    definition: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> bool {
    moves(record, definition)
        && !matches!(
            written((record, ""), &ConfigScope::Global, definition, reports),
            Ok(left) if left.iter().all(|left| left.nowhere)
        )
}

/// A credential's place as an answer names it: `pool.gw.account.a.api_key`, `operation.G.sources.tracker.token`.
fn spoken(place: &SecretPlace) -> String {
    let account = if place.record == ConfigRecord::Pool {
        "account."
    } else {
        ""
    };
    format!(
        "{}.{}.{account}{}",
        place.record.name(),
        place.key,
        place.steps.join(".")
    )
}

/// The secrets made for the record `key` of `record` that `definition` names, the stored record does not, and a write
/// retired: a version from before is put back. Each `[secret]` record comes without its `retired`, to be stored with
/// `definition`. A pool's are left as they are.
///
/// The inner `Err` is why `definition` cannot be stored: the credential one of them held is gone, or about to be, so
/// the record would name nothing.
pub(crate) async fn named_again(
    source: &Arc<dyn ai6::ConfigProvider>,
    scope: &ConfigScope,
    (record, key): (ConfigRecord, &str),
    definition: &StoredRecord,
) -> Result<Result<Vec<(String, StoredRecord)>, String>, ApiError> {
    if record == ConfigRecord::Pool || !MOVING.contains(&record) {
        return Ok(Ok(Vec::new()));
    }
    let place = SecretPlace {
        record,
        scope: scope_label(scope),
        key: key.to_owned(),
        steps: Vec::new(),
    };
    let mut names = BTreeSet::new();
    references(definition.value(), &mut names);
    names.retain(|name| place.is_sealed_name_of_record(name));
    if names.is_empty() {
        return Ok(Ok(Vec::new()));
    }
    let (source, scope) = (source.clone(), scope.clone());
    tokio::task::spawn_blocking(move || {
        let stored = crate::roster::stored_record(source.as_ref(), record, &scope, &place.key)?;
        let mut again = Vec::new();
        for name in names {
            if stored
                .as_ref()
                .is_some_and(|stored| pieces::references_secret(stored, &name))
            {
                continue;
            }
            let find = |scope| {
                crate::roster::stored_record(source.as_ref(), ConfigRecord::Secret, scope, &name)
            };
            let gone = match find(&scope)? {
                // One made for another record is judged by the right to name it alone.
                Some(held)
                    if made_for(&held, &name, &scope)
                        .is_none_or(|made| (made.record, &made.key) != (record, &place.key)) =>
                {
                    false
                }
                Some(held) if is_retired(&held) && held.get("remove_request").is_none() => {
                    let mut live = held;
                    live.remove("retired");
                    again.push((name.clone(), live));
                    false
                }
                Some(held) => is_retired(&held),
                None => scope == ConfigScope::Global || find(&ConfigScope::Global)?.is_none(),
            };
            if gone {
                return Ok(Err(format!(
                    "it names the secret {name:?}, whose credential was replaced and is removed: type the credential again, or name another secret"
                )));
            }
        }
        Ok(Ok(again))
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_: ai6::RosterError| ApiError::unavailable())
}

/// The secrets `value` names as `{ secret = "<name>" }`, wherever in it.
fn references(value: &ai6::guatiao::Value, into: &mut BTreeSet<String>) {
    use ai6::guatiao::{List, Map, TryAsRef};
    if let Some(list) = TryAsRef::<List>::try_as_ref(value) {
        list.iter().for_each(|item| references(item, into));
    } else if let Some(map) = TryAsRef::<Map>::try_as_ref(value) {
        if map.len() == 1
            && let Some(name) = map.get("secret").and_then(TryAsRef::<str>::try_as_ref)
        {
            into.insert(name.to_owned());
        }
        map.iter().for_each(|entry| references(entry.value(), into));
    }
}

/// Where a credential is written as a text in the settings of a provider that `definition`, the record `key` of
/// `record`, chose, as an answer names it: never the text. A pool's are not looked for, nor what counts as one only
/// because its declaration leads nowhere.
pub(crate) fn written_places(
    (record, key): (ConfigRecord, &str),
    definition: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> Vec<String> {
    if record == ConfigRecord::Pool || !MOVING.contains(&record) {
        return Vec::new();
    }
    written((record, key), &ConfigScope::Global, definition, reports)
        .unwrap_or_default()
        .iter()
        .filter(|found| !found.nowhere)
        .map(|found| spoken(&found.place))
        .collect()
}

/// Finds the credentials written in `definition`, the record `key` of `record`, and, unless `dry_run`, asks the Stations
/// of the scope's key to put each. `Ok(Ok(None))` when there is none.
///
/// A refusal that is the record's (a kind no Station reports, an account that signs in holding a value, no Station
/// to ask, a credential scope the pool does not name an Operation for, a literal that would remain) comes back as its
/// reason, for the caller to audit and answer 422 with; one that is the person's or the gateway's (no `config.manage`
/// on `config:secrets` and `config:secret`: 403, no Registry: 503) is the error. Where every value found counts as a
/// credential only because its setting's declaration leads nowhere, none of those refuses: it is `Ok(Ok(None))`, and the
/// record is stored as it was typed.
pub(crate) async fn prepare(
    gateway: &Gateway,
    person: &Person,
    (record, key): (ConfigRecord, &str),
    definition: StoredRecord,
    (source, scope): (&Arc<dyn ai6::ConfigProvider>, &ConfigScope),
    dry_run: bool,
) -> Result<Result<Option<Moved>, String>, ApiError> {
    let Some(sealing) = moving(record, &definition) else {
        return Ok(Ok(None));
    };
    let reports = crate::providers::every_host(gateway).await?;
    let found = match written((record, key), scope, &definition, &reports) {
        Ok(found) if found.is_empty() => return Ok(Ok(None)),
        Ok(found) => found,
        Err(reason) => return Ok(Err(reason)),
    };
    // A credential in an Operation's scope is read only by that Operation's Runs: the pool must serve it.
    if let Some(("operation", id)) = sealing.scope.split_once(':')
        && !pieces::plain_operations(&sealing.operations)
            .iter()
            .any(|served| served == id)
    {
        return Ok(Err(format!(
            "pool {key:?}: credential_scope {:?} names an Operation that the pool's `operations` do not list by its ID, so no Run could read the value: list {id:?} in `operations`, or choose another scope",
            sealing.scope
        )));
    }
    let nowhere = found.iter().all(|found| found.nowhere);
    let registry = match Sealer::of(gateway) {
        Err(_) if nowhere => return Ok(Ok(None)),
        registry => registry?,
    };
    for resource in [SECRETS, SECRET_RECORDS] {
        if !resource_action_allowed(gateway, person.clone(), resource.to_owned(), MANAGE).await? {
            if nowhere {
                return Ok(Ok(None));
            }
            return Err(ApiError::refused(
                StatusCode::FORBIDDEN,
                format!(
                    "moving a credential written in {} {key:?} into a Registry secret needs {MANAGE} on {resource}: name a secret as {{ secret = \"<name>\" }} instead",
                    record.name()
                ),
            ));
        }
    }
    let now = unix_timestamp()?;
    let key = key.to_owned();
    let (source, scope) = (source.clone(), scope.clone());
    let work = tokio::task::spawn_blocking(move || {
        let mut moved = Moved {
            definition,
            secrets: Vec::new(),
            sealed: Vec::new(),
            scope: sealing.scope.clone(),
            sealer: registry.clone(),
            would: Vec::new(),
            notes: Vec::new(),
        };
        let mut asked: Vec<Asked> = Vec::new();
        let operations = sealing.secret_operations();
        let mut failed = None;
        for credential in &found {
            let name = credential.place.sealed_name();
            let mark = credential.place.to_string();
            if dry_run {
                let request = SecretRequest::Put {
                    name: name.clone(),
                    scope: Some(sealing.scope.clone()),
                    value: String::new(),
                    expect: None,
                    operation: None,
                    stations: Vec::new(),
                    pins: BTreeMap::new(),
                };
                match registry.plan(&request, now) {
                    Ok(_) => moved.would.push(format!(
                        "{} would be sealed under scope {}",
                        spoken(&credential.place),
                        sealing.scope
                    )),
                    Err(reason) => {
                        failed = Some(reason);
                        break;
                    }
                }
                continue;
            }
            let id = uuid::Uuid::new_v4().simple().to_string();
            let secret = pieces::secret_record(&name, &sealing.scope, &operations, &mark, &id);
            // The record is written, retired, before the value is asked: whatever happens next, the sweep knows of it.
            if let Err(error) = source.put(
                ConfigRecord::Secret,
                &scope,
                &name,
                &secret.clone().with("retired", true),
            ) {
                failed = Some(format!("the secret's record could not be written: {error}"));
                break;
            }
            match registry.put(&id, &name, &sealing.scope, credential.value.as_str(), now) {
                Ok(target) => {
                    asked.push(Asked { target });
                    pieces::rewrite(&mut moved.definition, &credential.path, &name);
                    moved.secrets.push((name.clone(), secret));
                    let (account, setting) = match (record, credential.place.steps.as_slice()) {
                        (ConfigRecord::Pool, [account, setting]) => {
                            (account.clone(), setting.clone())
                        }
                        (_, steps) => (String::new(), steps.join(".")),
                    };
                    if record == ConfigRecord::Pool && operations.is_empty() {
                        moved.notes.push(format!(
                            "secret {name:?}, moved from {}, lists no `operations`, so a Run of any Operation may be leased it: list the pool's Operations by ID in `operations`",
                            spoken(&credential.place)
                        ));
                    }
                    moved.sealed.push(SealedCredential {
                        record: format!("{}/{key}", record.name()),
                        account,
                        key: setting,
                        secret: name,
                        request: id,
                    });
                }
                Err(reason) => {
                    let _ = source.remove(ConfigRecord::Secret, &scope, &name);
                    failed = Some(reason);
                    break;
                }
            }
        }
        // A literal that is still in the record is a credential this move did not reach: nothing is stored with it.
        if failed.is_none() && !dry_run {
            match written((record, &key), &scope, &moved.definition, &reports) {
                Ok(left) if left.is_empty() => {}
                Ok(left) => {
                    failed = Some(format!(
                        "{} credential(s) written in the record are still there after the move ({})",
                        left.len(),
                        left.iter()
                            .map(|left| spoken(&left.place))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
                Err(reason) => failed = Some(reason),
            }
        }
        if let Some(reason) = failed {
            // Nothing is stored, so what was asked is taken back.
            for sealed in &moved.sealed {
                match registry.take_back(&sealed.secret, &sealed.request, &sealing.scope, now) {
                    TakenBack::Withdrawn(request) => {
                        let _ = source.remove(ConfigRecord::Secret, &scope, &sealed.secret);
                        asked.push(request);
                    }
                    // A Station has it: the retired record stays, and the sweep removes the value once it is there.
                    TakenBack::Claimed => {}
                }
            }
            return Err((reason, asked));
        }
        Ok((moved, asked))
    })
    .await
    .map_err(|_| ApiError::internal())?;
    match work {
        Ok((moved, asked)) => {
            audit_asked(gateway, person, &asked).await?;
            Ok(Ok(Some(moved)))
        }
        Err((reason, asked)) => {
            audit_asked(gateway, person, &asked).await?;
            if nowhere {
                return Ok(Ok(None));
            }
            Ok(Err(format!(
                "{reason}. Nothing was stored: a credential is never stored unsealed, so name a secret as {{ secret = \"<name>\" }} or make a Station answerable"
            )))
        }
    }
}

/// Takes back a move that was not stored: a request no Station has is taken back with its retired record, and the value
/// of one a Station has is left for the sweep, which its retired record (written before it was asked) names. Best effort;
/// what it did is audited.
pub(crate) async fn revert(
    gateway: &Gateway,
    person: &Person,
    moved: Option<&Moved>,
    source: &Arc<dyn ai6::ConfigProvider>,
    scope: &ConfigScope,
) -> Result<(), ApiError> {
    let Some(moved) = moved else {
        return Ok(());
    };
    let now = unix_timestamp()?;
    let sealer = moved.sealer.clone();
    let names: Vec<SealedCredential> = moved.sealed.clone();
    let (value_scope, source, scope) = (moved.scope.clone(), source.clone(), scope.clone());
    let asked = tokio::task::spawn_blocking(move || {
        let mut asked = Vec::new();
        for sealed in &names {
            match sealer.take_back(&sealed.secret, &sealed.request, &value_scope, now) {
                TakenBack::Withdrawn(request) => {
                    let _ = source.remove(ConfigRecord::Secret, &scope, &sealed.secret);
                    asked.push(request);
                }
                // A Station has it: the retired record stays, and the sweep removes the value once it is there.
                TakenBack::Claimed => {}
            }
        }
        asked
    })
    .await
    .map_err(|_| ApiError::internal())?;
    audit_asked(gateway, person, &asked).await
}

/// [`revert`] for each of `moves`.
pub(crate) async fn revert_all(
    gateway: &Gateway,
    person: &Person,
    moves: &[Moved],
    source: &Arc<dyn ai6::ConfigProvider>,
    scope: &ConfigScope,
) -> Result<(), ApiError> {
    for moved in moves {
        revert(gateway, person, Some(moved), source, scope).await?;
    }
    Ok(())
}

/// `global` or `station:<id>`: how a configuration scope is written in a mark.
fn scope_label(scope: &ConfigScope) -> String {
    match scope {
        ConfigScope::Global => "global".to_owned(),
        other => other.as_text(),
    }
}

/// The place the mark `text` names, when it is one a write moves a credential out of.
fn marked(text: &str) -> Option<SecretPlace> {
    SecretPlace::parse(text).filter(|place| match place.record {
        ConfigRecord::Pool => place.steps.len() == 2,
        record => MOVING.contains(&record) && !place.steps.is_empty(),
    })
}

/// The place the secret record `record`, named `name` in `scope`, is the credential of: its mark names that scope, and its
/// name has the shape given for the place it was made for. `None` for a record with no mark, an unreadable one, or one
/// of another scope.
fn made_for(record: &StoredRecord, name: &str, scope: &ConfigScope) -> Option<SecretPlace> {
    marked(record.get_str("moved_from")?)
        .filter(|place| place.scope == scope_label(scope) && named_for(record, place, name))
}

/// Whether `name` has the shape given for `place`, or for the place a rename has since moved the mark from (`made_for`).
fn named_for(record: &StoredRecord, place: &SecretPlace, name: &str) -> bool {
    match record.get_str("made_for") {
        Some(first) => marked(first).is_some_and(|first| first.is_sealed_name(name)),
        None => place.is_sealed_name(name),
    }
}

/// The secrets of `scope` and of the global scope whose mark a rename has moved, each with the place it is the
/// credential of now: what [`moved_secrets`](ai6::directorates::q::inline_seal::moved_secrets) cannot tell by name.
pub(crate) fn renamed_secrets(
    source: &dyn ai6::ConfigProvider,
    scope: &ConfigScope,
) -> Result<BTreeMap<String, SecretPlace>, ai6::RosterError> {
    let mut found = BTreeMap::new();
    let own = (*scope != ConfigScope::Global).then(|| scope.clone());
    for scope in std::iter::once(ConfigScope::Global).chain(own) {
        let secrets = match source.definitions(ConfigRecord::Secret, &scope) {
            Ok(held) => held.records,
            Err(error) if error.kind() == ai6::RosterErrorKind::ReadOnly => continue,
            Err(error) => return Err(error),
        };
        for (name, record) in secrets {
            if record.get_str("made_for").is_some()
                && let Some(place) = made_for(&record, &name, &scope)
            {
                found.insert(name, place);
            }
        }
    }
    Ok(found)
}

fn is_retired(record: &StoredRecord) -> bool {
    record
        .get("retired")
        .and_then(|value| bool::try_from(value).ok())
        .unwrap_or(false)
}

/// The fields of a `[secret]` record that are the gateway's.
const MARKS: [&str; 8] = [
    "moved_from",
    "made_for",
    "named_by",
    "put_request",
    "retired",
    "remove_request",
    "remove_attempts",
    "remove_after",
];

/// Why a person's write of the secret record `definition` may not be stored over `stored` (`None`: it is new): it
/// changes a field only the gateway sets. A mark a person could write would let them retire, or point the sweep at,
/// a value of a scope or pool they have no right to.
pub(crate) fn mark_change(
    definition: &StoredRecord,
    stored: Option<&StoredRecord>,
) -> Option<String> {
    fn value<'a>(record: Option<&'a StoredRecord>, field: &str) -> Option<&'a ai6::guatiao::Value> {
        let held = record.and_then(|record| record.get(field));
        // Not retired is no `retired`.
        if field == "retired" && held.and_then(|held| bool::try_from(held).ok()) == Some(false) {
            None
        } else {
            held
        }
    }
    MARKS
        .into_iter()
        .find(|field| value(Some(definition), field) != value(stored, field))
        .map(|field| {
            format!(
                "`{field}` is set by the gateway for a credential it moved out of a record, and is not changed by a write: leave it as it is{}",
                if stored.is_some() { "" } else { " (or leave it out of a new record)" }
            )
        })
}

/// Every name a record of any scope may use for a secret or a Registry value, read once: the text of every pool,
/// loadout, overlay, Agent, Operation, Theater and secret provider, and the `key` of every `[secret]` record that reads
/// a Registry value under another name (an alias). A pass over many secrets asks this set, not the source, for each.
struct Named(BTreeSet<String>);

impl Named {
    fn read(source: &dyn ai6::ConfigProvider) -> Result<Self, ai6::RosterError> {
        fn texts(value: &ai6::guatiao::Value, into: &mut BTreeSet<String>) {
            use ai6::guatiao::{List, Map, TryAsRef};
            if let Some(text) = TryAsRef::<str>::try_as_ref(value) {
                into.insert(text.to_owned());
            } else if let Some(map) = TryAsRef::<Map>::try_as_ref(value) {
                map.iter().for_each(|entry| texts(entry.value(), into));
            } else if let Some(list) = TryAsRef::<List>::try_as_ref(value) {
                list.iter().for_each(|item| texts(item, into));
            }
        }
        let mut names = BTreeSet::new();
        for scope in source.scopes()? {
            for family in [
                ConfigRecord::Pool,
                ConfigRecord::Loadout,
                ConfigRecord::Overlay,
                ConfigRecord::Agent,
                ConfigRecord::Operation,
                ConfigRecord::Theater,
                ConfigRecord::SecretProvider,
            ] {
                match source.definitions(family, &scope) {
                    Ok(held) => held
                        .records
                        .iter()
                        .for_each(|(_, record)| texts(record.value(), &mut names)),
                    Err(error) if error.kind() == ai6::RosterErrorKind::ReadOnly => {}
                    Err(error) => return Err(error),
                }
            }
            match source.definitions(ConfigRecord::Secret, &scope) {
                Ok(held) => {
                    for (name, record) in &held.records {
                        names.extend(registry_key(record).filter(|key| key != name));
                    }
                }
                Err(error) if error.kind() == ai6::RosterErrorKind::ReadOnly => {}
                Err(error) => return Err(error),
            }
        }
        Ok(Self(names))
    }

    fn contains(&self, name: &str) -> bool {
        self.0.contains(name)
    }
}

/// The Registry value a `[secret]` record reads: its `key`, when its provider is `registry`.
fn registry_key(record: &StoredRecord) -> Option<String> {
    (record.get_str("provider") == Some(ai6::directorates::q::secret_kind::REGISTRY_PROVIDER))
        .then(|| record.get_str("key").map(str::to_owned))
        .flatten()
}

/// Whether anything still names the secret `name` of `scope`, read now: a record of any scope that a write moves them out
/// of, another `[secret]` record that reads the same Registry value, or any other record that can name a secret.
fn still_named(
    source: &dyn ai6::ConfigProvider,
    scope: &ConfigScope,
    name: &str,
) -> Result<bool, ai6::RosterError> {
    for held in source.scopes()? {
        for family in MOVING {
            let records = match source.definitions(family, &held) {
                Ok(records) => records.records,
                Err(error) if error.kind() == ai6::RosterErrorKind::ReadOnly => continue,
                Err(error) => return Err(error),
            };
            if records
                .iter()
                .any(|(_, record)| pieces::references_secret(record, name))
            {
                return Ok(true);
            }
        }
        let secrets = match source.definitions(ConfigRecord::Secret, &held) {
            Ok(secrets) => secrets.records,
            Err(error) if error.kind() == ai6::RosterErrorKind::ReadOnly => continue,
            Err(error) => return Err(error),
        };
        // Another record that reads the same value keeps it, whatever its own name.
        if secrets.iter().any(|(other, record)| {
            registry_key(record).as_deref() == Some(name) && !(held == *scope && other == name)
        }) {
            return Ok(true);
        }
    }
    match ai6::directorates::m::config::references_to(source, ConfigRecord::Secret, scope, name) {
        Ok(references) => Ok(references
            .iter()
            .any(|found| !(found.record == ConfigRecord::Secret && found.key == name))),
        Err(error) if error.kind() == ai6::RosterErrorKind::Invalid => Ok(false),
        Err(error) => Err(error),
    }
}

/// Marks the secret `name` retired, only while the record `key` of `family` is still `current`, what the caller decided on,
/// and the secret is still `record`. Whether it did: a conflict means something changed, and the next pass looks again.
fn retire(
    source: &dyn ai6::ConfigProvider,
    scope: &ConfigScope,
    (name, record): (&str, &StoredRecord),
    ((family, key), current): ((ConfigRecord, &str), Option<&StoredRecord>),
) -> Result<bool, ai6::RosterError> {
    let marked = record.clone().with("retired", true);
    match source.put_all_if(
        scope,
        &[(ConfigRecord::Secret, name.to_owned(), marked)],
        &[
            (family, key.to_owned(), current.cloned()),
            (ConfigRecord::Secret, name.to_owned(), Some(record.clone())),
        ],
    ) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ai6::RosterErrorKind::Conflict => Ok(false),
        Err(error) => Err(error),
    }
}

/// Retires the secrets the gateway made for the record `key` of `family` in `scope` that nothing names now: that record as
/// it is stored just now and every other that can name a secret, of any scope, are read, and the retirement holds only
/// while it is still what was read. Only a secret marked for this scope and record, whose name is the shape given for the
/// setting it names, is touched; a secret a person named is never one of them. Returns the names it retired.
///
/// # Errors
///
/// The source's.
pub(crate) fn retire_unreferenced(
    source: &dyn ai6::ConfigProvider,
    scope: &ConfigScope,
    (family, key): (ConfigRecord, &str),
) -> Result<Vec<String>, ai6::RosterError> {
    let current = crate::roster::stored_record(source, family, scope, key)?;
    let secrets = source.definitions(ConfigRecord::Secret, scope)?.records;
    let named = Named::read(source)?;
    let mut retired = Vec::new();
    for (name, record) in &secrets {
        let Some(place) = made_for(record, name, scope) else {
            continue;
        };
        if (place.record, place.key.as_str()) != (family, key)
            || is_retired(record)
            || named.contains(name)
        {
            continue;
        }
        if retire(
            source,
            scope,
            (name, record),
            ((family, key), current.as_ref()),
        )? {
            retired.push(name.clone());
        }
    }
    Ok(retired)
}

/// What a sweep may ask of the Stations and for how long.
#[derive(Clone, Copy)]
struct Pace {
    /// Seconds between sweeps, which a removal that failed waits a multiple of.
    every: f64,
    /// Removals asked of one value before the sweep stops asking and reports it.
    attempts: ai6::Limit,
}

impl Gateway {
    /// Finishes what writes began, and reports what it cannot: retires a marked secret no record names any more,
    /// asks the value of a retired one removed once the request that put it and the one that put its replacement are
    /// `Done`, and deletes its record once the removal is. Idempotent: any gateway replica may run it, at any time.
    ///
    /// # Errors
    ///
    /// Why the roster source or the Registry could not be read.
    pub async fn sweep_moved_credentials(&self) -> Result<SweepReport, String> {
        let Some(source) = self.roster.clone() else {
            return Ok(SweepReport::default());
        };
        let sealer = Sealer::of(self).map_err(|_| "there is no Registry".to_owned())?;
        let now = unix_timestamp().map_err(|_| "the clock is unreadable".to_owned())?;
        let limits = self.config.unex();
        let pace = Pace {
            every: limits.moved_credentials.sweep_every.0.as_secs_f64(),
            attempts: limits.moved_credentials.remove_attempts,
        };
        let (report, asked) =
            tokio::task::spawn_blocking(move || sweep(&sealer, source.as_ref(), now, pace))
                .await
                .map_err(|error| error.to_string())??;
        for request in &asked {
            crate::roster::audit_actor(
                self,
                SWEEP_ACTOR,
                SECRETS,
                "secret.request",
                &request.target,
            )
            .await
            .map_err(|_| "an audit row could not be written".to_owned())?;
        }
        for name in &report.removed {
            let _ = crate::roster::audit_actor(
                self,
                SWEEP_ACTOR,
                SECRET_RECORDS,
                "roster.remove",
                &format!("secret {name}"),
            )
            .await;
        }
        Ok(report)
    }
}

fn sweep(
    sealer: &Sealer,
    source: &dyn ai6::ConfigProvider,
    now: f64,
    pace: Pace,
) -> Result<(SweepReport, Vec<Asked>), String> {
    let mut report = SweepReport::default();
    let mut asked = Vec::new();
    let mut recorded: BTreeSet<String> = BTreeSet::new();
    let named = Named::read(source).map_err(|error| error.to_string())?;
    let scopes = source.scopes().map_err(|error| error.to_string())?;
    for scope in scopes {
        let secrets = match source.definitions(ConfigRecord::Secret, &scope) {
            Ok(held) => held.records,
            Err(error) if error.kind() == ai6::RosterErrorKind::ReadOnly => continue,
            Err(error) => return Err(error.to_string()),
        };
        recorded.extend(secrets.iter().map(|(name, _)| name.clone()));
        for (name, record) in &secrets {
            let Some(text) = record.get_str("moved_from") else {
                continue;
            };
            let Some(mark) = marked(text) else {
                report.orphans.push(format!(
                    "secret {name:?}: its mark is no setting a credential is moved out of"
                ));
                continue;
            };
            if mark.scope != scope_label(&scope) {
                report.orphans.push(format!(
                    "secret {name:?} of scope {} is marked for scope {}, so it is left alone",
                    scope_label(&scope),
                    mark.scope
                ));
                continue;
            }
            if !named_for(record, &mark, name) {
                report.orphans.push(format!(
                    "secret {name:?}: its name is not the one given for {text:?}, so it is left alone"
                ));
                continue;
            }
            if !is_retired(record) {
                let current = crate::roster::stored_record(source, mark.record, &scope, &mark.key)
                    .map_err(|error| error.to_string())?;
                if named.contains(name) {
                    continue;
                }
                if !retire(
                    source,
                    &scope,
                    (name, record),
                    ((mark.record, &mark.key), current.as_ref()),
                )
                .map_err(|error| error.to_string())?
                {
                    continue;
                }
                report.retired.push(name.clone());
                if current.is_none() {
                    report.orphans.push(format!(
                        "secret {name:?}: {} {:?} is gone",
                        mark.record.name(),
                        mark.key
                    ));
                }
            }
            finish_retirement(
                sealer,
                source,
                (&scope, name),
                now,
                pace,
                (&mut report, &mut asked),
            )?;
        }
    }
    orphan_values(sealer, &named, &recorded, now, (&mut report, &mut asked))?;
    Ok((report, asked))
}

/// Whether the state of a request is a `Done` of `verb` on `name`.
fn done_as(state: &Option<RequestStatus>, verb: &str, name: &str) -> bool {
    matches!(state, Some(RequestStatus::Done(done))
        if done.verb == verb && done.name.as_deref() == Some(name))
}

/// Takes one retired secret as far toward removal as what has been answered allows. Everything it decides on is read
/// again here, just before it acts, not taken from the pass that found the secret.
fn finish_retirement(
    sealer: &Sealer,
    source: &dyn ai6::ConfigProvider,
    (scope, name): (&ConfigScope, &str),
    now: f64,
    pace: Pace,
    (report, asked): (&mut SweepReport, &mut Vec<Asked>),
) -> Result<(), String> {
    let failed = |error: ai6::RosterError| error.to_string();
    let Some(record) =
        crate::roster::stored_record(source, ConfigRecord::Secret, scope, name).map_err(failed)?
    else {
        return Ok(());
    };
    if !is_retired(&record) || made_for(&record, name, scope).is_none() {
        return Ok(());
    }
    let delete = |report: &mut SweepReport| -> Result<(), String> {
        source
            .remove(ConfigRecord::Secret, scope, name)
            .map_err(failed)?;
        report.removed.push(name.to_owned());
        Ok(())
    };
    // Anything that names it, in any scope, keeps the value.
    if still_named(source, scope, name).map_err(failed)? {
        report
            .waiting
            .push(format!("secret {name:?}: a record still names it"));
        return Ok(());
    }
    // The answers first, then the values, so a put that is answered is seen to have written its value.
    let put = record
        .get_str("put_request")
        .and_then(|id| sealer.status(id, now));
    let values = sealer.values()?;
    let pending = matches!(
        put,
        Some(RequestStatus::Pending | RequestStatus::Unverified(_))
    );
    if matches!(&put, Some(RequestStatus::Done(done)) if !(done.verb == "put" && done.name.as_deref() == Some(name)))
    {
        report.waiting.push(format!(
            "secret {name:?}: its put_request is not a put of this value, so it is left alone"
        ));
        return Ok(());
    }
    if !values.contains(name) {
        if pending {
            report.waiting.push(format!(
                "secret {name:?}: the request that puts it is not answered"
            ));
            return Ok(());
        }
        return delete(report);
    }
    // The value is there. Its replacement, if any, must be stored before it goes: a failed or pending Put leaves it.
    let secrets = source
        .definitions(ConfigRecord::Secret, scope)
        .map_err(failed)?
        .records;
    for (other, held) in &secrets {
        if other == name
            || held.get_str("moved_from") != record.get_str("moved_from")
            || is_retired(held)
        {
            continue;
        }
        // One with no request was sealed by the Station that recorded it.
        let stored = match held.get_str("put_request") {
            Some(id) => done_as(&sealer.status(id, now), "put", other),
            None => values.contains(other),
        };
        if !stored {
            report.waiting.push(format!(
                "secret {name:?}: its replacement {other:?} is not stored yet, so it stays"
            ));
            return Ok(());
        }
    }
    let attempts = record
        .get("remove_attempts")
        .and_then(|value| u64::try_from(value).ok())
        .unwrap_or(0);
    let value_scope = record.get_str("scope").unwrap_or("global").to_owned();
    // A removal that failed is asked again after a wait that doubles, and reported once it has failed enough times.
    let backoff = |attempts: u64| {
        let wait = pace.every * f64::from(1_u32 << attempts.min(10));
        record
            .clone()
            .with("remove_attempts", attempts)
            .with("remove_after", (now + wait) as u64)
    };
    let without_request = |record: &StoredRecord| -> StoredRecord {
        let mut copy = record.clone();
        copy.remove("remove_request");
        copy
    };
    if let Some(id) = record.get_str("remove_request") {
        let state = sealer.status(id, now);
        match state {
            Some(RequestStatus::Done(ref done))
                if done.verb == "remove" && done.name.as_deref() == Some(name) =>
            {
                return delete(report);
            }
            Some(RequestStatus::Pending | RequestStatus::Unverified(_)) => {
                report
                    .waiting
                    .push(format!("secret {name:?}: its removal is not answered"));
                return Ok(());
            }
            // Failed, or the request is gone: it counts as an attempt.
            _ => {
                let failed_once = without_request(&backoff(attempts + 1));
                return match source.put_if(
                    ConfigRecord::Secret,
                    scope,
                    name,
                    Some(&record),
                    &failed_once,
                ) {
                    Ok(_) => Ok(()),
                    Err(error) if error.kind() == ai6::RosterErrorKind::Conflict => Ok(()),
                    Err(error) => Err(error.to_string()),
                };
            }
        }
    }
    if let Some(max) = pace.attempts.get()
        && attempts >= max
    {
        report.waiting.push(format!(
            "secret {name:?}: its removal failed {attempts} times and is not asked again; remove the value by hand, or raise [unex.moved_credentials] remove_attempts"
        ));
        return Ok(());
    }
    if record
        .get("remove_after")
        .and_then(|value| u64::try_from(value).ok())
        .is_some_and(|after| (now as u64) < after)
    {
        report.waiting.push(format!(
            "secret {name:?}: its removal failed {attempts} time(s) and waits before it is asked again"
        ));
        return Ok(());
    }
    // The request is named in the record first, so two replicas that find it do not both ask.
    let id = uuid::Uuid::new_v4().simple().to_string();
    let marked = record.clone().with("remove_request", id.as_str());
    match source.put_if(ConfigRecord::Secret, scope, name, Some(&record), &marked) {
        Ok(_) => {}
        Err(error) if error.kind() == ai6::RosterErrorKind::Conflict => return Ok(()),
        Err(error) => return Err(error.to_string()),
    }
    match sealer.remove_as(&id, name, &value_scope, now) {
        Ok(request) => asked.push(request),
        Err(reason) => {
            let _ = source.put_if(
                ConfigRecord::Secret,
                scope,
                name,
                Some(&marked),
                &without_request(&backoff(attempts + 1)),
            );
            report.waiting.push(format!(
                "secret {name:?}: its removal cannot be asked: {reason}"
            ));
        }
    }
    Ok(())
}

/// Values of the shape a move gives a secret that have no record in any scope, that nothing names, and that were written
/// longer ago than a request lives: what a write that died between asking and storing left behind. Asked removed, once
/// per request lifetime by this process.
fn orphan_values(
    sealer: &Sealer,
    named: &Named,
    recorded: &BTreeSet<String>,
    now: f64,
    (report, asked): (&mut SweepReport, &mut Vec<Asked>),
) -> Result<(), String> {
    static ASKED: std::sync::Mutex<BTreeMap<String, f64>> = std::sync::Mutex::new(BTreeMap::new());
    let lifetime = sealer.trust.request_lifetime_max() + sealer.trust.clock_skew();
    for info in sealer.value_infos()? {
        let shaped = MOVING
            .iter()
            .any(|family| info.name.starts_with(&format!("{}.", family.name())))
            && info.name.rsplit_once('.').is_some_and(|(_, hex)| {
                hex.len() == 8 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            });
        if !shaped || recorded.contains(&info.name) || info.written_at + lifetime > now {
            continue;
        }
        if named.contains(&info.name) {
            continue;
        }
        let mut recent = ASKED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if recent
            .get(&info.name)
            .is_some_and(|at| *at + lifetime > now)
        {
            continue;
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        match sealer.remove_as(&id, &info.name, info.scope.as_str(), now) {
            Ok(request) => {
                recent.insert(info.name.clone(), now);
                asked.push(request);
                report.orphans.push(format!(
                    "value {:?} has no record and nothing names it: asked removed",
                    info.name
                ));
            }
            Err(reason) => report.waiting.push(format!(
                "value {:?} has no record, and its removal cannot be asked: {reason}",
                info.name
            )),
        }
    }
    Ok(())
}

/// After a record is stored or removed: retires the secrets made for it that nothing names now. Never fails: the write is
/// done, so what goes wrong is logged, and the next sweep finds what was missed.
pub(crate) async fn after_write(
    source: &Arc<dyn ai6::ConfigProvider>,
    scope: &ConfigScope,
    (record, key): (ConfigRecord, &str),
) {
    if !MOVING.contains(&record) {
        return;
    }
    let (source, scope, name) = (source.clone(), scope.clone(), key.to_owned());
    let label = format!("{} {key:?}", record.name());
    match tokio::task::spawn_blocking(move || {
        retire_unreferenced(source.as_ref(), &scope, (record, &name))
    })
    .await
    {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => eprintln!(
            "universal-exports: the secrets moved from {label} could not be retired: {error}"
        ),
        Err(_) => {
            eprintln!("universal-exports: retiring the secrets moved from {label} stopped")
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ai6::directorates::q::sealing::{
        Certificate, Marks, Purpose, Recipient, Scope, SealingKey, Signer, SigningKey,
        StationCertificate, StationIdentity, Trust, Vault, publish_station_certificate,
    };
    use ai6::directorates::registry::backend::*;
    use ai6::directorates::registry::sealed::StationSealingKey;
    use ai6::directorates::registry::store::FileRegistry;
    use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};
    use axum::http::StatusCode;
    use serde_json::json;

    use super::{SecretPlace, SweepReport};
    use crate::Gateway;
    use crate::access_admin::token;
    use crate::controls::tests::{Served, served_configured};

    const PLANTED: &str = "sk-planted-credential-0451";
    const LATER: &str = "sk-planted-credential-9983";
    const NOW: f64 = 1_790_000_000.0;
    const ROLES: &str = r#"
        [role.managers]
        actions = ["config.read", "config.manage"]

        [role.readers]
        actions = ["config.read"]

        [[rule]]
        subject = "person:operator-007"
        scope = "config:pool"
        role = "managers"

        [[rule]]
        subject = "person:operator-007"
        scope = "config:secrets"
        role = "managers"

        [[rule]]
        subject = "person:operator-007"
        scope = "config:secret"
        role = "managers"

        [[rule]]
        subject = "person:operator-007"
        scope = "config:unex"
        role = "managers"

        [[rule]]
        subject = "person:viewer-007"
        scope = "config:pool"
        role = "managers"

        [[rule]]
        subject = "person:viewer-007"
        scope = "config:secret"
        role = "managers"

        [[rule]]
        subject = "person:viewer-007"
        scope = "config:secrets"
        role = "readers"

        [[rule]]
        subject = "person:operator-007"
        scope = "config:secret_provider"
        role = "managers"

        [[rule]]
        subject = "person:viewer-007"
        scope = "config:secret_provider"
        role = "managers"
    "#;

    struct Rig {
        served: Served,
        source: Arc<SqlProvider>,
        station: Vault,
        gateway: Gateway,
        signed: bool,
        _directory: crate::controls::tests::CaseDir,
    }

    fn real() -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
    }

    impl Rig {
        /// Has the Station `a` take up and answer what is waiting for it.
        fn serve(&self) -> Vec<String> {
            self.station
                .serve_requests(if self.signed { real() } else { NOW })
                .unwrap()
        }
    }

    /// A gateway over a roster in SQLite whose Stations report the `test-gateway` account kind, with one Station `a`
    /// that holds a `global` scope key when `keyed`; accepting unsigned records and requests, as `unsigned()` of the
    /// secret routes' tests does.
    async fn rig(keyed: bool) -> Rig {
        rig_with(ROLES, false, keyed, None).await
    }

    /// As [`rig`], but over a real root: the gateway signs its requests as M, trusts only what the root certified, and
    /// Station `a` is certified by it and signs its answers.
    async fn signed_rig() -> Rig {
        rig_with(ROLES, true, true, None).await
    }

    async fn rig_with(
        roles: &str,
        signed: bool,
        keyed: bool,
        limits: Option<ai6::UnexLimits>,
    ) -> Rig {
        let directory = crate::controls::tests::CaseDir::new();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let (root, m) = (SigningKey::generate(), Arc::new(SigningKey::generate()));
        let now = real();
        let trust = if signed {
            Trust::builder(vec![root.public_key()])
                .revocation_refresh(0.0)
                .build()
        } else {
            Trust::unsigned()
        };
        let purposes = [Purpose::ScopeKeyRecords, Purpose::SecretRequests]
            .into_iter()
            .collect();
        let signer = Signer::builder(
            m.clone(),
            Certificate::issue(
                &root,
                "m",
                &m.public_key(),
                purposes,
                1,
                (now - 100.0, now + 86_400.0),
            ),
        )
        .term(|| Some(1))
        .build();
        let slot: Arc<std::sync::Mutex<Option<Gateway>>> = Arc::default();
        let configure = {
            let (slot, trust, signer) = (slot.clone(), trust.clone(), signer.clone());
            move |gateway: Gateway| {
                let gateway = if signed {
                    gateway.secret_requester(signer, 300.0)
                } else {
                    gateway
                };
                let gateway = gateway.secret_trust(trust);
                *slot.lock().unwrap() = Some(gateway.clone());
                gateway
            }
        };
        let served = served_configured(roles, Some(source.clone()), limits, configure).await;
        let gateway = slot.lock().unwrap().take().unwrap();
        // A provider that lists no kinds leaves its kinds to nobody: its credentials cannot be told.
        let silent = json!({"id": "silent_accounts", "name": "s", "version": "0", "digest": "",
            "kinds": ["account_provider"]});
        let vault = json!({"id": "vault", "name": "v", "version": "0", "digest": "", "kinds": ["guacara_secrets"],
            "schema": {"type": "object", "properties": {
                "unlock": {"type": "string", "x-sensitive": true},
                "login": {"type": "object", "properties": {
                    "pin": {"type": "string", "x-sensitive": true},
                    "user": {"type": "string"}}},
                "server": {"type": "string"}}}});
        let of_guacara = json!({"id": "sealed-file", "name": "f", "version": "0", "digest": "",
            "kinds": ["guacara_secrets"],
            "schema": {"type": "object", "properties": {
                "phrase": {"type": "string", "x-sensitive": true},
                "path": {"type": "string"}}}});
        let entry = json!({
            "id": "gateway_accounts", "name": "g", "version": "0", "digest": "",
            "kinds": ["account_provider"],
            "account_kinds": [{"id": "test-gateway", "title": "t", "provides": ["anthropic-api"],
                "settings": {"properties": {
                    "api_key": {"type": "string", "x-sensitive": true},
                    "base_url": {"type": "string"}
                }}}, {"id": "deep", "title": "d", "provides": ["anthropic-api"],
                "settings": {"properties": {
                    "api_key": {"type": "string", "x-sensitive": true},
                    "extra": {"type": "object", "properties": {
                        "token": {"type": "string", "x-sensitive": true},
                        "label": {"type": "string"}}}
                }}}]
        });
        served
            .registry
            .check_in(
                "worker",
                serde_json::from_value(
                    json!({"operations": ["G", "L"], "providers": [entry, silent, vault, of_guacara]}),
                )
                .unwrap(),
            )
            .unwrap();
        let registry: Arc<dyn RegistryBackend> =
            Arc::new(FileRegistry::open(served.directory.path()));
        let key = Arc::new(SealingKey::generate());
        registry
            .publish_sealing_key(&StationSealingKey::new("a", key.public_key().to_text()))
            .unwrap();
        let mut builder = Vault::builder(registry.clone(), "a", key.clone())
            .trust(trust)
            .marks(Arc::new(Marks::in_memory()));
        if signed {
            builder = builder.clock(real).signer(signer);
        }
        let mut station = builder.build();
        if signed {
            let answers = Arc::new(SigningKey::generate());
            let held = StationCertificate {
                certificate: Certificate::issue_station(
                    &root,
                    "a",
                    &key.public_key().to_text(),
                    &answers.public_key(),
                    true,
                    1,
                    (now - 100.0, now + 86_400.0),
                ),
                issuer: None,
            };
            publish_station_certificate(registry.as_ref(), &held, "a", now).unwrap();
            station = station
                .into_builder()
                .identity(StationIdentity::new(answers, None))
                .build();
        }
        if keyed {
            station
                .put_scope_key(
                    &Scope::global(),
                    &[Recipient::named("a")],
                    if signed { now } else { NOW },
                )
                .unwrap();
        }
        Rig {
            served,
            source,
            station,
            gateway,
            signed,
            _directory: directory,
        }
    }

    fn pool(api_key: &str) -> serde_json::Value {
        json!({"handler": "claude", "allow_inline_credentials": true, "account": {"a": {
            "provider": "gateway_accounts", "kind": "test-gateway",
            "settings": {"base_url": "http://127.0.0.1:1", "api_key": api_key}
        }}})
    }

    async fn put(
        rig: &Rig,
        token: &str,
        body: serde_json::Value,
        revision: Option<&str>,
        confirm: bool,
    ) -> reqwest::Response {
        let mut request = reqwest::Client::new()
            .put(format!(
                "{}/v1/user/roster/pool/gw?confirm={confirm}",
                rig.served.base
            ))
            .bearer_auth(token)
            .json(&body);
        if let Some(revision) = revision {
            request = request.header("if-match", format!("\"{revision}\""));
        }
        request.send().await.unwrap()
    }

    fn held(rig: &Rig, record: ConfigRecord) -> Vec<(String, ai6::StoredRecord)> {
        rig.source
            .definitions(record, &ConfigScope::Global)
            .unwrap()
            .records
    }

    fn requests(rig: &Rig) -> Vec<String> {
        rig.served
            .registry
            .sealed_revisions()
            .unwrap()
            .into_keys()
            .filter(|name| name.starts_with("secret-request/"))
            .collect()
    }

    fn audited(rig: &Rig, action: &str) -> Vec<String> {
        rig.served
            .registry
            .list_audit(200)
            .unwrap()
            .into_iter()
            .filter(|record| record.action == action)
            .map(|record| record.target)
            .collect()
    }

    /// Everything the configuration store, the Registry's audit and the Registry's requests hold in the clear.
    fn retired(record: &ai6::StoredRecord) -> bool {
        record
            .get("retired")
            .and_then(|value| bool::try_from(value).ok())
            .unwrap_or(false)
    }

    /// The names of the values the Registry holds.
    fn values(rig: &Rig) -> Vec<String> {
        ai6::directorates::q::sealing::list_values(&rig.served.registry)
            .unwrap()
            .into_iter()
            .map(|value| value.name)
            .collect()
    }

    fn visible(rig: &Rig) -> String {
        let mut seen = String::new();
        for record in [ConfigRecord::Pool, ConfigRecord::Secret] {
            seen.push_str(&format!("{:?}", held(rig, record)));
        }
        for row in rig.served.registry.list_audit(500).unwrap() {
            seen.push_str(&format!("{row:?}"));
        }
        seen
    }

    fn stored_key(rig: &Rig) -> String {
        let pool = &held(rig, ConfigRecord::Pool)[0].1;
        pool.get("account")
            .and_then(ai6::guatiao::TryAsRef::<ai6::guatiao::Map>::try_as_ref)
            .and_then(|accounts| accounts.get("a"))
            .and_then(ai6::guatiao::TryAsRef::<ai6::guatiao::Map>::try_as_ref)
            .and_then(|account| account.get("settings"))
            .and_then(ai6::guatiao::TryAsRef::<ai6::guatiao::Map>::try_as_ref)
            .and_then(|settings| settings.get("api_key"))
            .and_then(ai6::guatiao::TryAsRef::<ai6::guatiao::Map>::try_as_ref)
            .and_then(|reference| reference.get("secret"))
            .and_then(ai6::guatiao::TryAsRef::<str>::try_as_ref)
            .expect("the credential is a reference")
            .to_owned()
    }

    #[tokio::test]
    async fn a_credential_written_in_a_pool_is_moved_and_the_store_holds_no_plaintext() {
        let rig = rig(true).await;
        let sent = put(&rig, &rig.served.operator, pool(PLANTED), None, true).await;
        assert_eq!(
            sent.status(),
            StatusCode::OK,
            "{}",
            sent.text().await.unwrap()
        );
        let answer: serde_json::Value = sent.json().await.unwrap();
        let sealed = answer["sealed"].as_array().unwrap();
        assert_eq!(sealed.len(), 1, "{answer}");
        let name = stored_key(&rig);
        assert!(name.starts_with("pool.gw.a.api_key."), "{name}");
        assert_eq!(sealed[0]["secret"], name);
        assert_eq!(sealed[0]["account"], "a");
        assert_eq!(sealed[0]["key"], "api_key");
        // The secret record reads the value the Stations hold, in the pool's scope.
        let secrets = held(&rig, ConfigRecord::Secret);
        assert_eq!(secrets.len(), 1);
        assert_eq!(secrets[0].0, name);
        assert_eq!(secrets[0].1.get_str("provider"), Some("registry"));
        assert_eq!(secrets[0].1.get_str("scope"), Some("global"));
        assert_eq!(secrets[0].1.get_str("key"), Some(name.as_str()));
        // One request is in the Registry, and the Station that serves it holds the value.
        assert_eq!(requests(&rig).len(), 1);
        assert!(
            requests(&rig)[0].ends_with(sealed[0]["request"].as_str().unwrap()),
            "the answer names the request"
        );
        rig.station.serve_requests(NOW).unwrap();
        assert_eq!(
            rig.station
                .read_value_in(&name, Some(&Scope::global()))
                .unwrap()
                .value
                .as_str(),
            PLANTED
        );
        // After the write, nothing in the store, the audit or an answer holds the value.
        let seen = format!("{answer} {}", visible(&rig));
        assert!(!seen.contains(PLANTED), "{seen}");
        assert_eq!(
            audited(&rig, "secret.request"),
            [format!("put global {name}")]
        );
        assert!(!audited(&rig, "roster.update").is_empty());
        // The base address is no credential, so it is stored as written.
        let pool = &held(&rig, ConfigRecord::Pool)[0].1;
        assert!(format!("{pool}").contains("http://127.0.0.1:1"));
    }

    #[tokio::test]
    async fn a_write_nobody_can_be_asked_for_is_refused_and_stores_nothing() {
        let rig = rig(false).await;
        let sent = put(&rig, &rig.served.operator, pool(PLANTED), None, true).await;
        assert_eq!(sent.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let refused = sent.text().await.unwrap();
        assert!(
            refused.contains("global") && refused.contains("no key"),
            "{refused}"
        );
        assert!(!refused.contains(PLANTED), "{refused}");
        assert!(held(&rig, ConfigRecord::Pool).is_empty(), "no pool stored");
        assert!(held(&rig, ConfigRecord::Secret).is_empty());
        assert!(requests(&rig).is_empty(), "nothing was asked");
        assert!(!visible(&rig).contains(PLANTED));
        assert_eq!(audited(&rig, "roster.refused").len(), 1);
    }

    #[tokio::test]
    async fn a_person_without_secret_rights_is_refused_naming_them_and_nothing_is_stored_or_asked()
    {
        let rig = rig(true).await;
        let sent = put(&rig, &rig.served.viewer, pool(PLANTED), None, true).await;
        assert_eq!(sent.status(), StatusCode::FORBIDDEN);
        let refused = sent.text().await.unwrap();
        assert!(
            refused.contains("config.manage") && refused.contains("config:secrets"),
            "{refused}"
        );
        assert!(held(&rig, ConfigRecord::Pool).is_empty());
        assert!(held(&rig, ConfigRecord::Secret).is_empty());
        assert!(requests(&rig).is_empty());
        assert!(!visible(&rig).contains(PLANTED));
        // A pool that holds no credential written in it needs no such right.
        let named = json!({"handler": "claude", "account": {"a": {
            "provider": "gateway_accounts", "kind": "test-gateway",
            "settings": {"api_key": {"secret": "team"}}}}});
        let sent = put(&rig, &rig.served.viewer, named, None, true).await;
        assert_eq!(
            sent.status(),
            StatusCode::OK,
            "{}",
            sent.text().await.unwrap()
        );
    }

    #[tokio::test]
    async fn a_second_write_retires_the_old_secret_and_asks_nothing_of_its_value_yet() {
        let rig = rig(true).await;
        put(&rig, &rig.served.operator, pool(PLANTED), None, true).await;
        let first = stored_key(&rig);
        let sent = put(&rig, &rig.served.operator, pool(LATER), None, true).await;
        assert_eq!(
            sent.status(),
            StatusCode::OK,
            "{}",
            sent.text().await.unwrap()
        );
        let second = stored_key(&rig);
        assert_ne!(first, second, "a fresh name for each move");
        let secrets = held(&rig, ConfigRecord::Secret);
        assert_eq!(
            secrets.len(),
            2,
            "the old one is kept, retired: {secrets:?}"
        );
        let live: Vec<&str> = secrets
            .iter()
            .filter(|(_, record)| !retired(record))
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(live, [second.as_str()]);
        assert!(
            secrets
                .iter()
                .any(|(name, record)| *name == first && retired(record))
        );
        let asks = audited(&rig, "secret.request");
        assert!(asks.contains(&format!("put global {second}")), "{asks:?}");
        assert!(
            !asks.iter().any(|ask| ask.starts_with("remove ")),
            "a removal waits for the replacing put to be done: {asks:?}"
        );
        assert!(!visible(&rig).contains(PLANTED) && !visible(&rig).contains(LATER));
    }

    #[tokio::test]
    async fn of_two_writers_of_one_account_only_the_one_holding_the_revision_is_kept() {
        let rig = rig(true).await;
        put(&rig, &rig.served.operator, pool(PLANTED), None, true).await;
        let revision = token(Some(&held(&rig, ConfigRecord::Pool)[0].1));
        let first = stored_key(&rig);
        // Two gateways read the same revision and each write a new value.
        let won = put(
            &rig,
            &rig.served.operator,
            pool(LATER),
            Some(&revision),
            true,
        )
        .await;
        assert_eq!(
            won.status(),
            StatusCode::OK,
            "{}",
            won.text().await.unwrap()
        );
        let kept = stored_key(&rig);
        let lost = put(
            &rig,
            &rig.served.operator,
            pool("sk-planted-credential-1234"),
            Some(&revision),
            true,
        )
        .await;
        assert_eq!(lost.status(), StatusCode::CONFLICT);
        assert!(lost.text().await.unwrap().contains("changed"));
        assert_eq!(stored_key(&rig), kept, "the first writer's record stands");
        let secrets = held(&rig, ConfigRecord::Secret);
        let names: Vec<&str> = secrets.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names.len(),
            2,
            "the loser's secret record is never stored: {secrets:?}"
        );
        assert!(names.contains(&kept.as_str()) && names.contains(&first.as_str()));
        assert_ne!(kept, first);
        // The loser took back what it had asked, and the Registry holds no request of its that a Station would do.
        let asks = audited(&rig, "secret.request");
        assert_eq!(
            asks.iter().filter(|ask| ask.starts_with("put ")).count(),
            3,
            "{asks:?}"
        );
        assert!(
            asks.iter()
                .any(|ask| ask.starts_with("withdraw global pool.gw.a.api_key.")),
            "{asks:?}"
        );
        assert!(!visible(&rig).contains("sk-planted-credential-1234"));
    }

    #[tokio::test]
    async fn a_dry_run_asks_nothing_and_lists_what_would_move_and_an_apply_moves_it() {
        let rig = rig(true).await;
        let apply = |dry_run: bool| {
            let rig = &rig;
            async move {
                reqwest::Client::new()
                    .post(format!("{}/v1/user/resources/apply", rig.served.base))
                    .bearer_auth(&rig.served.operator)
                    .json(&json!({"dry_run": dry_run, "confirm": true, "records": [
                        {"kind": "pool", "key": "gw", "definition": pool(PLANTED)}]}))
                    .send()
                    .await
                    .unwrap()
            }
        };
        let dry = apply(true).await;
        assert_eq!(dry.status(), StatusCode::OK);
        let dry: serde_json::Value = dry.json().await.unwrap();
        assert_eq!(dry["applied"], false, "{dry}");
        let changes = dry["changes"].to_string();
        assert!(
            changes.contains("pool.gw.account.a.api_key would be sealed under scope global"),
            "{changes}"
        );
        assert!(requests(&rig).is_empty(), "a dry run asks nothing");
        assert!(held(&rig, ConfigRecord::Pool).is_empty());
        assert!(!dry.to_string().contains(PLANTED));

        let done: serde_json::Value = apply(false).await.json().await.unwrap();
        assert_eq!(done["applied"], true, "{done}");
        assert!(
            !done["changes"].to_string().contains("retired"),
            "the gateway's own mark is not told as a field the document removes: {done}"
        );
        let name = stored_key(&rig);
        assert_eq!(done["sealed"][0]["secret"], name, "{done}");
        assert_eq!(requests(&rig).len(), 1);
        assert_eq!(held(&rig, ConfigRecord::Secret)[0].0, name);
        assert!(!format!("{done} {}", visible(&rig)).contains(PLANTED));
    }

    /// An account that signs in already refuses a credential written in its record, so the write is refused and
    /// nothing is asked; beside an account that holds one, it is left alone.
    #[tokio::test]
    async fn an_account_that_signs_in_is_skipped_and_nothing_is_asked_for_it() {
        let rig = rig(true).await;
        let signs_in = json!({"handler": "claude", "allow_inline_credentials": true, "account": {"s": {
            "provider": "gateway_accounts", "kind": "test-gateway", "credentials": "sign-in",
            "settings": {"base_url": "http://127.0.0.1:1", "api_key": PLANTED}}}});
        let refused = put(&rig, &rig.served.operator, signs_in, None, true).await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(requests(&rig).is_empty(), "nothing is asked for it");
        assert!(held(&rig, ConfigRecord::Pool).is_empty());

        let mut mixed = pool(PLANTED);
        mixed["account"]["s"] = json!({
            "provider": "gateway_accounts", "kind": "test-gateway", "credentials": "sign-in",
            "settings": {"base_url": "http://127.0.0.1:2"}});
        let sent = put(&rig, &rig.served.operator, mixed, None, true).await;
        assert_eq!(
            sent.status(),
            StatusCode::OK,
            "{}",
            sent.text().await.unwrap()
        );
        let answer: serde_json::Value = sent.json().await.unwrap();
        let sealed = answer["sealed"].as_array().unwrap();
        assert_eq!(
            sealed.len(),
            1,
            "only the account holding a value: {answer}"
        );
        assert_eq!(sealed[0]["account"], "a");
        assert_eq!(requests(&rig).len(), 1);
        let stored = serde_json::to_value(&held(&rig, ConfigRecord::Pool)[0].1).unwrap();
        assert_eq!(
            stored["account"]["s"]["settings"],
            json!({"base_url": "http://127.0.0.1:2"}),
            "the account that signs in is stored as written"
        );
    }

    #[tokio::test]
    async fn a_kind_no_station_reports_is_refused_naming_it_and_nothing_is_asked() {
        let rig = rig(true).await;
        let unknown = json!({"handler": "claude", "allow_inline_credentials": true, "account": {"a": {
            "provider": "silent_accounts", "kind": "mystery",
            "settings": {"token": PLANTED}}}});
        let sent = put(&rig, &rig.served.operator, unknown, None, true).await;
        assert_eq!(sent.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let refused = sent.text().await.unwrap();
        assert!(
            refused.contains("mystery") && refused.contains("silent_accounts"),
            "{refused}"
        );
        assert!(!refused.contains(PLANTED));
        assert!(requests(&rig).is_empty());
        assert!(held(&rig, ConfigRecord::Pool).is_empty());
    }

    #[tokio::test]
    async fn a_pool_in_a_narrower_scope_is_sealed_under_that_scope_s_key() {
        let rig = rig(true).await;
        rig.station
            .put_scope_key(
                &Scope::operation("G").unwrap(),
                &[Recipient::named("a")],
                NOW,
            )
            .unwrap();
        let mut narrowed = pool(PLANTED);
        narrowed["credential_scope"] = json!("operation:G");
        narrowed["operations"] = json!(["G"]);
        let sent = put(&rig, &rig.served.operator, narrowed, None, true).await;
        assert_eq!(
            sent.status(),
            StatusCode::OK,
            "{}",
            sent.text().await.unwrap()
        );
        let name = stored_key(&rig);
        let secrets = held(&rig, ConfigRecord::Secret);
        assert_eq!(secrets[0].1.get_str("scope"), Some("operation:G"));
        assert_eq!(
            audited(&rig, "secret.request"),
            [format!("put operation:G {name}")]
        );
        rig.station.serve_requests(NOW).unwrap();
        assert_eq!(
            rig.station
                .read_value_in(&name, Some(&Scope::operation("G").unwrap()))
                .unwrap()
                .value
                .as_str(),
            PLANTED
        );
    }

    /// A pool stored before the move existed holds its credential in the clear: a read shows it as `<redacted>`, the
    /// next write moves it, and a placeholder with nothing stored under it is refused and stored nowhere.
    #[tokio::test]
    async fn a_credential_stored_in_the_clear_is_shown_redacted_and_moved_by_its_next_write() {
        let rig = rig(true).await;
        rig.source
            .put(
                ConfigRecord::Pool,
                &ConfigScope::Global,
                "gw",
                &crate::rec(pool(PLANTED)),
            )
            .unwrap();
        let shown: serde_json::Value = reqwest::Client::new()
            .get(format!("{}/v1/user/roster/pool", rig.served.base))
            .bearer_auth(&rig.served.viewer)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(!shown.to_string().contains(PLANTED), "{shown}");
        let mut edited = shown["records"][0]["definition"].clone();
        assert_eq!(edited["account"]["a"]["settings"]["api_key"], "<redacted>");
        edited["account"]["a"]["priority"] = json!(3);
        let sent = put(&rig, &rig.served.operator, edited, None, true).await;
        assert_eq!(
            sent.status(),
            StatusCode::OK,
            "{}",
            sent.text().await.unwrap()
        );
        let name = stored_key(&rig);
        assert_eq!(requests(&rig).len(), 1);
        rig.station.serve_requests(NOW).unwrap();
        assert_eq!(
            rig.station
                .read_value_in(&name, Some(&Scope::global()))
                .unwrap()
                .value
                .as_str(),
            PLANTED,
            "the value the store held is the one the Stations now hold"
        );
        assert!(
            !visible(&rig).contains(PLANTED),
            "the store holds no plaintext now"
        );
        let stored = serde_json::to_value(&held(&rig, ConfigRecord::Pool)[0].1).unwrap();
        assert_eq!(stored["account"]["a"]["priority"], 3);
        // A placeholder with nothing stored under it is refused, not stored.
        let fresh = json!({"handler": "claude", "allow_inline_credentials": true, "account": {"a": {
            "provider": "gateway_accounts", "kind": "test-gateway",
            "settings": {"base_url": "http://127.0.0.1:1", "api_key": "<redacted>"}}}});
        let refused = reqwest::Client::new()
            .put(format!(
                "{}/v1/user/roster/pool/fresh?confirm=true",
                rig.served.base
            ))
            .bearer_auth(&rig.served.operator)
            .json(&fresh)
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            held(&rig, ConfigRecord::Pool)
                .iter()
                .all(|(key, _)| key != "fresh")
        );
    }

    async fn put_pool(
        rig: &Rig,
        token: &str,
        key: &str,
        body: serde_json::Value,
    ) -> reqwest::Response {
        reqwest::Client::new()
            .put(format!(
                "{}/v1/user/roster/pool/{key}?confirm=true",
                rig.served.base
            ))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    fn secret_names(rig: &Rig) -> Vec<String> {
        held(rig, ConfigRecord::Secret)
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    }

    fn secret(rig: &Rig, name: &str) -> ai6::StoredRecord {
        held(rig, ConfigRecord::Secret)
            .into_iter()
            .find(|(held, _)| held == name)
            .unwrap_or_else(|| panic!("no secret {name}"))
            .1
    }

    /// An account of a kind no host reports, that signs in, holding a value, is refused: it is never moved and never
    /// stored with a value in it.
    #[tokio::test]
    async fn a_sign_in_account_of_an_unreported_kind_that_holds_a_value_is_refused_and_nothing_is_stored()
     {
        let rig = rig(true).await;
        let unreported = json!({"handler": "claude", "allow_inline_credentials": true, "account": {"s": {
            "provider": "silent_accounts", "kind": "mystery", "credentials": "sign-in",
            "settings": {"api_key": PLANTED}}}});
        let refused = put(&rig, &rig.served.operator, unreported, None, true).await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let refused = refused.text().await.unwrap();
        assert!(
            refused.contains("sign-in") && refused.contains("mystery"),
            "{refused}"
        );
        assert!(!refused.contains(PLANTED));
        assert!(
            held(&rig, ConfigRecord::Pool).is_empty(),
            "nothing is stored"
        );
        assert!(requests(&rig).is_empty());
        assert!(!visible(&rig).contains(PLANTED));
    }

    #[tokio::test]
    async fn a_nested_sensitive_field_is_moved_too_and_no_literal_is_left() {
        let rig = rig(true).await;
        let nested = json!({"handler": "claude", "allow_inline_credentials": true, "account": {"d": {
            "provider": "gateway_accounts", "kind": "deep",
            "settings": {"api_key": PLANTED, "extra": {"token": LATER, "label": "x"}}}}});
        let sent = put(&rig, &rig.served.operator, nested, None, true).await;
        assert_eq!(
            sent.status(),
            StatusCode::OK,
            "{}",
            sent.text().await.unwrap()
        );
        let answer: serde_json::Value = sent.json().await.unwrap();
        let keys: Vec<&str> = answer["sealed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|sealed| sealed["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys, ["api_key", "extra.token"], "{answer}");
        let stored = serde_json::to_value(&held(&rig, ConfigRecord::Pool)[0].1).unwrap();
        assert!(
            stored["account"]["d"]["settings"]["extra"]["token"]["secret"].is_string(),
            "{stored}"
        );
        assert_eq!(stored["account"]["d"]["settings"]["extra"]["label"], "x");
        assert!(!visible(&rig).contains(PLANTED) && !visible(&rig).contains(LATER));
        assert_eq!(requests(&rig).len(), 2);
    }

    #[tokio::test]
    async fn moving_needs_both_secret_rights_and_a_pool_that_names_the_operation_of_an_operation_scope()
     {
        let only_routes = ROLES.replace("config:secret\"", "config:nothing\"");
        let rig = rig_with(&only_routes, false, true, None).await;
        let sent = put(&rig, &rig.served.operator, pool(PLANTED), None, true).await;
        assert_eq!(sent.status(), StatusCode::FORBIDDEN);
        let refused = sent.text().await.unwrap();
        assert!(
            refused.contains("config:secret ") || refused.contains("config:secret:"),
            "{refused}"
        );
        assert!(held(&rig, ConfigRecord::Pool).is_empty() && requests(&rig).is_empty());
        // An Operation's scope is read by that Operation's Runs: the pool must name it by ID.
        let rig = rig_with(ROLES, false, true, None).await;
        rig.station
            .put_scope_key(
                &Scope::operation("G").unwrap(),
                &[Recipient::named("a")],
                NOW,
            )
            .unwrap();
        let mut elsewhere = pool(PLANTED);
        elsewhere["credential_scope"] = json!("operation:G");
        let sent = put(&rig, &rig.served.operator, elsewhere.clone(), None, true).await;
        assert_eq!(sent.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(sent.text().await.unwrap().contains("operations"));
        elsewhere["operations"] = json!(["G*"]);
        let sent = put(&rig, &rig.served.operator, elsewhere, None, true).await;
        assert_eq!(
            sent.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "a glob is no ID"
        );
        assert!(held(&rig, ConfigRecord::Pool).is_empty() && requests(&rig).is_empty());
    }

    #[tokio::test]
    async fn the_answer_tells_a_moved_secret_that_lists_no_operation() {
        let rig = rig(true).await;
        let sent = put(&rig, &rig.served.operator, pool(PLANTED), None, true).await;
        let answer: serde_json::Value = sent.json().await.unwrap();
        assert!(
            answer["changes"]
                .to_string()
                .contains("lists no `operations`"),
            "{answer}"
        );
        let mut named = pool(PLANTED);
        named["operations"] = json!(["G"]);
        let sent = put_pool(&rig, &rig.served.operator, "named", named).await;
        let answer: serde_json::Value = sent.json().await.unwrap();
        assert!(
            !answer["changes"]
                .to_string()
                .contains("lists no `operations`"),
            "{answer}"
        );
    }

    /// Two quick writes: each value is put, the first is retired and its removal asked only once both puts are done.
    #[tokio::test]
    async fn two_quick_writes_leave_one_sealed_value_and_no_orphan_once_the_sweep_has_run() {
        let rig = signed_rig().await;
        let first_write = put(&rig, &rig.served.operator, pool(PLANTED), None, true).await;
        assert_eq!(
            first_write.status(),
            StatusCode::OK,
            "{}",
            first_write.text().await.unwrap()
        );
        let first = stored_key(&rig);
        let second_write = put(&rig, &rig.served.operator, pool(LATER), None, true).await;
        assert_eq!(
            second_write.status(),
            StatusCode::OK,
            "{}",
            second_write.text().await.unwrap()
        );
        let second = stored_key(&rig);
        // Both puts are still waiting: nothing may be asked of a value that is not there (a remove against
        // `value:none`), so the sweep only notes the retirement.
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert!(report.removed.is_empty(), "{report:?}");
        assert!(
            report.waiting.iter().any(|line| line.contains(&first)),
            "{report:?}"
        );
        assert!(
            !audited(&rig, "secret.request")
                .iter()
                .any(|ask| ask.starts_with("remove ")),
            "{:?}",
            audited(&rig, "secret.request")
        );
        assert_eq!(rig.serve().len(), 2, "both puts are done");
        assert_eq!(values(&rig).len(), 2);
        // Now the replacement is stored: the sweep asks the old value removed, and a second sweep finishes it.
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert!(report.removed.is_empty(), "{report:?}");
        assert!(audited(&rig, "secret.request").contains(&format!("remove global {first}")));
        assert_eq!(rig.serve().len(), 1, "the removal is done");
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert_eq!(report.removed, std::slice::from_ref(&first), "{report:?}");
        assert_eq!(
            secret_names(&rig),
            std::slice::from_ref(&second),
            "one record is left"
        );
        assert_eq!(
            values(&rig),
            std::slice::from_ref(&second),
            "one sealed value, no orphan"
        );
        // The sweep is idempotent.
        let again = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert_eq!(again, SweepReport::default());
        assert!(!visible(&rig).contains(PLANTED) && !visible(&rig).contains(LATER));
    }

    /// A replacement that is not stored leaves the old value as it was.
    #[tokio::test]
    async fn a_new_put_that_is_not_done_leaves_the_old_value_usable() {
        let rig = signed_rig().await;
        put(&rig, &rig.served.operator, pool(PLANTED), None, true).await;
        let first = stored_key(&rig);
        assert_eq!(rig.serve().len(), 1);
        put(&rig, &rig.served.operator, pool(LATER), None, true).await;
        // The new put waits (no Station has taken it up). Sweeps come and go.
        for _ in 0..3 {
            let report = rig.gateway.sweep_moved_credentials().await.unwrap();
            assert!(report.removed.is_empty(), "{report:?}");
        }
        assert!(
            !audited(&rig, "secret.request")
                .iter()
                .any(|ask| ask.starts_with("remove ")),
            "no removal is asked while the replacement is not stored"
        );
        assert_eq!(values(&rig), std::slice::from_ref(&first));
        let value = rig
            .station
            .read_value_in(&first, Some(&Scope::global()))
            .unwrap();
        assert_eq!(
            value.value.as_str(),
            PLANTED,
            "the old value is still readable"
        );
        assert!(retired(&secret(&rig, &first)), "it is retired, and kept");
    }

    /// Removing a pool retires the secrets made for it; the sweep removes them once their puts are done, and says
    /// what it found of a marked secret whose pool is gone.
    #[tokio::test]
    async fn removing_a_pool_retires_its_moved_secrets_and_the_sweep_finishes_them() {
        let rig = signed_rig().await;
        put(&rig, &rig.served.operator, pool(PLANTED), None, true).await;
        let name = stored_key(&rig);
        rig.serve();
        let removed = reqwest::Client::new()
            .delete(format!("{}/v1/user/roster/pool/gw", rig.served.base))
            .bearer_auth(&rig.served.operator)
            .send()
            .await
            .unwrap();
        assert_eq!(
            removed.status(),
            StatusCode::OK,
            "{}",
            removed.text().await.unwrap()
        );
        assert!(
            retired(&secret(&rig, &name)),
            "removal retires the secrets of the pool"
        );
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert!(report.removed.is_empty(), "{report:?}");
        assert!(audited(&rig, "secret.request").contains(&format!("remove global {name}")));
        rig.serve();
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert_eq!(report.removed, std::slice::from_ref(&name), "{report:?}");
        assert!(secret_names(&rig).is_empty() && values(&rig).is_empty());
        // A marked secret whose pool is gone, found by the sweep itself, is retired and reported.
        let orphan = "pool.gone.a.api_key.0badc0de";
        rig.source
            .put(
                ConfigRecord::Secret,
                &ConfigScope::Global,
                orphan,
                &ai6::directorates::q::inline_seal::secret_record(
                    orphan,
                    "global",
                    &[],
                    "pool:global/gone/a/api_key",
                    "0123456789abcdef",
                ),
            )
            .unwrap();
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert_eq!(report.retired, [orphan.to_owned()], "{report:?}");
        assert!(
            report.orphans.iter().any(|line| line.contains("gone")),
            "{report:?}"
        );
    }

    /// A key a Station sealed and recorded itself has no request of the gateway's: a key it replaced goes, and it
    /// goes with its pool.
    #[tokio::test]
    async fn a_marked_secret_with_no_put_request_replaces_another_and_goes_with_its_pool() {
        let rig = signed_rig().await;
        put(&rig, &rig.served.operator, pool(PLANTED), None, true).await;
        let first = stored_key(&rig);
        put(&rig, &rig.served.operator, pool(LATER), None, true).await;
        let second = stored_key(&rig);
        rig.serve();
        let mut record = secret(&rig, &second);
        assert!(record.remove("put_request").is_some());
        rig.source
            .put(ConfigRecord::Secret, &ConfigScope::Global, &second, &record)
            .unwrap();
        rig.gateway.sweep_moved_credentials().await.unwrap();
        rig.serve();
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert_eq!(report.removed, [first], "{report:?}");
        assert_eq!(values(&rig), std::slice::from_ref(&second));

        let removed = reqwest::Client::new()
            .delete(format!("{}/v1/user/roster/pool/gw", rig.served.base))
            .bearer_auth(&rig.served.operator)
            .send()
            .await
            .unwrap();
        assert_eq!(removed.status(), StatusCode::OK);
        rig.gateway.sweep_moved_credentials().await.unwrap();
        rig.serve();
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert_eq!(report.removed, [second], "{report:?}");
        assert!(secret_names(&rig).is_empty() && values(&rig).is_empty());
    }

    /// A name made for one pool is never claimed by another, though their prefixes are the same, and a person with
    /// only pool rights cannot get another pool's secret retired by naming it.
    #[tokio::test]
    async fn a_pool_retires_only_the_secrets_marked_for_it() {
        let rig = rig(true).await;
        // A secret a person made by hand is never retired by a pool, whatever its name looks like.
        let by_hand = SecretPlace::of_account("global", "um", "a", "api_key").sealed_name();
        rig.source
            .put(
                ConfigRecord::Secret,
                &ConfigScope::Global,
                &by_hand,
                &crate::rec(json!({"provider": "registry", "key": by_hand, "scope": "global"})),
            )
            .unwrap();
        let names = json!({"handler": "claude", "account": {"a": {
            "provider": "gateway_accounts", "kind": "test-gateway", "settings": {"api_key": {"secret": by_hand}}}}});
        let sent = put_pool(&rig, &rig.served.operator, "um", names).await;
        assert_eq!(
            sent.status(),
            StatusCode::OK,
            "{}",
            sent.text().await.unwrap()
        );
        let dropped =
            json!({"handler": "claude", "account": {"a": {"kind": "claude-oauth-token"}}});
        let sent = put_pool(&rig, &rig.served.operator, "um", dropped).await;
        assert_eq!(
            sent.status(),
            StatusCode::OK,
            "{}",
            sent.text().await.unwrap()
        );
        assert!(
            !retired(&secret(&rig, &by_hand)),
            "no mark, so not theirs to retire"
        );
        // Pool `a.b` account `c` and pool `a` account `b.c` give names with one stem.
        let dotted_pool = json!({"handler": "claude", "allow_inline_credentials": true, "account": {"c": {
            "provider": "gateway_accounts", "kind": "test-gateway", "settings": {"api_key": PLANTED}}}});
        let dotted_account = json!({"handler": "claude", "allow_inline_credentials": true, "account": {"b.c": {
            "provider": "gateway_accounts", "kind": "test-gateway", "settings": {"api_key": LATER}}}});
        for (key, body) in [("a.b", dotted_pool), ("a", dotted_account)] {
            let sent = put_pool(&rig, &rig.served.operator, key, body).await;
            assert_eq!(
                sent.status(),
                StatusCode::OK,
                "{}",
                sent.text().await.unwrap()
            );
        }
        let names = secret_names(&rig);
        assert_eq!(
            names.iter().filter(|name| **name != by_hand).count(),
            2,
            "{names:?}"
        );
        // Pool `a` drops its credential: only its own secret is retired.
        let plain = json!({"handler": "claude", "account": {"b.c": {
            "provider": "gateway_accounts", "kind": "test-gateway", "settings": {"api_key": {"secret": "team"}}}}});
        let sent = put_pool(&rig, &rig.served.operator, "a", plain).await;
        assert_eq!(
            sent.status(),
            StatusCode::OK,
            "{}",
            sent.text().await.unwrap()
        );
        let live: Vec<String> = held(&rig, ConfigRecord::Secret)
            .into_iter()
            .filter(|(name, record)| !retired(record) && *name != by_hand)
            .map(|(name, _)| name)
            .collect();
        assert_eq!(live.len(), 1, "{live:?}");
        assert_eq!(
            secret(&rig, &live[0]).get_str("moved_from"),
            Some("pool:global/a.b/c/api_key")
        );
        // Someone with only pool rights names pool `a.b`'s secret from a pool of their own, then drops it.
        let theirs = json!({"handler": "claude", "account": {"c": {
            "provider": "gateway_accounts", "kind": "test-gateway", "settings": {"api_key": {"secret": live[0]}}}}});
        for body in [
            theirs,
            json!({"handler": "claude", "account": {"c": {"kind": "claude-oauth-token"}}}),
        ] {
            let sent = put_pool(&rig, &rig.served.viewer, "evil", body).await;
            assert_eq!(
                sent.status(),
                StatusCode::OK,
                "{}",
                sent.text().await.unwrap()
            );
        }
        assert!(
            !retired(&secret(&rig, &live[0])),
            "it is not theirs to retire"
        );
        // Names of 48 bytes and more are cut, and still retired by their own pool.
        let (long_pool, long_account) = ("p".repeat(30), "a".repeat(30));
        let long = json!({"handler": "claude", "allow_inline_credentials": true, "account": {long_account.clone(): {
            "provider": "gateway_accounts", "kind": "test-gateway", "settings": {"api_key": PLANTED}}}});
        let sent = put_pool(&rig, &rig.served.operator, &long_pool, long).await;
        assert_eq!(
            sent.status(),
            StatusCode::OK,
            "{}",
            sent.text().await.unwrap()
        );
        let cut = secret_names(&rig)
            .into_iter()
            .find(|name| name.starts_with("pool.pppp"))
            .unwrap();
        assert!(cut.len() <= 64, "{cut}");
        let gone =
            json!({"handler": "claude", "account": {long_account: {"kind": "claude-oauth-token"}}});
        put_pool(&rig, &rig.served.operator, &long_pool, gone).await;
        assert!(retired(&secret(&rig, &cut)));
    }

    /// A writer that read a pool and finds another has changed it stores neither the pool nor its secrets, with or
    /// without `If-Match`: the change holds only while the pool is what was read.
    #[tokio::test]
    async fn a_conditional_move_stores_nothing_when_the_pool_changed_after_it_was_read() {
        let rig = rig(true).await;
        let global = ConfigScope::Global;
        let read = crate::rec(pool(PLANTED));
        rig.source
            .put(ConfigRecord::Pool, &global, "gw", &read)
            .unwrap();
        // Another gateway changes it.
        let other = crate::rec(pool(LATER));
        rig.source
            .put(ConfigRecord::Pool, &global, "gw", &other)
            .unwrap();
        let secrets = vec![(
            "pool.gw.a.api_key.0badc0de".to_owned(),
            ai6::directorates::q::inline_seal::secret_record(
                "pool.gw.a.api_key.0badc0de",
                "global",
                &[],
                "pool:gw/a/api_key",
                "r",
            ),
        )];
        // The secret's record is there, retired, before its value is asked: that is what the move holds to.
        rig.source
            .put(
                ConfigRecord::Secret,
                &global,
                &secrets[0].0,
                &secrets[0].1.clone().with("retired", true),
            )
            .unwrap();
        let mut moved = crate::rec(pool(PLANTED));
        ai6::directorates::q::inline_seal::rewrite(
            &mut moved,
            &["account", "a", "settings", "api_key"].map(str::to_owned),
            "pool.gw.a.api_key.0badc0de",
        );
        let stored = crate::roster::store_moved(
            rig.source.as_ref(),
            (ConfigRecord::Pool, &global, "gw"),
            None,
            Some(&read),
            (&moved, &secrets),
            (Vec::new(), &[]),
        )
        .unwrap();
        assert!(stored.is_err(), "the pool is not what the writer read");
        assert!(
            held(&rig, ConfigRecord::Secret)
                .iter()
                .all(|(_, record)| retired(record)),
            "no secret goes live"
        );
        assert_eq!(
            held(&rig, ConfigRecord::Pool)[0].1,
            other,
            "and the pool is the other writer's"
        );
        // Read afresh, it stores both together.
        let stored = crate::roster::store_moved(
            rig.source.as_ref(),
            (ConfigRecord::Pool, &global, "gw"),
            None,
            Some(&other),
            (&moved, &secrets),
            (Vec::new(), &[]),
        )
        .unwrap();
        assert!(stored.is_ok());
        assert_eq!(secret_names(&rig).len(), 1);
        assert!(!retired(&secret(&rig, &secrets[0].0)), "it is live now");
    }

    async fn write_at(
        rig: &Rig,
        token: &str,
        (kind, key, query): (&str, &str, &str),
        body: serde_json::Value,
    ) -> reqwest::Response {
        reqwest::Client::new()
            .put(format!(
                "{}/v1/user/roster/{kind}/{key}?confirm=true{query}",
                rig.served.base
            ))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    fn plain_pool(secret: &str) -> serde_json::Value {
        json!({"handler": "claude", "account": {"a": {
            "provider": "gateway_accounts", "kind": "test-gateway",
            "settings": {"api_key": {"secret": secret}}}}})
    }

    /// The credential of an account of a kind no Station reports may sit nested in a table, in a list or as a number, and
    /// the account may sign in: none of it is stored.
    #[tokio::test]
    async fn an_unreported_kinds_credential_nested_in_a_list_or_a_number_is_never_stored() {
        let rig = rig(true).await;
        for settings in [
            json!({"by_standard": {"anthropic-api": {"api_key": PLANTED}}}),
            json!({"token": [PLANTED]}),
            json!({"token": 4_242_424_242_u64}),
        ] {
            for credentials in ["secret", "sign-in"] {
                let body = json!({"handler": "claude", "allow_inline_credentials": true, "account": {"s": {
                    "provider": "silent_accounts", "kind": "mystery",
                    "credentials": credentials, "settings": settings}}});
                let sent = put(&rig, &rig.served.operator, body, None, true).await;
                assert_eq!(
                    sent.status(),
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "{credentials} {settings}"
                );
                let refused = sent.text().await.unwrap();
                assert!(refused.contains("mystery"), "{refused}");
                assert!(!refused.contains(PLANTED));
                assert!(
                    held(&rig, ConfigRecord::Pool).is_empty(),
                    "{credentials} {settings}"
                );
            }
        }
        assert!(requests(&rig).is_empty() && !visible(&rig).contains(PLANTED));
    }

    /// A person with only `config:secret` cannot write the gateway's marks, so they cannot point the sweep at a value:
    /// not at another scope, and not at the scope the secret is in.
    #[tokio::test]
    async fn a_person_cannot_write_the_gateways_marks_into_a_secret_record() {
        let rig = signed_rig().await;
        put(&rig, &rig.served.operator, pool(PLANTED), None, true).await;
        let name = stored_key(&rig);
        rig.serve();
        let live = secret(&rig, &name);
        let mark = live.get_str("moved_from").unwrap().to_owned();
        let forged = json!({"provider": "registry", "key": name, "scope": "global",
            "moved_from": mark, "put_request": "0123456789abcdef", "retired": true});
        // At another scope, where the record is new: the global value is not theirs to retire.
        let sent = write_at(
            &rig,
            &rig.served.viewer,
            ("secrets", &name, "&station=s1"),
            forged.clone(),
        )
        .await;
        assert_eq!(
            sent.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{}",
            sent.text().await.unwrap()
        );
        // Over the real record.
        let sent = write_at(&rig, &rig.served.viewer, ("secrets", &name, ""), forged).await;
        assert_eq!(sent.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(!retired(&secret(&rig, &name)));
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert!(
            report.removed.is_empty() && report.retired.is_empty(),
            "{report:?}"
        );
        assert_eq!(
            values(&rig),
            std::slice::from_ref(&name),
            "the value is still there"
        );
        // Their own fields of the record are theirs: it is stored, marks as they were.
        let mut edited = serde_json::to_value(secret(&rig, &name)).unwrap();
        edited["env"] = json!("MOVED_KEY");
        let sent = write_at(&rig, &rig.served.viewer, ("secrets", &name, ""), edited).await;
        assert_eq!(
            sent.status(),
            StatusCode::OK,
            "{}",
            sent.text().await.unwrap()
        );
        assert_eq!(
            secret(&rig, &name).get_str("moved_from"),
            Some(mark.as_str())
        );
    }

    /// A pool of one Station that still names a secret keeps it, though the global pool no longer does.
    #[tokio::test]
    async fn a_secret_a_pool_of_another_scope_still_names_is_not_retired() {
        let rig = rig(true).await;
        put(&rig, &rig.served.operator, pool(PLANTED), None, true).await;
        let name = stored_key(&rig);
        let sent = write_at(
            &rig,
            &rig.served.operator,
            ("pool", "gw", "&station=s1"),
            plain_pool(&name),
        )
        .await;
        assert_eq!(
            sent.status(),
            StatusCode::OK,
            "{}",
            sent.text().await.unwrap()
        );
        let sent = put(&rig, &rig.served.operator, plain_pool("team"), None, true).await;
        assert_eq!(
            sent.status(),
            StatusCode::OK,
            "{}",
            sent.text().await.unwrap()
        );
        assert!(
            !retired(&secret(&rig, &name)),
            "the Station's pool still names it"
        );
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert!(report.retired.is_empty(), "{report:?}");
        // The override goes: nothing names it, and the sweep retires it.
        let removed = reqwest::Client::new()
            .delete(format!(
                "{}/v1/user/roster/pool/gw?station=s1",
                rig.served.base
            ))
            .bearer_auth(&rig.served.operator)
            .send()
            .await
            .unwrap();
        assert_eq!(
            removed.status(),
            StatusCode::OK,
            "{}",
            removed.text().await.unwrap()
        );
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert_eq!(report.retired, std::slice::from_ref(&name), "{report:?}");
    }

    /// W1 decided on the pool it wrote and runs late, after W2 stored another: it retires nothing that is named now.
    #[tokio::test]
    async fn a_late_retirement_decided_on_a_stale_pool_retires_nothing_that_is_named() {
        let rig = signed_rig().await;
        put(&rig, &rig.served.operator, pool(PLANTED), None, true).await;
        let stale = held(&rig, ConfigRecord::Pool)[0].1.clone();
        put(&rig, &rig.served.operator, pool(LATER), None, true).await;
        let live = stored_key(&rig);
        let global = ConfigScope::Global;
        let source: Arc<dyn ConfigProvider> = rig.source.clone();
        // W1's retirement runs now, deciding on what it read then.
        let record = secret(&rig, &live);
        assert!(
            !super::retire(
                source.as_ref(),
                &global,
                (&live, &record),
                ((ConfigRecord::Pool, "gw"), Some(&stale))
            )
            .unwrap(),
            "the pool is not what it was read as, so it retires nothing"
        );
        super::after_write(&source, &global, (ConfigRecord::Pool, "gw")).await;
        assert!(
            !retired(&secret(&rig, &live)),
            "what a pool names is not retired"
        );
    }

    /// A value the sweep finds that no record accounts for, written longer ago than a request lives, is asked removed;
    /// a recent one, and one a pool names, are left.
    #[tokio::test]
    async fn the_sweep_removes_a_moved_value_that_has_no_record_once_it_is_old_enough() {
        let rig = signed_rig().await;
        let now = real();
        let global = Scope::global();
        let (old, recent, named) = (
            "pool.gw.a.api_key.0badc0d1",
            "pool.gw.a.api_key.0badc0d2",
            "pool.gw.a.api_key.0badc0d3",
        );
        for (name, at) in [
            (old, now - 100_000.0),
            (recent, now),
            (named, now - 100_000.0),
        ] {
            rig.station
                .write_value(
                    name,
                    &global,
                    "v",
                    ai6::directorates::registry::sealed::SealedExpect::Any,
                    at,
                )
                .unwrap();
        }
        let sent = put_pool(&rig, &rig.served.operator, "holder", plain_pool(named)).await;
        assert_eq!(
            sent.status(),
            StatusCode::OK,
            "{}",
            sent.text().await.unwrap()
        );
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert!(
            report.orphans.iter().any(|line| line.contains(old)),
            "{report:?}"
        );
        assert!(
            !report
                .orphans
                .iter()
                .any(|line| line.contains(recent) || line.contains(named))
        );
        rig.serve();
        let mut left = values(&rig);
        left.sort();
        assert_eq!(left, [recent, named], "only the old one is gone");
    }

    /// A removal that keeps failing is asked a set number of times, then reported and left.
    #[tokio::test]
    async fn a_removal_that_keeps_failing_is_given_up_after_the_set_number_of_attempts() {
        let mut limits = ai6::UnexLimits::default();
        limits.moved_credentials.remove_attempts = ai6::Limit::at(2);
        limits.moved_credentials.sweep_every = ai6::bounds::Seconds::new(0);
        let rig = rig_with(ROLES, true, true, Some(limits)).await;
        let name = "pool.gw.a.api_key.0badc0de";
        rig.station
            .write_value(
                name,
                &Scope::global(),
                "v",
                ai6::directorates::registry::sealed::SealedExpect::Any,
                real(),
            )
            .unwrap();
        // Its scope has no key, so no Station can be asked to remove it.
        let stuck = ai6::directorates::q::inline_seal::secret_record(
            name,
            "operation:zzz",
            &[],
            "pool:global/gw/a/api_key",
            "0123456789abcdef",
        )
        .with("retired", true);
        rig.source
            .put(ConfigRecord::Secret, &ConfigScope::Global, name, &stuck)
            .unwrap();
        for attempt in 1..=2_u64 {
            let report = rig.gateway.sweep_moved_credentials().await.unwrap();
            assert!(
                report
                    .waiting
                    .iter()
                    .any(|line| line.contains("cannot be asked")),
                "{report:?}"
            );
            assert_eq!(
                secret(&rig, name)
                    .get("remove_attempts")
                    .and_then(|value| u64::try_from(value).ok()),
                Some(attempt)
            );
        }
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert!(
            report
                .waiting
                .iter()
                .any(|line| line.contains("not asked again")),
            "{report:?}"
        );
        assert!(report.removed.is_empty());
        assert_eq!(values(&rig), [name]);
    }

    /// A write held for `confirm` asks nothing of a Station.
    #[tokio::test]
    async fn an_apply_held_for_confirmation_asks_nothing() {
        let rig = rig(true).await;
        let unex = json!({"secret_fields": ["bind_password"],
            "directory_config": {"url": "ldaps://dc", "bind_password": LATER}});
        let apply = |confirm: bool| {
            let rig = &rig;
            let unex = unex.clone();
            async move {
                reqwest::Client::new()
                    .post(format!("{}/v1/user/resources/apply", rig.served.base))
                    .bearer_auth(&rig.served.operator)
                    .json(&json!({"confirm": confirm, "records": [
                        {"kind": "pool", "key": "gw", "definition": pool(PLANTED)},
                        {"kind": "unex", "key": "settings", "definition": unex}]}))
                    .send()
                    .await
                    .unwrap()
            }
        };
        let held_back: serde_json::Value = apply(false).await.json().await.unwrap();
        assert_eq!(held_back["applied"], false, "{held_back}");
        assert!(requests(&rig).is_empty(), "nothing was asked");
        assert!(
            audited(&rig, "secret.request").is_empty(),
            "no request was made, not even one taken back"
        );
        assert!(held(&rig, ConfigRecord::Pool).is_empty() && secret_names(&rig).is_empty());
        let done: serde_json::Value = apply(true).await.json().await.unwrap();
        assert_eq!(done["applied"], true, "{done}");
        assert_eq!(requests(&rig).len(), 1);
    }

    /// A `put_request` that is the answered put of another value is no proof this value was put.
    #[tokio::test]
    async fn a_put_request_that_is_not_a_put_of_this_value_does_not_let_the_sweep_remove_it() {
        let rig = signed_rig().await;
        put(&rig, &rig.served.operator, pool(PLANTED), None, true).await;
        let live = stored_key(&rig);
        let real_put = secret(&rig, &live)
            .get_str("put_request")
            .unwrap()
            .to_owned();
        rig.serve();
        // A retired secret of the same setting, whose put_request names the answered put of the live one.
        let other = "pool.gw.a.api_key.0badc0e1";
        rig.station
            .write_value(
                other,
                &Scope::global(),
                "v",
                ai6::directorates::registry::sealed::SealedExpect::Any,
                real(),
            )
            .unwrap();
        let live_record = secret(&rig, &live);
        let forged = ai6::directorates::q::inline_seal::secret_record(
            other,
            "global",
            &[],
            live_record.get_str("moved_from").unwrap(),
            &real_put,
        )
        .with("retired", true);
        rig.source
            .put(ConfigRecord::Secret, &ConfigScope::Global, other, &forged)
            .unwrap();
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert!(
            report
                .waiting
                .iter()
                .any(|line| line.contains("not a put of this value")),
            "{report:?}"
        );
        assert!(
            !audited(&rig, "secret.request")
                .iter()
                .any(|ask| ask.starts_with("remove ")),
            "nothing was asked removed"
        );
        assert!(values(&rig).contains(&other.to_owned()));
    }

    /// Another writer applies the same change between this apply reading what it changes and storing it: the store
    /// step is not asked again, so the pool is not stored with its credential in it.
    #[tokio::test]
    async fn a_policy_change_applied_by_another_writer_in_between_still_stores_no_plaintext() {
        let rig = rig(true).await;
        let unex = json!({"secret_fields": ["bind_password"],
            "directory_config": {"url": "ldaps://dc", "bind_password": LATER}});
        let rival = crate::rec(unex.clone());
        *crate::roster::tests_between().lock().unwrap() = Some(Arc::new(
            move |source: &dyn ConfigProvider, keys: &[String]| {
                if keys.iter().any(|key| key == "racy") {
                    source
                        .put(ConfigRecord::Unex, &ConfigScope::Global, "settings", &rival)
                        .unwrap();
                }
            },
        ));
        let sent = reqwest::Client::new()
            .post(format!("{}/v1/user/resources/apply", rig.served.base))
            .bearer_auth(&rig.served.operator)
            .json(&json!({"confirm": false, "records": [
                {"kind": "pool", "key": "racy", "definition": pool(PLANTED)},
                {"kind": "unex", "key": "settings", "definition": unex}]}))
            .send()
            .await
            .unwrap();
        *crate::roster::tests_between().lock().unwrap() = None;
        let status = sent.status();
        let body = sent.text().await.unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        let answer: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            answer["applied"], false,
            "held, as it was when it was read: {answer}"
        );
        assert!(
            held(&rig, ConfigRecord::Pool).is_empty(),
            "the pool is not stored: {:?}",
            held(&rig, ConfigRecord::Pool)
        );
        assert!(!visible(&rig).contains(PLANTED) && requests(&rig).is_empty());
    }

    fn vault(unlock: impl Into<serde_json::Value>) -> serde_json::Value {
        json!({"provider": "vault", "server": "https://vault.example", "unlock": unlock.into()})
    }

    async fn put_vault(
        rig: &Rig,
        token: &str,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let sent = write_at(rig, token, ("secret_provider", "v", ""), body).await;
        let status = sent.status();
        let text = sent.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(json!(text)))
    }

    fn stored_vault(rig: &Rig) -> serde_json::Value {
        serde_json::to_value(&held(rig, ConfigRecord::SecretProvider)[0].1).unwrap()
    }

    /// The secret a setting of the stored provider names.
    fn named_at(rig: &Rig, setting: &str) -> String {
        stored_vault(rig).pointer(setting).unwrap()["secret"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[tokio::test]
    async fn a_credential_typed_into_a_secret_provider_is_sealed_and_no_version_of_it_holds_one() {
        let rig = rig(true).await;
        // A record from before, with a credential in it that neither its name nor its shape gives away, and one more
        // version of it.
        let earlier = "open planted sesame";
        for server in ["https://a.example", "https://vault.example"] {
            let mut before = vault(earlier);
            before["server"] = json!(server);
            rig.source
                .put(
                    ConfigRecord::SecretProvider,
                    &ConfigScope::Global,
                    "v",
                    &crate::rec(before),
                )
                .unwrap();
        }
        let kept = || {
            let versions = rig
                .source
                .versions(ConfigRecord::SecretProvider, &ConfigScope::Global, "v")
                .unwrap();
            let texts: Vec<String> = versions.iter().map(|kept| kept.definition.text()).collect();
            texts.join("\n")
        };
        assert!(kept().contains(earlier), "the name `unlock` says nothing");
        // Until it is saved, the record's page says which setting holds one, and what saving does.
        let page = async || -> serde_json::Value {
            let url = format!("{}/v1/user/roster/secret_provider", rig.served.base);
            let read = reqwest::Client::new().get(url);
            let read = read.bearer_auth(&rig.served.operator).send().await.unwrap();
            assert_eq!(read.status(), StatusCode::OK);
            read.json().await.unwrap()
        };
        let shown = page().await;
        let said = shown["records"][0]["settings_differ"].as_array().unwrap();
        assert_eq!(said.len(), 1, "{shown}");
        let line = said[0].as_str().unwrap();
        assert!(line.contains("secret_provider.v.unlock"), "{line}");
        assert!(
            line.contains("moves the text into a sealed secret"),
            "{line}"
        );
        assert!(!shown.to_string().contains(earlier), "{shown}");
        let mut typed = vault(LATER);
        typed["login"] = json!({"user": "u", "pin": "sk-planted-pin-77"});
        let (status, answer) = put_vault(&rig, &rig.served.operator, typed).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let (unlock, pin) = (named_at(&rig, "/unlock"), named_at(&rig, "/login/pin"));
        assert!(unlock.starts_with("secret_provider.v.unlock."), "{unlock}");
        assert!(pin.starts_with("secret_provider.v.login.pin."), "{pin}");
        let sealed = answer["sealed"].as_array().unwrap();
        assert_eq!(sealed.len(), 2, "{answer}");
        for (found, key, secret) in [
            (&sealed[0], "login.pin", &pin),
            (&sealed[1], "unlock", &unlock),
        ] {
            assert_eq!(found["record"], "secret_provider/v", "{answer}");
            assert_eq!(found["key"], key);
            assert_eq!(found["secret"], json!(secret));
            assert!(found.get("account").is_none(), "{answer}");
        }
        let marked = secret(&rig, &unlock);
        assert_eq!(
            marked.get_str("moved_from"),
            Some("secret_provider:global/v/unlock")
        );
        assert_eq!(marked.get_str("scope"), Some("global"));
        // The Station that serves the request holds the value; nothing else does, the older versions neither.
        rig.serve();
        let read = rig
            .station
            .read_value_in(&unlock, Some(&Scope::global()))
            .unwrap();
        assert_eq!(read.value.as_str(), LATER);
        let seen = format!(
            "{answer} {} {} {}",
            visible(&rig),
            stored_vault(&rig),
            kept()
        );
        for value in [earlier, LATER, "sk-planted-pin-77"] {
            assert!(!seen.contains(value), "{seen}");
        }
        let shown = page().await;
        assert!(
            shown["records"][0].get("settings_differ").is_none(),
            "{shown}"
        );
        assert!(
            kept().contains("https://a.example"),
            "the rest of a version stays"
        );
        // Read and written back it stays as it is, and asks nothing more.
        let asked = requests(&rig).len();
        let (status, answer) = put_vault(&rig, &rig.served.operator, stored_vault(&rig)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(named_at(&rig, "/unlock"), unlock);
        assert_eq!(requests(&rig).len(), asked);
    }

    /// A provider of Guácara's kind is described by another kind than AI6's own: its marks count all the same.
    #[tokio::test]
    async fn a_credential_of_a_guacara_provider_is_hidden_when_read_and_sealed_when_saved() {
        let rig = rig(true).await;
        let record = |phrase: &str| json!({"provider": "sealed-file", "path": "/srv/team.vault", "phrase": phrase});
        // One stored before, which neither its name nor its shape gives away.
        let earlier = "open planted sesame";
        rig.source
            .put(
                ConfigRecord::SecretProvider,
                &ConfigScope::Global,
                "v",
                &crate::rec(record(earlier)),
            )
            .unwrap();
        let read = reqwest::Client::new()
            .get(format!(
                "{}/v1/user/roster/secret_provider",
                rig.served.base
            ))
            .bearer_auth(&rig.served.operator)
            .send()
            .await
            .unwrap();
        assert_eq!(read.status(), StatusCode::OK);
        let shown = read.text().await.unwrap();
        assert!(shown.contains("<redacted>"), "{shown}");
        assert!(shown.contains("/srv/team.vault"), "{shown}");
        assert!(!shown.contains(earlier), "{shown}");

        let (status, answer) = put_vault(&rig, &rig.served.operator, record(LATER)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let name = named_at(&rig, "/phrase");
        assert!(name.starts_with("secret_provider.v.phrase."), "{name}");
        rig.serve();
        let read = rig
            .station
            .read_value_in(&name, Some(&Scope::global()))
            .unwrap();
        assert_eq!(read.value.as_str(), LATER);
        let seen = format!("{answer} {} {}", visible(&rig), stored_vault(&rig));
        for value in [earlier, LATER] {
            assert!(!seen.contains(value), "{seen}");
        }
    }

    #[tokio::test]
    async fn a_secret_provider_s_credential_is_stored_by_nobody_without_a_station_or_the_right() {
        for (keyed, viewer, status, says) in [
            (false, false, StatusCode::UNPROCESSABLE_ENTITY, "no key"),
            (true, true, StatusCode::FORBIDDEN, "config:secrets"),
        ] {
            let rig = rig(keyed).await;
            let person = if viewer {
                &rig.served.viewer
            } else {
                &rig.served.operator
            };
            let (answered, refused) = put_vault(&rig, person, vault(PLANTED)).await;
            assert_eq!(answered, status, "{refused}");
            let refused = refused.to_string();
            assert!(refused.contains(says), "{refused}");
            assert!(!refused.contains(PLANTED), "{refused}");
            assert!(held(&rig, ConfigRecord::SecretProvider).is_empty());
            assert!(held(&rig, ConfigRecord::Secret).is_empty() && requests(&rig).is_empty());
            // With a reference in its place, or no credential, no Station and no right to a value is needed.
            for unlock in [json!({"secret": "team"}), json!(null)] {
                let mut sent = vault(unlock);
                if sent["unlock"].is_null() {
                    sent.as_object_mut().unwrap().remove("unlock");
                }
                let (answered, answer) = put_vault(&rig, person, sent).await;
                assert_eq!(answered, StatusCode::OK, "{answer}");
            }
        }
    }

    #[tokio::test]
    async fn an_applied_secret_provider_is_sealed_too_and_a_dry_run_says_what_would_be() {
        let rig = rig(true).await;
        let apply = async |dry_run: bool| {
            let sent = reqwest::Client::new()
                .post(format!("{}/v1/user/resources/apply", rig.served.base))
                .bearer_auth(&rig.served.operator)
                .json(&json!({"dry_run": dry_run, "confirm": true, "records": [
                    {"kind": "secret_provider", "key": "v", "definition": vault(PLANTED)},
                    {"kind": "pool", "key": "gw", "definition": pool(LATER)}]}))
                .send()
                .await
                .unwrap();
            assert_eq!(sent.status(), StatusCode::OK);
            sent.text().await.unwrap()
        };
        let dry = apply(true).await;
        for would in ["secret_provider.v.unlock", "pool.gw.account.a.api_key"] {
            assert!(
                dry.contains(&format!("{would} would be sealed under scope global")),
                "{dry}"
            );
        }
        assert!(requests(&rig).is_empty() && held(&rig, ConfigRecord::Secret).is_empty());
        let done = apply(false).await;
        assert!(done.contains(&named_at(&rig, "/unlock")) && done.contains(&stored_key(&rig)));
        assert_eq!(requests(&rig).len(), 2);
        assert!(!format!("{dry} {done} {} {}", visible(&rig), stored_vault(&rig)).contains("sk-"));
    }

    /// Of a provider no host reports, a setting whose name says it holds a credential is one, and the rest is stored.
    #[test]
    fn a_provider_no_host_reports_is_sealed_by_the_names_of_its_settings() {
        let sent = json!({"provider": "elsewhere", "bind_password": PLANTED, "server": "s", "unlock": "u"});
        let found = crate::config_secrets::written_credentials(
            ConfigRecord::SecretProvider,
            &crate::rec(sent),
            &[],
        );
        let places: Vec<String> = found.iter().map(|(steps, _)| steps.join(".")).collect();
        assert_eq!(places, ["bind_password"]);
    }

    #[tokio::test]
    async fn a_replaced_or_removed_secret_provider_s_credential_is_retired_and_its_value_removed() {
        let rig = signed_rig().await;
        put_vault(&rig, &rig.served.operator, vault(PLANTED)).await;
        let first = named_at(&rig, "/unlock");
        let (status, answer) = put_vault(&rig, &rig.served.operator, vault(LATER)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let second = named_at(&rig, "/unlock");
        assert!(retired(&secret(&rig, &first)) && !retired(&secret(&rig, &second)));
        let gone = reqwest::Client::new()
            .delete(format!(
                "{}/v1/user/roster/secret_provider/v?force=true",
                rig.served.base
            ))
            .bearer_auth(&rig.served.operator)
            .send()
            .await
            .unwrap();
        assert_eq!(gone.status(), StatusCode::OK, "{:?}", gone.text().await);
        assert!(retired(&secret(&rig, &second)));
        rig.serve();
        rig.gateway.sweep_moved_credentials().await.unwrap();
        rig.serve();
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert_eq!(report.removed.len(), 2, "{report:?}");
        assert!(secret_names(&rig).is_empty() && values(&rig).is_empty());
    }

    /// A second `[secret]` record that reads the same Registry value keeps it, whatever its name.
    #[tokio::test]
    async fn an_alias_record_that_reads_the_same_value_keeps_it_alive() {
        let rig = signed_rig().await;
        put(&rig, &rig.served.operator, pool(PLANTED), None, true).await;
        let name = stored_key(&rig);
        rig.serve();
        let alias = crate::rec(json!({"provider": "registry", "key": name, "scope": "global"}));
        rig.source
            .put(ConfigRecord::Secret, &ConfigScope::Global, "alias", &alias)
            .unwrap();
        // The pool drops it: the alias still reads it, so it is neither retired nor removed.
        put(&rig, &rig.served.operator, plain_pool("team"), None, true).await;
        assert!(!retired(&secret(&rig, &name)));
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert!(
            report.retired.is_empty() && report.removed.is_empty(),
            "{report:?}"
        );
        // A value of the moved shape with no record of its own, that the alias reads, is not an orphan either.
        let orphan = "pool.gw.a.api_key.0badc0f1";
        rig.station
            .write_value(
                orphan,
                &Scope::global(),
                "v",
                ai6::directorates::registry::sealed::SealedExpect::Any,
                real() - 100_000.0,
            )
            .unwrap();
        let reads_it =
            crate::rec(json!({"provider": "registry", "key": orphan, "scope": "global"}));
        rig.source
            .put(
                ConfigRecord::Secret,
                &ConfigScope::Global,
                "other-alias",
                &reads_it,
            )
            .unwrap();
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert!(report.orphans.is_empty(), "{report:?}");
        // Without the alias the secret goes the way of an unnamed one.
        rig.source
            .remove(ConfigRecord::Secret, &ConfigScope::Global, "alias")
            .unwrap();
        let report = rig.gateway.sweep_moved_credentials().await.unwrap();
        assert_eq!(report.retired, std::slice::from_ref(&name), "{report:?}");
    }
}
