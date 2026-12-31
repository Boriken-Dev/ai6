// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where secrets come from: every place is read through a [`SecretKeeper`], by a secret's key and the further fields
//! the place takes, and may also lease, revoke and store.
//!
//! A provider that is loaded or built in is one of Guácara's kind `guacara_secrets`: `file` and `env` ([`builtin`]) are
//! registered by a Station before it scans for others, and a bootstrap file reads them before any library loads. Two
//! places are no provider: a value written `inline` in the reference, and the values sealed in the Registry.
//!
//! Calls block; make them from `spawn_blocking`, never on an async worker.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use guatiao::library::ProviderError;
use guatiao::schema::read::SchemaRef;
use guatiao::{Alloc, Map, Schema, Secret, Status, Value, ValueError};
use zeroize::Zeroizing;

#[cfg(feature = "daemon")]
use super::guacara::GuacaraSecrets;

/// The keys a secret's own fields may not use: the reference's (`provider`, `key`, `secret`) and
/// AI6's (`env`, `green_ink`, `kinds`, `targets`, and the gateway's marks of a secret it made from a pool's credential:
/// `moved_from`, `made_for`, `named_by`, `put_request`, `retired`, `remove_request`, `remove_attempts`,
/// `remove_after`).
pub const RESERVED_FIELDS: [&str; 15] = [
    "provider",
    "key",
    "secret",
    "env",
    "green_ink",
    "kinds",
    "targets",
    "moved_from",
    "made_for",
    "named_by",
    "put_request",
    "retired",
    "remove_request",
    "remove_attempts",
    "remove_after",
];

/// The places every program has without loading anything.
pub const BUILT_IN: [&str; 3] = ["file", "env", "inline"];

/// The place of values sealed in the Registry to named Stations. A Station makes it itself, so
/// it needs a Registry and a sealing key: nothing a bootstrap file reads can be kept there.
pub const REGISTRY_PROVIDER: &str = "registry";

/// The fields of a secret reference or a provider instance beyond the keys AI6 reads, by name,
/// as they were written. Never printed: [`Debug`](fmt::Debug) shows the names alone. They are held
/// as a Guatiao map in memory that is overwritten when it is freed, since a field such as
/// `inline`'s `value` may hold the secret itself. It serializes as the plain object.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretFields(Map);

impl Default for SecretFields {
    fn default() -> Self {
        Self(Map::new_in(Alloc::wiping()))
    }
}

impl SecretFields {
    /// The fields of `map`, copied into memory that is wiped when freed.
    ///
    /// # Errors
    ///
    /// When the copy cannot be allocated.
    pub fn new(map: &Map) -> Result<Self, ValueError> {
        map.clone_in(Alloc::wiping()).map(Self)
    }

    /// The fields of any serde object (a JSON one, say), for a caller that builds them from data.
    ///
    /// # Errors
    ///
    /// A message when `object` is not an object or holds what a value cannot.
    pub fn from_serde<T: serde::Serialize + ?Sized>(object: &T) -> Result<Self, String> {
        let value = guatiao_serde::adapt::to_value_in(object, Alloc::wiping())
            .map_err(|error| error.to_string())?;
        Map::try_from(value)
            .map(Self)
            .map_err(|_| "the fields are not a map".to_owned())
    }

    /// The field `name`.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name)
    }

    /// The field `name`, when it is text.
    pub fn get_str(&self, name: &str) -> Option<&str> {
        <&str>::try_from(self.0.get(name)?).ok()
    }

    /// The names, in order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys()
    }

    /// Whether there is none.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The fields as the map they are.
    pub fn as_map(&self) -> &Map {
        &self.0
    }

    /// The fields as a Guatiao map built in `alloc`.
    ///
    /// # Errors
    ///
    /// When the copy cannot be allocated.
    pub fn to_map_in(&self, alloc: Alloc) -> Result<Map, ProviderError> {
        self.0
            .clone_in(alloc)
            .map_err(|_| bad_value("a field of the secret cannot be handed to its provider"))
    }
}

impl fmt::Debug for SecretFields {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl serde::Serialize for SecretFields {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value = Value::from(self.0.clone());
        guatiao_serde::Serializable::from(&value).serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for SecretFields {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::DeserializeSeed as _;
        let value = guatiao_serde::ValueSeed::new(Alloc::wiping()).deserialize(deserializer)?;
        Map::try_from(value)
            .map(Self)
            .map_err(|_| serde::de::Error::custom("the fields are not a map"))
    }
}

/// Where one secret is: the provider (an instance's name, or a loaded provider's ID), its key
/// there, and the further fields that provider declares.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretSource {
    /// An instance (`[secret_provider.<name>]`) or a loaded provider with its default settings.
    pub provider: String,
    /// The secret at the provider: a path for `file`, a variable for `env`.
    pub key: String,
    /// What else the provider asks of one secret.
    pub fields: SecretFields,
}

impl SecretSource {
    /// The secret `key` of `provider`, with no further fields.
    pub fn new(provider: impl Into<String>, key: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            key: key.into(),
            fields: SecretFields::default(),
        }
    }
}

impl fmt::Debug for SecretSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretSource")
            .field("provider", &self.provider)
            .field("key", &self.key)
            .field("fields", &self.fields)
            .finish()
    }
}

/// A secret's value as it was read.
pub struct SecretRead {
    /// The value.
    pub value: Secret<String>,
    /// The revision of it, where one is kept: what a later [`SecretKeeper::store`] expects.
    pub revision: Option<String>,
}

/// A request for a lease of one secret.
#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "daemon"), allow(dead_code))]
pub(crate) struct SecretLeaseAsk {
    /// The secret at the provider.
    pub(crate) key: String,
    /// The further fields.
    pub(crate) fields: SecretFields,
    /// Seconds the lease may last.
    pub(crate) ttl_secs: f64,
    /// The Mission, or other holder, the lease is for.
    pub(crate) holder: String,
}

/// A lease a provider issued.
pub struct SecretLeased {
    /// What [`SecretKeeper::revoke`] takes.
    pub lease: String,
    /// The value.
    pub value: Secret<String>,
}

/// What a store left.
#[derive(Debug, Default)]
pub struct SecretStored {
    /// The revision now held, where one is kept.
    pub revision: Option<String>,
}

/// What a [`SecretKeeper`] stands on. An error's text never holds a value.
pub(crate) trait SecretPlace: Send + Sync {
    /// The names of what one secret may say besides its key.
    fn fields(&self) -> Vec<String>;

    fn read(&self, key: &str, fields: &SecretFields) -> Result<SecretRead, ProviderError>;

    /// `None` where the secret is not lent, and is read instead.
    fn lease(&self, _ask: SecretLeaseAsk) -> Result<Option<SecretLeased>, ProviderError> {
        Ok(None)
    }

    /// Ends a lease; one already gone is not an error.
    fn revoke(&self, _lease: &str) -> Result<(), ProviderError> {
        Err(not_offered("revoke"))
    }

    /// Keeps `value`, only over the revision `expect` where it names one: `GUATIAO_ERR_BUSY` when another is held.
    fn store(
        &self,
        _key: &str,
        _fields: &SecretFields,
        _value: &str,
        _expect: Option<&str>,
    ) -> Result<SecretStored, ProviderError> {
        Err(not_offered("store"))
    }
}

/// The names of the fields of `T`.
#[cfg_attr(not(feature = "daemon"), allow(dead_code))]
pub(crate) fn field_names<T: Schema>() -> Vec<String> {
    let schema = T::schema().ok();
    schema
        .as_ref()
        .and_then(SchemaRef::new)
        .map(|schema| {
            schema
                .fields()
                .map(|field| field.key().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn not_offered(what: &str) -> ProviderError {
    ProviderError::new(
        Status::GUATIAO_ERR_UNSUPPORTED,
        &format!("this secret provider does not {what}"),
    )
}

fn bad_value(message: &str) -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_BAD_VALUE, message)
}

/// Why a store did not keep its value. `Debug` shows a provider's status, never its words.
#[non_exhaustive]
pub enum SecretStoreError {
    /// The provider holds a revision other than the one the store expected.
    Conflict,
    /// The provider does not store.
    NotOffered,
    /// Anything else, from the provider.
    Failed(ProviderError),
}

impl fmt::Display for SecretStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflict => f.write_str("the secret changed since it was read"),
            Self::NotOffered => f.write_str("this secret provider does not store"),
            Self::Failed(_) => f.write_str("the secret provider did not store the value"),
        }
    }
}

impl fmt::Debug for SecretStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflict => f.write_str("Conflict"),
            Self::NotOffered => f.write_str("NotOffered"),
            Self::Failed(error) => f
                .debug_tuple("Failed")
                .field(&format_args!("{:?}", error.status))
                .finish(),
        }
    }
}

impl std::error::Error for SecretStoreError {}

/// A place secrets are kept in, and the further fields it takes.
pub struct SecretKeeper {
    place: Box<dyn SecretPlace>,
    fields: Vec<String>,
}

impl fmt::Debug for SecretKeeper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretKeeper")
            .field("fields", &self.fields)
            .finish_non_exhaustive()
    }
}

impl SecretKeeper {
    /// Over a built provider of Guácara's kind.
    #[cfg(feature = "daemon")]
    #[must_use]
    pub fn new(provider: Box<dyn guacara_api::SecretProvider>) -> Self {
        Self::of(GuacaraSecrets::new(provider))
    }

    /// The values written in the references themselves.
    #[must_use]
    pub fn inline() -> Self {
        Self::of(Inline)
    }

    pub(crate) fn of(place: impl SecretPlace + 'static) -> Self {
        Self {
            fields: place.fields(),
            place: Box::new(place),
        }
    }

    /// The fields one secret may name besides `key`.
    pub fn fields(&self) -> &[String] {
        &self.fields
    }

    /// Refuses a field this provider does not take, naming it and never its value.
    ///
    /// # Errors
    ///
    /// Which field.
    pub fn check_fields(&self, fields: &SecretFields) -> Result<(), String> {
        match fields
            .names()
            .find(|name| !self.fields.iter().any(|f| f == name))
        {
            Some(unknown) => Err(format!("its provider takes no field `{unknown}`")),
            None => Ok(()),
        }
    }

    /// Reads `key` with `fields`.
    ///
    /// # Errors
    ///
    /// The provider's.
    pub fn read(&self, key: &str, fields: &SecretFields) -> Result<SecretRead, ProviderError> {
        self.place.read(key, fields)
    }

    /// Leases `key` with `fields` for `ttl_secs`; `None` from a provider that does not lease.
    ///
    /// # Errors
    ///
    /// The provider's.
    pub fn lease(
        &self,
        key: &str,
        fields: &SecretFields,
        ttl_secs: f64,
        holder: &str,
    ) -> Result<Option<SecretLeased>, ProviderError> {
        self.place.lease(SecretLeaseAsk {
            key: key.to_owned(),
            fields: fields.clone(),
            ttl_secs,
            holder: holder.to_owned(),
        })
    }

    /// Revokes `lease`.
    ///
    /// # Errors
    ///
    /// The provider's.
    pub fn revoke(&self, lease: &str) -> Result<(), ProviderError> {
        self.place.revoke(lease)
    }

    /// Stores `value` as `key` with `fields`, replacing only the revision `expect` names when it
    /// names one.
    ///
    /// # Errors
    ///
    /// [`SecretStoreError::Conflict`] when the provider holds another revision.
    pub fn store(
        &self,
        key: &str,
        fields: &SecretFields,
        value: &str,
        expect: Option<&str>,
    ) -> Result<SecretStored, SecretStoreError> {
        self.place
            .store(key, fields, value, expect)
            .map_err(|error| match error.status {
                Status::GUATIAO_ERR_BUSY => SecretStoreError::Conflict,
                Status::GUATIAO_ERR_UNSUPPORTED => SecretStoreError::NotOffered,
                _ => SecretStoreError::Failed(error),
            })
    }
}

/// `inline`: a secret is its own field `value`.
struct Inline;

impl SecretPlace for Inline {
    fn fields(&self) -> Vec<String> {
        vec!["value".to_owned()]
    }

    fn read(&self, _key: &str, fields: &SecretFields) -> Result<SecretRead, ProviderError> {
        let value = read_inline(fields).map_err(|(_, message)| bad_value(&message))?;
        Ok(SecretRead {
            value: Secret::new(value.as_str().to_owned()),
            revision: None,
        })
    }
}

/// Why a built-in provider could not read a secret: the kind of failure and a message naming
/// the file or variable, never the value.
pub(crate) type ReadFailure = (io::ErrorKind, String);

/// `file`: the file `key`, relative to `dir` when relative; one trailing newline is dropped.
pub(crate) fn read_file(dir: Option<&Path>, key: &str) -> Result<Zeroizing<String>, ReadFailure> {
    if key.trim().is_empty() {
        return Err((
            io::ErrorKind::InvalidInput,
            "a secret of the file provider names no file (`key`)".to_owned(),
        ));
    }
    let path = match dir {
        Some(dir) if Path::new(key).is_relative() => dir.join(key),
        _ => PathBuf::from(key),
    };
    let mut value = Zeroizing::new(
        std::fs::read_to_string(&path)
            .map_err(|error| (error.kind(), format!("{}: {error}", path.display())))?,
    );
    if value.ends_with('\n') {
        value.pop();
        if value.ends_with('\r') {
            value.pop();
        }
    }
    if value.is_empty() {
        return Err((
            io::ErrorKind::InvalidData,
            format!("the secret file {} is empty", path.display()),
        ));
    }
    Ok(value)
}

/// `env`: the variable `key` of this process.
pub(crate) fn read_env(key: &str) -> Result<Zeroizing<String>, ReadFailure> {
    if !agentic_host_child::posix::is_name(key) {
        return Err((
            io::ErrorKind::InvalidInput,
            format!("{key:?} is not an environment variable's name"),
        ));
    }
    match std::env::var(key) {
        Ok(value) if value.is_empty() => Err((
            io::ErrorKind::InvalidData,
            format!("the environment variable {key} is empty"),
        )),
        Ok(value) => Ok(Zeroizing::new(value)),
        Err(std::env::VarError::NotPresent) => Err((
            io::ErrorKind::NotFound,
            format!("the environment variable {key} is not set"),
        )),
        Err(std::env::VarError::NotUnicode(_)) => Err((
            io::ErrorKind::InvalidData,
            format!("the environment variable {key} is not UTF-8"),
        )),
    }
}

/// `inline`: the field `value`, which must be the only one.
pub(crate) fn read_inline(fields: &SecretFields) -> Result<Zeroizing<String>, ReadFailure> {
    if let Some(other) = fields.names().find(|name| *name != "value") {
        return Err((
            io::ErrorKind::InvalidInput,
            format!("the inline provider takes only `value`, not `{other}`"),
        ));
    }
    match fields.get_str("value") {
        Some(value) if !value.is_empty() => Ok(Zeroizing::new(value.to_owned())),
        _ => Err((
            io::ErrorKind::InvalidInput,
            "an inline secret holds its value as non-empty text in `value`".to_owned(),
        )),
    }
}

/// Refuses fields `provider` (a built-in) does not take; `None` for another provider, which
/// declares its own.
pub(crate) fn builtin_fields_check(provider: &str, fields: &SecretFields) -> Option<String> {
    match provider {
        "file" | "env" => fields
            .names()
            .next()
            .map(|name| format!("the {provider} provider takes no field `{name}`")),
        "inline" => read_inline(fields).err().map(|(_, message)| message),
        _ => None,
    }
}

/// Refuses settings a built-in provider instance does not take; `None` for another provider.
pub(crate) fn builtin_settings_check(provider: &str, settings: &SecretFields) -> Option<String> {
    let allowed: &[&str] = match provider {
        "file" => &["dir"],
        "env" | "inline" => &[],
        _ => return None,
    };
    if let Some(name) = settings.names().find(|name| !allowed.contains(name)) {
        return Some(format!("the {provider} provider has no setting `{name}`"));
    }
    if provider == "file"
        && settings.get("dir").is_some_and(|_| {
            settings
                .get_str("dir")
                .is_none_or(|dir| dir.trim().is_empty())
        })
    {
        return Some("the file provider's `dir` is a non-empty path".to_owned());
    }
    None
}

/// The built-in providers, registered by a Station before it scans for others.
pub mod builtin {
    use std::io;
    use std::path::PathBuf;

    use guacara_api::{
        Answer as _, Field, Host, Outcome, ProviderInfo, Read, Reading, SecretProvider,
    };
    use guatiao::library::ProviderError;
    use guatiao::{FromValue, Schema, ToValue, Value};

    use super::{ReadFailure, bad_value, read_env, read_file};

    /// `file`'s settings.
    #[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
    #[map(crate = ::guatiao, deny_unknown_fields)]
    pub struct FileSecretsConfig {
        /// The directory a relative key is read from. Default: the Station's secrets directory
        /// (`[station.secrets] dir`); the working directory where there is none.
        #[schema(title = "Directory", format = "folder-path")]
        pub dir: Option<PathBuf>,
    }

    /// `env`'s settings: none.
    #[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
    #[map(crate = ::guatiao, deny_unknown_fields)]
    pub struct EnvSecretsConfig {}

    /// Reads each secret from a file, the item its path.
    #[derive(guatiao::Provider, Debug, Clone, Default)]
    #[provider(
        SecretProvider,
        id = "file",
        name = "Secret files",
        crate = ::guatiao,
        config = FileSecretsConfig
    )]
    pub struct FileSecrets {
        dir: Option<PathBuf>,
    }

    impl From<FileSecretsConfig> for FileSecrets {
        fn from(config: FileSecretsConfig) -> Self {
            Self { dir: config.dir }
        }
    }

    /// Reads each secret from the reading process's environment, the item the variable.
    #[derive(guatiao::Provider, Debug, Clone, Default)]
    #[provider(
        SecretProvider,
        id = "env",
        name = "Environment variables",
        crate = ::guatiao,
        config = EnvSecretsConfig
    )]
    pub struct EnvSecrets;

    impl From<EnvSecretsConfig> for EnvSecrets {
        fn from(_: EnvSecretsConfig) -> Self {
            Self
        }
    }

    /// The text `read` as the one field of an item.
    fn answer(
        read: Result<zeroize::Zeroizing<String>, ReadFailure>,
    ) -> Result<Value, ProviderError> {
        match read {
            Ok(text) => Read::of(vec![Field::new("value", text.as_str())]).to_answer(),
            Err((io::ErrorKind::NotFound, _)) => {
                Read::not(Outcome::Missing, "no such secret").to_answer()
            }
            Err((_, message)) => Err(bad_value(&message)),
        }
    }

    impl SecretProvider for FileSecrets {
        fn describe(&self) -> Result<ProviderInfo, ProviderError> {
            Ok(ProviderInfo::new("Secret files"))
        }

        fn read(&self, request: Reading, _: &dyn Host) -> Result<Value, ProviderError> {
            answer(read_file(self.dir.as_deref(), &request.item))
        }
    }

    impl SecretProvider for EnvSecrets {
        fn describe(&self) -> Result<ProviderInfo, ProviderError> {
            Ok(ProviderInfo::new("Environment variables"))
        }

        fn read(&self, request: Reading, _: &dyn Host) -> Result<Value, ProviderError> {
            answer(read_env(&request.item))
        }
    }

    guatiao::local_providers!(
        id = "ai6-secrets",
        version = env!("CARGO_PKG_VERSION"),
        providers = [FileSecrets, EnvSecrets]
    );
}

#[cfg(test)]
pub(crate) mod testing {
    //! A secret provider for tests: `fake-<key>-0451` for every key, lent, and its check ins recorded by holder.

    use std::sync::Mutex;

    use guacara_api::{
        Acted, Acting, ActionInfo, Answer as _, Field, Host, ItemInfo, Looked, Looking,
        ProviderInfo, Read, Reading, SecretProvider,
    };
    use guatiao::library::ProviderError;
    use guatiao::{FromValue, Schema, Secret, ToValue, Value};

    /// The check outs that ended, with the holder each was for.
    pub(crate) static REVOKED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    /// The check outs, with their holders.
    pub(crate) static ISSUED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

    /// How many of `holder`'s check outs ended.
    pub(crate) fn revoked_for(holder: &str) -> usize {
        REVOKED
            .lock()
            .unwrap()
            .iter()
            .filter(|(of, _)| of == holder)
            .count()
    }

    #[derive(ToValue, FromValue, Schema, Debug, Clone, Default)]
    #[map(crate = ::guatiao)]
    pub(crate) struct FakeSecretsConfig {}

    /// `fake-<key>-0451` for every key.
    #[derive(guatiao::Provider, Debug, Clone, Default)]
    #[provider(
        SecretProvider,
        id = "fake-secrets",
        name = "Fake secrets",
        crate = ::guatiao,
        config = FakeSecretsConfig
    )]
    pub(crate) struct FakeSecrets;

    impl From<FakeSecretsConfig> for FakeSecrets {
        fn from(_: FakeSecretsConfig) -> Self {
            Self
        }
    }

    /// The item `id`, one that is lent.
    pub(crate) fn lent(id: &str) -> ItemInfo {
        let mut item = ItemInfo::default();
        id.clone_into(&mut item.id);
        "token".clone_into(&mut item.kind);
        let mut check_out = ActionInfo::default();
        "check_out".clone_into(&mut check_out.name);
        item.actions = vec![check_out];
        item
    }

    impl SecretProvider for FakeSecrets {
        fn describe(&self) -> Result<ProviderInfo, ProviderError> {
            let mut info = ProviderInfo::new("Fake secrets");
            (info.can_look, info.can_act) = (true, true);
            Ok(info)
        }

        fn look(&self, request: Looking, _: &dyn Host) -> Result<Looked, ProviderError> {
            Ok(Looked::of(lent(&request.item)))
        }

        fn read(&self, request: Reading, _: &dyn Host) -> Result<Value, ProviderError> {
            let value = format!("fake-{}-0451", request.item);
            Read::of(vec![Field::new("value", value.as_str())]).to_answer()
        }

        fn act(&self, request: Acting, _: &dyn Host) -> Result<Value, ProviderError> {
            let mut acted = Acted::done(None);
            if request.action == "check_out" {
                let lease = uuid::Uuid::new_v4().simple().to_string();
                let holder = request.caller.on_behalf.unwrap_or_default();
                ISSUED.lock().unwrap().push((holder, lease.clone()));
                acted.lease = Some(Secret::new(lease));
            } else if let Some(lease) = request.lease {
                let issued = ISSUED.lock().unwrap();
                let holder = issued.iter().find(|(_, issued)| issued == lease.expose());
                let holder = holder.map(|(holder, _)| holder.clone()).unwrap_or_default();
                REVOKED
                    .lock()
                    .unwrap()
                    .push((holder, lease.expose().clone()));
            }
            acted.to_answer()
        }
    }

    guatiao::local_providers!(
        id = "ai6-fake-secrets",
        version = env!("CARGO_PKG_VERSION"),
        providers = [FakeSecrets]
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "daemon")]
    #[test]
    fn no_place_takes_a_field_a_secret_keeps_for_ai6() {
        let guacara = SecretKeeper::new(Box::new(testing::FakeSecrets));
        let registry = field_names::<crate::directorates::q::sealing::RegistrySecretFields>();
        assert_eq!(guacara.fields(), ["field"]);
        assert_eq!(SecretKeeper::inline().fields(), ["value"]);
        assert!(registry.contains(&"scope".to_owned()));
        for field in guacara.fields().iter().chain(&registry) {
            assert!(!RESERVED_FIELDS.contains(&field.as_str()), "{field}");
        }
    }
}
