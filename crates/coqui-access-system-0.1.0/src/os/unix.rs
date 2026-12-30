//! Unix: accounts and groups through NSS (so SSSD and LDAP accounts appear), passwords and
//! whether an account may sign in now through PAM.
#![forbid(unsafe_code)]

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use coqui_access::guatiao::library::ProviderError;
use nonstick::{
    AuthnFlags, ConversationAdapter, ErrorCode, Result as PamResult, Transaction,
    TransactionBuilder,
};
use uzers::User;
use uzers::os::unix::UserExt;

use super::Account;
use super::sigchld::Call;
use crate::SystemAccountsConfig;

/// The first uid the platform's own tools give a person.
#[cfg(target_os = "freebsd")]
pub(crate) const FIRST_PERSON_UID: u32 = 1001;
#[cfg(target_os = "macos")]
pub(crate) const FIRST_PERSON_UID: u32 = 501;
#[cfg(not(any(target_os = "freebsd", target_os = "macos")))]
pub(crate) const FIRST_PERSON_UID: u32 = 1000;

pub(crate) fn by_name(
    name: &str,
    _config: &SystemAccountsConfig,
) -> Result<Option<Account>, ProviderError> {
    Ok(uzers::get_user_by_name(name).and_then(account))
}

pub(crate) fn by_id(
    id: &str,
    _config: &SystemAccountsConfig,
) -> Result<Option<Account>, ProviderError> {
    // Digits only, so `+5` or ` 5` is not uid 5.
    if !id.bytes().all(|byte| byte.is_ascii_digit()) {
        return Ok(None);
    }
    Ok(id
        .parse()
        .ok()
        .and_then(uzers::get_user_by_uid)
        .and_then(account))
}

/// The account, or `None` for a name that is not UTF-8.
fn account(user: User) -> Option<Account> {
    let name = user.name().to_str()?.to_owned();
    let display_name = user
        .gecos()
        .to_str()
        .and_then(|gecos| gecos.split(',').next())
        .map(str::trim)
        .filter(|full| !full.is_empty())
        .map(str::to_owned);
    let groups = uzers::get_user_groups(user.name(), user.primary_group_id())
        .unwrap_or_default()
        .iter()
        .filter_map(|group| group.name().to_str().map(str::to_owned))
        .collect();
    Some(Account {
        id: user.uid().to_string(),
        name,
        display_name,
        groups,
        uid: Some(user.uid()),
        home: user.home_dir().to_str().map(str::to_owned),
        disabled: false,
    })
}

/// Answers the masked prompt with the password, when there is one, and refuses every other
/// prompt.
struct Answer {
    password: Option<String>,
}

impl ConversationAdapter for Answer {
    fn prompt(&self, _request: impl AsRef<OsStr>) -> PamResult<OsString> {
        Err(ErrorCode::ConversationError)
    }

    fn masked_prompt(&self, _request: impl AsRef<OsStr>) -> PamResult<OsString> {
        self.password
            .as_ref()
            .map(OsString::from)
            .ok_or(ErrorCode::ConversationError)
    }

    fn error_msg(&self, _message: impl AsRef<OsStr>) {}

    fn info_msg(&self, _message: impl AsRef<OsStr>) {}
}

/// `pam_authenticate`, then `pam_acct_mgmt`, under the configured service.
pub(crate) fn check_password(
    name: &str,
    password: &str,
    config: &SystemAccountsConfig,
) -> Result<bool, ProviderError> {
    let answer = Answer {
        password: Some(password.to_owned()),
    };
    let _call = Call::begin();
    let checked = TransactionBuilder::new_with_service(&config.pam_service)
        .username(name)
        .build(answer.into_conversation())
        .and_then(|mut transaction| {
            transaction.authenticate(AuthnFlags::empty())?;
            transaction.account_management(AuthnFlags::empty())
        });
    match checked {
        Ok(()) => Ok(true),
        Err(code) if is_refusal(code) => Ok(false),
        Err(code) => Err(ProviderError::internal(&format!(
            "PAM could not check the password: {code}"
        ))),
    }
}

/// A PAM answer that means "not this password, or not this account now", as opposed to
/// "could not find out".
fn is_refusal(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::AuthenticationError
            | ErrorCode::UserUnknown
            | ErrorCode::MaxTries
            | ErrorCode::PermissionDenied
            | ErrorCode::AccountExpired
            | ErrorCode::NewAuthTokRequired
            | ErrorCode::AuthTokExpired
            | ErrorCode::CredentialsExpired
            | ErrorCode::CredentialsInsufficient
            | ErrorCode::ConversationError
    )
}

/// `pam_acct_mgmt` alone under the configured service: no password, and nobody to answer a
/// question. `SILENT` because nobody reads the modules' messages either.
pub(crate) fn may_sign_in(
    account: &Account,
    config: &SystemAccountsConfig,
) -> Result<bool, ProviderError> {
    let _call = Call::begin();
    let checked = TransactionBuilder::new_with_service(&config.pam_service)
        .username(&account.name)
        .build(Answer { password: None }.into_conversation())
        .and_then(|mut transaction| transaction.account_management(AuthnFlags::SILENT));
    match checked {
        Ok(()) => Ok(true),
        Err(code) if is_account_refusal(code) => {
            // Without its file the service is `other`, whose refusal says nothing of the account.
            if let Err(lack) = rules_of(&config.pam_service, Path::new("/")) {
                return Err(ProviderError::internal(&lacking(
                    &config.pam_service,
                    &lack,
                )));
            }
            if may_mean_unreadable(code, account.uid, uzers::get_effective_uid()) {
                return Err(could_not_say(code, &config.pam_service));
            }
            Ok(false)
        }
        Err(code) => Err(could_not_say(code, &config.pam_service)),
    }
}

/// A PAM answer to an account check with no password that means "not this account now", as
/// opposed to "could not find out". It differs from [`is_refusal`] where the code speaks of the
/// caller: too few rights to read the account's data, or a question nobody could answer.
fn is_account_refusal(code: ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::AuthenticationError
            | ErrorCode::UserUnknown
            | ErrorCode::MaxTries
            | ErrorCode::PermissionDenied
            | ErrorCode::AccountExpired
            | ErrorCode::NewAuthTokRequired
            | ErrorCode::AuthTokExpired
            | ErrorCode::CredentialsExpired
    )
}

/// Whether a refusal can be `pam_unix` having no right to read the account: Debian's
/// `common-account` passes over that answer and ends in `pam_deny`, whose code this is. Only for a
/// process that is not root asking about an account other than its own.
fn may_mean_unreadable(code: ErrorCode, account: Option<u32>, process: u32) -> bool {
    code == ErrorCode::AuthenticationError && process != 0 && account != Some(process)
}

fn could_not_say(code: ErrorCode, service: &str) -> ProviderError {
    let file = match rules_of(service, Path::new("/")) {
        Ok(file) | Err(Lack::AccountRule(file)) => file,
        Err(Lack::File) => expected_file(service),
    };
    let hint = match code {
        ErrorCode::AuthInfoUnavailable
        | ErrorCode::CredentialsInsufficient
        | ErrorCode::AuthenticationError => {
            " (pam_unix answers root about any account, others only about their own)"
        }
        _ => "",
    };
    ProviderError::internal(&format!(
        "PAM could not say whether the account may sign in, by {}: {code}{hint}; \
         account_check \"off\" looks accounts up without asking",
        file.display()
    ))
}

/// Linux-PAM, as opposed to OpenPAM: it takes its words in any case, and reads `pam.conf` only
/// where there is no `pam.d` folder.
const LINUX_PAM: bool = cfg!(any(target_os = "linux", target_os = "android"));

/// Where PAM looks for a service, in its order: a folder `pam.d` with a file per service, or a
/// file `pam.conf` whose lines begin with the service's name.
#[cfg(any(target_os = "linux", target_os = "android"))]
const PLACES: &[&str] = &["etc/pam.d", "usr/lib/pam.d", "etc/pam.conf"];
#[cfg(target_os = "macos")]
const PLACES: &[&str] = &[
    "private/var/db/ManagedConfigurationFiles/com.apple.pam/etc/pam.d",
    "private/var/db/ManagedConfigurationFiles/com.apple.pam/etc/pam.conf",
    "etc/pam.d",
    "etc/pam.conf",
    "usr/local/etc/pam.d",
    "usr/local/etc/pam.conf",
    "usr/share/pam.d",
];
#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
const PLACES: &[&str] = &[
    "etc/pam.d",
    "etc/pam.conf",
    "usr/local/etc/pam.d",
    "usr/local/etc/pam.conf",
];

/// What a service lacks for PAM to have account rules of its own for it.
#[derive(Debug, PartialEq, Eq)]
enum Lack {
    File,
    /// This file is the service's, and PAM reads no account rule in it.
    AccountRule(PathBuf),
}

/// Refuses a service PAM has no account rules for: PAM would use `other` or refuse everyone, and
/// every lookup would answer that there is no such person.
pub(crate) fn check_service(service: &str) -> Result<(), ProviderError> {
    match rules_of(service, Path::new("/")) {
        Ok(_) => Ok(()),
        Err(lack) => Err(ProviderError::bad_value(&lacking(service, &lack))),
    }
}

fn lacking(service: &str, lack: &Lack) -> String {
    let what = match lack {
        Lack::File => format!(
            "has no file PAM can read: make {} with an account line",
            expected_file(service).display()
        ),
        Lack::AccountRule(file) => format!(
            "has no line PAM reads as an account rule in {}: give it one",
            file.display()
        ),
    };
    format!(
        "pam_service {service:?} {what}, or set account_check to \"off\" to look accounts up \
         without asking PAM"
    )
}

/// The file to make for a service, by the name PAM opens.
fn expected_file(service: &str) -> PathBuf {
    Path::new("/etc/pam.d").join(folded(service))
}

/// A word as this PAM compares it.
fn folded(word: &str) -> String {
    if LINUX_PAM {
        word.to_ascii_lowercase()
    } else {
        word.to_owned()
    }
}

/// The file under `root` where PAM finds the service, when it holds an account rule.
fn rules_of(service: &str, root: &Path) -> Result<PathBuf, Lack> {
    let service = folded(service);
    let is_folder = |place: &str| place.ends_with("pam.d");
    let folders_only = LINUX_PAM
        && PLACES
            .iter()
            .any(|place| is_folder(place) && root.join(place).is_dir());
    for place in PLACES {
        let mut path = root.join(place);
        let one_file_per_service = is_folder(place);
        if one_file_per_service {
            path.push(&service);
        } else if folders_only {
            continue;
        }
        // Read, not only seen: PAM passes over a file this process may not read.
        let Some(text) = path.is_file().then(|| fs::read(&path).ok()).flatten() else {
            continue;
        };
        let text = String::from_utf8_lossy(&text).replace("\\\n", " ");
        let mut rules = text
            .lines()
            .map(|line| {
                line.split('#')
                    .next()
                    .unwrap_or_default()
                    .split_whitespace()
            })
            .filter_map(|mut words| {
                let named = one_file_per_service || folded(words.next()?) == service;
                named.then_some(words)
            })
            .peekable();
        if !one_file_per_service && rules.peek().is_none() {
            continue;
        }
        return if rules.any(is_account_rule) {
            Ok(path)
        } else {
            Err(Lack::AccountRule(path))
        };
    }
    Err(Lack::File)
}

/// The words PAM takes between `account` and the module; `[value=action ...]` is the other form.
const CONTROLS: &[&str] = if LINUX_PAM {
    &[
        "required",
        "requisite",
        "sufficient",
        "optional",
        "include",
        "substack",
    ]
} else {
    &[
        "required",
        "requisite",
        "sufficient",
        "optional",
        "include",
        "binding",
    ]
};

/// Whether PAM reads these words as an account rule, or as taking in another file, which may hold
/// one (`@include` is Debian's). Nothing else of the syntax is judged.
fn is_account_rule<'a>(mut words: impl Iterator<Item = &'a str>) -> bool {
    let Some(kind) = words.next() else {
        return false;
    };
    if kind == "@include" {
        return words.next().is_some();
    }
    folded(kind.strip_prefix('-').unwrap_or(kind)) == "account"
        && words.next().is_some_and(|control| {
            control.starts_with('[') || CONTROLS.contains(&folded(control).as_str())
        })
        && words.next().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_uid_is_digits_only() {
        let config = SystemAccountsConfig::default();
        for id in ["", "+0", " 0", "0x0", "-1", "4294967296"] {
            assert_eq!(by_id(id, &config).unwrap(), None, "{id:?}");
        }
    }

    #[test]
    fn root_is_found_by_name_and_by_id() {
        let config = SystemAccountsConfig::default();
        let root = by_name("root", &config).unwrap().unwrap();
        assert_eq!(root.id, "0");
        assert_eq!(root.uid, Some(0));
        assert_eq!(by_id("0", &config).unwrap().unwrap().name, "root");
        assert!(!root.groups.is_empty());
        assert_eq!(by_name("no-such-account-x", &config).unwrap(), None);
    }

    #[test]
    fn the_conversation_answers_only_the_masked_prompt() {
        let answer = Answer {
            password: Some("pw".to_owned()),
        };
        assert_eq!(answer.masked_prompt("Password: ").unwrap(), "pw");
        assert_eq!(answer.prompt("login: "), Err(ErrorCode::ConversationError));
        let nobody = Answer { password: None };
        assert_eq!(
            nobody.masked_prompt("Password: "),
            Err(ErrorCode::ConversationError)
        );
    }

    /// What each code means when no password was given: `true` is "not this account now", which
    /// a lookup answers with nobody; `false` is "could not find out", which is an error.
    const ACCOUNT_CODES: &[(ErrorCode, bool, &str)] = &[
        (ErrorCode::AccountExpired, true, "the account has expired"),
        (
            ErrorCode::NewAuthTokRequired,
            true,
            "the password must be changed first",
        ),
        (
            ErrorCode::AuthTokExpired,
            true,
            "the password expired and may not be changed",
        ),
        (
            ErrorCode::CredentialsExpired,
            true,
            "the account's credentials have expired",
        ),
        (
            ErrorCode::PermissionDenied,
            true,
            "pam_time, pam_access: not now, not from here",
        ),
        (
            ErrorCode::AuthenticationError,
            true,
            "pam_deny, pam_nologin, pam_succeed_if",
        ),
        (
            ErrorCode::UserUnknown,
            true,
            "the modules know no such account",
        ),
        (ErrorCode::MaxTries, true, "the account's tries are used up"),
        (
            ErrorCode::AuthInfoUnavailable,
            false,
            "pam_unix cannot read the account's data",
        ),
        (
            ErrorCode::CredentialsInsufficient,
            false,
            "this process may not read the data",
        ),
        (
            ErrorCode::ConversationError,
            false,
            "a module asked, and nobody answers",
        ),
        (ErrorCode::OpenError, false, "a module could not be loaded"),
        (ErrorCode::SymbolError, false, "a module lacks the function"),
        (ErrorCode::ServiceError, false, "a module failed"),
        (
            ErrorCode::SystemError,
            false,
            "the system failed; also a module that is not there",
        ),
        (ErrorCode::BufferError, false, "no memory"),
        (ErrorCode::Abort, false, "PAM could not read its files"),
        (ErrorCode::Ignore, false, "no module had anything to say"),
        (ErrorCode::TryAgain, false, "not for account management"),
        (ErrorCode::SessionError, false, "not for account management"),
        (
            ErrorCode::CredentialsUnavailable,
            false,
            "not for account management",
        ),
        (
            ErrorCode::CredentialsError,
            false,
            "not for account management",
        ),
        (ErrorCode::NoModuleData, false, "not for account management"),
        (ErrorCode::AuthTokError, false, "not for account management"),
        (
            ErrorCode::AuthTokRecoveryError,
            false,
            "not for account management",
        ),
        (
            ErrorCode::AuthTokLockBusy,
            false,
            "not for account management",
        ),
        (
            ErrorCode::AuthTokDisableAging,
            false,
            "not for account management",
        ),
    ];

    #[test]
    fn each_account_code_is_a_refusal_or_an_error() {
        for (code, refused, why) in ACCOUNT_CODES {
            assert_eq!(is_account_refusal(*code), *refused, "{code:?}: {why}");
        }
    }

    #[test]
    fn pam_deny_says_nothing_of_an_account_this_process_may_not_read() {
        let refused = ErrorCode::AuthenticationError;
        assert!(may_mean_unreadable(refused, Some(1001), 1000));
        assert!(!may_mean_unreadable(refused, Some(1000), 1000), "its own");
        assert!(!may_mean_unreadable(refused, Some(1001), 0), "root");
        let expired = ErrorCode::AccountExpired;
        assert!(!may_mean_unreadable(expired, Some(1001), 1000));
    }

    #[test]
    fn an_account_pam_could_not_judge_is_an_error_naming_the_setting_and_the_file() {
        let error = could_not_say(ErrorCode::AuthInfoUnavailable, "coqui-no-such-service");
        let told = format!("{error:?}");
        for word in ["account_check", "/etc/pam.d/coqui-no-such-service", "root"] {
            assert!(told.contains(word), "{word} in {told}");
        }
    }

    /// A folder of its own standing for `/`, holding the given files.
    fn machine(files: &[(&str, &str)]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = root.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        root
    }

    #[test]
    fn a_service_is_found_where_pam_reads_it() {
        let root = machine(&[
            ("etc/pam.d/app", "account required pam_unix.so\n"),
            ("etc/pam.d/other", "account required pam_deny.so\n"),
        ]);
        let found = |service: &str| rules_of(service, root.path());
        assert_eq!(found("app"), Ok(root.path().join("etc/pam.d/app")));
        assert_eq!(found("another"), Err(Lack::File), "`other` is not its own");
        assert_eq!(found("."), Err(Lack::File), "a folder is no file");
        assert_eq!(found("APP").is_ok(), LINUX_PAM, "Linux-PAM lowercases it");
    }

    #[test]
    fn a_line_of_pam_conf_names_the_service() {
        let conf = "# app2 is a comment\napp account required pam_unix.so\napp3 auth required x\n";
        let root = machine(&[("etc/pam.conf", conf)]);
        let found = |service: &str| rules_of(service, root.path());
        let file = root.path().join("etc/pam.conf");
        assert_eq!(found("app"), Ok(file.clone()));
        assert_eq!(found("app2"), Err(Lack::File));
        assert_eq!(found("app3"), Err(Lack::AccountRule(file)));
        // Linux-PAM reads pam.conf only where there is no pam.d folder.
        fs::create_dir_all(root.path().join("etc/pam.d")).unwrap();
        assert_eq!(found("app").is_err(), LINUX_PAM);
    }

    #[test]
    fn a_file_needs_a_line_pam_reads_as_an_account_rule() {
        let held = |text: &str| {
            let root = machine(&[("etc/pam.d/app", text)]);
            rules_of("app", root.path()).is_ok()
        };
        for text in [
            "auth required a.so\n\taccount\trequired\tpam_unix.so",
            "-account optional pam_sss.so",
            "account [success=1 default=ignore] pam_unix.so",
            "account include system-auth # as login does",
            "@include common-account",
            "account \\\n required pam_unix.so",
        ] {
            assert!(held(text), "{text:?}");
        }
        assert_eq!(held("account substack system-auth"), LINUX_PAM);
        assert_eq!(held("Account Required pam_unix.so"), LINUX_PAM);
        for text in [
            "",
            "auth required pam_unix.so",
            "auth include system-auth",
            "# account required pam_unix.so",
            "acount required pam_unix.so",
            "account requird pam_unix.so",
            "account required",
            "@include",
        ] {
            assert!(!held(text), "{text:?}");
        }
    }

    #[test]
    fn what_a_service_lacks_is_told_with_the_file_and_the_setting() {
        let file = lacking("app", &Lack::File);
        let rule = lacking("app", &Lack::AccountRule("/etc/pam.d/app".into()));
        assert_ne!(file, rule);
        for told in [file, rule] {
            for word in ["account_check", "/etc/pam.d/app"] {
                assert!(told.contains(word), "{word} in {told}");
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_distribution_s_own_folder_counts_after_etc() {
        let root = machine(&[("usr/lib/pam.d/app", "account required pam_unix.so")]);
        let found = || rules_of("app", root.path());
        assert_eq!(found(), Ok(root.path().join("usr/lib/pam.d/app")));
        // PAM opens the first file there is, whatever it holds.
        fs::create_dir_all(root.path().join("etc/pam.d")).unwrap();
        let first = root.path().join("etc/pam.d/app");
        fs::write(&first, "").unwrap();
        assert_eq!(found(), Err(Lack::AccountRule(first)));
    }
}
