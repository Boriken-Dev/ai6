//! Account administration: the accounts an account provider keeps, through the gateway.
//!
//! The provider is the `unex` record's `accounts`, else the authenticator's provider when it
//! offers the accounts kind. Every route needs `account.manage` at `config:accounts`; an
//! account is removed through `departed`, with everything that signs in as it; a secret is shown once and is
//! never audited or logged.

use std::sync::Arc;

use ai6::directorates::m::records::EditorForm;
use ai6::wire::access::{AccountBody, AccountChanged, AccountUnlocked, AccountView};
use ai6::{AccountInfo, AccountPut, Accounts, CONFIG_ACCESS, CONFIG_ACCOUNTS, Editor, Person};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use uuid::Uuid;

use crate::access_admin::{AdminError, live};
use crate::answer::{Input, answer};
use crate::{
    ApiError, Gateway, authorize_resource_action, bearer, new_secret, resolve_user, unix_timestamp,
};

pub(crate) fn provider(gateway: &Gateway) -> Result<Arc<dyn Accounts>, AdminError> {
    gateway
        .accounts
        .clone()
        .ok_or_else(|| AdminError::Conflict("no account provider".to_owned()))
}

pub(crate) async fn audit(
    gateway: &Gateway,
    person: &Person,
    action: &str,
    target: &str,
) -> Result<(), AdminError> {
    let registry = gateway
        .registry
        .clone()
        .ok_or_else(|| AdminError::Api(ApiError::unavailable()))?;
    let record = ai6::AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(person),
        action: action.to_owned(),
        operation: String::new(),
        resource: Some(CONFIG_ACCOUNTS.to_owned()),
        target: ai6::bounds::one_line_cut(target, gateway.config.unex().text.roster_target_bytes),
        at: unix_timestamp()?,
    };
    tokio::task::spawn_blocking(move || registry.record_audit(&record))
        .await
        .map_err(|_| AdminError::Api(ApiError::internal()))?
        .map_err(|_| AdminError::Api(ApiError::internal()))
}

pub(crate) async fn listed(accounts: Arc<dyn Accounts>) -> Result<Vec<AccountInfo>, AdminError> {
    tokio::task::spawn_blocking(move || accounts.accounts())
        .await
        .map_err(|_| AdminError::Api(ApiError::internal()))?
        .map_err(|_| AdminError::Api(ApiError::unavailable()))
}

/// `GET /v1/user/accounts`: needs `account.manage`.
pub(crate) async fn list(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Response, AdminError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    authorize_resource_action(
        &gateway,
        person,
        CONFIG_ACCOUNTS.to_owned(),
        "account.manage",
    )
    .await?;
    let accounts = provider(&gateway)?;
    let views: Vec<AccountView> = listed(accounts)
        .await?
        .into_iter()
        // A personal key's account is managed as a key, by its maker.
        .filter(|info| !info.name.starts_with(crate::keys::PERSONAL_PREFIX))
        .map(AccountView::from)
        .collect();
    Ok(answer(&headers, &views))
}

/// The account dialogs' schemas, under the permissions needed to submit them.
pub(crate) async fn form(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(kind): Path<String>,
) -> Result<Json<ai6::RecordForm>, AdminError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    authorize_resource_action(
        &gateway,
        person.clone(),
        CONFIG_ACCOUNTS.to_owned(),
        "account.manage",
    )
    .await?;
    let form = match kind.as_str() {
        "new" => EditorForm::Account,
        "groups" => {
            authorize_resource_action(&gateway, person, CONFIG_ACCESS.to_owned(), "access.manage")
                .await?;
            EditorForm::AccountGroups
        }
        _ => return Err(ApiError::not_found().into()),
    };
    form.form()
        .map(Json)
        .map_err(|_| ApiError::internal().into())
}

/// The person an account is: its ID and name, in the groups it has.
fn person_of(info: &AccountInfo, groups: &[String]) -> Person {
    Person {
        id: info.id.clone(),
        name: info.name.clone(),
        groups: groups.to_vec(),
        ..Person::default()
    }
}

/// Refuses a change that touches a chief unless a chief makes it: the account is a chief
/// subject now, or would be after the change.
pub(crate) fn chief_guard(
    effective: &ai6::EffectiveAccess,
    editor: &Editor,
    before: Option<&AccountInfo>,
    name: &str,
    groups_after: &[String],
) -> Result<(), AdminError> {
    if editor.chief {
        return Ok(());
    }
    let now = before.map_or_else(
        || Person {
            name: name.to_owned(),
            ..Person::default()
        },
        |info| person_of(info, &info.groups),
    );
    let after = before.map_or_else(
        || Person {
            name: name.to_owned(),
            groups: groups_after.to_vec(),
            ..Person::default()
        },
        |info| person_of(info, groups_after),
    );
    if effective.is_chief(&now) || effective.is_chief(&after) {
        return Err(AdminError::Refused(
            "only a chief changes an account that is chief".to_owned(),
        ));
    }
    Ok(())
}

/// Refuses a change that takes anything from one of `people` who is a chief subject (by name,
/// ID or a group), unless a chief makes it. Each is judged as the directory or the roster of
/// people seen has them: `chief_guard` sees only the account's own name and groups.
pub(crate) fn chief_guard_people(
    effective: &ai6::EffectiveAccess,
    editor: &Editor,
    people: &[Person],
) -> Result<(), AdminError> {
    if !editor.chief && people.iter().any(|person| effective.is_chief(person)) {
        return Err(AdminError::Refused(
            "only a chief changes a person who is chief".to_owned(),
        ));
    }
    Ok(())
}

/// `PUT /v1/user/accounts/{name}`: makes the account or changes it. A `groups` change also
/// needs `access.manage` at `config:access`, since groups confer roles. A new account gets a
/// password, shown once.
pub(crate) async fn put_account(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Input(body): Input<AccountBody>,
) -> Result<Response, AdminError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    authorize_resource_action(
        &gateway,
        person.clone(),
        CONFIG_ACCOUNTS.to_owned(),
        "account.manage",
    )
    .await?;
    checked_name(&gateway, &name)?;
    let accounts = provider(&gateway)?;
    let live = live(&gateway)?;
    let effective = live.effective();
    let editor = Editor::new(person.clone(), &effective);
    let existing = listed(accounts.clone())
        .await?
        .into_iter()
        .find(|info| info.name == name);
    if body.groups.is_some()
        && !effective.holds(
            &person,
            "access.manage",
            CONFIG_ACCESS,
            &ai6::Lineage::default(),
        )
    {
        audit(
            &gateway,
            &person,
            "account.refused",
            &format!("{name}: groups need access.manage"),
        )
        .await?;
        return Err(AdminError::Refused(
            "changing an account's groups needs access.manage on the global policy".to_owned(),
        ));
    }
    let groups_after = body
        .groups
        .clone()
        .or_else(|| existing.as_ref().map(|info| info.groups.clone()))
        .unwrap_or_default();
    if let Err(error) = chief_guard(&effective, &editor, existing.as_ref(), &name, &groups_after) {
        audit(
            &gateway,
            &person,
            "account.refused",
            &format!("{name}: chief"),
        )
        .await?;
        return Err(error);
    }
    let creating = existing.is_none();
    if creating {
        let left = crate::departed::left_under_name(&gateway, &name).await?;
        if !left.is_empty() {
            audit(
                &gateway,
                &person,
                "account.refused",
                &format!("{name}: left over: {}", left.join(", ")),
            )
            .await?;
            return Err(AdminError::Conflict(format!(
                "an account named {name} is not made: {} of an earlier account of that name are \
                 still held. Clear them with DELETE /v1/user/accounts/{name}, then make the account",
                left.join(" and ")
            )));
        }
        // A rule is policy a person wrote, so no removal takes it: it is named instead.
        let rules = effective.rules_naming_account(&name);
        if !rules.is_empty() {
            audit(
                &gateway,
                &person,
                "account.refused",
                &format!("{name}: named by access {}", rules.join(", ")),
            )
            .await?;
            return Err(AdminError::Conflict(format!(
                "an account named {name} is not made: the access policy still names account:{name} \
                 in {}, and the new account would hold what that grants. Remove it from the access \
                 policy, make the account, then grant it what it should have",
                rules.join(" and ")
            )));
        }
    }
    let put = AccountPut {
        name: name.clone(),
        groups: body.groups,
        disabled: body.disabled,
        expires_unix: body.expires_unix,
        ..AccountPut::default()
    };
    let secret = {
        let (accounts, name) = (accounts.clone(), name.clone());
        let work = move || {
            let made = accounts.put(put)?.secret;
            if !creating || made.is_some() {
                return Ok::<_, ai6::guatiao::library::ProviderError>(made);
            }
            let secret = new_secret();
            accounts.put(AccountPut {
                name,
                secret: Some(secret.clone()),
                ..AccountPut::default()
            })?;
            Ok(Some(secret))
        };
        if creating {
            hashing(&gateway).await?.run(work).await.ok()
        } else {
            tokio::task::spawn_blocking(work).await.ok()
        }
        .ok_or_else(|| AdminError::Api(ApiError::internal()))?
        .map_err(|error| AdminError::Refused(error.to_string()))?
    };
    audit(
        &gateway,
        &person,
        "account.update",
        &format!("{name}{}", if creating { " (new)" } else { "" }),
    )
    .await?;
    let account = changed_account(accounts, &name).await?;
    Ok(answer(&headers, &AccountChanged { account, secret }))
}

/// `POST /v1/user/accounts/{name}/secret`: sets a new password for the account (or takes the
/// one its provider makes) and shows it once; it is in no audit record or log.
pub(crate) async fn reset_secret(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Response, AdminError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    authorize_resource_action(
        &gateway,
        person.clone(),
        CONFIG_ACCOUNTS.to_owned(),
        "account.manage",
    )
    .await?;
    checked_name(&gateway, &name)?;
    let accounts = provider(&gateway)?;
    let live = live(&gateway)?;
    let effective = live.effective();
    let editor = Editor::new(person.clone(), &effective);
    let Some(existing) = listed(accounts.clone())
        .await?
        .into_iter()
        .find(|info| info.name == name)
    else {
        return Err(AdminError::Api(ApiError::not_found()));
    };
    if let Err(error) = chief_guard(
        &effective,
        &editor,
        Some(&existing),
        &name,
        &existing.groups,
    ) {
        audit(
            &gateway,
            &person,
            "account.refused",
            &format!("{name}: chief"),
        )
        .await?;
        return Err(error);
    }
    let secret = {
        let (accounts, name) = (accounts.clone(), name.clone());
        let candidate = new_secret();
        let place = hashing(&gateway).await?;
        place
            .run(move || {
                let outcome = accounts.put(AccountPut {
                    name,
                    secret: Some(candidate.clone()),
                    ..AccountPut::default()
                })?;
                Ok::<_, ai6::guatiao::library::ProviderError>(outcome.secret.unwrap_or(candidate))
            })
            .await
            .map_err(|_| AdminError::Api(ApiError::internal()))?
            .map_err(|error| AdminError::Refused(error.to_string()))?
    };
    audit(&gateway, &person, "account.secret", &name).await?;
    // A new password ends what was known of the old one: the browsers that were the person's
    // devices are known no more.
    gateway.login_guard().forget_devices(&existing.id).await;
    let account = changed_account(accounts, &name).await?;
    Ok(answer(
        &headers,
        &AccountChanged {
            account,
            secret: Some(secret),
        },
    ))
}

/// `POST /v1/user/accounts/{name}/unlock`: forgets what was counted against the account from
/// everywhere, and against its person's later steps, so that someone who was held off by other
/// people's wrong tries signs in at once. Needs `account.manage` at `config:accounts` and is
/// audited before anything is changed. What one address counted against the account stays and
/// ends with the window.
pub(crate) async fn unlock(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Response, AdminError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    authorize_resource_action(
        &gateway,
        person.clone(),
        CONFIG_ACCOUNTS.to_owned(),
        "account.manage",
    )
    .await?;
    checked_name(&gateway, &name)?;
    let listed = match provider(&gateway) {
        Ok(accounts) => listed(accounts).await?,
        Err(_) => Vec::new(),
    };
    let id = match listed.into_iter().find(|info| info.name == name) {
        Some(info) => info.id,
        // A person of a directory has no account here, and is held off like any other.
        None => {
            named_in_directory(&gateway, &name)
                .await?
                .ok_or_else(|| AdminError::Api(ApiError::not_found()))?
                .id
        }
    };
    audit(&gateway, &person, "account.unlock", &name).await?;
    if let Err(error) = gateway.login_guard().unlock(&name, Some(&id)).await {
        // Not a success with a log line: the administrator is told, and the record says so.
        tracing::warn!("the counts of an account were not cleared: {error}");
        audit(&gateway, &person, "account.unlock.failed", &name).await?;
        return Err(AdminError::Api(ApiError::refused(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "the counts were not cleared".to_owned(),
        )));
    }
    Ok(answer(&headers, &AccountUnlocked { account: name }))
}

/// Whom the directory has under `name`.
async fn named_in_directory(gateway: &Gateway, name: &str) -> Result<Option<Person>, AdminError> {
    let directory = gateway
        .access
        .as_ref()
        .ok_or_else(|| AdminError::Api(ApiError::unavailable()))?
        .directory
        .clone();
    let value = name.to_owned();
    tokio::task::spawn_blocking(move || {
        directory.lookup(ai6::Lookup {
            by: "name".to_owned(),
            value,
            ..ai6::Lookup::default()
        })
    })
    .await
    .map_err(|_| AdminError::Api(ApiError::internal()))?
    .map_err(|_| AdminError::Api(ApiError::unavailable()))
}

async fn changed_account(
    accounts: Arc<dyn Accounts>,
    name: &str,
) -> Result<AccountView, AdminError> {
    listed(accounts)
        .await?
        .into_iter()
        .find(|info| info.name == name)
        .map(AccountView::from)
        .ok_or(AdminError::Api(ApiError::internal()))
}

pub(crate) fn checked_name(gateway: &Gateway, name: &str) -> Result<(), AdminError> {
    if name.starts_with(crate::keys::PERSONAL_PREFIX) {
        return Err(AdminError::Refused(format!(
            "an account name may not start with {:?}, which is a personal key's",
            crate::keys::PERSONAL_PREFIX
        )));
    }
    if name.trim().is_empty()
        || !gateway
            .config
            .unex()
            .text
            .access_name_bytes
            .allows(name.len())
        || name.chars().any(char::is_control)
    {
        Err(AdminError::Api(ApiError::bad_request()))
    } else {
        Ok(())
    }
}

/// Person `id` as a change is judged: as the directory has them now (when it answers) and as the
/// roster of people seen last had them (ID, name, groups), or just the ID when neither knows them.
pub(crate) async fn people_by_id(gateway: &Gateway, id: &str) -> Result<Vec<Person>, AdminError> {
    let registry = gateway
        .registry
        .clone()
        .ok_or_else(|| AdminError::Api(ApiError::unavailable()))?;
    let directory = gateway
        .access
        .as_ref()
        .ok_or_else(|| AdminError::Api(ApiError::unavailable()))?
        .directory
        .clone();
    let (looked, seen) = (id.to_owned(), id.to_owned());
    let live = tokio::task::spawn_blocking(move || {
        directory.lookup(ai6::Lookup {
            by: "id".to_owned(),
            value: looked,
            ..ai6::Lookup::default()
        })
    })
    .await
    .map_err(|_| AdminError::Api(ApiError::internal()))?
    .ok()
    .flatten();
    let known = tokio::task::spawn_blocking(move || registry.principal(&seen))
        .await
        .map_err(|_| AdminError::Api(ApiError::internal()))?
        .map_err(|_| AdminError::Api(ApiError::unavailable()))?;
    let mut people: Vec<Person> = live.into_iter().collect();
    people.extend(known.map(|record| Person {
        id: record.id,
        name: record.name,
        groups: record.groups,
        ..Person::default()
    }));
    if people.is_empty() {
        people.push(Person {
            id: id.to_owned(),
            ..Person::default()
        });
    }
    Ok(people)
}

/// A place in the bound on password checks for the making of a hash, which takes the memory a
/// check does. The administrator who asks is known, so a flood of strangers' tries does not keep
/// them out; one past the bound is told to try again.
async fn hashing(gateway: &Gateway) -> Result<crate::hash_bound::Place, AdminError> {
    gateway
        .hashing()
        .place(crate::hash_bound::Who::Known)
        .await
        .map_err(|busy| AdminError::Api(ApiError::busy(busy.retry_after)))
}
