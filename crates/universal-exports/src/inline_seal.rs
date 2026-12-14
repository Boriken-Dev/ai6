//! A credential written in a pool's accounts, moved into a Registry secret as the pool is written.
//!
//! The gateway holds no sealing key, so it asks the Stations that hold the scope's key to put each
//! value (`SecretRequest::Put`, as `POST /v1/user/secrets/requests` does), then stores the pool record
//! with `{ secret = "<name>" }` where the value was, beside a `[secret.<name>]` record naming the
//! `registry` provider and the scope. The value is in a sealed request and nowhere else: never in the
//! configuration store, a log line, an error, an audit row or an answer. With no Station to ask the
//! write is refused, so nothing is stored unsealed.
//!
//! Nothing here is per process: the request, its answer and the records are in the Registry and the
//! configuration store, so any gateway replica can take the write.

use std::collections::BTreeMap;
use std::sync::Arc;

use ai6::directorates::q::inline_seal as pieces;
use ai6::directorates::q::sealing::{self, SecretRequest};
use ai6::{ConfigRecord, Person, StoredRecord};
use axum::http::StatusCode;
use serde::Serialize;

use crate::{ApiError, Gateway, resource_action_allowed, unix_timestamp};

/// The authorization resource of the secrets written, and what moving a value needs on it.
const SECRETS: &str = "config:secrets";
const MANAGE: &str = "config.manage";

/// A credential moved into a Registry secret by a write.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SealedCredential {
    /// The account that held it, by its key in the pool record.
    pub account: String,
    /// The setting that held it.
    pub key: String,
    /// The Registry secret now named in its place.
    pub secret: String,
    /// The request to read the answer of, at `GET /v1/user/secrets/requests/{request}`.
    pub request: String,
}

/// A request left in the Registry, as the audit says it.
pub(crate) struct Asked {
    /// `put <scope> <name>` or `remove <scope> <name>`.
    target: String,
}

/// What a pool write moves, once every value is asked.
pub(crate) struct Moved {
    /// The pool record with each credential written as `{ secret = ... }`.
    pub(crate) definition: StoredRecord,
    /// The `[secret.<name>]` records that read the moved values.
    pub(crate) secrets: Vec<(String, StoredRecord)>,
    /// What moved, for the answer.
    pub(crate) sealed: Vec<SealedCredential>,
    /// The scope the values are in.
    scope: String,
    /// The requests left, for the audit.
    asked: Vec<Asked>,
    /// What asked them, to take them back.
    sealer: Sealer,
    /// What a dry run says would move (`pool.<id>.account.<name>.<key> would be sealed under scope <scope>`).
    pub(crate) would: Vec<String>,
}

/// The Registry and the keys the gateway asks Stations with, owned so a blocking task can hold them.
#[derive(Clone)]
pub(crate) struct Sealer {
    registry: Arc<dyn ai6::RegistryBackend>,
    trust: sealing::Trust,
    requester: Option<(sealing::Signer, f64)>,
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

    /// Leaves `request` in the Registry for the Stations of its scope; the request's ID and audit target.
    fn ask(&self, request: &SecretRequest, now: f64) -> Result<(String, String), String> {
        let (recipients, target) = self.plan(request, now)?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        sealing::ask(
            self.registry.as_ref(),
            &self.trust,
            &id,
            request,
            &recipients,
            self.requester
                .as_ref()
                .map(|(signer, lifetime)| (signer, *lifetime)),
            now,
        )
        .map_err(|error| format!("no Station could be asked: {error}"))?;
        Ok((id, target))
    }

    /// Undoes the `put` request `id` of `name`: takes the request back when no Station has taken it up, else asks the
    /// Stations of `scope` to remove the value.
    fn take_back(&self, name: &str, id: &str, scope: &str, now: f64) -> Result<Asked, String> {
        if let Ok(true) = sealing::withdraw(self.registry.as_ref(), id) {
            return Ok(Asked {
                target: format!("withdraw {scope} {name}"),
            });
        }
        self.remove_value(name, scope, now)
    }

    /// Asks the Stations of `scope` to remove the value `name`.
    pub(crate) fn remove_value(&self, name: &str, scope: &str, now: f64) -> Result<Asked, String> {
        let request = SecretRequest::Remove {
            name: name.to_owned(),
            scope: scope.to_owned(),
        };
        self.ask(&request, now).map(|(_, target)| Asked { target })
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

/// Whether the pool record `definition` allows credentials written in it, which is when a write of it may move one.
pub(crate) fn allows(definition: &StoredRecord) -> bool {
    pieces::pool_sealing(definition).is_some_and(|pool| pool.allowed)
}

/// Finds the credentials the pool record `definition` of `pool` holds and, unless `dry_run`, asks the Stations of the
/// scope's key to put each. `Ok(Ok(None))` when there is none.
///
/// A refusal that is the record's (a kind no Station reports, no Station to ask) comes back as its reason, for the
/// caller to audit and answer 422 with; one that is the person's or the gateway's (no `config.manage` on
/// `config:secrets`: 403, no Registry: 503) is the error.
pub(crate) async fn prepare(
    gateway: &Gateway,
    person: &Person,
    pool: &str,
    definition: StoredRecord,
    dry_run: bool,
) -> Result<Result<Option<Moved>, String>, ApiError> {
    let Some(sealing) = pieces::pool_sealing(&definition).filter(|sealing| sealing.allowed) else {
        return Ok(Ok(None));
    };
    let reports = crate::providers::every_host(gateway).await?;
    let found = match pieces::inline_credentials(&definition, &reports) {
        Ok(found) if found.is_empty() => return Ok(Ok(None)),
        Ok(found) => found,
        Err(reason) => return Ok(Err(reason)),
    };
    let registry = Sealer::of(gateway)?;
    if !resource_action_allowed(gateway, person.clone(), SECRETS.to_owned(), MANAGE).await? {
        return Err(ApiError::refused(
            StatusCode::FORBIDDEN,
            format!(
                "moving a credential written in pool {pool:?} into a Registry secret needs {MANAGE} on {SECRETS}: name a secret as {{ secret = \"<name>\" }} instead"
            ),
        ));
    }
    let now = unix_timestamp()?;
    let pool = pool.to_owned();
    let work = tokio::task::spawn_blocking(move || {
        let mut moved = Moved {
            definition,
            secrets: Vec::new(),
            sealed: Vec::new(),
            scope: sealing.scope.clone(),
            asked: Vec::new(),
            sealer: registry.clone(),
            would: Vec::new(),
        };
        let operations = pieces::plain_operations(&sealing.operations);
        let mut failed = None;
        for credential in &found {
            let name = pieces::sealed_name(&pool, &credential.account, &credential.key);
            let request = SecretRequest::Put {
                name: name.clone(),
                scope: Some(sealing.scope.clone()),
                value: credential.value.as_str().to_owned(),
                expect: None,
                operation: None,
                stations: Vec::new(),
                pins: BTreeMap::new(),
            };
            if dry_run {
                match registry.plan(&request, now) {
                    Ok(_) => moved.would.push(format!(
                        "pool.{pool}.account.{}.{} would be sealed under scope {}",
                        credential.account, credential.key, sealing.scope
                    )),
                    Err(reason) => {
                        failed = Some(reason);
                        break;
                    }
                }
                continue;
            }
            match registry.ask(&request, now) {
                Ok((id, target)) => {
                    moved.asked.push(Asked { target });
                    pieces::rewrite(
                        &mut moved.definition,
                        &credential.account,
                        &credential.key,
                        &name,
                    );
                    moved.secrets.push((
                        name.clone(),
                        pieces::secret_record(&name, &sealing.scope, &operations),
                    ));
                    moved.sealed.push(SealedCredential {
                        account: credential.account.clone(),
                        key: credential.key.clone(),
                        secret: name,
                        request: id,
                    });
                }
                Err(reason) => {
                    failed = Some(reason);
                    break;
                }
            }
        }
        if let Some(reason) = failed {
            // Nothing is stored, so what was asked is taken back.
            for sealed in &moved.sealed {
                if let Ok(asked) =
                    registry.take_back(&sealed.secret, &sealed.request, &sealing.scope, now)
                {
                    moved.asked.push(asked);
                }
            }
            return Err((reason, moved.asked));
        }
        Ok(moved)
    })
    .await
    .map_err(|_| ApiError::internal())?;
    match work {
        Ok(moved) => {
            audit_asked(gateway, person, &moved.asked).await?;
            Ok(Ok(Some(moved)))
        }
        Err((reason, asked)) => {
            audit_asked(gateway, person, &asked).await?;
            Ok(Err(format!(
                "{reason}. Nothing was stored: a credential is never stored unsealed, so name a secret as {{ secret = \"<name>\" }} or make a Station answerable"
            )))
        }
    }
}

/// Takes back a move that was not stored: its secret records are dropped and the Stations are asked to remove the
/// values. Best effort; the requests left are audited.
pub(crate) async fn revert(
    gateway: &Gateway,
    person: &Person,
    moved: Option<&Moved>,
    source: &Arc<dyn ai6::ConfigProvider>,
    scope: &ai6::ConfigScope,
) -> Result<(), ApiError> {
    let Some(moved) = moved else {
        return Ok(());
    };
    let now = unix_timestamp()?;
    let sealer = moved.sealer.clone();
    let names: Vec<(String, String)> = moved
        .sealed
        .iter()
        .map(|sealed| (sealed.secret.clone(), sealed.request.clone()))
        .collect();
    let (value_scope, source, scope) = (moved.scope.clone(), source.clone(), scope.clone());
    let asked = tokio::task::spawn_blocking(move || {
        let mut asked = Vec::new();
        for (name, id) in &names {
            let _ = source.remove(ConfigRecord::Secret, &scope, name);
            if let Ok(request) = sealer.take_back(name, id, &value_scope, now) {
                asked.push(request);
            }
        }
        asked
    })
    .await
    .map_err(|_| ApiError::internal())?;
    audit_asked(gateway, person, &asked).await
}

/// Removes the values and `[secret.<name>]` records that `old`, the pool `pool` as it was stored, moved and that `new`
/// no longer names: a write that replaced a credential, or dropped an account. Best effort: a value whose removal no
/// Station could be asked for is left with its record, and the audit says so.
pub(crate) async fn clean_up(
    gateway: &Gateway,
    person: &Person,
    source: &Arc<dyn ai6::ConfigProvider>,
    scope: &ai6::ConfigScope,
    pool: &str,
    (old, new): (&StoredRecord, &StoredRecord),
) -> Result<(), ApiError> {
    if pieces::moved_secrets(old, pool).is_empty() {
        return Ok(());
    }
    let sealer = Sealer::of(gateway)?;
    let now = unix_timestamp()?;
    let kept: Vec<String> = pieces::moved_secrets(new, pool)
        .into_iter()
        .map(|(_, name)| name)
        .collect();
    let stale: Vec<String> = pieces::moved_secrets(old, pool)
        .into_iter()
        .map(|(_, name)| name)
        .filter(|name| !kept.contains(name))
        .collect();
    let (source, scope, pool) = (source.clone(), scope.clone(), pool.to_owned());
    let (asked, left) = tokio::task::spawn_blocking(move || {
        let (mut asked, mut left) = (Vec::new(), Vec::new());
        for name in &stale {
            // The value is where its record says, whatever the pool's scope is now.
            let held =
                crate::roster::stored_record(source.as_ref(), ConfigRecord::Secret, &scope, name)
                    .ok()
                    .flatten();
            let in_scope = held
                .as_ref()
                .and_then(|record| record.get_str("scope"))
                .unwrap_or("global")
                .to_owned();
            match sealer.remove_value(name, &in_scope, now) {
                Ok(request) => {
                    asked.push(request);
                    let _ = source.remove(ConfigRecord::Secret, &scope, name);
                }
                Err(reason) => left.push(format!(
                    "pool {pool:?}: secret {name:?} was not removed: {reason}"
                )),
            }
        }
        (asked, left)
    })
    .await
    .map_err(|_| ApiError::internal())?;
    audit_asked(gateway, person, &asked).await?;
    for line in left {
        crate::roster::audit(gateway, person, SECRETS, "roster.cleanup", &line).await?;
    }
    Ok(())
}

/// [`revert`] for each of `moves`.
pub(crate) async fn revert_all(
    gateway: &Gateway,
    person: &Person,
    moves: &[Moved],
    source: &Arc<dyn ai6::ConfigProvider>,
    scope: &ai6::ConfigScope,
) -> Result<(), ApiError> {
    for moved in moves {
        revert(gateway, person, Some(moved), source, scope).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ai6::directorates::q::sealing::{Recipient, Scope, SealingKey, Trust, Vault};
    use ai6::directorates::registry::backend::*;
    use ai6::directorates::registry::sealed::StationSealingKey;
    use ai6::directorates::registry::store::FileRegistry;
    use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};
    use axum::http::StatusCode;
    use serde_json::json;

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
        subject = "person:viewer-007"
        scope = "config:pool"
        role = "managers"

        [[rule]]
        subject = "person:viewer-007"
        scope = "config:secrets"
        role = "readers"
    "#;

    struct Rig {
        served: Served,
        source: Arc<SqlProvider>,
        station: Vault,
        _directory: tempfile::TempDir,
    }

    /// A gateway over a roster in SQLite whose Stations report the `test-gateway` account kind, with one Station `a`
    /// that holds a `global` scope key when `keyed`.
    async fn rig(keyed: bool) -> Rig {
        let directory = tempfile::tempdir().unwrap();
        let location = format!("sqlite:{}", directory.path().join("roster.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let served = served_configured(ROLES, Some(source.clone()), None, |gateway| {
            gateway.secret_trust(Trust::unsigned())
        })
        .await;
        // A provider that lists no kinds leaves its kinds to nobody: its credentials cannot be told.
        let silent = json!({"id": "silent_accounts", "name": "s", "version": "0", "digest": "",
            "kinds": ["account_provider"]});
        let entry = json!({
            "id": "gateway_accounts", "name": "g", "version": "0", "digest": "",
            "kinds": ["account_provider"],
            "account_kinds": [{"id": "test-gateway", "title": "t", "provides": ["anthropic-api"],
                "settings": {"properties": {
                    "api_key": {"type": "string", "x-sensitive": true},
                    "base_url": {"type": "string"}
                }}}]
        });
        served
            .registry
            .check_in(
                "worker",
                serde_json::from_value(
                    json!({"operations": ["G", "L"], "providers": [entry, silent]}),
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
        let station = Vault::builder(registry, "a", key)
            .trust(Trust::unsigned())
            .build();
        if keyed {
            station
                .put_scope_key(&Scope::global(), &[Recipient::named("a")], NOW)
                .unwrap();
        }
        Rig {
            served,
            source,
            station,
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
    async fn a_second_write_leaves_one_secret_record_and_asks_the_old_value_removed() {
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
        assert_eq!(secrets.len(), 1, "{secrets:?}");
        assert_eq!(secrets[0].0, second);
        let asks = audited(&rig, "secret.request");
        assert!(asks.contains(&format!("put global {second}")), "{asks:?}");
        assert!(asks.contains(&format!("remove global {first}")), "{asks:?}");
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
        assert_eq!(
            secrets.len(),
            1,
            "the loser's secret record is gone: {secrets:?}"
        );
        assert_eq!(secrets[0].0, kept);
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
        let weakened = dry["weakened"].to_string();
        assert!(
            weakened.contains("pool.gw.account.a.api_key would be sealed under scope global"),
            "{weakened}"
        );
        assert!(requests(&rig).is_empty(), "a dry run asks nothing");
        assert!(held(&rig, ConfigRecord::Pool).is_empty());
        assert!(!dry.to_string().contains(PLANTED));

        let done: serde_json::Value = apply(false).await.json().await.unwrap();
        assert_eq!(done["applied"], true, "{done}");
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
}
