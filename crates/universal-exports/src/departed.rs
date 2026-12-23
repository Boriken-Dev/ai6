//! What an account leaves behind when it goes, and the one act that removes it with all of that.
//!
//! The account provider's account is the name and the person ID. Beside it, AI6 keeps what can
//! sign in or act as the person: the certificate pins and map entries (by account **name**, so a
//! new account of that name would inherit them), and, by person **ID**, the second factor,
//! passkeys, sign-ins, personal API keys and Bohío keys. Removing an account takes all of those in
//! the same act, audited first. What only records history (the audit log, the principals roster,
//! conversations, preferences, grants that name the person and are answered "no" for a person the
//! directory no longer knows) stays.
//!
//! Only a person the directory no longer has is cleared: one it still has, under that name or
//! another, or did not answer for, keeps everything, and the answer names who was left and why. A
//! directory that does not answer removes nothing: only this act clears, and only after the
//! provider has removed the account or says there was none.

use ai6::directorates::registry::node_grants::{NodeGrantStore as _, Sealer};
use ai6::directorates::registry::node_seal::SignerSealer;
use ai6::{AccountPins, Accounts, PinChange, PinStore as _, RegistryBackend};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use serde::Serialize;
use std::sync::Arc;

use crate::access_admin::{AdminError, live};
use crate::accounts::{audit, checked_name, chief_guard, chief_guard_people, listed, provider};
use crate::{ApiError, Gateway, authorize_resource_action, bearer, resolve_user};
use ai6::{CONFIG_ACCOUNTS, Editor, Lookup, Person};

/// What removing an account took, by what it was.
#[derive(Debug, Default, Serialize)]
pub(crate) struct Removed {
    /// Whether the account provider held the account and removed it.
    pub account: bool,
    /// What was taken beside it: `certificate pins`, `certificate map entries`, `second factor`, `passkeys`, `sign-ins`,
    /// `personal keys`, `bohio keys`.
    pub cleared: Vec<String>,
    /// The people that went by the account's name and were left alone: the directory still has
    /// them, or did not answer.
    pub kept: Vec<Kept>,
}

fn registry(gateway: &Gateway) -> Result<Arc<dyn RegistryBackend>, AdminError> {
    gateway
        .registry
        .clone()
        .ok_or_else(|| AdminError::Api(ApiError::unavailable()))
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Result<T, AdminError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| AdminError::Api(ApiError::internal()))?
        .map_err(|_| AdminError::Api(ApiError::unavailable()))
}

/// What is kept under the account name `name` that would sign in as a new account of that name:
/// the certificate pins and map entries. Empty when nothing is.
pub(crate) async fn left_under_name(
    gateway: &Gateway,
    name: &str,
) -> Result<Vec<&'static str>, AdminError> {
    let registry = registry(gateway)?;
    let name = name.to_owned();
    let held = blocking(move || registry.account_pins(&name)).await?;
    Ok(named_items(&held))
}

fn named_items(held: &AccountPins) -> Vec<&'static str> {
    let mut found = Vec::new();
    if !held.pins.is_empty() {
        found.push("certificate pins");
    }
    if !held.matches.is_empty() {
        found.push("certificate map entries");
    }
    found
}

/// Whether a provider's error is "there is no such account".
fn is_missing(error: &ai6::guatiao::library::ProviderError) -> bool {
    error.status == ai6::guatiao::Status::GUATIAO_ERR_NOT_FOUND
}

/// Removes `id` from `accounts` (a provider keyed by person ID), `true` when it held one.
async fn remove_from(accounts: Arc<dyn Accounts>, id: String) -> Result<bool, AdminError> {
    match tokio::task::spawn_blocking(move || accounts.remove(id))
        .await
        .map_err(|_| AdminError::Api(ApiError::internal()))?
    {
        Ok(()) => Ok(true),
        Err(error) if is_missing(&error) => Ok(false),
        Err(_) => Err(AdminError::Api(ApiError::unavailable())),
    }
}

/// The people the roster of people seen has under `name`, other than `own_id`, as it last saw
/// each: ID, name and groups (an account that is gone from its directory is still found that way).
async fn seen_as(
    gateway: &Gateway,
    name: &str,
    own_id: Option<&str>,
) -> Result<Vec<Person>, AdminError> {
    let registry = registry(gateway)?;
    let seen = blocking(move || registry.principals()).await?;
    Ok(seen
        .into_iter()
        .filter(|principal| principal.name == name && Some(principal.id.as_str()) != own_id)
        .map(|principal| Person {
            id: principal.id,
            name: principal.name,
            groups: principal.groups,
            ..Person::default()
        })
        .collect())
}

/// What the directory says of a person ID.
enum Standing {
    /// It answers for the person, now under this name.
    Live(String),
    /// It answers that it has no such person.
    Gone,
    /// It did not answer.
    Silent,
}

/// Asks the directory for person `id`.
async fn standing(gateway: &Gateway, id: &str) -> Result<Standing, AdminError> {
    let directory = gateway
        .access
        .as_ref()
        .ok_or_else(|| AdminError::Api(ApiError::unavailable()))?
        .directory
        .clone();
    let lookup = Lookup {
        by: "id".to_owned(),
        value: id.to_owned(),
        ..Lookup::default()
    };
    let answer = tokio::task::spawn_blocking(move || directory.lookup(lookup))
        .await
        .map_err(|_| AdminError::Api(ApiError::internal()))?;
    Ok(match answer {
        Ok(Some(person)) => Standing::Live(person.name),
        Ok(None) => Standing::Gone,
        Err(_) => Standing::Silent,
    })
}

/// Why a person was left alone.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum KeptBecause {
    /// The directory still has the person, under the name in `now` (the same or another).
    InDirectory,
    /// The directory did not answer, so nothing is cleared for the person.
    DirectoryDidNotAnswer,
}

/// A person the removal left alone: they went by the account's name, and the directory has them.
#[derive(Debug, Serialize)]
pub(crate) struct Kept {
    pub id: String,
    /// The name the roster of people seen has for them.
    pub name: String,
    pub because: KeptBecause,
    /// The name the directory has for them now, when it answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub now: Option<String>,
}

impl Kept {
    fn of(person: &Person, standing: Standing) -> Option<Self> {
        let (because, now) = match standing {
            Standing::Gone => return None,
            Standing::Live(now) => (KeptBecause::InDirectory, Some(now)),
            Standing::Silent => (KeptBecause::DirectoryDidNotAnswer, None),
        };
        Some(Self {
            id: person.id.clone(),
            name: person.name.clone(),
            because,
            now,
        })
    }

    /// As the audit record words it.
    fn said(&self) -> String {
        match (&self.because, &self.now) {
            (KeptBecause::InDirectory, Some(now)) => {
                format!("{} (still in the directory as {now})", self.id)
            }
            _ => format!("{} (the directory did not answer)", self.id),
        }
    }
}

/// Takes from the Registry and the providers what can sign in or act as person `id`.
async fn clear_person(
    gateway: &Gateway,
    id: &str,
    cleared: &mut Vec<String>,
) -> Result<(), AdminError> {
    let registry = registry(gateway)?;
    let mut note = |what: &str| {
        if !cleared.iter().any(|done| done == what) {
            cleared.push(what.to_owned());
        }
    };
    if let Some(access) = gateway.access.as_ref() {
        if let Some(factors) = access.factors.clone()
            && remove_from(factors, id.to_owned()).await?
        {
            note("second factor");
        }
        if let Some((_, passkeys)) = access.passkeys.clone() {
            let passkeys: Arc<dyn Accounts> = passkeys;
            if remove_from(passkeys, id.to_owned()).await? {
                note("passkeys");
            }
        }
    }
    let keys = {
        let (registry, id) = (registry.clone(), id.to_owned());
        blocking(move || registry.api_keys(Some(&id))).await?
    };
    for key in keys {
        if let Some(provider) = gateway
            .access
            .as_ref()
            .and_then(|access| access.keys.clone())
        {
            remove_from(provider.accounts(), key.account.clone()).await?;
        }
        let (registry, key_id) = (registry.clone(), key.id.clone());
        blocking(move || registry.remove_api_key(&key_id)).await?;
        note("personal keys");
    }
    let held = {
        let registry = registry.clone();
        blocking(move || registry.bohio_keys()).await?
    };
    for key in held.into_iter().filter(|key| key.person == id) {
        let (registry, person) = (registry.clone(), id.to_owned());
        let at = crate::unix_timestamp()?;
        let sealer: Option<SignerSealer> = crate::node_grants::sealer_of(gateway).ok();
        blocking(move || {
            registry
                .remove_bohio_key(
                    &key.id,
                    &person,
                    at,
                    sealer.as_ref().map(|sealer| sealer as &dyn Sealer),
                )
                .map(|_| ())
        })
        .await?;
        note("bohio keys");
    }
    let ended = {
        let (registry, id) = (registry.clone(), id.to_owned());
        blocking(move || registry.revoke_person_logins(&id, &[])).await?
    };
    if ended > 0 {
        note("sign-ins");
    }
    // The browsers that were known as the person's devices are nobody's: an account made again
    // under the name starts with none.
    gateway.login_guard().forget_devices(id).await;
    Ok(())
}

/// `DELETE /v1/user/accounts/{name}`: removes the account and everything that can sign in or act
/// as it, or, when no such account is held, clears what is left under its name. Needs
/// `account.manage` at `config:accounts`; a chief's account only a chief removes, and nobody removes
/// the account they are signed in as. Audited `account.remove` before anything is taken, and
/// `account.remove.cleared` with what was.
pub(crate) async fn remove_account(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Json<Removed>, AdminError> {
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
    if let Some(info) = &existing
        && (info.id == person.id || info.name == person.name)
    {
        return Err(AdminError::Refused(
            "an account is not removed by the person signed in as it".to_owned(),
        ));
    }
    if let Err(error) = chief_guard(
        &effective,
        &editor,
        existing.as_ref(),
        &name,
        &existing
            .as_ref()
            .map(|info| info.groups.clone())
            .unwrap_or_default(),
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
    // Only a person the directory no longer has is cleared. The account's own ID is asked after
    // the provider has removed it (a directory behind the same provider then answers no), the
    // others, who went by the name in the roster of people seen, before anything is taken.
    let own = existing.as_ref().map(|info| Person {
        id: info.id.clone(),
        name: info.name.clone(),
        groups: info.groups.clone(),
        ..Person::default()
    });
    let seen = seen_as(&gateway, &name, own.as_ref().map(|own| own.id.as_str())).await?;
    let mut kept = Vec::new();
    let mut leaving = Vec::new();
    for other in seen {
        let answer = standing(&gateway, &other.id).await?;
        match Kept::of(&other, answer) {
            Some(held) => kept.push(held),
            None => leaving.push(other),
        }
    }
    let refusal = if leaving.iter().any(|gone| gone.id == person.id) {
        Some(AdminError::Refused(
            "an account is not removed by the person signed in as it".to_owned(),
        ))
    } else {
        chief_guard_people(&effective, &editor, &leaving).err()
    };
    if let Some(error) = refusal {
        audit(
            &gateway,
            &person,
            "account.refused",
            &format!("{name}: person to clear"),
        )
        .await?;
        return Err(error);
    }
    let pins = left_under_name(&gateway, &name).await?;
    if existing.is_none() && pins.is_empty() && leaving.is_empty() && kept.is_empty() {
        return Err(AdminError::Api(ApiError::not_found()));
    }
    audit(&gateway, &person, "account.remove", &name).await?;
    let mut removed = Removed::default();
    if existing.is_some() {
        removed.account = remove_from(accounts, name.clone()).await?;
    }
    if let Some(own) = own {
        let answer = standing(&gateway, &own.id).await?;
        match Kept::of(&own, answer) {
            Some(held) => kept.push(held),
            None => leaving.push(own),
        }
    }
    // From here the provider has said the account is gone (or never was); an error before this
    // point took nothing.
    let held = {
        let (registry, name) = (registry(&gateway)?, name.clone());
        blocking(move || registry.account_pins(&name)).await?
    };
    if !held.pins.is_empty() || !held.matches.is_empty() {
        let change = PinChange {
            remove: held.pins.clone(),
            match_remove: held.matches.clone(),
            ..PinChange::default()
        };
        let (registry, name) = (registry(&gateway)?, name.clone());
        blocking(move || registry.change_pins(&name, &change, usize::MAX)).await?;
        removed
            .cleared
            .extend(named_items(&held).into_iter().map(str::to_owned));
    }
    for gone in &leaving {
        clear_person(&gateway, &gone.id, &mut removed.cleared).await?;
    }
    let left = if kept.is_empty() {
        String::new()
    } else {
        format!(
            "; left alone: {}",
            kept.iter().map(Kept::said).collect::<Vec<_>>().join(", ")
        )
    };
    audit(
        &gateway,
        &person,
        "account.remove.cleared",
        &format!("{name}: {}{left}", removed.cleared.join(", ")),
    )
    .await?;
    removed.kept = kept;
    Ok(Json(removed))
}
