// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The keys the gateway keeps, held as secrets that `ai6.cfg` references.
//!
//! Each of the link keys (the agent link, Liaison, browsers and Stations) and the pages key is a
//! [`GatewayKey`]: the reference `ai6.cfg` names, or, when it names none, the file where earlier
//! releases kept the key. The gateway reads the secret and stops with a message when there is
//! none: a key is never made at start, since a gateway that made a different key would be a
//! different gateway to every relay and Station that pinned the old one, and two gateways given a
//! mistyped reference would each make their own. `universal-exports config make-keys` makes each
//! named key its provider does not hold yet, once, and stores it there.

use std::io;

use ai6::bootstrap::{GatewayKey, SecretRef};
use ai6::directorates::m::provider_secrets::Zeroizing;
use cabuya::auth::{Identity, Method};

use crate::PagesKey;

/// Where the secrets a key is held in are read and, for a key `config make-keys` makes, stored.
pub trait KeySecrets {
    /// The text the secret `reference` holds; `None` when its provider holds none under that key.
    ///
    /// # Errors
    ///
    /// A message that names the secret and never quotes it.
    fn read(&self, reference: &SecretRef) -> Result<Option<Zeroizing<String>>, String>;

    /// Stores `text` as the secret `reference` names, only when there is none: `Ok(false)` when
    /// there is one already, which another gateway made first.
    ///
    /// # Errors
    ///
    /// A message when the provider cannot store, naming the secret.
    fn store_new(&self, reference: &SecretRef, text: &str) -> Result<bool, String>;
}

/// The `file` and `env` providers, which a gateway reads before anything loads. A file is made
/// owner-only; a variable cannot be written, and any other provider is not one of these.
#[derive(Debug, Clone, Copy, Default)]
pub struct BuiltInSecrets;

impl KeySecrets for BuiltInSecrets {
    fn read(&self, reference: &SecretRef) -> Result<Option<Zeroizing<String>>, String> {
        match reference.read() {
            Ok(text) => Ok(Some(Zeroizing::new(text.as_str().to_owned()))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    fn store_new(&self, reference: &SecretRef, text: &str) -> Result<bool, String> {
        let SecretRef::Provider(source) = reference else {
            return Err(format!("{} cannot be written", reference.describe()));
        };
        if source.provider != "file" {
            return Err(format!(
                "{} cannot be written by the gateway",
                reference.describe()
            ));
        }
        let path = std::path::Path::new(&source.key);
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("{}: the directory: {error}", reference.describe()))?;
        }
        match ai6::private_file::create_new(path, text.as_bytes()) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            Err(error) => Err(format!("{}: {error}", reference.describe())),
        }
    }
}

/// A key held, and whether the gateway made it now.
#[derive(Debug)]
pub struct HeldKey<T> {
    /// The key.
    pub key: T,
    /// Whether `config make-keys` made it now, because the configuration named a secret its
    /// provider did not hold yet.
    pub made: bool,
}

/// What an absent key is, said as the gateway refuses to start: the setting, where it looked, and
/// how a deployment that has the key, and one that has not, names it.
fn not_named(setting: &str, key: &GatewayKey) -> String {
    format!(
        "{setting} is neither named in ai6.cfg nor present: {} does not exist, and the gateway \
         does not make a key it was not told to keep. A deployment that has the key an earlier \
         release made leaves it at that place, or stores its contents in a secret provider and \
         names it, {setting} = {{ provider = \"NAME\", key = \"KEY\" }}; a new deployment names \
         where the key is to be kept and runs `universal-exports config make-keys` once",
        key.reference.describe()
    )
}

/// What a named key its provider does not hold is, said as the gateway refuses to start.
fn named_missing(setting: &str, key: &GatewayKey) -> String {
    format!(
        "{setting} names {}, which holds no key, and the gateway makes no key at start: store the \
         key this gateway had there, or run `universal-exports config make-keys` once to make it",
        key.reference.describe()
    )
}

/// Reads the secret `key` names. When it holds none, a key the configuration named is made with
/// `make` when `making` (`config make-keys`), stored, and read back as another gateway's would be
/// if it was first; otherwise, and for a key the configuration did not name, the answer is why the
/// start stops.
fn held<T>(
    secrets: &dyn KeySecrets,
    setting: &str,
    key: &GatewayKey,
    making: bool,
    parse: impl Fn(&str) -> Result<T, String>,
    make: impl FnOnce() -> Result<(T, Zeroizing<String>), String>,
) -> Result<HeldKey<T>, String> {
    let at = |error: String| format!("{setting}: {error}");
    if let Some(text) = secrets.read(&key.reference).map_err(at)? {
        let key = parse(text.as_str())
            .map_err(|error| format!("{setting}: {}: {error}", key.reference.describe()))?;
        return Ok(HeldKey { key, made: false });
    }
    if !key.named {
        return Err(not_named(setting, key));
    }
    if !making {
        return Err(named_missing(setting, key));
    }
    let (made, text) = make().map_err(at)?;
    if secrets
        .store_new(&key.reference, text.as_str())
        .map_err(at)?
    {
        return Ok(HeldKey {
            key: made,
            made: true,
        });
    }
    // Another gateway made it first: theirs is the key.
    let text = secrets
        .read(&key.reference)
        .map_err(at)?
        .ok_or_else(|| format!("{setting}: {} cannot be read", key.reference.describe()))?;
    let key = parse(text.as_str())
        .map_err(|error| format!("{setting}: {}: {error}", key.reference.describe()))?;
    Ok(HeldKey { key, made: false })
}

/// The link key `key` names, of `method`: the PEM text of a PKCS#8 key. With `making` (`config
/// make-keys`) a named key its provider does not hold is made and stored there.
///
/// # Errors
///
/// The setting, and why: no key where none was named, a named key not held when not `making`,
/// text that is no key of `method`, or a provider that cannot read or store.
pub fn link_key(
    secrets: &dyn KeySecrets,
    setting: &str,
    key: &GatewayKey,
    method: Method,
    making: bool,
) -> Result<HeldKey<Identity>, String> {
    held(
        secrets,
        setting,
        key,
        making,
        |text| crate::identity_from_text(text, method).map_err(|error| error.to_string()),
        || {
            let made = Identity::generate(method).map_err(|error| error.to_string())?;
            let text = crate::identity_text(&made).map_err(|error| error.to_string())?;
            Ok((made, text))
        },
    )
}

/// The pages key `key` names. A key nobody named is the file in the pages directory that earlier
/// releases wrote, 32 raw bytes; a key `ai6.cfg` names is 32 bytes written as base64 text, made
/// and stored with `making` as [`link_key`] does.
///
/// # Errors
///
/// As [`link_key`].
pub fn pages_key(
    secrets: &dyn KeySecrets,
    setting: &str,
    key: &GatewayKey,
    making: bool,
) -> Result<HeldKey<PagesKey>, String> {
    if let (false, Some(path)) = (key.named, key.file()) {
        return match std::fs::read(&path) {
            // 32 raw bytes, or the base64 text a loopback first start keeps there.
            Ok(bytes) => PagesKey::from_bytes(&bytes)
                .or_else(|raw| {
                    std::str::from_utf8(&bytes)
                        .map_err(|_| raw.clone())
                        .and_then(|text| PagesKey::parse(text.trim()).map_err(|_| raw))
                })
                .map(|key| HeldKey { key, made: false })
                .map_err(|error| format!("{setting}: {}: {error}", path.display())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Err(not_named(setting, key)),
            Err(error) => Err(format!("{setting}: {}: {error}", path.display())),
        };
    }
    held(secrets, setting, key, making, PagesKey::parse, || {
        let made = PagesKey::generate();
        let text = Zeroizing::new(made.text());
        Ok((made, text))
    })
}

/// How `ai6.cfg` stands for a key, as `config check` says it: what an existing deployment does to
/// move the key into a secret provider, or what stops the start.
#[derive(Debug, PartialEq, Eq)]
pub enum KeyStanding {
    /// Named, and the provider holds it.
    Named,
    /// Named, and the provider does not hold it: the start is refused until `config make-keys`
    /// makes it.
    NamedMissing,
    /// Not named, and the file earlier releases kept it in is there: it is used as it is.
    FileKept,
    /// Not named and not there: the start is refused.
    Missing,
}

/// The standing of `key` under `setting`, without making anything.
///
/// # Errors
///
/// When the provider cannot be read.
pub fn standing(
    secrets: &dyn KeySecrets,
    setting: &str,
    key: &GatewayKey,
    raw_file: bool,
) -> Result<KeyStanding, String> {
    let present = if raw_file && !key.named {
        key.file().is_some_and(|path| path.is_file())
    } else {
        secrets
            .read(&key.reference)
            .map_err(|error| format!("{setting}: {error}"))?
            .is_some()
    };
    Ok(match (key.named, present) {
        (true, true) => KeyStanding::Named,
        (true, false) => KeyStanding::NamedMissing,
        (false, true) => KeyStanding::FileKept,
        (false, false) => KeyStanding::Missing,
    })
}

/// The lines `config check` prints for a key, and whether the start would be refused.
pub fn describe_standing(
    setting: &str,
    key: &GatewayKey,
    standing: &KeyStanding,
    contents: &str,
) -> (String, bool) {
    let at = key.reference.describe();
    match standing {
        KeyStanding::Named => (format!("key {setting}: named, held by {at}"), false),
        KeyStanding::NamedMissing => (named_missing(setting, key), true),
        KeyStanding::FileKept => (
            format!(
                "key {setting}: not named; {at} is used as it is. To keep it in a secret provider \
                 instead, store {contents} there and set {setting} = {{ provider = \"NAME\", \
                 key = \"KEY\" }} in ai6.cfg"
            ),
            false,
        ),
        KeyStanding::Missing => (not_named(setting, key), true),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use ai6::directorates::q::secret_kind::SecretSource;

    use super::*;

    /// A secret provider that is a map in memory, standing for any provider that can store.
    #[derive(Default)]
    struct Memory {
        held: RefCell<BTreeMap<String, String>>,
        stores: RefCell<usize>,
    }

    impl KeySecrets for Memory {
        fn read(&self, reference: &SecretRef) -> Result<Option<Zeroizing<String>>, String> {
            let SecretRef::Provider(source) = reference else {
                return Err("not a provider".to_owned());
            };
            Ok(self
                .held
                .borrow()
                .get(&source.key)
                .map(|text| Zeroizing::new(text.clone())))
        }

        fn store_new(&self, reference: &SecretRef, text: &str) -> Result<bool, String> {
            let SecretRef::Provider(source) = reference else {
                return Err("not a provider".to_owned());
            };
            *self.stores.borrow_mut() += 1;
            Ok(self
                .held
                .borrow_mut()
                .insert(source.key.clone(), text.to_owned())
                .is_none())
        }
    }

    fn named(key: &str) -> GatewayKey {
        GatewayKey::named(SecretRef::Provider(SecretSource::new("test", key)))
    }

    fn unnamed(path: &std::path::Path) -> GatewayKey {
        GatewayKey::unnamed_file(path)
    }

    #[test]
    fn a_named_key_not_held_stops_the_start_and_make_keys_makes_it_once() {
        let secrets = Memory::default();
        let key = named("browser");
        let error = link_key(
            &secrets,
            "[unex] browser_link_identity",
            &key,
            Method::Noise,
            false,
        )
        .unwrap_err();
        assert!(error.contains("[unex] browser_link_identity"), "{error}");
        assert!(error.contains("config make-keys"), "{error}");
        assert_eq!(*secrets.stores.borrow(), 0, "the start makes nothing");
        let made = link_key(
            &secrets,
            "[unex] browser_link_identity",
            &key,
            Method::Noise,
            true,
        )
        .unwrap();
        assert!(made.made);
        assert_eq!(*secrets.stores.borrow(), 1);
        let again = link_key(
            &secrets,
            "[unex] browser_link_identity",
            &key,
            Method::Noise,
            false,
        )
        .unwrap();
        assert!(!again.made);
        assert_eq!(*secrets.stores.borrow(), 1, "a held key is not made again");
        assert_eq!(again.key.peer_id(), made.key.peer_id());
    }

    #[test]
    fn a_key_nobody_named_and_nobody_left_stops_the_start_and_makes_nothing() {
        let dir = crate::controls::tests::CaseDir::new();
        let key = unnamed(&dir.path().join("browser-link"));
        let error = link_key(
            &BuiltInSecrets,
            "[unex] browser_link_identity",
            &key,
            Method::Noise,
            true,
        )
        .unwrap_err();
        assert!(error.contains("[unex] browser_link_identity"), "{error}");
        assert!(
            error.contains("neither named in ai6.cfg nor present"),
            "{error}"
        );
        assert!(error.contains("provider"), "{error}");
        assert!(
            !dir.path().join("browser-link").exists(),
            "nothing was made: {error}"
        );
    }

    #[test]
    fn the_file_an_earlier_release_left_is_the_key_as_it_is() {
        let dir = crate::controls::tests::CaseDir::new();
        let path = dir.path().join("link");
        let made = crate::link_key::open_link_key(&path, Method::Noise).unwrap();
        let key = unnamed(&path);
        let held = link_key(
            &BuiltInSecrets,
            "[unex] browser_link_identity",
            &key,
            Method::Noise,
            false,
        )
        .unwrap();
        assert!(!held.made);
        assert_eq!(held.key.peer_id(), made.peer_id());
    }

    #[test]
    fn a_key_that_is_no_key_is_refused_naming_the_setting_and_never_quoting_it() {
        let secrets = Memory::default();
        secrets
            .held
            .borrow_mut()
            .insert("browser".to_owned(), "not-a-key-text".to_owned());
        let error = link_key(
            &secrets,
            "[unex] browser_link_identity",
            &named("browser"),
            Method::Noise,
            false,
        )
        .unwrap_err();
        assert!(error.contains("[unex] browser_link_identity"), "{error}");
        assert!(!error.contains("not-a-key-text"), "{error}");
    }

    #[test]
    fn the_pages_key_is_32_bytes_as_text_and_the_legacy_file_is_32_raw_bytes() {
        let secrets = Memory::default();
        let made = pages_key(&secrets, "[unex] pages_key", &named("pages"), true).unwrap();
        assert!(made.made);
        let text = secrets.held.borrow().get("pages").cloned().unwrap();
        assert_eq!(PagesKey::parse(&text).unwrap(), made.key);
        let standard = {
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD.encode([7u8; 32])
        };
        assert_eq!(
            PagesKey::parse(&standard).unwrap(),
            PagesKey::from_bytes(&[7u8; 32]).unwrap()
        );
        assert!(PagesKey::parse("AAAA").is_err());

        let dir = crate::controls::tests::CaseDir::new();
        let file = dir.path().join(".key");
        std::fs::write(&file, [9u8; 32]).unwrap();
        let held = pages_key(&BuiltInSecrets, "[unex] pages_key", &unnamed(&file), false).unwrap();
        assert_eq!(held.key, PagesKey::from_bytes(&[9u8; 32]).unwrap());
        std::fs::remove_file(&file).unwrap();
        let error =
            pages_key(&BuiltInSecrets, "[unex] pages_key", &unnamed(&file), true).unwrap_err();
        assert!(
            error.contains("neither named in ai6.cfg nor present"),
            "{error}"
        );
        assert!(!file.exists());
    }

    #[test]
    fn config_check_says_how_a_deployment_moves_and_what_stops_the_start() {
        let secrets = Memory::default();
        let dir = crate::controls::tests::CaseDir::new();
        let kept = dir.path().join("kept");
        crate::link_key::open_link_key(&kept, Method::Noise).unwrap();
        let line = |setting: &str, key: &GatewayKey| {
            let standing = standing(&BuiltInSecrets, setting, key, false).unwrap();
            describe_standing(setting, key, &standing, "its contents")
        };
        let (said, refused) = line("[unex] agent_link_identity", &unnamed(&kept));
        assert!(!refused);
        assert!(said.contains("store its contents"), "{said}");
        assert!(said.contains("[unex] agent_link_identity"), "{said}");
        let (said, refused) = line(
            "[unex] agent_link_identity",
            &unnamed(&dir.path().join("absent")),
        );
        assert!(refused, "{said}");
        let standing = standing(&secrets, "[unex] browser_link_identity", &named("b"), false);
        assert_eq!(standing, Ok(KeyStanding::NamedMissing));
        let (said, refused) = describe_standing(
            "[unex] browser_link_identity",
            &named("b"),
            &KeyStanding::NamedMissing,
            "its contents",
        );
        assert!(refused, "a named key not held stops the start: {said}");
        assert!(said.contains("config make-keys"), "{said}");
    }
}
