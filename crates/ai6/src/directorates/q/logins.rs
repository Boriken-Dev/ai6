//! Harness logins kept sealed in the Registry: a login's files, what a Run's home does with
//! them, and the renewal round.
//!
//! Harnesses do their own refreshing, so AI6 keeps no provider's token endpoint. A login is a set
//! of files sealed together as one value. A Run gets a copy in a home of its own; when its
//! harness renews it, the new copy goes back under a revision check, and when another Station's
//! does, the Run's files are rewritten in place. A renewal round renews a login before it ends
//! by running that CLI's own command in a throwaway home.
//!
//! What a harness writes is not trusted to be a login: one whose refresh was refused deletes its
//! file (Grok 1.0.70) or blanks its tokens (Claude Code 2.1.318), and a command's exit status does
//! not show it (Grok exits 0). So only the files decide, a copy that lost anything a login had or
//! ends earlier never replaces the one in the Registry, and the Run's files are put back.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use zeroize::{Zeroize, Zeroizing};

use super::pools::{Account, AccountKind, AccountPool};
use super::sealing::{Recipient, Vault, VaultError};
use super::sign_in::SignedIn;
use crate::backoff::Backoff;
use crate::bounds::Limit;
use crate::directorates::registry::accounts::{AccountRef, LoginState, RenewalLease};
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::sealed::SealedExpect;
use crate::station::limits::AccountLimits;

pub use super::login_standing::sealed_name;

/// The files of one login, by path relative to a home. `Debug` shows the paths alone, and the bytes
/// are overwritten when it is dropped.
#[derive(Default, Clone, PartialEq, Eq)]
pub struct LoginFiles(BTreeMap<String, Vec<u8>>);

impl fmt::Debug for LoginFiles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl Drop for LoginFiles {
    fn drop(&mut self) {
        self.0.values_mut().for_each(Zeroize::zeroize);
    }
}

impl LoginFiles {
    /// Reads `files` from `home`; a file that is not there is left out, and so is one reached
    /// through a link or larger than `largest`, since a Run's commands can put anything in
    /// its home and what is read here is sealed for other Stations. Nothing else is read.
    ///
    /// # Errors
    ///
    /// Any failure but a missing file, naming the path.
    pub fn read(home: &Path, files: &[String], largest: Limit) -> io::Result<Self> {
        let mut read = BTreeMap::new();
        for file in files {
            let path = home.join(file);
            let plain = plain_path(home, Path::new(file))
                && std::fs::symlink_metadata(&path)
                    .is_ok_and(|found| found.is_file() && largest.allows(found.len()));
            if !plain {
                continue;
            }
            match std::fs::read(&path) {
                Ok(bytes) => {
                    read.insert(file.clone(), bytes);
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(io::Error::new(
                        error.kind(),
                        format!("{}: {error}", path.display()),
                    ));
                }
            }
        }
        Ok(Self(read))
    }

    /// A login of the one file `file` holding `bytes`.
    pub fn from_file(file: &str, bytes: Vec<u8>) -> Self {
        Self(BTreeMap::from([(file.to_owned(), bytes)]))
    }

    /// Writes each file under `home` readable only by this user, each replaced whole, so a harness
    /// reading one sees the old login or the new.
    ///
    /// # Errors
    ///
    /// When a directory or file cannot be made, naming the path.
    pub fn write(&self, home: &Path) -> io::Result<()> {
        for (file, bytes) in &self.0 {
            let path = home.join(file);
            let at = |error: io::Error| {
                io::Error::new(error.kind(), format!("{}: {error}", path.display()))
            };
            // The file itself may be a link: replacing it leaves what it pointed at alone.
            if !plain_path(home, Path::new(file).parent().unwrap_or(Path::new(""))) {
                return Err(at(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a link stands in its way",
                )));
            }
            let parent = path.parent().unwrap_or(home);
            std::fs::create_dir_all(parent).map_err(at)?;
            private_dirs(home, parent).map_err(at)?;
            crate::private_file::replace(&path, bytes).map_err(at)?;
        }
        Ok(())
    }

    /// The paths of the files, relative to a home.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    /// The bytes of `file`.
    pub fn get(&self, file: &str) -> Option<&[u8]> {
        self.0.get(file).map(Vec::as_slice)
    }

    /// The files as the sealed value's text. The ordered map is the original
    /// ciphertext payload: each filename maps to the base64 of the exact file bytes.
    pub(crate) fn to_value(&self) -> Zeroizing<String> {
        let base64 = base64::engine::general_purpose::STANDARD;
        let files: BTreeMap<_, _> = self
            .0
            .iter()
            .map(|(file, bytes)| (file, EncodedLoginFile(base64.encode(bytes))))
            .collect();
        Zeroizing::new(serde_json::to_string(&files).expect("filenames and base64 serialize"))
    }

    pub(crate) fn from_value(value: &str) -> Option<Self> {
        let base64 = base64::engine::general_purpose::STANDARD;
        let files: BTreeMap<String, EncodedLoginFile> = serde_json::from_str(value).ok()?;
        let mut login = Self(BTreeMap::new());
        for (file, encoded) in files {
            login.0.insert(file, base64.decode(&encoded.0).ok()?);
        }
        Some(login)
    }

    /// A digest of every file: what tells a home's copy has changed.
    fn digest(&self) -> String {
        let mut digest = Sha256::new();
        for (file, bytes) in &self.0 {
            digest.update((file.len() as u64).to_be_bytes());
            digest.update(file.as_bytes());
            digest.update((bytes.len() as u64).to_be_bytes());
            digest.update(bytes);
        }
        data_encoding::HEXLOWER.encode(&digest.finalize())
    }

    /// When the login ends, as Unix seconds, when its files say: the earliest `expires_at`,
    /// `expiresAt` or `expiry` they hold (a number in seconds or milliseconds, or RFC 3339), else
    /// the earliest `exp` of an access token that is a JWT.
    pub fn expires_at(&self) -> Option<f64> {
        let mut named = None;
        let mut token = None;
        for bytes in self.0.values() {
            if let Some(document) = HarnessLoginDocument::read(bytes) {
                scan_expiry(document.root(), &mut named, &mut token);
            }
        }
        named.or(token)
    }

    /// Why this copy is no login to keep, given the copy it would replace; `None` when it can be
    /// kept. A file gone or empty, a file that was JSON and is not, and a text the old copy held
    /// that is now empty or gone are what a harness that was refused leaves behind.
    fn fault_against(&self, older: &Self, files: &[String]) -> Option<&'static str> {
        for file in files {
            let Some(bytes) = self.0.get(file).filter(|bytes| !bytes.is_empty()) else {
                return Some("its harness removed its login file");
            };
            let Some(old) = older
                .0
                .get(file)
                .and_then(|old| HarnessLoginDocument::read(old))
            else {
                continue;
            };
            let Some(new) = HarnessLoginDocument::read(bytes) else {
                return Some("its login file is not whole");
            };
            if lost_text(Some(old.root()), Some(new.root())) {
                return Some("its harness blanked its login");
            }
        }
        None
    }

    /// [`LoginFiles::fault_against`] for a copy a Run's own commands could have written: one that names another
    /// account, or holds an API key the older copy had not, is no copy to keep either.
    fn planted_against(&self, older: &Self, files: &[String]) -> Option<&'static str> {
        self.fault_against(older, files).or_else(|| {
            files.iter().find_map(|file| {
                let old = HarnessLoginDocument::read(older.0.get(file)?)?;
                let new = HarnessLoginDocument::read(self.0.get(file)?)?;
                if gained_api_key(Some(old.root()), new.root()) {
                    Some("its login gained an API key")
                } else if names_another_account(old.root(), new.root()) {
                    Some("its login names another account")
                } else {
                    None
                }
            })
        })
    }
}

/// Whether no part of `file` under `home` is a link, so what is read or written there is the home's
/// own and not whatever a Run pointed it at.
fn plain_path(home: &Path, file: &Path) -> bool {
    let mut path = home.to_path_buf();
    for part in file.components() {
        path.push(part);
        match std::fs::symlink_metadata(&path) {
            Ok(found) if found.file_type().is_symlink() => return false,
            Ok(_) => {}
            Err(_) => return true,
        }
    }
    true
}

#[derive(Serialize, Deserialize)]
#[serde(transparent)]
struct EncodedLoginFile(String);

impl Drop for EncodedLoginFile {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Inspection parses a copy of the harness's own document. The vault and the
/// harness always receive the original bytes, including unknown members.
#[derive(Deserialize)]
#[serde(transparent)]
// typed-boundary: free-form the harness's own login document, which the vault keeps as it came
struct HarnessLoginDocument(serde_json::Value);

impl HarnessLoginDocument {
    fn read(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }

    fn root(&self) -> LoginNode<'_> {
        LoginNode(&self.0)
    }
}

impl Drop for HarnessLoginDocument {
    fn drop(&mut self) {
        use serde_json::Value::{Array, Object, String};
        let mut pending = vec![&mut self.0];
        while let Some(node) = pending.pop() {
            match node {
                String(text) => text.zeroize(),
                Array(items) => pending.extend(items),
                Object(fields) => pending.extend(fields.values_mut()),
                _ => {}
            }
        }
    }
}

/// A view of the opaque harness body. The readers below project only login
/// credentials, identity and expiry from it.
#[derive(Clone, Copy)]
// typed-boundary: free-form a borrowed view of the harness's own login document
struct LoginNode<'a>(&'a serde_json::Value);

impl<'a> LoginNode<'a> {
    fn members(self) -> impl Iterator<Item = (&'a str, Self)> {
        self.0
            .as_object()
            .into_iter()
            .flatten()
            .map(|(key, node)| (key.as_str(), Self(node)))
    }

    fn items(self) -> impl Iterator<Item = Self> {
        self.0.as_array().into_iter().flatten().map(Self)
    }

    fn member(self, key: &str) -> Option<Self> {
        self.0.get(key).map(Self)
    }

    fn text(self) -> Option<&'a str> {
        self.0.as_str()
    }

    fn has_text(self) -> bool {
        self.text().is_some_and(|text| !text.is_empty())
    }

    fn expiry(self) -> Option<f64> {
        if let Some(number) = self.0.as_f64() {
            // An epoch past year 5000 in seconds is written in milliseconds.
            return Some(if number > 1e11 {
                number / 1000.0
            } else {
                number
            });
        }
        let parsed = time::OffsetDateTime::parse(
            self.text()?,
            &time::format_description::well_known::Rfc3339,
        )
        .ok()?;
        Some(parsed.unix_timestamp_nanos() as f64 / 1e9)
    }
}

/// Whether a previously nonempty token is empty or gone, including the
/// token Grok writes under `key`. Harness versions may change other fields.
fn lost_text(old: Option<LoginNode<'_>>, new: Option<LoginNode<'_>>) -> bool {
    old.into_iter()
        .flat_map(LoginNode::members)
        .any(|(key, value)| {
            let replacement = new.and_then(|node| node.member(key));
            (names_token(key) && value.has_text() && !replacement.is_some_and(LoginNode::has_text))
                || lost_text(Some(value), replacement)
        })
}

fn names_token(key: &str) -> bool {
    key == "key" || key.to_ascii_lowercase().contains("token")
}

/// The account names a harness writes, indexed by location in its document or JWT claims.
type LoginIdentities = BTreeMap<String, Zeroizing<String>>;

fn identities(node: LoginNode<'_>) -> LoginIdentities {
    let mut found = BTreeMap::new();
    collect_identities(node, "", &mut found);
    found
}

fn collect_identities(node: LoginNode<'_>, path: &str, found: &mut LoginIdentities) {
    const NAMES: [&str; 9] = [
        "account_id",
        "accountId",
        "accountUuid",
        "chatgpt_account_id",
        "chatgpt_user_id",
        "email",
        "emailAddress",
        "sub",
        "user_id",
    ];
    for (key, value) in node.members() {
        let here = format!("{path}/{key}");
        match value.text() {
            Some(text) if NAMES.contains(&key) => {
                found.insert(here, Zeroizing::new(text.to_owned()));
            }
            Some(text)
                if matches!(key, "id_token" | "idToken" | "access_token" | "accessToken") =>
            {
                if let Some(claims) = jwt_claims(text) {
                    collect_identities(claims.root(), &here, found);
                }
            }
            _ => collect_identities(value, &here, found),
        }
    }
    for (index, value) in node.items().enumerate() {
        collect_identities(value, &format!("{path}/{index}"), found);
    }
}

/// The claims are unverified hints for identity and renewal. The provider verifies the token. Read by the
/// harness crates' own reader, so a token has one way of being read.
fn jwt_claims(token: &str) -> Option<HarnessLoginDocument> {
    coqui_acp_harness::account::jwt_claims(token).map(HarnessLoginDocument)
}

/// Whether both name an account in the same place and the names differ. A harness that renews its login may leave out
/// the name its sign-in wrote, so a copy that names none is not another account's.
fn names_another_account(old: LoginNode<'_>, new: LoginNode<'_>) -> bool {
    let (old, new) = (identities(old), identities(new));
    old.iter().any(|(at, value)| {
        new.get(at)
            .is_some_and(|now| now.as_str() != value.as_str())
    })
}

/// A new API key could send every Run of the account to another account's quota.
fn gained_api_key(old: Option<LoginNode<'_>>, new: LoginNode<'_>) -> bool {
    new.members().any(|(key, value)| {
        let previous = old.and_then(|node| node.member(key));
        let lower = key.to_ascii_lowercase();
        (value.has_text()
            && (lower.contains("api_key") || lower.contains("apikey"))
            && !previous.is_some_and(LoginNode::has_text))
            || gained_api_key(previous, value)
    })
}

fn scan_expiry(node: LoginNode<'_>, named: &mut Option<f64>, token: &mut Option<f64>) {
    let earliest = |slot: &mut Option<f64>, at: f64| {
        *slot = Some(slot.map_or(at, |own: f64| own.min(at)));
    };
    for (key, value) in node.members() {
        match key {
            "expires_at" | "expiresAt" | "expiry" => {
                if let Some(at) = value.expiry() {
                    earliest(named, at);
                }
            }
            "access_token" | "accessToken" => {
                let expiration = value
                    .text()
                    .and_then(jwt_claims)
                    .and_then(|claims| claims.root().member("exp")?.0.as_f64());
                if let Some(at) = expiration {
                    earliest(token, at);
                }
            }
            _ => scan_expiry(value, named, token),
        }
    }
    for value in node.items() {
        scan_expiry(value, named, token);
    }
}

#[cfg(unix)]
fn private_dirs(home: &Path, leaf: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let mut dir = leaf;
    while dir.starts_with(home) {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        match dir.parent() {
            Some(parent) => dir = parent,
            None => break,
        }
    }
    Ok(())
}

/// Windows keeps the directories' inherited access list, logged where the account
/// is declared; the files in them have an access list of their own.
#[cfg(not(unix))]
fn private_dirs(_home: &Path, _leaf: &Path) -> io::Result<()> {
    Ok(())
}

/// Why a login could not be handled. Never holds a token: its files' contents reach no message.
#[derive(Debug)]
pub enum LoginError {
    /// The sealed value's.
    Vault(VaultError),
    /// A file.
    Io(io::Error),
    /// A login directory lacks a file the account names.
    Missing(String),
}

impl fmt::Display for LoginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Vault(error) => error.fmt(f),
            Self::Io(error) => error.fmt(f),
            Self::Missing(file) => write!(f, "the login has no file {file:?}"),
        }
    }
}

impl std::error::Error for LoginError {}

impl From<VaultError> for LoginError {
    fn from(error: VaultError) -> Self {
        Self::Vault(error)
    }
}

impl From<io::Error> for LoginError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// The most a login's file may hold: no more than the Registry would keep of it.
fn largest_file(vault: &Vault) -> Limit {
    vault.registry().limits().accounts.sealed_bytes
}

/// Seals the login in `dir` to `stations` as `account`'s, replacing one it had. Nothing is taken
/// from `dir`.
///
/// # Errors
///
/// A file `files` names is not there, or a Station's key cannot be used.
pub fn add_login(
    vault: &Vault,
    account: &AccountRef,
    dir: &Path,
    files: &[String],
    stations: &[Recipient],
    now: f64,
) -> Result<u64, LoginError> {
    let login = LoginFiles::read(dir, files, largest_file(vault))?;
    if let Some(file) = files.iter().find(|file| login.get(file).is_none()) {
        return Err(LoginError::Missing(file.clone()));
    }
    seal_login(vault, account, &login, stations, SealedExpect::Any, now)
}

/// Seals `login` to `stations` as `account`'s, replacing one it had, and records its standing. The login is whatever
/// its caller read or made: a harness's files from a home, or the credentials a provider's sign-in made.
///
/// # Errors
///
/// A Station's key cannot be used, the Registry refuses, or `expect` says what the account's sealed value is at and it
/// is another ([`VaultError::Conflict`]).
pub fn seal_login(
    vault: &Vault,
    account: &AccountRef,
    login: &LoginFiles,
    stations: &[Recipient],
    expect: SealedExpect,
    now: f64,
) -> Result<u64, LoginError> {
    let name = sealed_name(account);
    let revision = vault.seal_to(&name, &login.to_value(), stations, expect, now)?;
    let names: Vec<String> = stations
        .iter()
        .map(|station| station.station().to_owned())
        .collect();
    let expires_at = login.expires_at();
    vault
        .registry()
        .change_login(account, &mut |state| {
            *state = Some(LoginState {
                stations: names.clone(),
                revision,
                expires_at,
                renewed_at: Some(now),
                last_result: Some("added".to_owned()),
                last_attempt_at: Some(now),
                ..LoginState::default()
            });
        })
        .map_err(VaultError::from)?;
    // A login a person just added answers the provider's refusal of the one before it.
    vault
        .registry()
        .clear_sign_in_needed(account)
        .map_err(VaultError::from)?;
    Ok(revision)
}

/// Records `revision` of `account`'s login, with who it is sealed to now and when it ends; a
/// `renewed` one clears what failed before.
fn note_revision(
    vault: &Vault,
    account: &AccountRef,
    revision: u64,
    stations: &BTreeSet<String>,
    expires_at: Option<f64>,
    renewed: Option<f64>,
) -> Result<(), LoginError> {
    let names: Vec<String> = stations.iter().cloned().collect();
    vault
        .registry()
        .change_login(account, &mut |state| {
            let state = state.get_or_insert_with(LoginState::default);
            if state.revision > revision {
                return;
            }
            state.stations.clone_from(&names);
            state.revision = revision;
            state.expires_at = expires_at;
            if renewed.is_some() {
                state.renewed_at = renewed;
                state.checked_at = None;
                state.failures = 0;
                state.next_try = None;
                state.warned_at = None;
                state.needs_person = None;
                state.last_result = Some("renewed".to_owned());
                state.last_attempt_at = renewed;
            }
        })
        .map_err(VaultError::from)?;
    if renewed.is_some() {
        vault
            .registry()
            .clear_sign_in_needed(account)
            .map_err(VaultError::from)?;
    }
    Ok(())
}

/// What a home's copy and the Registry's are known to be, kept beside the home so a Station that
/// restarts can still tell what its harness renewed while it was down.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunLogin {
    /// The account.
    pub account: AccountRef,
    /// The files, relative to the home.
    pub files: Vec<String>,
    /// The Run's home.
    pub home: PathBuf,
    /// The revision the home's copy was last at.
    pub revision: u64,
    /// The revision its harness last started on.
    #[serde(default)]
    pub started: u64,
    /// Which account the Registry's login belongs to, as an [`AccountReader`] said when the home
    /// was written or a copy was first checked; a copy that reads as another is not kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    identity: Option<String>,
    /// Since when a copy the harness renewed has waited for an account read that could not be
    /// answered, as Unix seconds; kept so a Station that restarts still holds the home for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deferred_since: Option<u64>,
    /// Not before this time is the provider asked again after it could not answer.
    #[serde(skip)]
    retry_at: u64,
    /// The pool account's identity could not be read, so the last copy was kept unchecked.
    #[serde(skip)]
    kept_unchecked: bool,
    /// That has been announced for this home.
    #[serde(skip)]
    unchecked_announced: bool,
    digest: String,
}

/// Why an [`AccountReader`] has no account to name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadFailure {
    /// The provider answered, and refuses the login or names no account: a refused or expired
    /// token (401, 403), or a login or profile that is not what the provider issues.
    Refused(String),
    /// The provider could not answer now: the network failed, the request timed out, or it said
    /// to wait (429) or failed itself (5xx). Nothing is known about the login.
    Unavailable(String),
}

impl fmt::Display for ReadFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(why) | Self::Unavailable(why) => f.write_str(why),
        }
    }
}

/// Reads which account a login belongs to, with the login's own token, for a kind whose files
/// name none (Claude Code's hold only opaque tokens), so a copy a Run wrote back can be held to
/// the pool account's.
pub trait AccountReader: Send + Sync {
    /// The account `login` signs in as, in the provider's own words for it (an ID, never a token);
    /// `Ok(None)` when this kind of login cannot be asked, which leaves its copies unchecked.
    ///
    /// A pool account whose own login cannot be read ([`ReadFailure::Refused`], for example a
    /// token with no profile scope) is not asked about: its copies are kept unchecked and the
    /// Station warns once per home, naming the pool account.
    ///
    /// # Errors
    ///
    /// [`ReadFailure::Refused`]: a copy that is refused is not kept, and the Registry's login is
    /// put back in the home. [`ReadFailure::Unavailable`]: the copy is neither kept nor
    /// replaced; it stays in the home and the next look asks again. The words name no token.
    fn account_of(&self, login: &LoginFiles) -> Result<Option<String>, ReadFailure>;

    /// Applies `[accounts] login_read_timeout` and `login_read_bytes` to the reads after this one.
    fn set_limits(&self, _limits: &crate::station::limits::AccountLimits) {}
}

/// The reader of a Station that has none for a kind: no copy of it is checked.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoAccountReader;

impl AccountReader for NoAccountReader {
    fn account_of(&self, _login: &LoginFiles) -> Result<Option<String>, ReadFailure> {
        Ok(None)
    }
}

/// What the account check made of a copy.
enum Verdict {
    Keep,
    Restore(&'static str),
    Wait(&'static str),
}

/// What one look at a home did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Synced {
    /// Nothing had changed.
    Unchanged,
    /// The harness renewed the login, and the new copy reached the Registry as this revision.
    Renewed(u64),
    /// Another Station's renewal reached the home as this revision.
    Rewritten(u64),
    /// What the harness left was not kept, for this reason; the home holds this revision again.
    Restored(u64, &'static str),
    /// A copy the harness renewed is neither kept nor replaced: its account could not be asked
    /// now (`first`: for the first time). It stays in the home and a later look asks again.
    Waiting {
        /// Why it waits.
        reason: &'static str,
        /// Whether this is the first look to wait.
        first: bool,
    },
}

impl RunLogin {
    /// Writes `account`'s current login under `home`.
    ///
    /// # Errors
    ///
    /// When it cannot be opened, or written.
    pub fn materialize(
        vault: &Vault,
        account: &AccountRef,
        files: &[String],
        home: &Path,
    ) -> Result<Self, LoginError> {
        Self::materialize_read(vault, account, files, home, &NoAccountReader)
    }

    /// [`RunLogin::materialize`], noting which account the login is, as `reader` says, so the copies
    /// the Run writes back are held to it.
    ///
    /// # Errors
    ///
    /// When it cannot be opened, or written.
    pub fn materialize_read(
        vault: &Vault,
        account: &AccountRef,
        files: &[String],
        home: &Path,
        reader: &dyn AccountReader,
    ) -> Result<Self, LoginError> {
        let opened = vault.open(&sealed_name(account))?;
        let login = LoginFiles::from_value(&opened.value).ok_or(VaultError::Unreadable)?;
        if let Some(file) = files.iter().find(|file| login.get(file).is_none()) {
            return Err(LoginError::Missing(file.clone()));
        }
        login.write(home)?;
        let written = Self {
            account: account.clone(),
            files: files.to_vec(),
            home: home.to_path_buf(),
            revision: opened.revision,
            started: opened.revision,
            identity: reader.account_of(&login).ok().flatten(),
            deferred_since: None,
            retry_at: 0,
            kept_unchecked: false,
            unchecked_announced: false,
            digest: login.digest(),
        };
        written.save()?;
        Ok(written)
    }

    fn state_path(home: &Path) -> PathBuf {
        let mut name = home.as_os_str().to_owned();
        name.push(".login.json");
        PathBuf::from(name)
    }

    fn save(&self) -> io::Result<()> {
        let path = Self::state_path(&self.home);
        let bytes = serde_json::to_vec(self).map_err(io::Error::other)?;
        crate::private_file::replace(&path, &bytes)
    }

    /// Notes that a harness starts on the home's copy as it is now.
    pub fn harness_starts(&mut self) {
        self.started = self.revision;
    }

    /// What a Station that restarted kept about `home`; `None` when it kept nothing.
    pub fn recall(home: &Path) -> Option<Self> {
        let bytes = std::fs::read(Self::state_path(home)).ok()?;
        serde_json::from_slice(&bytes)
            .inspect_err(|_| {
                // Not read past: a field this version does not know may say the copy is not to be kept.
                tracing::warn!(
                    "what this Station kept about the login in {} cannot be read by this version, so a login renewed \
                     there is not taken back",
                    home.display()
                );
            })
            .ok()
    }

    /// Removes the home and what is kept beside it.
    ///
    /// # Errors
    ///
    /// What removing them failed with.
    pub fn remove(&self) -> io::Result<()> {
        match std::fs::remove_dir_all(&self.home) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        match std::fs::remove_file(Self::state_path(&self.home)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// What `reader` makes of `copy`: kept when it is the pool account's or the kind cannot be
    /// asked, put back when it is another account's or refused, and waited on when the provider
    /// cannot answer now. The pool account is who the Registry's login `held` signed in as when
    /// the home was written, else as it reads now; one that cannot be read leaves copies
    /// unchecked ([`RunLogin::take_unchecked_warning`]).
    fn account_verdict(
        &mut self,
        reader: &dyn AccountReader,
        copy: &LoginFiles,
        held: &LoginFiles,
    ) -> Verdict {
        if self.identity.is_none() {
            match reader.account_of(held) {
                Ok(identity) => self.identity = identity,
                Err(ReadFailure::Unavailable(_)) => {
                    return Verdict::Wait("the pool account's login could not be asked now");
                }
                Err(ReadFailure::Refused(_)) => {
                    self.kept_unchecked = true;
                    return Verdict::Keep;
                }
            }
        }
        let Some(wanted) = self.identity.as_deref() else {
            return Verdict::Keep;
        };
        match reader.account_of(copy) {
            Ok(Some(found)) if found == wanted => Verdict::Keep,
            Ok(Some(_)) => Verdict::Restore("its login is another account's"),
            Ok(None) | Err(ReadFailure::Refused(_)) => {
                Verdict::Restore("its account could not be read")
            }
            Err(ReadFailure::Unavailable(_)) => Verdict::Wait("its account could not be asked now"),
        }
    }

    /// Whether the last copy was kept without a check because the pool account's own login could
    /// not be read; true once per home, so the Station warns once.
    pub fn take_unchecked_warning(&mut self) -> bool {
        let warn = self.kept_unchecked && !self.unchecked_announced;
        if warn {
            self.unchecked_announced = true;
        }
        warn
    }

    /// Since when a renewed copy has waited for a read, as Unix seconds; `None` when none waits.
    #[must_use]
    pub fn deferred_since(&self) -> Option<f64> {
        self.deferred_since.map(|since| since as f64)
    }

    /// Writes the current login over the home's copy, keeping nothing the harness left.
    fn rewrite(&mut self, opened: &super::sealing::Opened) -> Result<LoginFiles, LoginError> {
        let login = LoginFiles::from_value(&opened.value).ok_or(VaultError::Unreadable)?;
        login.write(&self.home)?;
        self.revision = opened.revision;
        self.deferred_since = None;
        self.digest = login.digest();
        self.save()?;
        Ok(login)
    }

    /// One look at the home: a renewed copy goes back under the revision check, and a newer
    /// revision comes to the home. `registry_revision` is what the Registry holds now, when the
    /// caller has read it.
    ///
    /// # Errors
    ///
    /// When the home or the Registry fails; the next look tries again.
    pub fn sync(
        &mut self,
        vault: &Vault,
        registry_revision: Option<u64>,
        now: f64,
    ) -> Result<Synced, LoginError> {
        self.sync_read(
            vault,
            registry_revision,
            now,
            &NoAccountReader,
            Duration::ZERO,
        )
    }

    /// [`RunLogin::sync`], keeping a renewed copy only when `reader` says it is the pool account's
    /// ([`AccountReader`]). A copy of another account, or one whose account cannot be read, leaves
    /// the Registry's login and the home restored to it. A reader that could not answer is asked
    /// again no sooner than `read_retry` later (`[accounts] login_read_retry`).
    ///
    /// # Errors
    ///
    /// When the home or the Registry fails; the next look tries again.
    pub fn sync_read(
        &mut self,
        vault: &Vault,
        registry_revision: Option<u64>,
        now: f64,
        reader: &dyn AccountReader,
        read_retry: Duration,
    ) -> Result<Synced, LoginError> {
        let on_disk = LoginFiles::read(&self.home, &self.files, largest_file(vault))?;
        if on_disk.digest() == self.digest {
            if registry_revision.is_none_or(|held| held == self.revision) {
                return Ok(Synced::Unchanged);
            }
            let opened = vault.open(&sealed_name(&self.account))?;
            self.rewrite(&opened)?;
            return Ok(Synced::Rewritten(opened.revision));
        }
        let name = sealed_name(&self.account);
        let held = vault.open(&name)?;
        let current = LoginFiles::from_value(&held.value).ok_or(VaultError::Unreadable)?;
        if let Some(fault) = on_disk.planted_against(&current, &self.files) {
            self.rewrite(&held)?;
            return Ok(Synced::Restored(held.revision, fault));
        }
        let (ours, theirs) = (on_disk.expires_at(), current.expires_at());
        if let (Some(ours), Some(theirs)) = (ours, theirs)
            && ours < theirs
        {
            self.rewrite(&held)?;
            return Ok(Synced::Restored(
                held.revision,
                "it ends sooner than the Registry's",
            ));
        }
        // A copy made from a revision since replaced is kept only if it plainly ends later, or if the newer
        // revision only changed who holds the login.
        let newest = held.revision == self.revision
            || current.digest() == self.digest
            || matches!((ours, theirs), (Some(ours), Some(theirs)) if ours > theirs);
        if !newest {
            self.rewrite(&held)?;
            return Ok(Synced::Restored(
                held.revision,
                "another Station's renewal reached the Registry first",
            ));
        }
        if (now as u64) < self.retry_at {
            return Ok(Synced::Waiting {
                reason: "the provider could not answer a moment ago",
                first: false,
            });
        }
        self.kept_unchecked = false;
        match self.account_verdict(reader, &on_disk, &current) {
            Verdict::Keep => {}
            Verdict::Restore(fault) => {
                self.deferred_since = None;
                self.rewrite(&held)?;
                return Ok(Synced::Restored(held.revision, fault));
            }
            Verdict::Wait(reason) => {
                self.retry_at = (now + read_retry.as_secs_f64()) as u64;
                let first = self.deferred_since.is_none();
                if first {
                    self.deferred_since = Some(now as u64);
                    self.save()?;
                }
                return Ok(Synced::Waiting { reason, first });
            }
        }
        self.deferred_since = None;
        match vault.replace(&name, &on_disk.to_value(), held.revision, now) {
            Ok(revision) => {
                self.revision = revision;
                self.digest = on_disk.digest();
                self.save()?;
                note_revision(
                    vault,
                    &self.account,
                    revision,
                    &held.stations,
                    ours,
                    Some(now),
                )?;
                Ok(Synced::Renewed(revision))
            }
            // Beaten since the read: the next look sees which copy is newest.
            Err(VaultError::Conflict { .. }) => Ok(Synced::Unchanged),
            Err(error) => Err(error.into()),
        }
    }
}

/// How a renewal command ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenewEnd {
    /// It exited with success.
    Success,
    /// It exited otherwise, with its code when it had one.
    Failed(Option<i32>),
    /// It could not start, or was killed at its time limit.
    NotRun(String),
    /// Its provider says the login is gone (a refresh token it refuses) or may not be renewed as it stands: only a
    /// person signing in again helps, so the login needs one at once.
    Refused(String),
}

/// Runs a login's renewal command. What it prints is never read: it could hold a token.
pub trait LoginRenewer: Send + Sync {
    /// Whether this renewer can renew `account`'s login with no model turn: by default, when the
    /// account names a `renew_command`.
    fn can_renew(&self, account: &Account) -> bool {
        !account.renewal().is_empty()
    }

    /// Runs `account`'s command with `home` as its home, for no longer than `timeout`.
    fn renew(&self, account: &Account, home: &Path, timeout: Duration) -> RenewEnd;

    /// Runs `account`'s sign-out command the same way, to end the login at its provider.
    fn sign_out(&self, account: &Account, home: &Path, timeout: Duration) -> RenewEnd {
        let _ = (account, home, timeout);
        RenewEnd::NotRun("no sign-out command".to_owned())
    }
}

/// Runs the command with `HOME` (and `USERPROFILE`) at the throwaway home, the account's
/// `renew_env`, the Station's `PATH` unless that names one, and on Windows what a process needs to
/// start. A harness's other variables stay out, so no other login can be reached.
#[derive(Debug, Clone, Copy, Default)]
pub struct CommandRenewer;

impl LoginRenewer for CommandRenewer {
    fn renew(&self, account: &Account, home: &Path, timeout: Duration) -> RenewEnd {
        run_command(account.renewal(), account.renewal_env(), home, timeout)
    }

    fn sign_out(&self, account: &Account, home: &Path, timeout: Duration) -> RenewEnd {
        run_command(account.logout(), &BTreeMap::new(), home, timeout)
    }
}

fn run_command(
    argv: &[String],
    env: &BTreeMap<String, String>,
    home: &Path,
    timeout: Duration,
) -> RenewEnd {
    let Some((program, arguments)) = argv.split_first() else {
        return RenewEnd::NotRun("no command".to_owned());
    };
    // The harness the login is of, found where a Run of it is.
    let path: BTreeMap<String, String> = std::env::var("PATH")
        .map(|path| ("PATH".to_owned(), path))
        .into_iter()
        .chain(env.clone())
        .collect();
    let mut command = Command::new(crate::directorates::section_00::programs::start_name(
        program, &path,
    ));
    command
        .args(arguments)
        .current_dir(home)
        .env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for name in ["PATH", "SYSTEMROOT", "TEMP", "TMP", "WINDIR"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command.envs(env);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return RenewEnd::NotRun(format!("{program}: {error}")),
    };
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return RenewEnd::Success,
            Ok(Some(status)) => return RenewEnd::Failed(status.code()),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return RenewEnd::NotRun(format!("{program} did not finish within {timeout:?}"));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(error) => return RenewEnd::NotRun(format!("{program}: {error}")),
        }
    }
}

/// A login's standing, for what a round says to people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoticeKind {
    /// A Station was leased its renewal.
    Leased(String),
    /// It was renewed.
    Renewed,
    /// A renewal ran and left it as it was.
    Unchanged,
    /// A renewal failed; another comes after the backoff.
    Failed,
    /// It will not renew without a person.
    NeedsPerson,
    /// It may lapse, and nothing can renew it with no model turn.
    MayLapse,
    /// A person's request to add or remove a Station, or to sign out, was made.
    Changed,
}

/// One thing a round did or found. The text names files and exit codes, never their contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginNotice {
    /// The account.
    pub account: AccountRef,
    /// What happened.
    pub kind: NoticeKind,
    /// As a person reads it.
    pub text: String,
}

/// Whether a round should renew this login at `now`: its known end is within `renew_within`, or
/// where that cannot be read its last renewal is `renew_after` old, and no backoff or person stands
/// in the way.
pub fn renewal_due(login: &LoginState, limits: &AccountLimits, now: f64) -> bool {
    if login.needs_person.is_some() || login.next_try.is_some_and(|next| next > now) {
        return false;
    }
    match login.expires_at {
        Some(end) => end - now <= limits.renew_within.0.as_secs_f64(),
        None => {
            let last = login.renewed_at.into_iter().chain(login.checked_at);
            last.fold(f64::NEG_INFINITY, f64::max) + limits.renew_after.0.as_secs_f64() <= now
        }
    }
}

/// The instant a login round is run at: the Registry's own clock, which is the database's in one, so that
/// the renewal lease [`assign_renewals`] grants and the wait [`run_leases`] sets after a failure are the same
/// span whichever Station's clock is ahead or behind; the Station's own `station_now` in a Registry of files, or
/// when the database cannot be asked (the round's first read then fails and it does not run). Both functions
/// take the instant as given, so that a caller with a clock of its own can drive them.
pub fn round_clock(registry: &dyn RegistryBackend, station_now: f64) -> f64 {
    registry.registry_clock(station_now).unwrap_or(station_now)
}

/// The logins of `pools`: the accounts that keep one, and whether a command can renew each.
pub fn login_accounts<'a>(
    pools: impl IntoIterator<Item = &'a AccountPool>,
) -> Vec<(AccountRef, &'a Account)> {
    let mut accounts = Vec::new();
    for pool in pools {
        for account in pool.accounts() {
            if (account.kind() == AccountKind::HarnessLogin || account.signs_in())
                && account.keeps_login_files()
            {
                accounts.push((AccountRef::new(pool.id(), account.name()), account));
            }
        }
    }
    accounts
}

/// The Headquarters Station's round: for each login that is due, grants one Station its renewal
/// lease, this one when the login names it, else the first named Station in `live`. A login the
/// `renewer` cannot renew is left to its next real use, and a person is told it may lapse.
///
/// A lease is one Registry write that fails when another is still good, so however many Stations
/// believe they are Headquarters, one holds it. The round's state is the Registry's: the next
/// Headquarters carries on where this one stopped.
///
/// # Errors
///
/// When the Registry cannot be read.
pub fn assign_renewals(
    registry: &dyn RegistryBackend,
    logins: &[(AccountRef, &Account)],
    renewer: &dyn LoginRenewer,
    headquarters: &str,
    live: &[String],
    limits: &AccountLimits,
    now: f64,
) -> io::Result<Vec<LoginNotice>> {
    let states = registry.accounts()?;
    let mut notices = Vec::new();
    for (reference, account) in logins {
        let Some(login) = states
            .iter()
            .find(|state| state.account == *reference)
            .and_then(|state| state.login.as_ref())
        else {
            continue;
        };
        if !renewal_due(login, limits, now) || login.leased_at(now).is_some() {
            continue;
        }
        if !renewer.can_renew(account) {
            let warned = login
                .warned_at
                .is_some_and(|at| at + limits.renew_after.0.as_secs_f64() > now);
            if !warned {
                registry.change_login(reference, &mut |state| {
                    if let Some(state) = state {
                        state.warned_at = Some(now);
                    }
                })?;
                notices.push(LoginNotice {
                    account: reference.clone(),
                    kind: NoticeKind::MayLapse,
                    text: format!(
                        "account {reference}'s login may lapse: its handler has no way to renew \
                         it with no model turn here, so it waits for its next real use"
                    ),
                });
            }
            continue;
        }
        let holder = if login.stations.iter().any(|named| named == headquarters) {
            headquarters
        } else if let Some(named) = login
            .stations
            .iter()
            .find(|named| live.iter().any(|alive| alive == *named))
        {
            named.as_str()
        } else {
            continue;
        };
        let until = now + limits.renew_lease.0.as_secs_f64();
        let mut granted = false;
        registry.change_login(reference, &mut |state| {
            granted = false;
            if let Some(state) = state
                && state.leased_at(now).is_none()
                && renewal_due(state, limits, now)
            {
                state.lease = Some(RenewalLease {
                    station: holder.to_owned(),
                    until,
                });
                granted = true;
            }
        })?;
        if granted {
            notices.push(LoginNotice {
                account: reference.clone(),
                kind: NoticeKind::Leased(holder.to_owned()),
                text: format!("account {reference}'s renewal is leased to Station {holder:?}"),
            });
        }
    }
    Ok(notices)
}

/// Runs the renewals this Station holds the lease of, each in a throwaway home under `scratch`,
/// removed whatever happens.
///
/// # Errors
///
/// When the Registry cannot be read.
pub fn run_leases(
    vault: &Vault,
    logins: &[(AccountRef, &Account)],
    renewer: &dyn LoginRenewer,
    scratch: &Path,
    limits: &AccountLimits,
    now: f64,
) -> io::Result<Vec<LoginNotice>> {
    let states = vault.registry().accounts()?;
    let mut notices = Vec::new();
    for (reference, account) in logins {
        let lease = states
            .iter()
            .find(|state| state.account == *reference)
            .and_then(|state| state.login.as_ref())
            .and_then(|login| login.leased_at(now))
            .filter(|lease| lease.station == vault.station())
            .cloned();
        let Some(lease) = lease else {
            continue;
        };
        let timeout = limits
            .renew_timeout
            .0
            .min(Duration::from_secs_f64((lease.until - now).max(0.0)));
        let outcome = renew_once(vault, reference, account, renewer, scratch, timeout, now);
        notices.extend(settle(vault, reference, outcome, limits, now)?);
    }
    Ok(notices)
}

/// Renews `reference`'s login now because its provider refused it with `why`. One that nothing
/// here can renew, or that a renewal leaves as it was, is marked as needing a person; a renewal
/// that fails counts as one of the round's. Nothing is done while the login already needs a
/// person, waits after a failure, or is leased to another Station.
///
/// # Errors
///
/// When the Registry cannot be read or written.
#[allow(clippy::too_many_arguments)]
pub fn renew_refused(
    vault: &Vault,
    reference: &AccountRef,
    account: &Account,
    renewer: &dyn LoginRenewer,
    scratch: &Path,
    limits: &AccountLimits,
    why: &str,
    now: f64,
) -> io::Result<Vec<LoginNotice>> {
    let renewable = renewer.can_renew(account);
    let mut taken = false;
    vault.registry().change_login(reference, &mut |state| {
        taken = false;
        if let Some(state) = state
            && state.needs_person.is_none()
            && state.next_try.is_none_or(|next| next <= now)
            && state.leased_at(now).is_none()
        {
            state.lease = Some(RenewalLease {
                station: vault.station().to_owned(),
                until: now + limits.renew_lease.0.as_secs_f64(),
            });
            taken = true;
        }
    })?;
    if !taken {
        return Ok(Vec::new());
    }
    let refused =
        |how: &str| Outcome::Lost(format!("the service refuses the login ({why}), {how}"));
    let outcome = if renewable {
        let timeout = limits.renew_timeout.0.min(limits.renew_lease.0);
        match renew_once(vault, reference, account, renewer, scratch, timeout, now) {
            Outcome::Unchanged { .. } => refused("and a renewal left it as it was"),
            other => other,
        }
    } else {
        refused("and nothing here can renew it")
    };
    settle(vault, reference, outcome, limits, now)
}

/// What one renewal came to.
enum Outcome {
    Renewed,
    Unchanged {
        expired: bool,
    },
    Failed(String),
    /// Only a person can renew it.
    Lost(String),
}

fn renew_once(
    vault: &Vault,
    reference: &AccountRef,
    account: &Account,
    renewer: &dyn LoginRenewer,
    scratch: &Path,
    timeout: Duration,
    now: f64,
) -> Outcome {
    let attempt = || -> Result<Outcome, LoginError> {
        let name = sealed_name(reference);
        let opened = vault.open(&name)?;
        let before = LoginFiles::from_value(&opened.value).ok_or(VaultError::Unreadable)?;
        std::fs::create_dir_all(scratch)?;
        let home = tempfile::Builder::new()
            .prefix("renewing-")
            .tempdir_in(scratch)?;
        before.write(home.path())?;
        let end = renewer.renew(account, home.path(), timeout);
        if let RenewEnd::Refused(why) = &end {
            let address = crate::directorates::q::sign_in::ADDRESS_CHANGED;
            return Ok(Outcome::Lost(if why == address {
                crate::directorates::q::sign_in::address_changed(reference)
            } else {
                why.clone()
            }));
        }
        let after = LoginFiles::read(home.path(), account.login_files(), largest_file(vault))?;
        // A token the provider has already rotated must not be lost, whatever the exit status. Only the harness itself
        // wrote in this home, from this login, so whose login it is is not asked: the old copy no longer works.
        if let Some(fault) = after.fault_against(&before, account.login_files()) {
            return Ok(Outcome::Failed(format!("{fault} ({})", describe(&end))));
        }
        if after.digest() == before.digest() {
            return match end {
                RenewEnd::Success => Ok(Outcome::Unchanged {
                    expired: before.expires_at().is_some_and(|at| at <= now),
                }),
                other => Ok(Outcome::Failed(describe(&other))),
            };
        }
        let (ours, theirs) = (after.expires_at(), before.expires_at());
        if let (Some(ours), Some(theirs)) = (ours, theirs)
            && ours < theirs
        {
            return Ok(Outcome::Failed(
                "the renewed login ends sooner than the one it would replace".to_owned(),
            ));
        }
        match vault.replace(&name, &after.to_value(), opened.revision, now) {
            Ok(revision) => {
                note_revision(
                    vault,
                    reference,
                    revision,
                    &opened.stations,
                    ours,
                    Some(now),
                )?;
                Ok(Outcome::Renewed)
            }
            Err(VaultError::Conflict { .. }) => {
                // A Run's harness renewed it meanwhile: the Registry's copy may be the only one
                // that still works. Keep whichever plainly ends later.
                let held = vault.open(&name)?;
                let current = LoginFiles::from_value(&held.value).ok_or(VaultError::Unreadable)?;
                if account.signs_in() {
                    // Credentials a provider's sign-in made are the same ones this renewal started from when only who
                    // may hold them changed: its answer then replaces them, at the revision they are at. Any other are
                    // someone's new sign-in, which a renewal never overwrites. Expiries are never compared: a later one
                    // is no reason to take a person's credentials away.
                    let unchanged = match (
                        SignedIn::from_login(&before),
                        SignedIn::from_login(&current),
                    ) {
                        (Some(started), Some(now_held)) => {
                            started.credentials().eq(now_held.credentials())
                        }
                        _ => false,
                    };
                    if !unchanged {
                        return Ok(Outcome::Unchanged { expired: false });
                    }
                    let revision = vault.replace(&name, &after.to_value(), held.revision, now)?;
                    note_revision(vault, reference, revision, &held.stations, ours, Some(now))?;
                    return Ok(Outcome::Renewed);
                }
                if matches!((ours, current.expires_at()), (Some(ours), Some(held_end)) if ours > held_end)
                {
                    let revision = vault.replace(&name, &after.to_value(), held.revision, now)?;
                    note_revision(vault, reference, revision, &held.stations, ours, Some(now))?;
                }
                Ok(Outcome::Renewed)
            }
            Err(error) => Err(error.into()),
        }
    };
    match attempt() {
        Ok(outcome) => outcome,
        Err(error) => Outcome::Failed(error.to_string()),
    }
}

fn describe(end: &RenewEnd) -> String {
    match end {
        RenewEnd::Success => "its command exited with success".to_owned(),
        RenewEnd::Failed(Some(code)) => format!("its command exited with code {code}"),
        RenewEnd::Failed(None) => "its command was stopped by a signal".to_owned(),
        RenewEnd::NotRun(reason) | RenewEnd::Refused(reason) => reason.clone(),
    }
}

/// Records how a renewal ended and frees its lease.
fn settle(
    vault: &Vault,
    reference: &AccountRef,
    outcome: Outcome,
    limits: &AccountLimits,
    now: f64,
) -> io::Result<Vec<LoginNotice>> {
    let failure = match &outcome {
        Outcome::Failed(reason) | Outcome::Lost(reason) => Some(reason.clone()),
        Outcome::Unchanged { expired: true } => {
            Some("its renewal left a login that has ended as it was".to_owned())
        }
        _ => None,
    };
    let lost = matches!(outcome, Outcome::Lost(_));
    let mut marked = false;
    let after = vault.registry().change_login(reference, &mut |state| {
        let Some(state) = state else {
            return;
        };
        state.lease = None;
        state.last_attempt_at = Some(now);
        state.last_result = Some(match &failure {
            Some(reason) => format!("failed: {reason}"),
            None if matches!(outcome, Outcome::Renewed) => "renewed".to_owned(),
            None => "unchanged".to_owned(),
        });
        match &failure {
            None => {
                if !matches!(outcome, Outcome::Renewed) {
                    state.checked_at = Some(now);
                }
                state.failures = 0;
                state.next_try = None;
            }
            Some(reason) => {
                state.failures = state.failures.saturating_add(1);
                state.next_try = Some(now + backoff(state.failures, limits));
                marked = lost
                    || !limits
                        .renew_attempts
                        .allows(state.failures.saturating_add(1));
                if lost {
                    state.needs_person = Some(reason.clone());
                } else if marked {
                    state.needs_person = Some(format!(
                        "{} renewals failed in a row; the last: {reason}",
                        state.failures
                    ));
                }
            }
        }
    })?;
    let failures = after.as_ref().map_or(0, |login| login.failures);
    Ok(vec![match (&outcome, failure) {
        (Outcome::Renewed, _) => LoginNotice {
            account: reference.clone(),
            kind: NoticeKind::Renewed,
            text: format!("account {reference}'s login was renewed"),
        },
        (_, Some(reason)) if lost => LoginNotice {
            account: reference.clone(),
            kind: NoticeKind::NeedsPerson,
            text: format!(
                "account {reference}'s login needs a person: {reason}. Its Runs go to the next account or route"
            ),
        },
        (_, Some(reason)) if marked => LoginNotice {
            account: reference.clone(),
            kind: NoticeKind::NeedsPerson,
            text: format!(
                "account {reference}'s login needs a person: {failures} renewals failed in a row; \
                 the last: {reason}. Its Runs go to the next account or route"
            ),
        },
        (_, Some(reason)) => LoginNotice {
            account: reference.clone(),
            kind: NoticeKind::Failed,
            text: format!("account {reference}'s login was not renewed ({failures}): {reason}"),
        },
        _ => LoginNotice {
            account: reference.clone(),
            kind: NoticeKind::Unchanged,
            text: format!("account {reference}'s renewal left its login as it was"),
        },
    }])
}

/// The wait after the `failures`th failure: `renew_backoff`, doubled each time, up to
/// `renew_backoff_max`.
fn backoff(failures: u32, limits: &AccountLimits) -> f64 {
    Backoff::doubling(limits.renew_backoff.0, limits.renew_backoff_max.0)
        .wait_after(failures)
        .as_secs_f64()
}

#[cfg(test)]
mod tests;
