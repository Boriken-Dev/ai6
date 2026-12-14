//! The credentials a provider's own sign-in made, as the Registry seals them.
//!
//! An account that says `credentials = "sign-in"` holds no loadout secret: what its provider's sign-in answered (a
//! LiteLLM key with the refresh token and client that renew it, an Open WebUI key or session) is one document, sealed
//! to the Stations that may hold it exactly as a harness's login files are, and renewed by the provider on the Station
//! that holds the renewal lease, under the same revision check. The document is the one file [`SIGN_IN_FILE`] of that
//! account's login, so the sealing, the Stations a login is added to, the lease and the round of renewals are the ones
//! a harness login has.
//!
//! The values are secrets: they are overwritten when the document is dropped, `Debug` shows the keys alone, and no
//! error or message here holds one.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use super::login_standing::sealed_name;
use super::logins::{LoginError, LoginFiles};
use super::pools::SIGN_IN_FILE;
use super::sealing::{Vault, VaultError};
use crate::directorates::registry::accounts::AccountRef;

/// The credentials a sign-in made and when they end, by the keys the account's kind names them with.
#[derive(Clone, PartialEq, Eq)]
pub struct SignedIn {
    credentials: BTreeMap<String, String>,
    expires_at: Option<String>,
    /// The account's settings as the provider kept them when it signed in (the address among them): what the
    /// credentials were made for.
    settings: BTreeMap<String, String>,
}

/// The sealed file's text: typed, so what is read back is what was written and nothing else.
#[derive(Serialize)]
struct Written<'a> {
    credentials: &'a BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expires_at: Option<&'a str>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    settings: &'a BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    credentials: BTreeMap<String, String>,
    #[serde(default)]
    expires_at: Option<String>,
    #[serde(default)]
    settings: BTreeMap<String, String>,
}

impl fmt::Debug for SignedIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignedIn")
            .field("keys", &self.credentials.keys().collect::<Vec<_>>())
            .field("expires_at", &self.expires_at)
            .field("settings", &self.settings)
            .finish()
    }
}

impl Drop for SignedIn {
    fn drop(&mut self) {
        self.credentials.values_mut().for_each(Zeroize::zeroize);
    }
}

impl SignedIn {
    /// The credentials `credentials` (by key) that end at `expires_at`, as RFC 3339 text, when the provider said.
    pub fn new(
        credentials: impl IntoIterator<Item = (String, String)>,
        expires_at: Option<String>,
    ) -> Self {
        Self {
            credentials: credentials.into_iter().collect(),
            expires_at,
            settings: BTreeMap::new(),
        }
    }

    /// These credentials as made for the account settings `settings` (as the provider keeps them): the address a
    /// credential may be sent to is the one in them.
    #[must_use]
    pub fn kept(mut self, settings: impl IntoIterator<Item = (String, String)>) -> Self {
        self.settings = settings.into_iter().collect();
        self
    }

    /// The settings the credentials were made for, by key.
    pub fn settings(&self) -> impl Iterator<Item = (&str, &str)> {
        self.settings
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }

    /// Whether `record_base_url`, the address a record now names, is the one these credentials were made for: the same
    /// scheme, host and port as the address the provider kept at sign-in. A credential is sent only where it was made;
    /// the path is the provider's to complete (Open WebUI keeps a server's `/api`). Credentials sealed with no address
    /// go nowhere.
    pub fn made_for(&self, record_base_url: Option<&str>) -> bool {
        let origin = |text: &str| {
            url::Url::parse(text.trim())
                .ok()
                .filter(url::Url::has_host)
                .map(|address| address.origin().ascii_serialization())
        };
        match (
            self.settings.get("base_url").and_then(|kept| origin(kept)),
            record_base_url.and_then(origin),
        ) {
            (Some(kept), Some(named)) => kept == named,
            _ => false,
        }
    }

    /// The value of the credential `key`.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.credentials.get(key).map(String::as_str)
    }

    /// The keys the sign-in made, in order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.credentials.keys().map(String::as_str)
    }

    /// Every credential, by key.
    pub fn credentials(&self) -> impl Iterator<Item = (&str, &str)> {
        self.credentials
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }

    /// When the credentials end, as RFC 3339 text, when the provider said.
    pub fn expires_at(&self) -> Option<&str> {
        self.expires_at.as_deref()
    }

    /// This sign-in after a renewal: the credentials the provider answered over the ones it left out, and the new end
    /// when it gave one.
    #[must_use]
    pub fn renewed(
        &self,
        credentials: impl IntoIterator<Item = (String, String)>,
        expires_at: Option<String>,
    ) -> Self {
        let mut merged = self.credentials.clone();
        merged.extend(credentials);
        Self {
            credentials: merged,
            expires_at: expires_at.or_else(|| self.expires_at.clone()),
            settings: self.settings.clone(),
        }
    }

    /// The login the Registry seals: the one file [`SIGN_IN_FILE`].
    pub fn to_login(&self) -> LoginFiles {
        LoginFiles::from_file(SIGN_IN_FILE, self.to_bytes().to_vec())
    }

    /// The sign-in a sealed login holds; `None` when it holds no [`SIGN_IN_FILE`] or that is not one.
    pub fn from_login(login: &LoginFiles) -> Option<Self> {
        Self::from_bytes(login.get(SIGN_IN_FILE)?)
    }

    /// The sign-in a file's text holds.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let read: Read = serde_json::from_slice(bytes).ok()?;
        Some(Self {
            credentials: read.credentials,
            expires_at: read.expires_at,
            settings: read.settings,
        })
    }

    /// The text of the sealed file, overwritten when dropped.
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(
            serde_json::to_vec(&Written {
                credentials: &self.credentials,
                expires_at: self.expires_at.as_deref(),
                settings: &self.settings,
            })
            .expect("a map of text serializes"),
        )
    }
}

/// The sign-in sealed as `account`'s, with the revision it was opened at.
///
/// # Errors
///
/// [`VaultError::NotFound`] when none was sealed, [`VaultError::NotNamed`] when it is not sealed to this Station, or the
/// value is not a sign-in ([`VaultError::Unreadable`]).
pub fn open(vault: &Vault, account: &AccountRef) -> Result<(SignedIn, u64), LoginError> {
    let opened = vault.open(&sealed_name(account))?;
    let login = LoginFiles::from_value(&opened.value).ok_or(VaultError::Unreadable)?;
    let signed = SignedIn::from_login(&login).ok_or(VaultError::Unreadable)?;
    Ok((signed, opened.revision))
}

/// What a renewal says when the address a record names is not the one its credentials were made for.
pub const ADDRESS_CHANGED: &str = "the address changed since the sign-in";

/// What is said when the address a record names is not the one its credentials were made for. It names the account and
/// the command that signs in again, and no value.
pub fn address_changed(account: &AccountRef) -> String {
    format!(
        "account {}/{}: {ADDRESS_CHANGED}: `ai6 pools sign-in {} {} --replace`",
        account.pool, account.account, account.pool, account.account
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made() -> SignedIn {
        SignedIn::new(
            [
                ("api_key".to_owned(), "sk-canary-1".to_owned()),
                ("refresh_token".to_owned(), "refresh-canary-1".to_owned()),
            ],
            Some("2031-01-01T00:00:00Z".to_owned()),
        )
    }

    #[test]
    fn a_sign_in_is_one_sealed_file_and_reads_back_whole() {
        let login = made().to_login();
        assert_eq!(format!("{login:?}"), r#"{"sign-in.json"}"#);
        let back = SignedIn::from_login(&login).expect("the file is a sign-in");
        assert_eq!(back, made());
        assert_eq!(back.get("api_key"), Some("sk-canary-1"));
        assert_eq!(login.expires_at(), Some(1_924_992_000.0));
    }

    #[test]
    fn credentials_go_only_to_the_origin_they_were_made_for() {
        let signed = made().kept([("base_url".to_owned(), "https://chat.example/api".to_owned())]);
        assert!(
            signed.made_for(Some("https://chat.example")),
            "the provider completes the path"
        );
        assert!(signed.made_for(Some("https://chat.example/api/")));
        for elsewhere in [
            "https://chat.example:8443",
            "http://chat.example",
            "https://evil.example",
            "https://chat.example.evil.example",
            "not an address",
        ] {
            assert!(!signed.made_for(Some(elsewhere)), "{elsewhere}");
        }
        assert!(!signed.made_for(None));
        assert!(
            !made().made_for(Some("https://chat.example")),
            "sealed with no address"
        );
        let back = SignedIn::from_login(&signed.to_login()).unwrap();
        assert_eq!(back, signed);
        assert_eq!(
            back.renewed([], None).settings().collect::<Vec<_>>(),
            [("base_url", "https://chat.example/api")]
        );
    }

    #[test]
    fn debug_shows_the_keys_and_no_value() {
        let shown = format!("{:?}", made());
        assert!(
            shown.contains("api_key") && shown.contains("refresh_token"),
            "{shown}"
        );
        assert!(!shown.contains("canary"), "{shown}");
    }

    #[test]
    fn a_renewal_keeps_what_the_provider_left_out_and_takes_what_it_answered() {
        let renewed = made().renewed([("api_key".to_owned(), "sk-canary-2".to_owned())], None);
        assert_eq!(renewed.get("api_key"), Some("sk-canary-2"));
        assert_eq!(renewed.get("refresh_token"), Some("refresh-canary-1"));
        assert_eq!(renewed.expires_at(), Some("2031-01-01T00:00:00Z"));
    }

    #[test]
    fn a_file_that_is_no_sign_in_is_refused() {
        assert!(SignedIn::from_bytes(b"{}").is_none());
        assert!(SignedIn::from_bytes(br#"{"credentials":{},"other":1}"#).is_none());
        assert!(SignedIn::from_bytes(b"not json").is_none());
    }
}
