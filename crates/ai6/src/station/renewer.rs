//! Renews a sealed Claude Code, Codex or Grok login through that harness's account provider.
//!
//! The providers know how their harness renews a login with no model turn (Claude Code's `auth
//! status` inside its window, Codex's token refresh over its app server, `grok models`), which variables the
//! harness reads for a credential and so are removed while it does, and when a login is lost; AI6
//! keeps no command for them. A login of another harness is still renewed by its account's
//! `renew_command`, and every sign-out is its `logout_command`.
//!
//! The renewal round hands the renewer a throwaway home that already holds the login's files.
//! The provider looks at the login there as it is and lets the harness rewrite it in place; the
//! round reads the files back and decides from them, as it does after a command.
//!
//! The credentials a provider's own sign-in made (`credentials = "sign-in"`) are renewed the same way, by that account's
//! provider: the home holds the one file they are sealed as, the provider is asked to renew them, and what it answers
//! is written back to the file, for the round to put under the revision check.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use coqui_acp_api::guatiao::Status;
use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::{
    AccountGrant, AccountProvider, Credentials, LoginMethodInfo, LoginOutcome, LoginPrompter,
    LoginRequest, ProcessSpawner, RenewRequest,
};
use coqui_acp_claude::{AccountSettings as ClaudeSettings, ClaudeAccounts};
use coqui_acp_codex::{AccountSettings as CodexSettings, CodexAccounts};
use coqui_acp_harness::LocalSpawner;
use coqui_acp_harness::stdio::StdioAccountSettings;
use coqui_acp_harness::vendors::grok::{self, GrokAccounts};

use crate::directorates::q::logins::{CommandRenewer, LoginRenewer, RenewEnd};
use crate::directorates::q::sign_in::{ADDRESS_CHANGED, SignedIn};
use crate::directorates::q::{
    Account, CLAUDE_LOGIN_FILE, CODEX_LOGIN_FILE, GROK_LOGIN_FILE, SIGN_IN_FILE,
};
use crate::directorates::section_00::programs::HarnessSearch;
use crate::station::plugins::Plugins;

/// The programs of the harnesses whose logins AI6 makes and renews; the one named like its handler, on the `PATH`, for
/// each that is not set.
#[derive(Debug, Clone, Default)]
pub struct HarnessPrograms {
    claude: Option<String>,
    codex: Option<String>,
    grok: Option<String>,
}

impl HarnessPrograms {
    /// `claude`, `codex` and `grok`, found on the `PATH`.
    pub const DEFAULT: Self = Self {
        claude: None,
        codex: None,
        grok: None,
    };

    /// Runs `executable` for Claude Code.
    #[must_use]
    pub fn claude(mut self, executable: impl Into<String>) -> Self {
        self.claude = Some(executable.into());
        self
    }

    /// Runs `executable` for Codex.
    #[must_use]
    pub fn codex(mut self, executable: impl Into<String>) -> Self {
        self.codex = Some(executable.into());
        self
    }

    /// Runs `executable` for Grok.
    #[must_use]
    pub fn grok(mut self, executable: impl Into<String>) -> Self {
        self.grok = Some(executable.into());
        self
    }

    /// The program set for `harness`.
    pub(crate) fn chosen(&self, harness: Harness) -> Option<&str> {
        match harness {
            Harness::Claude => self.claude.as_deref(),
            Harness::Codex => self.codex.as_deref(),
            Harness::Grok => self.grok.as_deref(),
        }
    }

    /// What to start for `harness`: the program set, else where `search` finds it, else its bare name.
    fn executable(&self, harness: Harness, search: &HarnessSearch) -> String {
        if let Some(chosen) = self.chosen(harness) {
            return chosen.to_owned();
        }
        harness
            .found(search)
            .and_then(|path| path.into_os_string().into_string().ok())
            .unwrap_or_else(|| harness.program().to_owned())
    }

    /// `harness`'s account provider over its program, whose commands take `timeout` at the longest.
    fn provider(&self, harness: Harness, timeout: Duration) -> Box<dyn AccountProvider> {
        let limit = u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX);
        let executable = self.executable(harness, &HarnessSearch::own());
        match harness {
            Harness::Claude => Box::new(ClaudeAccounts::new(ClaudeSettings {
                executable,
                command_timeout_ms: limit,
                ..ClaudeSettings::default()
            })),
            Harness::Codex => Box::new(CodexAccounts::new(CodexSettings {
                executable,
                command_timeout_ms: limit,
                ..CodexSettings::default()
            })),
            Harness::Grok => Box::new(GrokAccounts::new(StdioAccountSettings {
                executable: Some(executable),
                command_timeout_ms: limit,
                ..StdioAccountSettings::default()
            })),
        }
    }
}

/// The harness a login belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Harness {
    Claude,
    Codex,
    Grok,
}

impl Harness {
    /// The harness whose own login file `account` keeps, and that file, when it keeps one.
    pub(crate) fn of(account: &Account) -> Option<(Self, &'static str)> {
        let files = account.login_files();
        if files.iter().any(|file| file == CLAUDE_LOGIN_FILE) {
            Some((Self::Claude, CLAUDE_LOGIN_FILE))
        } else if files.iter().any(|file| file == CODEX_LOGIN_FILE) {
            Some((Self::Codex, CODEX_LOGIN_FILE))
        } else if files.iter().any(|file| file == GROK_LOGIN_FILE) {
            Some((Self::Grok, GROK_LOGIN_FILE))
        } else {
            None
        }
    }

    /// The harness of the sign-in service `id`, when its login is one a pool keeps.
    pub(crate) fn named(id: &str) -> Option<Self> {
        match id {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "grok" => Some(Self::Grok),
            _ => None,
        }
    }

    /// The handler whose pools keep its login. Grok is an agent the `acp` handler runs.
    pub(crate) fn handler(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Grok => "acp",
        }
    }

    /// Its name as a person reads it.
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Grok => "Grok",
        }
    }

    /// Where `search` finds its program, else where its own installer puts it: Grok's is `.grok/bin` of the home, which
    /// a service's `PATH` lacks.
    pub(crate) fn found(self, search: &HarnessSearch) -> Option<PathBuf> {
        if let Some(found) = search.find(self.program(), &BTreeMap::new()) {
            return Some(found.path);
        }
        let (home, name) = match (self, cfg!(windows)) {
            (Self::Grok, true) => ("USERPROFILE", "grok.exe"),
            (Self::Grok, false) => ("HOME", "grok"),
            _ => return None,
        };
        std::env::var_os(home)
            .map(|home| PathBuf::from(home).join(".grok").join("bin").join(name))
            .filter(|path| path.is_file())
    }

    /// The program it is, by the name its handler starts it with.
    pub(crate) fn program(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Grok => "grok",
        }
    }

    /// The file its login is kept in, relative to a home.
    pub(crate) fn file(self) -> &'static str {
        match self {
            Self::Claude => CLAUDE_LOGIN_FILE,
            Self::Codex => CODEX_LOGIN_FILE,
            Self::Grok => GROK_LOGIN_FILE,
        }
    }

    /// The ways to sign in that make the login a pool of it keeps, as its provider lists them. Those that make another
    /// kind (a key of the console, a token) are left out: no login file comes of them.
    pub(crate) fn methods(self) -> Vec<LoginMethodInfo> {
        let mut logins = match self {
            Self::Claude => coqui_acp_claude::accounts::offer().logins,
            Self::Codex => coqui_acp_codex::accounts::offer().logins,
            Self::Grok => grok::logins(),
        };
        logins.retain(|login| login.produces == self.kind().0);
        logins
    }

    /// Runs the sign-in `request` asks for with its program, and answers what it made.
    pub(crate) fn login(
        self,
        programs: &HarnessPrograms,
        request: LoginRequest,
        spawner: Object<dyn ProcessSpawner>,
        prompter: Object<dyn LoginPrompter>,
    ) -> Result<LoginOutcome, ProviderError> {
        let limit = Duration::from_millis(request.timeout_ms);
        programs
            .provider(self, limit)
            .login(request, spawner, prompter)
    }

    /// The kind of account the provider keeps this login as, and the credential key holding its file.
    pub(crate) fn kind(self) -> (&'static str, &'static str) {
        match self {
            Self::Claude => (
                coqui_acp_claude::accounts::LOGIN,
                coqui_acp_claude::accounts::FILE_KEY,
            ),
            Self::Codex => (
                coqui_acp_codex::accounts::CHATGPT,
                coqui_acp_codex::accounts::FILE_KEY,
            ),
            Self::Grok => (grok::LOGIN, "auth_json"),
        }
    }
}

/// The account providers a Station has loaded, which renew what their own sign-ins made.
#[derive(Clone)]
struct Providers(Arc<Plugins>);

impl fmt::Debug for Providers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Providers")
    }
}

/// Renews the logins of Claude Code, Codex and Grok through their account providers, the credentials a provider's
/// sign-in made through that provider, and every other login, and every sign-out, by the account's own commands.
#[derive(Debug, Clone, Default)]
pub struct ProviderRenewer {
    programs: HarnessPrograms,
    providers: Option<Providers>,
}

impl ProviderRenewer {
    /// The providers' own programs: `claude`, `codex` and `grok`, found on the `PATH`.
    pub const DEFAULT: Self = Self {
        programs: HarnessPrograms::DEFAULT,
        providers: None,
    };

    /// Renews the harnesses' logins with `programs`.
    #[must_use]
    pub fn programs(mut self, programs: HarnessPrograms) -> Self {
        self.programs = programs;
        self
    }

    /// Renews the credentials a provider's sign-in made through the account providers `plugins` has loaded. Without
    /// them such an account is not renewed, and the round says so.
    #[must_use]
    pub fn account_providers(mut self, plugins: Arc<Plugins>) -> Self {
        self.providers = Some(Providers(plugins));
        self
    }

    /// Renews a Claude Code login with the program `executable` instead of `claude`.
    #[must_use]
    pub fn claude_program(mut self, executable: impl Into<String>) -> Self {
        self.programs = self.programs.claude(executable);
        self
    }

    /// Renews a Codex login with the program `executable` instead of `codex`.
    #[must_use]
    pub fn codex_program(mut self, executable: impl Into<String>) -> Self {
        self.programs = self.programs.codex(executable);
        self
    }

    /// Renews a Grok login with the program `executable` instead of `grok`.
    #[must_use]
    pub fn grok_program(mut self, executable: impl Into<String>) -> Self {
        self.programs = self.programs.grok(executable);
        self
    }

    /// Asks `harness`'s account provider to renew the login `file` of `home`. The grant carries
    /// the file's text, which the provider compares with what the directory holds.
    fn renew_through(
        &self,
        harness: Harness,
        file: &str,
        account: &str,
        home: &Path,
        timeout: Duration,
    ) -> Result<(), ProviderError> {
        let bad = |why: &str| ProviderError::new(Status::GUATIAO_ERR_BAD_VALUE, why);
        let path = home.join(file);
        let dir = path
            .parent()
            .ok_or_else(|| bad("a login file is in a directory"))?;
        let text = std::fs::read_to_string(&path).map_err(|error| {
            ProviderError::new(
                Status::GUATIAO_ERR_NOT_FOUND,
                &format!("the login file could not be read: {}", error.kind()),
            )
        })?;
        let (kind, key) = harness.kind();
        let credentials: Credentials = [(key, text.as_str())].into_iter().collect();
        let grant = AccountGrant::new(account, kind)
            .credentials(credentials)
            .state_dir(dir.to_string_lossy());
        let spawner = LocalSpawner::new().files(dir).into_object();
        // Renewed or not, the files decide: a login the harness left as it was is `Unchanged`
        // to the round, and one it lost is a refusal here.
        self.programs
            .provider(harness, timeout)
            .renew(RenewRequest::new(grant), spawner)?;
        Ok(())
    }
}

impl ProviderRenewer {
    /// Whether the provider of the sign-in `account` holds says its kind renews.
    fn sign_in_renews(&self, account: &Account) -> bool {
        let (Some(providers), Some(provided)) = (&self.providers, account.provided()) else {
            return false;
        };
        if providers.0.is_script(provided.provider_id()) {
            return false;
        }
        providers
            .0
            .account_provider(provided.provider_id(), None)
            .ok()
            .and_then(|provider| provider.offers().ok())
            .and_then(|offer| offer.kind(provided.kind_id()).map(|kind| kind.renews))
            .unwrap_or(false)
    }

    /// Asks the account's provider to renew the sign-in sealed in `home`, and writes the answer back there, within
    /// `timeout`. The provider's refusal names no credential.
    ///
    /// Credentials are handed only to a provider this program links in or the host loaded, never to one a source
    /// serves, and only for the address they were made for. The provider is asked on a thread of its own, so the round
    /// is never held past its lease; an answer that comes after is dropped.
    fn renew_sign_in(&self, account: &Account, home: &Path, timeout: Duration) -> RenewEnd {
        let not_run = |why: &str| RenewEnd::NotRun(why.to_owned());
        let Some(providers) = self.providers.as_ref() else {
            return not_run("this Station has no account providers loaded");
        };
        let Some(provided) = account.provided() else {
            return not_run("the account is of a kind the harness keeps");
        };
        if providers.0.is_script(provided.provider_id()) {
            return RenewEnd::NotRun(format!(
                "the account provider {:?} is a script, and a script is never handed a sign-in's credentials",
                provided.provider_id()
            ));
        }
        let path = home.join(SIGN_IN_FILE);
        let Some(held) = std::fs::read(&path)
            .ok()
            .and_then(|bytes| SignedIn::from_bytes(&bytes))
        else {
            return not_run("the sealed sign-in could not be read");
        };
        // The credentials go to the address they were made for and to none the record names since.
        if !held.made_for(provided.base_url()) {
            return RenewEnd::Refused(ADDRESS_CHANGED.to_owned());
        }
        let credentials: Credentials = held.credentials().collect();
        let (name, kind, settings) = (
            account.name().to_owned(),
            provided.kind_id().to_owned(),
            provided.chosen_settings().clone(),
        );
        let (plugins, id) = (providers.0.clone(), provided.provider_id().to_owned());
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let asked = plugins
                .account_provider(&id, None)
                .map_err(|error| {
                    (
                        false,
                        format!("the account provider {id:?} is not available: {error}"),
                    )
                })
                .and_then(|provider| {
                    let grant = AccountGrant::new(name, kind)
                        .settings(settings.value().clone())
                        .credentials(credentials);
                    // A script was refused above, and a native provider is lent no host: this one looks nothing up.
                    let host = ai6_api::account::NoAccountHost::object(
                        ai6_api::account::AccountHostContext::default(),
                    );
                    provider
                        .renew(
                            RenewRequest::new(grant),
                            LocalSpawner::new().into_object(),
                            host,
                        )
                        .map_err(|error| (error.status == Status::GUATIAO_ERR_GONE, reason(&error)))
                })
                .map(|report| {
                    let made: Option<Vec<(String, String)>> = report.credentials.map(|made| {
                        made.expose()
                            .iter()
                            .map(|(key, value)| (key.clone(), value.clone()))
                            .collect()
                    });
                    (made, report.expires_at)
                });
            let _ = send.send(asked);
        });
        let (made, expires_at) = match receive.recv_timeout(timeout) {
            Ok(Ok(answer)) => answer,
            // The login is gone: a refresh token the provider refuses is only a person's to replace.
            Ok(Err((true, why))) => return RenewEnd::Refused(why),
            Ok(Err((false, why))) => {
                return RenewEnd::NotRun(format!("the account provider refused: {why}"));
            }
            Err(_) => return not_run("the renewal ran past its lease, and its answer was dropped"),
        };
        // A renewal that made nothing (not yet due, nothing to renew a given key with) leaves the sign-in as it is, and
        // the round judges it from the file: one that has ended is a failure there.
        let Some(made) = made else {
            return RenewEnd::Success;
        };
        let renewed = held.renewed(made, expires_at);
        match crate::private_file::replace(&path, &renewed.to_bytes()) {
            Ok(()) => RenewEnd::Success,
            Err(error) => RenewEnd::NotRun(format!(
                "the renewed sign-in was not written: {}",
                error.kind()
            )),
        }
    }
}

impl LoginRenewer for ProviderRenewer {
    fn can_renew(&self, account: &Account) -> bool {
        if account.signs_in() {
            return self.sign_in_renews(account);
        }
        Harness::of(account).is_some() || CommandRenewer.can_renew(account)
    }

    fn renew(&self, account: &Account, home: &Path, timeout: Duration) -> RenewEnd {
        if account.signs_in() {
            return self.renew_sign_in(account, home, timeout);
        }
        let Some((harness, file)) = Harness::of(account) else {
            return CommandRenewer.renew(account, home, timeout);
        };
        match self.renew_through(harness, file, account.name(), home, timeout) {
            Ok(()) => RenewEnd::Success,
            Err(error) => {
                RenewEnd::NotRun(format!("the account provider refused: {}", reason(&error)))
            }
        }
    }

    fn sign_out(&self, account: &Account, home: &Path, timeout: Duration) -> RenewEnd {
        CommandRenewer.sign_out(account, home, timeout)
    }
}

/// The provider's own words for why it refused, which hold no credential.
fn reason(error: &ProviderError) -> String {
    let message = error.message();
    if message.is_empty() {
        format!("status {:?}", error.status)
    } else {
        message.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::q::AccountKind;

    #[test]
    fn a_login_s_program_is_started_from_the_user_s_own_programs_when_the_path_lacks_it() {
        let home = tempfile::tempdir().unwrap();
        let programs = home.path().join(".local").join("bin");
        std::fs::create_dir_all(&programs).unwrap();
        let name = if cfg!(windows) {
            "claude.exe"
        } else {
            "claude"
        };
        let program = programs.join(name);
        std::fs::write(&program, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let empty = home.path().join("empty");
        let search = HarnessSearch::new(Some(empty.display().to_string()), Some(home.path()));
        let found = HarnessPrograms::DEFAULT.executable(Harness::Claude, &search);
        // Windows finds it by an ending of `PATHEXT`, which is in capitals.
        assert!(
            found.eq_ignore_ascii_case(&program.to_string_lossy()),
            "{found}"
        );
        let set = HarnessPrograms::DEFAULT.claude("/opt/claude");
        assert_eq!(set.executable(Harness::Claude, &search), "/opt/claude");
        let absent = HarnessPrograms::DEFAULT.executable(Harness::Codex, &search);
        assert_eq!(absent, "codex");
    }

    fn login(files: &[&str]) -> Account {
        Account::new("shared", AccountKind::HarnessLogin).files(files.iter().copied())
    }

    fn fake() -> String {
        let program = crate::test_binaries::built("fake_claude_status", "examples")
            .expect("build the stand-in first: cargo build -p ai6 --example fake_claude_status");
        program.to_string_lossy().into_owned()
    }

    fn now_ms() -> u64 {
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after 1970");
        u64::try_from(since.as_millis()).expect("fits")
    }

    fn claude_login(expires_ms: u64, refresh: &str) -> String {
        format!(
            r#"{{"claudeAiOauth":{{"accessToken":"access-old","refreshToken":"{refresh}","expiresAt":{expires_ms},"scopes":["user:inference","user:profile"]}}}}"#
        )
    }

    fn home_with(text: &str) -> tempfile::TempDir {
        let home = tempfile::tempdir().expect("a home");
        let dir = home.path().join(".claude");
        std::fs::create_dir_all(&dir).expect("a directory");
        std::fs::write(dir.join(".credentials.json"), text).expect("a login");
        home
    }

    fn stored(home: &Path) -> String {
        std::fs::read_to_string(home.join(CLAUDE_LOGIN_FILE)).expect("the login stays")
    }

    #[test]
    fn the_login_files_the_pools_name_are_the_providers_own() {
        assert_eq!(
            CLAUDE_LOGIN_FILE,
            format!(".claude/{}", coqui_acp_claude::accounts::CREDENTIALS_FILE)
        );
        assert_eq!(
            CODEX_LOGIN_FILE,
            format!(".codex/{}", coqui_acp_codex::accounts::AUTH_FILE)
        );
    }

    #[test]
    fn a_login_of_a_known_harness_renews_with_no_command_and_any_other_needs_one() {
        let renewer = ProviderRenewer::DEFAULT;
        assert!(renewer.can_renew(&login(&[CLAUDE_LOGIN_FILE])));
        assert!(renewer.can_renew(&login(&[CODEX_LOGIN_FILE])));
        assert!(renewer.can_renew(&login(&[GROK_LOGIN_FILE])));
        assert!(!renewer.can_renew(&login(&[".other/auth.json"])));
        assert!(
            renewer.can_renew(&login(&[".other/auth.json"]).renew_command(["other", "models"]))
        );
    }

    #[test]
    fn a_login_near_its_end_is_renewed_by_the_provider_and_the_new_copy_is_in_the_home() {
        let home = home_with(&claude_login(now_ms() + 60_000, "refresh-old"));
        let renewer = ProviderRenewer::DEFAULT.claude_program(fake());
        let end = renewer.renew(
            &login(&[CLAUDE_LOGIN_FILE]),
            home.path(),
            Duration::from_secs(30),
        );
        assert_eq!(end, RenewEnd::Success);
        let after = stored(home.path());
        assert!(after.contains("refresh-rotated"), "{}", after.len());
        assert!(!after.contains("refresh-old"));
    }

    #[test]
    fn a_login_far_from_its_end_is_left_as_it_is() {
        let text = claude_login(now_ms() + 6 * 3_600_000, "refresh-old");
        let home = home_with(&text);
        let renewer = ProviderRenewer::DEFAULT.claude_program(fake());
        let end = renewer.renew(
            &login(&[CLAUDE_LOGIN_FILE]),
            home.path(),
            Duration::from_secs(30),
        );
        assert_eq!(end, RenewEnd::Success);
        assert_eq!(stored(home.path()), text);
    }

    #[test]
    fn a_login_the_provider_finds_blank_is_not_renewed_and_the_refusal_names_no_credential() {
        let home = home_with(r#"{"claudeAiOauth":{"accessToken":"","refreshToken":""}}"#);
        let renewer = ProviderRenewer::DEFAULT.claude_program(fake());
        let end = renewer.renew(
            &login(&[CLAUDE_LOGIN_FILE]),
            home.path(),
            Duration::from_secs(30),
        );
        let RenewEnd::NotRun(why) = end else {
            panic!("a blank login is not renewed");
        };
        assert!(why.starts_with("the account provider refused"), "{why}");
        assert!(!why.contains("refresh-old"));
    }

    #[test]
    fn a_login_with_no_file_in_the_home_is_not_run() {
        let home = tempfile::tempdir().expect("a home");
        let end = ProviderRenewer::DEFAULT.renew(
            &login(&[CLAUDE_LOGIN_FILE]),
            home.path(),
            Duration::from_secs(5),
        );
        assert!(matches!(end, RenewEnd::NotRun(_)), "{end:?}");
    }
}
