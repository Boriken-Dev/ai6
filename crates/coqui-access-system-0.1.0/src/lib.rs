//! The operating system's own accounts as an authenticator and a directory.
#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]
#![warn(missing_debug_implementations)]
#![warn(missing_docs)]
#![warn(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::alloc_instead_of_core
)]

mod os;

use core::fmt;

use coqui_access::guatiao::library::ProviderError;
use coqui_access::guatiao::{Provider, ToValue};
use coqui_access::{
    Attempt, Authenticator, Description, Directory, Lookup, Person, Verdict, takes,
};
use coqui_builder::{Describe, Leaf};
use guatiao_builder::Described;

/// The PAM service checked unless the configuration names another.
pub const DEFAULT_PAM_SERVICE: &str = "coqui-access";
/// The lowest uid admitted unless the configuration says otherwise: the first uid this
/// platform gives a person (Linux 1000, FreeBSD 1001, macOS 501; 0 elsewhere).
pub const DEFAULT_MIN_UID: u32 = os::FIRST_PERSON_UID;
/// The Windows domain an account belongs to unless the configuration names another: `.`,
/// the machine's own accounts.
pub const DEFAULT_DOMAIN: &str = ".";
/// Whether this build can reach the operating system's accounts: Unix and Windows.
pub const SUPPORTED: bool = os::SUPPORTED;

/// Who a lookup asks whether an account may sign in now (Unix). Windows says it of a disabled
/// account by itself, so the setting has no effect there.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Leaf)]
#[map(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum AccountCheck {
    /// PAM's account management under [`SystemAccountsConfig::pam_service`], with no password and
    /// no question: an account it refuses (expired, outside its hours, password to change) is not
    /// found. On Linux a locked password is no refusal.
    #[default]
    Pam,
    /// Nobody: every account NSS knows is found, expired or not.
    Off,
}

/// Options of [`SystemAccounts`], as a host's configuration holds them. Every key is optional.
#[derive(Debug, Clone, PartialEq, Eq, Describe)]
#[map(deny_unknown_fields)]
#[non_exhaustive]
pub struct SystemAccountsConfig {
    /// The PAM service passwords and accounts are checked under (Unix). It needs a file of that
    /// name in `/etc/pam.d` with `auth` and `account` lines: without them PAM uses `other`, which
    /// refuses everyone on some systems.
    #[map(default = String::from(DEFAULT_PAM_SERVICE))]
    pub pam_service: String,
    /// Whether a lookup asks PAM that the account may sign in now (Unix): `pam` or `off`.
    #[map(default)]
    pub account_check: AccountCheck,
    /// The lowest uid admitted (Unix). `0` admits root.
    #[map(default = DEFAULT_MIN_UID)]
    pub min_uid: u32,
    /// The groups an account must belong to one of; empty admits any.
    #[map(default)]
    pub groups: Vec<String>,
    /// The Windows domain accounts belong to; `.` is the machine's own accounts.
    #[map(default = String::from(DEFAULT_DOMAIN))]
    pub domain: String,
}

impl Default for SystemAccountsConfig {
    fn default() -> Self {
        Self {
            pam_service: DEFAULT_PAM_SERVICE.to_owned(),
            account_check: AccountCheck::Pam,
            min_uid: DEFAULT_MIN_UID,
            groups: Vec::new(),
            domain: DEFAULT_DOMAIN.to_owned(),
        }
    }
}

/// A setting that admits more than the defaults do. Reported, never refused: the host
/// decides what to do about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum NonDefault {
    /// `min_uid` is 0 on Unix: root can sign in.
    AdmitsRoot,
    /// `min_uid` is below [`DEFAULT_MIN_UID`] but not 0 on Unix: service accounts can sign in.
    AdmitsServiceAccounts,
    /// `account_check` is `off` on Unix: a lookup finds disabled and expired accounts.
    AdmitsDisabledAccounts,
}

impl fmt::Display for NonDefault {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::AdmitsRoot => "min_uid 0 admits root",
            Self::AdmitsServiceAccounts => "min_uid admits service accounts",
            Self::AdmitsDisabledAccounts => "account_check off finds disabled and expired accounts",
        })
    }
}

impl SystemAccountsConfig {
    /// What these options admit beyond the defaults, on this platform. Empty with the
    /// defaults.
    pub fn non_defaults(&self) -> Vec<NonDefault> {
        // Windows accounts carry no uid and say themselves that they are disabled, so neither
        // setting admits anything there.
        #[cfg(unix)]
        {
            let uid = match self.min_uid {
                0 => Some(NonDefault::AdmitsRoot),
                uid if uid < DEFAULT_MIN_UID => Some(NonDefault::AdmitsServiceAccounts),
                _ => None,
            };
            let check = (self.account_check == AccountCheck::Off)
                .then_some(NonDefault::AdmitsDisabledAccounts);
            uid.into_iter().chain(check).collect()
        }
        #[cfg(not(unix))]
        Vec::new()
    }

    fn check(&self) -> Result<(), ProviderError> {
        let plain = |text: &str| !text.is_empty() && !text.chars().any(char::is_control);
        // Windows accounts carry no uid: a threshold there would silently admit everyone.
        #[cfg(not(unix))]
        if self.min_uid != DEFAULT_MIN_UID {
            return Err(ProviderError::bad_value(
                "min_uid has no meaning here: Windows accounts carry no uid",
            ));
        }
        if !plain(&self.pam_service) || self.pam_service.contains('/') {
            return Err(ProviderError::bad_value(
                "pam_service must be a service name: not empty, no '/' and no control characters",
            ));
        }
        if !plain(&self.domain) {
            return Err(ProviderError::bad_value(
                "domain must not be empty or hold control characters",
            ));
        }
        if !self.groups.iter().all(|group| plain(group)) {
            return Err(ProviderError::bad_value(
                "a group must not be empty or hold control characters",
            ));
        }
        if self.account_check == AccountCheck::Pam {
            os::check_service(&self.pam_service)?;
        }
        Ok(())
    }
}

/// Options for [`SystemAccounts`]; every one has a default.
#[derive(Debug, Clone, Default)]
#[must_use]
pub struct SystemAccountsBuilder {
    config: SystemAccountsConfig,
}

impl SystemAccountsBuilder {
    /// The PAM service passwords and accounts are checked under. Default
    /// [`DEFAULT_PAM_SERVICE`].
    pub fn pam_service(mut self, service: impl Into<String>) -> Self {
        self.config.pam_service = service.into();
        self
    }

    /// Whether a lookup asks PAM that the account may sign in now (Unix). Default
    /// [`AccountCheck::Pam`].
    pub fn account_check(mut self, check: AccountCheck) -> Self {
        self.config.account_check = check;
        self
    }

    /// The lowest uid admitted. Default [`DEFAULT_MIN_UID`]; `0` admits root.
    pub fn min_uid(mut self, uid: u32) -> Self {
        self.config.min_uid = uid;
        self
    }

    /// The groups an account must belong to one of. Default: none, which admits any.
    pub fn groups(mut self, groups: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.config.groups = groups.into_iter().map(Into::into).collect();
        self
    }

    /// The Windows domain accounts belong to. Default [`DEFAULT_DOMAIN`].
    pub fn domain(mut self, domain: impl Into<String>) -> Self {
        self.config.domain = domain.into();
        self
    }

    /// Makes the provider. Nothing is looked up yet.
    ///
    /// # Errors
    ///
    /// Unsupported on a platform with no implementation ([`SUPPORTED`] is false); a bad
    /// value for an empty or malformed service, domain or group, and on Unix, with
    /// [`AccountCheck::Pam`], for a service with no file where PAM looks for one, or whose file
    /// holds no account rule.
    pub fn build(self) -> Result<SystemAccounts, ProviderError> {
        if !SUPPORTED {
            return Err(ProviderError::unsupported(
                "this platform's accounts are not supported",
            ));
        }
        self.config.check()?;
        Ok(SystemAccounts {
            config: self.config,
        })
    }
}

/// The operating system's accounts: who may sign in is who the OS lets sign in, narrowed by
/// [`SystemAccountsConfig::min_uid`] and [`SystemAccountsConfig::groups`].
///
/// Read only: accounts are managed with the OS's own tools. Every call blocks on the OS
/// (PAM may sleep seconds after a wrong password, and a lookup runs the account modules of
/// [`SystemAccountsConfig::pam_service`]), so a host calls it from a blocking thread.
#[derive(Debug, Provider)]
#[provider(
    Authenticator,
    Directory,
    id = "coqui_access_system",
    name = "System accounts",
    config = Described<SystemAccountsConfig>,
    crate = ::coqui_access::guatiao
)]
pub struct SystemAccounts {
    config: SystemAccountsConfig,
}

impl SystemAccounts {
    /// Options for the OS's accounts, each at its default.
    pub fn builder() -> SystemAccountsBuilder {
        SystemAccountsBuilder::default()
    }

    /// The provider these options describe.
    ///
    /// # Errors
    ///
    /// As [`SystemAccountsBuilder::build`].
    pub fn new(config: SystemAccountsConfig) -> Result<Self, ProviderError> {
        SystemAccountsBuilder { config }.build()
    }

    /// The options in force.
    pub fn config(&self) -> &SystemAccountsConfig {
        &self.config
    }

    /// The account `lookup` names, when the OS has it and these options admit it. PAM is not
    /// asked: a sign-in asks it with the password.
    fn admitted(&self, lookup: &Lookup) -> Result<Option<os::Account>, ProviderError> {
        if lookup.value.is_empty() || lookup.value.contains('\0') {
            return Ok(None);
        }
        let found = match lookup.by.as_str() {
            "id" => os::by_id(&lookup.value, &self.config)?,
            "name" => os::by_name(&lookup.value, &self.config)?,
            _ => None,
        };
        Ok(found.filter(|account| account.admitted_by(&self.config)))
    }
}

impl TryFrom<Described<SystemAccountsConfig>> for SystemAccounts {
    type Error = ProviderError;

    fn try_from(config: Described<SystemAccountsConfig>) -> Result<Self, Self::Error> {
        Self::new(config.0)
    }
}

impl TryFrom<SystemAccountsConfig> for SystemAccounts {
    type Error = ProviderError;

    fn try_from(config: SystemAccountsConfig) -> Result<Self, Self::Error> {
        Self::new(config)
    }
}

impl os::Account {
    fn admitted_by(&self, config: &SystemAccountsConfig) -> bool {
        self.uid.is_none_or(|uid| uid >= config.min_uid)
            && (config.groups.is_empty()
                || self
                    .groups
                    .iter()
                    .any(|group| config.groups.iter().any(|allowed| allowed == group)))
    }

    fn owner(&self) -> Option<String> {
        match self.uid {
            Some(uid) => Some(format!("{uid}:{}", self.name)),
            None => (!self.id.is_empty()).then(|| self.id.clone()),
        }
    }

    /// The person, with `uid` and `home` as attributes where the OS has them: what a
    /// per-user pin file is found and trusted by.
    fn person(self) -> Person {
        let owner = self.owner();
        let mut attributes = Person::default().attributes;
        if let Some(uid) = self.uid
            && let Ok(value) = uid.to_string().to_value()
        {
            attributes.insert("uid".to_owned(), value);
        }
        if let Some(home) = &self.home
            && let Ok(value) = home.to_value()
        {
            attributes.insert("home".to_owned(), value);
        }
        Person {
            id: self.id,
            name: self.name,
            display_name: self.display_name,
            email: None,
            groups: self.groups,
            owner,
            attributes,
        }
    }
}

impl Authenticator for SystemAccounts {
    /// A name the OS does not have, or these options do not admit, is `Unknown`; a wrong
    /// password, or a disabled, locked or expired account, is `Invalid`; success names the
    /// account `by: "id"` (the uid, or the SID on Windows).
    fn authenticate(&self, attempt: Attempt) -> Result<Verdict, ProviderError> {
        let (Some(name), Some(password)) = (attempt.name, attempt.secret) else {
            return Ok(Verdict::Unknown);
        };
        let lookup = Lookup {
            by: "name".to_owned(),
            value: name,
            ..Lookup::default()
        };
        let Some(account) = self.admitted(&lookup)? else {
            return Ok(Verdict::Unknown);
        };
        if account.disabled || password.is_empty() || password.contains('\0') {
            return Ok(Verdict::Invalid);
        }
        Ok(
            if os::check_password(&account.name, &password, &self.config)? {
                let owner = account.owner();
                Verdict::Valid(Lookup {
                    by: "id".to_owned(),
                    value: account.id,
                    owner,
                    ..Lookup::default()
                })
            } else {
                Verdict::Invalid
            },
        )
    }

    fn describe(&self) -> Result<Description, ProviderError> {
        Ok(Description {
            name: Some("System accounts".to_owned()),
            takes: Some(takes::PASSWORD.to_owned()),
        })
    }
}

impl Directory for SystemAccounts {
    /// By `id` (uid, or SID on Windows) or `name`; an unadmitted account, or one that may not
    /// sign in now, is `None`. Where PAM could not say, an error: never the person.
    fn lookup(&self, lookup: Lookup) -> Result<Option<Person>, ProviderError> {
        let Some(account) = self.admitted(&lookup)?.filter(|account| !account.disabled) else {
            return Ok(None);
        };
        if self.config.account_check == AccountCheck::Pam
            && !os::may_sign_in(&account, &self.config)?
        {
            return Ok(None);
        }
        Ok(Some(account.person()))
    }

    fn describe(&self) -> Result<Description, ProviderError> {
        Ok(Description {
            name: Some("System accounts".to_owned()),
            takes: None,
        })
    }
}

#[cfg(test)]
mod tests;
