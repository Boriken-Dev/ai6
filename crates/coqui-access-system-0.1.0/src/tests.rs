use coqui_access::guatiao::{FromValue, Status, ToValue};

use super::*;

/// The provider with PAM left out of its lookups, for tests about anything else: a machine that
/// builds this has no file for the default service.
fn unchecked() -> SystemAccountsBuilder {
    SystemAccounts::builder().account_check(AccountCheck::Off)
}

fn account(uid: Option<u32>, groups: &[&str]) -> os::Account {
    os::Account {
        id: "1".to_owned(),
        name: "someone".to_owned(),
        display_name: None,
        groups: groups.iter().map(|group| (*group).to_owned()).collect(),
        uid,
        home: None,
        disabled: false,
    }
}

#[test]
fn a_person_carries_its_uid_and_home_when_the_os_gave_them() {
    let mut full = account(Some(1234), &["staff"]);
    full.home = Some("/home/someone".to_owned());
    let person = full.person();
    let text = |name: &str| {
        person
            .attributes
            .get(name)
            .and_then(|value| String::from_value(value).ok())
    };
    assert_eq!(text("home").as_deref(), Some("/home/someone"));
    assert_eq!(text("uid").as_deref(), Some("1234"));
    let bare = account(None, &[]).person();
    assert!(bare.attributes.is_empty(), "nothing is invented");
}

#[test]
fn the_defaults_are_the_documented_ones_and_list_no_non_default() {
    let config = SystemAccountsConfig::default();
    assert_eq!(config.pam_service, "coqui-access");
    assert_eq!(config.account_check, AccountCheck::Pam);
    assert_eq!(config.domain, ".");
    assert!(config.groups.is_empty());
    #[cfg(target_os = "linux")]
    assert_eq!(config.min_uid, 1000);
    #[cfg(target_os = "freebsd")]
    assert_eq!(config.min_uid, 1001);
    #[cfg(target_os = "macos")]
    assert_eq!(config.min_uid, 501);
    assert!(config.non_defaults().is_empty());
}

#[test]
fn a_configuration_omitting_every_key_reads_as_the_defaults() {
    let empty = coqui_access::guatiao::Map::new().into();
    assert_eq!(
        Described::<SystemAccountsConfig>::from_value(&empty)
            .unwrap()
            .0,
        SystemAccountsConfig::default()
    );
    // Windows accounts carry no uid, so a min_uid there is refused and the default is kept.
    let uid = if cfg!(unix) { 5 } else { DEFAULT_MIN_UID };
    let written = Described(
        unchecked()
            .min_uid(uid)
            .groups(["wheel"])
            .build()
            .unwrap()
            .config()
            .clone(),
    )
    .to_value()
    .unwrap();
    let read = Described::<SystemAccountsConfig>::from_value(&written)
        .unwrap()
        .0;
    assert_eq!(read.min_uid, uid);
    assert_eq!(read.groups, ["wheel"]);
    assert_eq!(read.account_check, AccountCheck::Off);
}

#[test]
fn a_misspelled_key_is_refused() {
    let mut map = coqui_access::guatiao::Map::new();
    map.set("min_id", 5u32.to_value().unwrap());
    assert!(Described::<SystemAccountsConfig>::from_value(&map.into()).is_err());
}

#[test]
fn admitting_root_or_service_accounts_is_reported_not_refused() {
    #[cfg(unix)]
    {
        let with = |min_uid, account_check| SystemAccountsConfig {
            min_uid,
            account_check,
            ..SystemAccountsConfig::default()
        };
        assert_eq!(
            with(0, AccountCheck::Pam).non_defaults(),
            [NonDefault::AdmitsRoot]
        );
        assert_eq!(
            with(1, AccountCheck::Off).non_defaults(),
            [
                NonDefault::AdmitsServiceAccounts,
                NonDefault::AdmitsDisabledAccounts
            ]
        );
    }
    assert_eq!(NonDefault::AdmitsRoot.to_string(), "min_uid 0 admits root");
}

#[test]
fn a_check_is_pam_or_off() {
    for (text, expected) in [("pam", AccountCheck::Pam), ("off", AccountCheck::Off)] {
        let mut map = coqui_access::guatiao::Map::new();
        map.set("account_check", text);
        let read = Described::<SystemAccountsConfig>::from_value(&map.into()).unwrap();
        assert_eq!(read.0.account_check, expected);
    }
    let mut map = coqui_access::guatiao::Map::new();
    map.set("account_check", "on");
    assert!(Described::<SystemAccountsConfig>::from_value(&map.into()).is_err());
}

#[cfg(unix)]
#[test]
fn a_service_with_no_file_is_refused_unless_the_check_is_off() {
    let builder = SystemAccounts::builder().pam_service("coqui-no-such-service");
    let refused = builder.clone().build().unwrap_err();
    assert_eq!(refused.status, Status::GUATIAO_ERR_BAD_VALUE);
    let told = format!("{refused:?}");
    for word in ["account_check", "/etc/pam.d/coqui-no-such-service"] {
        assert!(told.contains(word), "{word} in {told}");
    }
    assert!(builder.account_check(AccountCheck::Off).build().is_ok());
}

#[cfg(not(unix))]
#[test]
fn the_account_check_has_no_effect_where_there_is_no_pam() {
    for check in [AccountCheck::Pam, AccountCheck::Off] {
        let accounts = SystemAccounts::builder()
            .account_check(check)
            .build()
            .unwrap();
        assert!(accounts.config().non_defaults().is_empty());
    }
}

#[cfg(not(unix))]
#[test]
fn a_min_uid_is_refused_where_accounts_carry_no_uid() {
    assert!(
        SystemAccounts::builder()
            .min_uid(DEFAULT_MIN_UID)
            .build()
            .is_ok()
    );
    assert!(SystemAccounts::builder().min_uid(5).build().is_err());
}

#[test]
fn malformed_options_are_refused_with_a_bad_value() {
    for builder in [
        unchecked().pam_service(""),
        unchecked().pam_service("../login"),
        unchecked().pam_service("a\0b"),
        unchecked().domain(""),
        unchecked().groups([""]),
    ] {
        let refused = builder.build().unwrap_err();
        assert_eq!(refused.status, Status::GUATIAO_ERR_BAD_VALUE);
    }
}

#[test]
fn min_uid_and_groups_narrow_who_is_admitted() {
    let config = SystemAccountsConfig {
        min_uid: 1000,
        groups: vec!["staff".to_owned(), "wheel".to_owned()],
        ..SystemAccountsConfig::default()
    };
    assert!(account(Some(1000), &["users", "wheel"]).admitted_by(&config));
    assert!(!account(Some(999), &["wheel"]).admitted_by(&config));
    assert!(!account(Some(1000), &["users"]).admitted_by(&config));
    // No uid (Windows): only the groups apply.
    assert!(account(None, &["staff"]).admitted_by(&config));
    let any = SystemAccountsConfig {
        min_uid: 0,
        ..SystemAccountsConfig::default()
    };
    assert!(account(Some(0), &[]).admitted_by(&any));
}

#[test]
fn an_attempt_without_a_name_and_password_is_unknown_and_an_unknown_name_too() {
    let accounts = unchecked().build().unwrap();
    assert_eq!(
        accounts.authenticate(Attempt::default()).unwrap(),
        Verdict::Unknown
    );
    let nobody = Attempt {
        name: Some("no-such-account-x".to_owned()),
        secret: Some("pw".to_owned()),
        ..Attempt::default()
    };
    assert_eq!(accounts.authenticate(nobody).unwrap(), Verdict::Unknown);
    for value in ["", "a\0b"] {
        let lookup = Lookup {
            by: "name".to_owned(),
            value: value.to_owned(),
            ..Lookup::default()
        };
        assert_eq!(accounts.lookup(lookup).unwrap(), None);
    }
    let other = Lookup {
        by: "email".to_owned(),
        value: "a@b".to_owned(),
        ..Lookup::default()
    };
    assert_eq!(accounts.lookup(other).unwrap(), None);
}

#[test]
fn the_provider_says_what_it_takes() {
    let accounts = unchecked().build().unwrap();
    let described = Authenticator::describe(&accounts).unwrap();
    assert_eq!(described.takes.as_deref(), Some("password"));
    assert_eq!(described.name.as_deref(), Some("System accounts"));
}

#[cfg(unix)]
#[test]
fn root_is_not_admitted_by_default_but_is_with_min_uid_zero() {
    let root = || Lookup {
        by: "id".to_owned(),
        value: "0".to_owned(),
        ..Lookup::default()
    };
    let accounts = unchecked().build().unwrap();
    assert_eq!(accounts.lookup(root()).unwrap(), None);
    let everyone = unchecked().min_uid(0).build().unwrap();
    let person = everyone.lookup(root()).unwrap().unwrap();
    assert_eq!(person.name, "root");
    assert_eq!(person.id, "0");
    let attempt = Attempt {
        name: Some("root".to_owned()),
        secret: Some("not root's password".to_owned()),
        ..Attempt::default()
    };
    assert_eq!(accounts.authenticate(attempt).unwrap(), Verdict::Unknown);
}

#[test]
fn person_owner_uses_uid_and_name_on_unix_or_sid_on_windows() {
    let unix_account = os::Account {
        id: "1000".to_owned(),
        name: "ana".to_owned(),
        display_name: None,
        groups: Vec::new(),
        uid: Some(1000),
        home: Some("/home/ana".to_owned()),
        disabled: false,
    };
    assert_eq!(unix_account.owner().as_deref(), Some("1000:ana"));
    let unix_person = unix_account.person();
    assert_eq!(unix_person.id, "1000");
    assert_eq!(unix_person.owner.as_deref(), Some("1000:ana"));

    let windows_sid = "S-1-5-21-100-200-300-1001";
    let windows_account = os::Account {
        id: windows_sid.to_owned(),
        name: "ana".to_owned(),
        display_name: None,
        groups: Vec::new(),
        uid: None,
        home: None,
        disabled: false,
    };
    assert_eq!(windows_account.owner().as_deref(), Some(windows_sid));
    let windows_person = windows_account.person();
    assert_eq!(windows_person.id, windows_sid);
    assert_eq!(windows_person.owner.as_deref(), Some(windows_sid));
}
