//! A Station's side of harness logins kept sealed in the Registry: the key it opens them with, the
//! homes it writes them to, and what it does when a revision moves or a harness renews.

use crate::TimelineDetailKey;
use std::collections::BTreeMap;
#[cfg(feature = "publisher")]
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use crate::directorates::q::login_admin::{Commands, apply_requests, reach_every};
use crate::directorates::q::logins::{
    LoginNotice, NoAccountReader, NoticeKind, RunLogin, Synced, assign_renewals, login_accounts,
    renew_refused as q_renew_refused, round_clock, run_leases, sealed_name,
};
use crate::directorates::q::sealing::{
    CERTIFICATE_FILE, CertificateStanding, EPOCH_FILE, EpochStore, MARKS_FILE, Marks,
    PROMPT_KEY_FILE, PromptKey, REVOKED_FILE, Renewed, SEALING_KEY_FILE, SIGNING_KEY_FILE,
    SealingKey, Signer, SigningKey, StationIdentity, TRUST_FILE, TrustFile, Vault, VaultError,
};
use crate::directorates::q::{Account, AccountPool};
use crate::directorates::registry::accounts::AccountRef;
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::sealed::StationSealingKey;
use crate::directorates::registry::store::AuditRecord;
use crate::directorates::registry::timeline::TimelineEvent;
use crate::station::renewer::{HarnessPrograms, ProviderRenewer};

use super::DaemonState;
use super::accounts::Site;

mod claude_account;
pub(super) use claude_account::ClaudeAccountReader;

/// The timeline kind of an account's event.
const TIMELINE_KIND: &str = "account";

/// A home's login, locked on its own, so a look at one home holds up no other. Empty while its
/// first login is being written.
type HomeLogin = Arc<Mutex<Option<RunLogin>>>;

/// The Station's vault, the homes it keeps current, and where its renewals stand.
#[derive(Clone, Default)]
pub(crate) struct LoginDesk {
    vault: Option<Arc<Vault>>,
    /// Every home this Station wrote a login to, by path. The list's lock is never held over a
    /// look at a home, nor is it waited for while a home's is held.
    homes: Arc<Mutex<BTreeMap<PathBuf, HomeLogin>>>,
    /// What each home last failed with, so a failure that lasts is logged once.
    failed: Arc<Mutex<BTreeMap<PathBuf, String>>>,
    /// When this Station last ran the Headquarters round.
    last_round: Arc<Mutex<Option<Instant>>>,
    renewing: Arc<AtomicBool>,
    /// The programs harnesses sign in and renew with.
    programs: HarnessPrograms,
    /// The sign-ins that run here now, as they hold their accounts in the Registry.
    #[cfg(feature = "publisher")]
    pub(super) signing_in: Arc<Mutex<BTreeSet<String>>>,
    certificates: Arc<Mutex<Certificates>>,
    /// Reads which account a login belongs to, for the kinds whose files name none; none for a
    /// kind it cannot ask, whose copies are then not checked.
    reader: Option<Arc<dyn crate::directorates::q::logins::AccountReader>>,
}

/// What this Station knows of its own certificate, and of the renewals others asked for.
#[derive(Default)]
struct Certificates {
    standing: CertificateStanding,
    /// The certificate records already looked at for a request, by name, at their revision.
    seen: BTreeMap<String, u64>,
    /// Why its own was last not renewed, so that it is logged once.
    failed: Option<String>,
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl LoginDesk {
    pub(crate) fn vault(&self) -> Option<&Arc<Vault>> {
        self.vault.as_ref()
    }

    /// The programs harnesses sign in and renew with.
    pub(super) fn programs(&self) -> &HarnessPrograms {
        &self.programs
    }

    /// How this Station's certificate stood at the last check-in.
    pub(super) fn certificate(&self) -> CertificateStanding {
        lock(&self.certificates).standing.clone()
    }

    /// The homes `wanted` picks, taken from the list so that each is locked without it.
    fn homes_where(&self, wanted: impl Fn(&Path) -> bool) -> Vec<(PathBuf, HomeLogin)> {
        lock(&self.homes)
            .iter()
            .filter(|(home, _)| wanted(home))
            .map(|(home, login)| (home.clone(), Arc::clone(login)))
            .collect()
    }

    /// What tells which account a login copy belongs to, reading as `limits` says.
    fn reader(
        &self,
        limits: &crate::station::limits::AccountLimits,
    ) -> &dyn crate::directorates::q::logins::AccountReader {
        let reader = self.reader.as_deref().unwrap_or(&NoAccountReader);
        reader.set_limits(limits);
        reader
    }
}
/// Builds a [`LoginDesk`]: set what differs from the defaults, then [`build`](Self::build).
#[derive(Clone)]
#[must_use]
pub(crate) struct LoginDeskBuilder(LoginDesk);

impl LoginDesk {
    /// A builder over the default [`LoginDesk`].
    #[cfg(test)]
    pub(crate) fn builder() -> LoginDeskBuilder {
        LoginDeskBuilder(Self::default())
    }

    /// A builder over this value, to change what it holds.
    pub(crate) fn into_builder(self) -> LoginDeskBuilder {
        LoginDeskBuilder(self)
    }
}

impl LoginDeskBuilder {
    /// The finished [`LoginDesk`].
    #[must_use]
    pub(crate) fn build(self) -> LoginDesk {
        self.0
    }

    pub(crate) fn vault(mut self, vault: Arc<Vault>) -> Self {
        self.0.vault = Some(vault);
        self
    }

    /// Signs in and renews with `programs` in place of the ones on the `PATH`.
    #[cfg(test)]
    pub(crate) fn programs(mut self, programs: HarnessPrograms) -> Self {
        self.0.programs = programs;
        self
    }

    /// Holds the copies a Run writes back to the pool account's, as `reader` reads accounts.
    pub(crate) fn account_reader(
        mut self,
        reader: Arc<dyn crate::directorates::q::logins::AccountReader>,
    ) -> Self {
        self.0.reader = Some(reader);
        self
    }
}

fn open_marks_and_trust(
    dir: &Path,
) -> std::io::Result<(
    Arc<Marks>,
    TrustFile,
    crate::directorates::q::sealing::Trust,
)> {
    let marks = Arc::new(Marks::open(&dir.join(MARKS_FILE))?);
    let trust_file = TrustFile::open(&dir.join(TRUST_FILE))?;
    let trust = trust_file
        .trust()?
        .into_builder()
        .revocations_kept(&dir.join(REVOKED_FILE))?
        .build();
    Ok((marks, trust_file, trust))
}

/// Opens this host's existing sealing key in `dir` without creating or publishing keys or taking up
/// M's key: how `ai6 secret-trust check` inspects a Station's sealed values with the Station's own
/// access and trust.
///
/// # Errors
///
/// When the sealing key does not exist or cannot be read, or when the marks or trust files fail to
/// open.
pub(crate) fn open_existing_vault(
    dir: &Path,
    registry: &Arc<dyn RegistryBackend>,
    station: &str,
) -> std::io::Result<Arc<Vault>> {
    let key = Arc::new(SealingKey::open_existing(&dir.join(SEALING_KEY_FILE))?);
    let (marks, _, trust) = open_marks_and_trust(dir)?;
    Ok(Arc::new(
        Vault::builder(registry.clone(), station, key)
            .marks(marks)
            .trust(trust)
            .build(),
    ))
}

/// Opens this Station's sealing key in `dir`, making it on first use, and publishes its public
/// half, vouched for by the identity in the same directory where this build has one. The key it
/// signs its answers to secret requests with is made beside it, and the certificate an operator
/// left there is published. What its sealing trust reports goes to standard error here and to the
/// check-in and the audit log once the Station serves.
///
/// # Errors
///
/// When a key cannot be read or made, or the Registry cannot be written.
pub(crate) fn open_vault(
    dir: &Path,
    registry: &Arc<dyn RegistryBackend>,
    station: &str,
    policy: &crate::directorates::m::policies::PolicyHandle,
) -> std::io::Result<Arc<Vault>> {
    let key = Arc::new(SealingKey::open_or_create(&dir.join(SEALING_KEY_FILE))?);
    registry.publish_sealing_key(&published(dir, station, &key))?;
    let answers = Arc::new(SigningKey::open_or_create(&dir.join(SIGNING_KEY_FILE))?);
    let prompt = Arc::new(PromptKey::open_or_create(&dir.join(PROMPT_KEY_FILE))?);
    let (marks, trust_file, trust) = open_marks_and_trust(dir)?;
    let trust = trust.into_builder().policy(policy.clone()).build();
    let mut m_signer_in_registry = false;
    let signs = !trust.accepts_unsigned();
    let now = unix_seconds();
    let mut vault = Vault::builder(registry.clone(), station, key)
        .marks(marks)
        .trust(trust)
        .identity(StationIdentity::new(answers, Some(dir.join(CERTIFICATE_FILE))).prompt(prompt))
        .build();
    if signs {
        // M signs in its own epoch, kept beside its key and raised each time a Station takes the
        // key up; never in a term a Registry writer could set.
        let (signer, store) = match &trust_file.signer_file {
            Some(path) => (
                Some(Signer::from_file(Path::new(path))?),
                EpochStore::File(dir.join(EPOCH_FILE)),
            ),
            None => {
                // Every use of the vault says the same until the revocation reads.
                let opened = match vault.open_m_signer() {
                    Err(VaultError::RevocationUnread(_)) => {
                        tracing::warn!(
                            "M's key was not taken up, so this Station signs nothing until it \
                             starts again with every revocation read"
                        );
                        None
                    }
                    opened => opened.map_err(std::io::Error::other)?,
                };
                if opened.is_some() {
                    m_signer_in_registry = true;
                }
                (opened, EpochStore::Registry)
            }
        };
        if let Some(signer) = signer {
            match vault.take_up_m_key(signer, &store, now) {
                Ok(signer) => vault = vault.into_builder().signer(signer).build(),
                Err(error) => {
                    tracing::warn!(%error, "M's key was not taken up, so this Station signs nothing");
                }
            }
        }
    }
    if !vault.trust().accepts_uncertified_stations() {
        // What others seal to is the certificate in the Registry: one left here goes there.
        drop(vault.publish_own_certificate(now));
    }
    let vault = vault
        .into_builder()
        .m_signer_in_registry(m_signer_in_registry)
        .build();
    // Values an earlier build sealed to each Station separately move under the `global` scope
    // key; a value this Station cannot open stays for one that can.
    match vault.migrate_legacy(unix_seconds()) {
        Ok(moved) if !moved.is_empty() => {
            tracing::info!("{} secret(s) moved under the global scope key", moved.len());
        }
        Ok(_) => {}
        Err(error) => tracing::warn!(%error, "sealed secrets were not moved under a scope key"),
    }
    Ok(Arc::new(vault))
}

#[cfg(feature = "station-tls")]
fn published(dir: &Path, station: &str, key: &SealingKey) -> StationSealingKey {
    let public = key.public_key().to_text();
    let signed = crate::station::identity::open_identity(dir)
        .map_err(|error| error.to_string())
        .and_then(|identity| {
            let _ = crate::directorates::q::sealing::match_dir_owner(
                &dir.join(crate::station::identity::IDENTITY_FILE),
            );
            crate::station::identity::sign_sealing_key(&identity, station, &public, dir)
        });
    signed.unwrap_or_else(|error| {
        tracing::warn!(%error, "this Station's sealing key is published unsigned");
        StationSealingKey::new(station, public.clone())
    })
}

#[cfg(not(feature = "station-tls"))]
fn published(_dir: &Path, station: &str, key: &SealingKey) -> StationSealingKey {
    StationSealingKey::new(station, key.public_key().to_text())
}

/// Picks up the homes an earlier run of this Station left, so what a harness renewed while the
/// Station was down still goes back, and removes any throwaway home a renewal left.
pub(super) fn recover(state: &DaemonState) {
    let desk = &state.station.credentials.accounts.logins;
    let Ok(root) = state.station.credentials.accounts.homes() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(&root) else {
        return;
    };
    let mut homes = lock(&desk.homes);
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("renewing-") {
            if let Err(error) = std::fs::remove_dir_all(&path) {
                tracing::warn!(%error, "a renewal's home {name:?} was not removed");
            }
            continue;
        }
        #[cfg(feature = "publisher")]
        if name.starts_with(super::account_sign_ins::HOME_PREFIX) {
            super::account_sign_ins::recover(state, &path);
            continue;
        }
        let Ok(inside) = std::fs::read_dir(&path) else {
            continue;
        };
        for home in inside.flatten().filter(|home| home.path().is_dir()) {
            if let Some(login) = RunLogin::recall(&home.path())
                && login.home == home.path()
            {
                homes.insert(home.path(), Arc::new(Mutex::new(Some(login))));
            }
        }
    }
    drop(homes);
    tend(state);
}

/// Writes `account`'s login under the Mission's home and points the harness at it. A home it
/// already has, from an earlier Run of the Mission, is brought up to date first, so whatever
/// its last harness renewed goes back and a resume takes the current login.
pub(super) fn hand_over(
    state: &DaemonState,
    pool: &AccountPool,
    account: &Account,
    mission_id: &str,
    site: Site,
    environment: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    let name = format!("{}/{}", pool.id(), account.name());
    if !site.on_station {
        return Err(format!(
            "account {name}'s login is written to a home on the Station, so its harness must run \
             on the Station's own host"
        ));
    }
    let desk = &state.station.credentials.accounts;
    let vault = desk
        .logins
        .vault()
        .ok_or_else(|| format!("account {name}: this Station has no sealing key"))?;
    let home = desk
        .private_home(mission_id, pool, account)
        .map_err(|error| format!("account {name}'s home could not be made: {error}"))?;
    let reference = AccountRef::new(pool.id(), account.name());
    let entry = Arc::clone(lock(&desk.logins.homes).entry(home.clone()).or_default());
    let mut held_login = lock(&entry);
    let reader = desk.logins.reader(&state.station.limits().accounts);
    if let Some(login) = held_login.as_mut() {
        let now = state.clock.now() as f64;
        let held = vault
            .registry()
            .sealed_value(&sealed_name(&reference))
            .ok()
            .flatten()
            .map(|record| record.revision);
        let retry = state.station.limits().accounts.login_read_retry.0;
        let synced = login
            .sync_read(vault, held, now, reader, retry)
            .map_err(|error| format!("account {name}'s login could not be read: {error}"))?;
        report_sync(state, login, &synced);
        if matches!(synced, Synced::Renewed(_)) {
            moved(state, vec![reference.clone()]);
        }
        login.harness_starts();
    } else {
        let mut login =
            RunLogin::materialize_read(vault, &reference, account.login_files(), &home, reader)
                .map_err(|error| format!("account {name}'s login could not be written: {error}"))?;
        login.harness_starts();
        *held_login = Some(login);
    }
    drop(held_login);
    let home = home.display().to_string();
    environment.insert("HOME".to_owned(), home.clone());
    if cfg!(windows) {
        environment.insert("USERPROFILE".to_owned(), home);
    }
    Ok(())
}

/// The renewer a round uses: Claude Code's and Codex's logins through their providers, a provider's own sign-in through
/// the account providers this Station has loaded, and any other login by the account's command.
fn renewer(state: &DaemonState) -> ProviderRenewer {
    ProviderRenewer::default()
        .programs(state.station.credentials.accounts.logins.programs().clone())
        .account_providers(state.plugins.clone())
}

/// The instant a login round runs at: the Registry's clock, which is the database's in a SQL one, not this
/// Station's, so that a renewal lease and the wait after a failed renewal are one span whichever Station's clock is
/// ahead or behind.
pub(super) fn round_now(state: &DaemonState) -> f64 {
    round_clock(state.intake.as_ref(), state.clock.now() as f64)
}

fn unix_seconds() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

/// Takes up the secret requests addressed to this Station: a person's `secret put`, `rotate`,
/// `grant` or `revoke` through the gateway, which holds no key to do it itself. Blocks on the
/// Registry.
pub(super) fn serve_secret_requests(state: &DaemonState) {
    let Some(vault) = state.station.credentials.accounts.logins.vault() else {
        return;
    };
    let mover = super::credentials::secret_mover(state);
    let served = match &mover {
        Some(mover) => vault.serve_requests_with(unix_seconds(), mover),
        None => vault.serve_requests(unix_seconds()),
    };
    match served {
        Ok(answered) if !answered.is_empty() => {
            tracing::info!("answered {} secret request(s)", answered.len());
            for id in answered {
                audit_target(state, "secret.request", format!("request {id}"));
            }
        }
        Ok(_) => {}
        Err(error) => tracing::warn!(%error, "secret requests were not served"),
    }
}

/// Looks at this Station's certificate and, where this Station holds M's key, renews it when it is
/// due (`[scheduler] renew_certificate_before`) and those of the Stations a charge or a person
/// asked for. Each renewal is audited once. Blocks on the Registry.
pub(super) fn renew_certificates(state: &DaemonState) {
    let desk = &state.station.credentials.accounts.logins;
    let Some(vault) = desk.vault() else {
        return;
    };
    let now = unix_seconds();
    let before = state.station.limits().scheduler.renew_certificate_before.0;
    let mut standing = vault.certificate_standing(before, now);
    if vault.holds_m_key()
        && !before.is_zero()
        && let Some(due) = &standing.due
    {
        match vault.renew_station(vault.station(), now) {
            Ok(serial) => {
                let target = format!("serial {serial}: {}", due.why);
                audit_target(state, "station.certificate.renewed", target);
                standing = CertificateStanding::default();
            }
            // Another holder of M's key was first.
            Err(VaultError::Conflict { .. }) => {}
            Err(error) => {
                let why = error.to_string();
                let last = lock(&desk.certificates).failed.replace(why.clone());
                if last.as_ref() != Some(&why) {
                    tracing::warn!("this Station's certificate was not renewed: {why}");
                }
            }
        }
    }
    // The lock is not held over the Registry: a charge's round reads the standing.
    let mut seen = {
        let mut held = lock(&desk.certificates);
        held.standing = standing;
        std::mem::take(&mut held.seen)
    };
    let done = vault.renew_asked(&mut seen, now);
    lock(&desk.certificates).seen = seen;
    match done {
        Ok(done) => {
            for Renewed {
                station,
                by,
                outcome,
            } in done
            {
                let (action, said) = match outcome {
                    Ok(serial) => ("station.certificate.renewed", format!("serial {serial}")),
                    Err(error) => ("station.certificate.not-renewed", error.to_string()),
                };
                audit_of(state, &station, action, format!("{said}, asked by {by}"));
            }
        }
        Err(error) => tracing::warn!(%error, "requests for new certificates were not read"),
    }
}

/// One look at every home this Station keeps: what a harness renewed goes back under the revision
/// check, and a revision another Station wrote comes to the home. A home its Mission's end removed
/// is forgotten. Blocks on the Registry and the disk.
pub(super) fn tend(state: &DaemonState) {
    let sealed = look(state);
    moved(state, sealed);
}

/// [`tend`], answering the accounts whose newer login this Station sealed.
fn look(state: &DaemonState) -> Vec<AccountRef> {
    let mut sealed = Vec::new();
    let desk = &state.station.credentials.accounts.logins;
    let Some(vault) = desk.vault() else {
        return sealed;
    };
    lock(&desk.homes).retain(|home, _| home.exists());
    let homes = desk.homes_where(|_| true);
    if homes.is_empty() {
        return sealed;
    }
    let revisions = match state.intake.sealed_revisions() {
        Ok(revisions) => revisions,
        Err(error) => {
            tracing::warn!(%error, "logins were not checked");
            return sealed;
        }
    };
    let now = state.clock.now() as f64;
    let retry = state.station.limits().accounts.login_read_retry.0;
    let reader = desk.reader(&state.station.limits().accounts);
    for (home, entry) in homes {
        let mut entry = lock(&entry);
        // Its Mission's end may have removed it since the list was taken.
        let Some(login) = entry.as_mut().filter(|_| home.exists()) else {
            continue;
        };
        let held = revisions.get(&sealed_name(&login.account)).copied();
        match login.sync_read(vault, held, now, reader, retry) {
            Ok(synced) => {
                lock(&desk.failed).remove(&home);
                report_sync(state, login, &synced);
                if matches!(synced, Synced::Renewed(_)) {
                    sealed.push(login.account.clone());
                }
            }
            Err(error) => {
                let text = error.to_string();
                let mut failed = lock(&desk.failed);
                if failed.get(&home) != Some(&text) {
                    tracing::info!(
                        "account {}'s login was not kept current: {text}",
                        login.account
                    );
                    failed.insert(home, text);
                }
            }
        }
    }
    sealed
}

/// Has the gateway tell the other Stations that hold the logins of `accounts` that this one sealed newer revisions, so
/// their Runs take them now; their poll finds what they were not told.
#[cfg(feature = "publisher")]
fn moved(state: &DaemonState, accounts: Vec<AccountRef>) {
    if let Some(publisher) = &state.publisher {
        let wait = state.station.limits().publisher.request_timeout.0;
        publisher.link_handle().tell_logins_moved(accounts, wait);
    }
}

#[cfg(not(feature = "publisher"))]
fn moved(_state: &DaemonState, _accounts: Vec<AccountRef>) {}

/// The Station's accounts as the gateway's orders reach them. It holds no publisher, whose threads end only when nobody
/// holds it.
#[cfg(feature = "publisher")]
struct Orders {
    state: DaemonState,
    link: crate::station::gateway_link::LinkHandle,
}

#[cfg(feature = "publisher")]
impl Orders {
    /// Brings this Station's own homes up to date, and has the others told of what it sealed, `sealed` among them.
    fn tend(&self, sealed: Option<AccountRef>) {
        let mut moved = look(&self.state);
        moved.extend(sealed);
        let wait = self.state.station.limits().publisher.request_timeout.0;
        self.link.tell_logins_moved(moved, wait);
    }
}

#[cfg(feature = "publisher")]
impl crate::station::gateway_link::AccountDesk for Orders {
    fn login_moved(&self, account: &AccountRef) {
        tracing::debug!("another Station sealed a newer login of account {account}");
        self.tend(None);
    }

    fn sign_in(&self, stream: &dyn cabuya::mux::LinkStream) {
        if let Some(account) = super::account_sign_ins::serve(&self.state.current(), stream) {
            self.tend(Some(account));
        }
    }
}

/// Hands this Station the gateway's word that `account`'s login moved, with no link.
#[cfg(all(test, feature = "publisher"))]
pub(super) fn told(state: &DaemonState, account: &AccountRef) {
    use crate::station::gateway_link::{AccountDesk as _, LinkHandle};
    let (state, link) = (state.clone(), LinkHandle::new());
    Orders { state, link }.login_moved(account);
}

/// Lets the gateway's orders about accounts reach this Station.
#[cfg(feature = "publisher")]
pub(super) fn take_orders(state: &DaemonState) {
    if let Some(publisher) = &state.publisher {
        let link = publisher.link_handle().clone();
        let mut state = state.clone();
        state.publisher = None;
        publisher
            .link_handle()
            .set_accounts(Some(Arc::new(Orders { state, link })));
    }
}

fn report_sync(state: &DaemonState, login: &mut RunLogin, synced: &Synced) {
    let account = &login.account;
    match synced {
        Synced::Unchanged => {}
        Synced::Rewritten(revision) => {
            tracing::info!("account {account}'s login reached a Run at revision {revision}");
        }
        Synced::Renewed(revision) => {
            tracing::info!("a harness renewed account {account}'s login: revision {revision}");
            audit(state, "pool.login.renewed", account);
        }
        Synced::Restored(revision, reason) => {
            tracing::info!(
                "account {account}'s login in a Run's home was not kept ({reason}); it \
                 holds revision {revision} again"
            );
            audit(state, "pool.login.restored", account);
        }
        Synced::Waiting { reason, first } => {
            if *first {
                tracing::info!(
                    "account {account}'s login in a Run's home is neither kept nor replaced \
                     ({reason}); it stays there and the next look asks again"
                );
            }
        }
    }
    if login.take_unchecked_warning() {
        tracing::warn!(
            "account {}'s own login could not be read, so a login a Run writes back is kept \
             without a check of its account",
            login.account
        );
    }
}

impl LoginDesk {
    /// The account whose renewed copy, in a home under `dir`, waits on an account read that could
    /// not be answered, and since when (Unix seconds).
    pub(super) fn waiting_copy(&self, dir: &Path) -> Option<(String, f64)> {
        self.homes_where(|home| home.starts_with(dir))
            .into_iter()
            .find_map(|(_, entry)| {
                let entry = lock(&entry);
                let login = entry.as_ref()?;
                Some((login.account.to_string(), login.deferred_since()?))
            })
    }
}

/// The Headquarters Station's round, at most every `[accounts] renew_every`; 0 runs none. Blocks on
/// the Registry.
pub(super) fn round(state: &DaemonState) {
    let limits = &state.station.limits().accounts;
    let every = limits.renew_every.0;
    let desk = &state.station.credentials.accounts.logins;
    if every.is_zero() {
        return;
    }
    {
        let mut last = lock(&desk.last_round);
        if last.is_some_and(|at| at.elapsed() < every) {
            return;
        }
        *last = Some(Instant::now());
    }
    let Some(catalog) = state.station.credentials.catalog() else {
        return;
    };
    let logins = login_accounts(catalog.pools());
    if logins.is_empty() {
        return;
    }
    let live: Vec<String> = state
        .intake
        .stations(state.intake.limits().stations.gone_dark_after.0)
        .unwrap_or_default()
        .iter()
        .map(|record| record.station().to_owned())
        .collect();
    let now = round_now(state);
    match assign_renewals(
        state.intake.as_ref(),
        &logins,
        &renewer(state),
        &state.station_id,
        &live,
        limits,
        now,
    ) {
        Ok(notices) => notices.iter().for_each(|notice| tell(state, notice)),
        Err(error) => tracing::warn!(%error, "the login renewal round did not run"),
    }
}

/// Whether this Station keeps logins that could be leased to it, and no run is going.
pub(super) fn begin_renewals(state: &DaemonState) -> bool {
    let desk = &state.station.credentials.accounts.logins;
    if desk.vault().is_none() {
        return false;
    }
    state
        .station
        .credentials
        .catalog()
        .is_some_and(|catalog| !login_accounts(catalog.pools()).is_empty())
        && !desk.renewing.swap(true, Ordering::AcqRel)
}

/// Runs the renewals this Station holds the lease of. Blocks on the commands: call it off the
/// scheduler's beat, between [`begin_renewals`] and [`end_renewals`].
pub(super) fn run_renewals(state: &DaemonState) {
    let accounts = &state.station.credentials.accounts;
    let (Some(vault), Some(catalog), Ok(scratch)) = (
        accounts.logins.vault(),
        state.station.credentials.catalog(),
        accounts.homes(),
    ) else {
        return;
    };
    let logins = login_accounts(catalog.pools());
    let mut sealed = Vec::new();
    let mut heard = |notices: Vec<LoginNotice>| {
        for notice in notices {
            tell(state, &notice);
            if matches!(notice.kind, NoticeKind::Renewed | NoticeKind::Changed) {
                sealed.push(notice.account);
            }
        }
    };
    match run_leases(
        vault,
        &logins,
        &renewer(state),
        &scratch,
        &state.station.limits().accounts,
        round_now(state),
    ) {
        Ok(notices) => heard(notices),
        Err(error) => tracing::warn!(%error, "leased renewals did not run"),
    }
    let commands = Commands {
        renewer: &renewer(state),
        scratch: &scratch,
        timeout: state.station.limits().accounts.renew_timeout.0,
    };
    match apply_requests(vault, &logins, commands, round_now(state)) {
        Ok(notices) => heard(notices),
        Err(error) => tracing::warn!(%error, "requested login changes did not run"),
    }
    match reach_every(vault, round_now(state)) {
        Ok(notices) => heard(notices),
        Err(error) => {
            tracing::warn!(%error, "logins for every Station were not sealed to those certified since");
        }
    }
    moved(state, sealed);
}

/// The provider refused `account`'s login when its usage was read: it is renewed at once, or
/// marked as needing a person. While the renewals of a round run, they are left to do it.
pub(super) fn renew_refused(state: &DaemonState, account: &AccountRef, why: &str) {
    let accounts = &state.station.credentials.accounts;
    let (Some(vault), Some(catalog), Ok(scratch)) = (
        accounts.logins.vault(),
        state.station.credentials.catalog(),
        accounts.homes(),
    ) else {
        return;
    };
    let logins = login_accounts(catalog.pools());
    let Some((_, member)) = logins.iter().find(|(reference, _)| reference == account) else {
        return;
    };
    if accounts.logins.renewing.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut sealed = Vec::new();
    match q_renew_refused(
        vault,
        account,
        member,
        &renewer(state),
        &scratch,
        &state.station.limits().accounts,
        why,
        round_now(state),
    ) {
        Ok(notices) => {
            for notice in notices {
                tell(state, &notice);
                if matches!(notice.kind, NoticeKind::Renewed | NoticeKind::Changed) {
                    sealed.push(notice.account);
                }
            }
        }
        Err(error) => tracing::warn!("the refused login of {account} was not renewed: {error}"),
    }
    end_renewals(state);
    moved(state, sealed);
}

pub(super) fn end_renewals(state: &DaemonState) {
    state
        .station
        .credentials
        .accounts
        .logins
        .renewing
        .store(false, Ordering::Release);
}

/// A line for a Run that failed while the login it started with was renewed from under it: a
/// harness may hold its token in memory and be refused, and a resume takes the current login.
pub(super) fn stale_note(state: &DaemonState, mission_id: &str) -> Option<String> {
    let wanted = super::accounts::path_component(mission_id);
    let homes = state
        .station
        .credentials
        .accounts
        .logins
        .homes_where(|home| {
            home.parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name.to_string_lossy() == wanted)
        });
    let login = homes
        .into_iter()
        .find_map(|(_, entry)| lock(&entry).clone())?;
    let account = &login.account;
    let started = login.started;
    (login.revision > started).then(|| {
        format!(
            "account {account}'s login was renewed while this Run ran (revision {started} to \
             {}); a harness that keeps its token in memory may have been refused, and a resume \
             takes the current one",
            login.revision
        )
    })
}

/// Says what a round did: the log always; a person is told through the audit log and the timeline
/// of each Operation that may draw the account, and the board shows the account's state.
pub(super) fn tell(state: &DaemonState, notice: &LoginNotice) {
    tracing::info!("{}", notice.text);
    let action = match notice.kind {
        NoticeKind::Renewed => "pool.login.renewed",
        NoticeKind::NeedsPerson => "pool.login.needs_person",
        NoticeKind::MayLapse => "pool.login.may_lapse",
        NoticeKind::Leased(_)
        | NoticeKind::Unchanged
        | NoticeKind::Failed
        | NoticeKind::Changed => return,
    };
    audit(state, action, &notice.account);
    if matches!(notice.kind, NoticeKind::Renewed) {
        super::usage_reads::after_renewal(state, &notice.account);
    }
    if !matches!(notice.kind, NoticeKind::NeedsPerson | NoticeKind::MayLapse) {
        return;
    }
    let operations = state
        .intake
        .accounts()
        .ok()
        .and_then(|states| {
            states
                .into_iter()
                .find(|account| account.account == notice.account)
        })
        .and_then(|account| account.profile())
        .map(|profile| profile.operations)
        .unwrap_or_default();
    let now = state.clock.now() as f64;
    let event_action = action.rsplit('.').next().unwrap_or(action);
    for operation in operations {
        let event = TimelineEvent::new(TIMELINE_KIND, event_action, operation, now)
            .station(state.station_id.clone())
            .detail(TimelineDetailKey::Account, notice.account.to_string())
            .detail(TimelineDetailKey::Note, notice.text.as_str());
        if let Err(error) = state.intake.record_event(&event) {
            tracing::warn!(%error, "account event was not recorded");
        }
    }
}

fn audit(state: &DaemonState, action: &str, account: &AccountRef) {
    audit_target(state, action, account.to_string());
}

fn audit_target(state: &DaemonState, action: &str, target: String) {
    audit_of(state, &state.station_id, action, target);
}

/// [`audit_target`] of an act on Station `station`.
fn audit_of(state: &DaemonState, station: &str, action: &str, target: String) {
    let record = AuditRecord {
        id: format!(
            "{}-{}",
            action.replace('.', "-"),
            uuid::Uuid::new_v4().simple()
        ),
        actor: state.station_id.clone(),
        action: action.to_owned(),
        operation: String::new(),
        resource: Some(format!("station:{station}")),
        target,
        at: state.clock.now() as f64,
    };
    if let Err(error) = state.intake.record_audit(&record) {
        tracing::error!(%error, "audit record {action} was not written");
    }
}
