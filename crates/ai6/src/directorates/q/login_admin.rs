//! What a person does to a harness login kept sealed in the Registry: add one from a host where
//! the CLI is signed in, change which Stations may hold it, forget it, and optionally sign it out
//! at the provider.
//!
//! Every act is audited first, and an audit the Registry refuses refuses the act. Nothing here
//! prints or returns a login's contents: a person's request that needs a Station's sealing key is
//! recorded on the login as a [`LoginRequest`], and a Station holding the login makes it at its
//! next round ([`apply_requests`]).

use std::collections::BTreeSet;
use std::fmt;
use std::io;
use std::path::Path;
use std::time::Duration;

use super::login_standing::{self as standing, describe, sealed_name};
use super::logins::{
    LoginError, LoginFiles, LoginNotice, LoginRenewer, NoticeKind, RenewEnd, add_login as seal,
    seal_login,
};
use super::pools::Account;
use super::sealing::{Recipient, Vault, VaultError};
use crate::directorates::registry::accounts::{AccountRef, LoginRequest, LoginRequestAction};
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::sealed::SealedExpect;

/// Why an act on a login was refused. Never holds a login's contents.
#[derive(Debug)]
pub enum AdminError {
    /// The audit record could not be written, so nothing was done.
    Audit(io::Error),
    /// The account already holds a login and the act was not asked to replace it.
    Exists,
    /// The account's declaration names no login files, so it keeps no login in the Registry.
    NoFiles,
    /// The account holds no login.
    NoLogin,
    /// This Station is not one the login is sealed to, so it cannot open it.
    NotHolder,
    /// What a sign-in made is not what the account keeps as its login.
    NotSignIn,
    /// The account's credentials are a provider's sign-in, which holds no login files to add.
    SignInAccount,
    /// The login is for every certified Station, and none holds a certificate.
    NoneCertified,
    /// The account declares no sign-out command.
    NoSignOut,
    /// The sign-out command did not end with success, so the login was kept.
    SignOut(String),
    /// Sealing, opening or the files.
    Login(LoginError),
    /// The Registry.
    Registry(io::Error),
}

impl fmt::Display for AdminError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Audit(error) => write!(f, "the audit record was refused, so nothing was done: {error}"),
            Self::Exists => f.write_str("the account already holds a login; pass --replace to replace it"),
            Self::NoFiles => f.write_str("the account declares no login `files`, so it keeps no login in the Registry"),
            Self::NoLogin => f.write_str("the account holds no login"),
            Self::SignInAccount => f.write_str("the account takes its credentials from its provider's sign-in and keeps no login files: run `ai6 pools sign-in POOL ACCOUNT`, which adds the sign-in"),
            Self::NoneCertified => f.write_str("the login is for every Station with a certificate, and no Station holds one: certify them (https://boriken-dev.github.io/ai6/certificate-trust/#step-6), or name the Stations"),
            Self::NotSignIn => f.write_str("the account does not keep what this sign-in made: set `credentials = \"sign-in\"` on it, or for a Claude or Codex login name its file in `files`"),
            Self::NotHolder => f.write_str("this Station is not one the login is sealed to"),
            Self::NoSignOut => f.write_str("the account declares no `logout_command`, so it cannot be signed out at its provider; nothing was changed"),
            Self::SignOut(why) => write!(f, "signing out failed ({why}); the login was kept"),
            Self::Login(error) => error.fmt(f),
            Self::Registry(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for AdminError {}

impl From<LoginError> for AdminError {
    fn from(error: LoginError) -> Self {
        Self::Login(error)
    }
}

impl From<VaultError> for AdminError {
    fn from(error: VaultError) -> Self {
        match error {
            VaultError::NotNamed | VaultError::NotFound => Self::NotHolder,
            other => Self::Login(LoginError::Vault(other)),
        }
    }
}

impl From<io::Error> for AdminError {
    fn from(error: io::Error) -> Self {
        Self::Registry(error)
    }
}

/// Writes the audit record of an act; the act waits for it.
fn audit_first(
    registry: &dyn RegistryBackend,
    actor: &str,
    action: &str,
    operation: &str,
    target: &str,
    resource: Option<String>,
    now: f64,
) -> Result<(), AdminError> {
    standing::audit_first(registry, actor, action, operation, target, resource, now)
        .map_err(AdminError::Audit)
}

/// Who a login is sealed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Holders<'a> {
    /// Whoever may hold it now, by names or as every Station; every Station when the account holds no login.
    #[default]
    AsNow,
    /// Every Station with a certificate, also one certified later: [`reach_every`] seals it to that one.
    Every,
    /// These and no other.
    Named(&'a [Recipient]),
}

/// The Stations `holders` are at this moment, and whether the login is for every one.
fn holders_now(
    vault: &Vault,
    account: &AccountRef,
    holders: Holders<'_>,
) -> Result<(Vec<Recipient>, bool), AdminError> {
    let registry = vault.registry();
    if let Holders::Named(stations) = holders
        && !stations.is_empty()
    {
        return Ok((stations.to_vec(), false));
    }
    if holders == Holders::AsNow && !registry.logins_of_every_station()?.contains(account) {
        let held: Vec<Recipient> = registry
            .accounts()?
            .into_iter()
            .find(|state| state.account == *account)
            .and_then(|state| state.login)
            .map(|login| login.stations.iter().map(Recipient::named).collect())
            .unwrap_or_default();
        if !held.is_empty() {
            return Ok((held, false));
        }
    }
    let every = vault
        .every_station()
        .map_err(LoginError::from)?
        .recipients();
    if every.is_empty() {
        return Err(AdminError::NoneCertified);
    }
    Ok((every, true))
}

/// Runs `seal` with the choice of who holds `account`'s login kept beside it. A choice that leaves Stations out is
/// kept first, so that no round seals to them meanwhile; one for every Station only once the login is sealed.
fn sealing_for<T>(
    vault: &Vault,
    account: &AccountRef,
    every: bool,
    seal: impl FnOnce() -> Result<T, AdminError>,
) -> Result<T, AdminError> {
    let registry = vault.registry();
    let narrowed = !every && registry.let_every_station_hold(account, false)?;
    match seal() {
        Ok(sealed) => {
            if every {
                registry.let_every_station_hold(account, true)?;
            }
            Ok(sealed)
        }
        Err(error) => {
            if narrowed {
                registry.let_every_station_hold(account, true)?;
            }
            Err(error)
        }
    }
}

/// Who `stations` are, as the audit names them.
fn named(stations: &[Recipient], every: bool) -> String {
    let names: Vec<&str> = stations.iter().map(Recipient::station).collect();
    let names = names.join(",");
    if every {
        format!("every({names})")
    } else {
        names
    }
}

/// Where a login is read from, and who may hold it.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    /// The home the CLI is signed in under.
    pub from: &'a Path,
    /// The Stations it is sealed to.
    pub holders: Holders<'a>,
    /// Whether it may replace a login the account already holds.
    pub replace: bool,
}

/// What runs a command and where: the renewer that does, the directory throwaway homes are made in
/// and how long a command may take.
#[derive(Clone, Copy)]
pub struct Commands<'a> {
    /// Runs the account's commands.
    pub renewer: &'a dyn LoginRenewer,
    /// Where a throwaway home is made, removed whatever happens.
    pub scratch: &'a Path,
    /// The longest a command may take.
    pub timeout: Duration,
}

/// Seals the login the CLI left under `source.from` as `account`'s, to `source.holders`, from the
/// files `declared` names. Nothing is taken from the host.
///
/// # Errors
///
/// [`AdminError::Exists`] without `replace` when the account already holds a login,
/// [`AdminError::NoFiles`], a missing file ([`LoginError::Missing`]), the audit,
/// [`AdminError::NoneCertified`], or a named Station that is uncertified or has no usable key.
pub fn add_login(
    vault: &Vault,
    actor: &str,
    account: &AccountRef,
    declared: &Account,
    source: Source<'_>,
    now: f64,
) -> Result<u64, AdminError> {
    let Source {
        from,
        holders,
        replace,
    } = source;
    if declared.signs_in() {
        return Err(AdminError::SignInAccount);
    }
    if !declared.keeps_login_files() {
        return Err(AdminError::NoFiles);
    }
    let registry = vault.registry();
    if !replace && standing::holds_login(registry, account)? {
        return Err(AdminError::Exists);
    }
    // Looking at the files harms nothing, so a login that is not there is refused before it is
    // audited.
    let found = LoginFiles::read(
        from,
        declared.login_files(),
        registry.limits().accounts.sealed_bytes,
    )
    .map_err(LoginError::from)?;
    if let Some(file) = declared
        .login_files()
        .iter()
        .find(|file| found.get(file).is_none())
    {
        return Err(LoginError::Missing(file.clone()).into());
    }
    drop(found);
    let (stations, every) = holders_now(vault, account, holders)?;
    audit_first(
        registry,
        actor,
        if replace {
            "pool.login.replace"
        } else {
            "pool.login.add"
        },
        "",
        &account.to_string(),
        Some(format!("station:{}", vault.station())),
        now,
    )?;
    sealing_for(vault, account, every, || {
        Ok(seal(
            vault,
            account,
            from,
            declared.login_files(),
            &stations,
            now,
        )?)
    })
}

/// Who may hold a sign-in, and whether it may replace one.
#[derive(Debug, Clone, Copy)]
pub struct SignInTo<'a> {
    /// The Stations it is sealed to.
    pub holders: Holders<'a>,
    /// Whether it may replace a sign-in the account already holds.
    pub replace: bool,
}

/// Seals `made`, the login a sign-in of a person made, as `account`'s, to `to.holders`: the credentials of an account
/// that signs in, or the files of a harness's own login. The act is audited first, with the Stations it seals to;
/// nothing is printed or returned of the login.
///
/// # Errors
///
/// [`AdminError::NotSignIn`] when `made` is not the login `declared` keeps, [`AdminError::Exists`]
/// without `replace` when the account already holds one (also when one was sealed since it was looked at),
/// [`AdminError::NoneCertified`], the audit, or a named Station that is uncertified or has no usable key.
pub fn add_sign_in(
    vault: &Vault,
    actor: &str,
    account: &AccountRef,
    declared: &Account,
    made: &LoginFiles,
    to: SignInTo<'_>,
    now: f64,
) -> Result<u64, AdminError> {
    let mut files: Vec<&str> = declared.login_files().iter().map(String::as_str).collect();
    files.sort_unstable();
    if files.is_empty() || !made.files().eq(files) {
        return Err(AdminError::NotSignIn);
    }
    let registry = vault.registry();
    if !to.replace && standing::holds_login(registry, account)? {
        return Err(AdminError::Exists);
    }
    let (stations, every) = holders_now(vault, account, to.holders)?;
    audit_first(
        registry,
        actor,
        match (declared.signs_in(), to.replace) {
            (true, true) => "pool.sign_in.replace",
            (true, false) => "pool.sign_in.add",
            (false, true) => "pool.login.replace",
            (false, false) => "pool.login.add",
        },
        "",
        &format!("{account} stations={}", named(&stations, every)),
        Some(format!("station:{}", vault.station())),
        now,
    )?;
    // Without `replace` nothing is there to replace: a sign-in sealed since it was looked for is not overwritten.
    let expect = if to.replace {
        SealedExpect::Any
    } else {
        SealedExpect::Absent
    };
    sealing_for(vault, account, every, || {
        seal_login(vault, account, made, &stations, expect, now).map_err(|error| match error {
            LoginError::Vault(VaultError::Conflict { .. }) => AdminError::Exists,
            other => other.into(),
        })
    })
}

/// Seals each login that is for every Station to those certified since it was last sealed, and drops those whose
/// certificate no longer holds. Each change is audited before it is made, and only a Station holding the login makes
/// it; one that lost a race with another write waits for the next round.
///
/// # Errors
///
/// When the Registry, or which certificates were withdrawn, cannot be read: nothing is changed on a guess.
pub fn reach_every(vault: &Vault, now: f64) -> Result<Vec<LoginNotice>, AdminError> {
    let registry = vault.registry();
    let accounts = registry.logins_of_every_station()?;
    if accounts.is_empty() {
        return Ok(Vec::new());
    }
    let every = vault.every_station().map_err(LoginError::from)?;
    let actor = format!("station:{}", vault.station());
    let mut notices = Vec::new();
    for account in accounts {
        let name = sealed_name(&account);
        let Some(reach) = vault.reach(&name, &every)? else {
            continue;
        };
        for (action, stations) in [
            ("pool.login.station.add", &reach.added),
            ("pool.login.station.remove", &reach.dropped),
        ] {
            for station in stations {
                audit_first(
                    registry,
                    &actor,
                    action,
                    "",
                    &format!("{account} {station}"),
                    Some(actor.clone()),
                    now,
                )?;
            }
        }
        let revision = match vault.extend_to(&name, &reach, now) {
            Ok(revision) => revision,
            Err(VaultError::Conflict { .. } | VaultError::NotFound | VaultError::NotNamed) => {
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        note_stations(vault, &account, revision, &reach.stations())?;
        let mut changes = Vec::new();
        if !reach.added.is_empty() {
            changes.push(format!("sealed to {}", reach.added.join(", ")));
        }
        if !reach.dropped.is_empty() {
            changes.push(format!(
                "no longer sealed to {}, whose certificate does not hold: what it opened stays with it",
                reach.dropped.join(", ")
            ));
        }
        notices.push(LoginNotice {
            text: format!("account {account}: {}", changes.join("; ")),
            account,
            kind: NoticeKind::Changed,
        });
    }
    Ok(notices)
}

/// Records that a sign-in is made at an address that is plain `http` beyond this computer, which a person said to allow.
/// It is written before the sign-in runs, whether it ends well or not.
///
/// # Errors
///
/// The audit.
pub fn audit_plain_http_sign_in(
    registry: &dyn RegistryBackend,
    actor: &str,
    account: &AccountRef,
    station: &str,
    now: f64,
) -> Result<(), AdminError> {
    audit_first(
        registry,
        actor,
        "pool.sign_in.plain_http",
        "",
        &account.to_string(),
        Some(format!("station:{station}")),
        now,
    )
}

/// Records which Stations a login is sealed to after a change, keeping its other standing.
fn note_stations(
    vault: &Vault,
    account: &AccountRef,
    revision: u64,
    stations: &BTreeSet<String>,
) -> Result<(), AdminError> {
    let names: Vec<String> = stations.iter().cloned().collect();
    vault.registry().change_login(account, &mut |state| {
        if let Some(state) = state
            && state.revision <= revision
        {
            state.revision = revision;
            state.stations.clone_from(&names);
        }
    })?;
    Ok(())
}

/// Seals `account`'s login to one more Station, as this Station can open it.
///
/// # Errors
///
/// [`AdminError::NotHolder`] when this Station cannot open it, the audit, or an uncertified
/// Station or one with no usable key.
pub fn add_station(
    vault: &Vault,
    actor: &str,
    account: &AccountRef,
    station: &Recipient,
    now: f64,
) -> Result<u64, AdminError> {
    let name = sealed_name(account);
    vault.open(&name)?;
    audit_first(
        vault.registry(),
        actor,
        "pool.login.station.add",
        "",
        &format!("{account} {}", station.station()),
        Some(format!("station:{}", vault.station())),
        now,
    )?;
    let mut stations = vault.open(&name)?.stations;
    let revision = vault.add_station(&name, station, now)?;
    stations.insert(station.station().to_owned());
    note_stations(vault, account, revision, &stations)?;
    Ok(revision)
}

/// Lets every certified Station hold `account`'s login from now on, sealing it to those that hold a certificate today.
///
/// # Errors
///
/// [`AdminError::NotHolder`] when this Station cannot open it, the audit, or those of [`reach_every`].
pub fn add_every_station(
    vault: &Vault,
    actor: &str,
    account: &AccountRef,
    now: f64,
) -> Result<Vec<LoginNotice>, AdminError> {
    vault.open(&sealed_name(account))?;
    audit_first(
        vault.registry(),
        actor,
        "pool.login.station.every",
        "",
        &account.to_string(),
        Some(format!("station:{}", vault.station())),
        now,
    )?;
    vault.registry().let_every_station_hold(account, true)?;
    let mut notices = reach_every(vault, now)?;
    notices.retain(|notice| notice.account == *account);
    Ok(notices)
}

/// Stops sealing `account`'s login to `station`, which drops that Station's copy. What it already
/// opened stays with it, so a login it held should be replaced. A login that was for every Station is from then on
/// for the ones left, by name.
///
/// # Errors
///
/// [`AdminError::NotHolder`] when this Station cannot open it, the audit, or the last Station.
pub fn remove_station(
    vault: &Vault,
    actor: &str,
    account: &AccountRef,
    station: &str,
    now: f64,
) -> Result<u64, AdminError> {
    let name = sealed_name(account);
    vault.open(&name)?;
    audit_first(
        vault.registry(),
        actor,
        "pool.login.station.remove",
        "",
        &format!("{account} {station}"),
        Some(format!("station:{}", vault.station())),
        now,
    )?;
    let mut stations = vault.open(&name)?.stations;
    let revision = sealing_for(vault, account, false, || {
        Ok(vault.remove_station(&name, station, now)?)
    })?;
    stations.remove(station);
    note_stations(vault, account, revision, &stations)?;
    Ok(revision)
}

/// Forgets `account`'s login: the sealed value and what the Registry kept of its standing. Needs
/// no key, so any host with the Registry can.
///
/// # Errors
///
/// [`AdminError::NoLogin`] when there is none, or the audit.
pub fn forget_login(
    registry: &dyn RegistryBackend,
    actor: &str,
    station: &str,
    account: &AccountRef,
    now: f64,
) -> Result<(), AdminError> {
    if !standing::holds_login(registry, account)? {
        return Err(AdminError::NoLogin);
    }
    audit_first(
        registry,
        actor,
        "pool.login.forget",
        "",
        &account.to_string(),
        Some(format!("station:{station}")),
        now,
    )?;
    standing::forget(registry, account)?;
    Ok(())
}

/// Signs `account`'s login out at its provider with the account's `logout_command`, run in a
/// throwaway home under `scratch`, then forgets it. When the command does not end with success the
/// login is kept.
///
/// # Errors
///
/// [`AdminError::NoSignOut`] when the account declares no command (nothing is changed),
/// [`AdminError::NotHolder`], [`AdminError::SignOut`], or those of [`forget_login`].
pub fn sign_out_and_forget(
    vault: &Vault,
    commands: Commands<'_>,
    actor: &str,
    account: &AccountRef,
    declared: &Account,
    now: f64,
) -> Result<(), AdminError> {
    let Commands {
        renewer,
        scratch,
        timeout,
    } = commands;
    if declared.logout().is_empty() {
        return Err(AdminError::NoSignOut);
    }
    let opened = vault.open(&sealed_name(account))?;
    let login = LoginFiles::from_value(&opened.value).ok_or(VaultError::Unreadable)?;
    audit_first(
        vault.registry(),
        actor,
        "pool.login.sign_out",
        "",
        &account.to_string(),
        Some(format!("station:{}", vault.station())),
        now,
    )?;
    std::fs::create_dir_all(scratch)?;
    let home = tempfile::Builder::new()
        .prefix("renewing-")
        .tempdir_in(scratch)?;
    login.write(home.path()).map_err(LoginError::from)?;
    let end = renewer.sign_out(declared, home.path(), timeout);
    drop(home);
    if end != RenewEnd::Success {
        return Err(AdminError::SignOut(match end {
            RenewEnd::Failed(Some(code)) => format!("its command exited with code {code}"),
            RenewEnd::Failed(None) => "its command was stopped by a signal".to_owned(),
            RenewEnd::NotRun(reason) | RenewEnd::Refused(reason) => reason,
            RenewEnd::Success => unreachable!("handled above"),
        }));
    }
    forget_login(vault.registry(), actor, vault.station(), account, now)
}

/// Makes the requests waiting on logins this Station holds, oldest first, each audited before it
/// is made and cleared once it is done. One that cannot be made at all (a Station with no key, the
/// last Station, a sign-out that failed) is cleared with its reason on the login; one that only
/// waits (an account this Station does not declare, a lost race) stays for the next round.
///
/// # Errors
///
/// When the Registry cannot be read.
pub fn apply_requests(
    vault: &Vault,
    logins: &[(AccountRef, &Account)],
    commands: Commands<'_>,
    now: f64,
) -> io::Result<Vec<LoginNotice>> {
    let states = vault.registry().accounts()?;
    let mut notices = Vec::new();
    for state in &states {
        let Some(login) = state.login.as_ref().filter(|login| {
            !login.requests.is_empty() && login.stations.iter().any(|s| s == vault.station())
        }) else {
            continue;
        };
        let account = &state.account;
        for asked in &login.requests {
            let done = make(vault, logins, commands, account, asked, now);
            let Some(outcome) = done else {
                continue;
            };
            let text = match &outcome {
                Ok(text) => text.clone(),
                Err(error) => format!("{} was not made: {error}", describe(&asked.action)),
            };
            let result = match outcome {
                Ok(_) => None,
                Err(error) => Some(format!("{} failed: {error}", describe(&asked.action))),
            };
            let cleared = vault.registry().change_login(account, &mut |state| {
                if let Some(state) = state {
                    state.requests.retain(|known| known != asked);
                    if let Some(result) = &result {
                        state.last_result = Some(result.clone());
                        state.last_attempt_at = Some(now);
                    }
                }
            });
            if let Err(error) = cleared {
                tracing::warn!(%error, "account {account}'s request was not cleared");
            }
            notices.push(LoginNotice {
                account: account.clone(),
                kind: NoticeKind::Changed,
                text: format!("account {account}: {text}"),
            });
        }
    }
    Ok(notices)
}

/// Makes one request: `None` when it must wait, else how it ended.
fn make(
    vault: &Vault,
    logins: &[(AccountRef, &Account)],
    commands: Commands<'_>,
    account: &AccountRef,
    asked: &LoginRequest,
    now: f64,
) -> Option<Result<String, AdminError>> {
    let actor = format!("station:{}", vault.station());
    let by = &asked.by;
    match &asked.action {
        LoginRequestAction::AddStation { station } => {
            match add_station(vault, &actor, account, &Recipient::named(station), now) {
                Err(AdminError::Login(LoginError::Vault(VaultError::Conflict { .. }))) => None,
                other => {
                    Some(other.map(|_| format!("sealed to Station {station:?}, asked by {by}")))
                }
            }
        }
        LoginRequestAction::RemoveStation { station } => {
            match remove_station(vault, &actor, account, station, now) {
                Err(AdminError::Login(LoginError::Vault(VaultError::Conflict { .. }))) => None,
                other => Some(
                    other
                        .map(|_| format!("no longer sealed to Station {station:?}, asked by {by}")),
                ),
            }
        }
        LoginRequestAction::SignOutAndForget => {
            let (_, declared) = logins.iter().find(|(known, _)| known == account)?;
            Some(
                sign_out_and_forget(vault, commands, &actor, account, declared, now)
                    .map(|()| format!("signed out at the provider and forgotten, asked by {by}")),
            )
        }
    }
}

#[cfg(test)]
mod tests;
