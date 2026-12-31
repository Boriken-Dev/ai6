#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

extern crate alloc;

use core::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};

use guacara_api::error::unsupported;
use guacara_api::guatiao::library::ProviderError;
use guacara_api::guatiao::{Provider, Value};
use guacara_api::{
    Acting, Answer, Holding, Host, Listed, Listing, Lock, Locking, Looked, Looking, Placed,
    Placing, ProviderInfo, Reading, Removing, SecretProvider, Stating, Unlocking, VaultInfo,
    Vaulted, Vaulting, Writing, Written,
};

mod settings;
mod store;

pub use settings::{MemorySettings, SeedField, SeedItem};
pub use store::{CHECK_IN, CHECK_OUT, CHECKED_OUT, SET_PASSWORD};

use store::Store;

/// A provider that keeps its items in the instance that was built, and forgets them when it is dropped.
///
/// Built from [`MemorySettings`]; an instance has no state outside itself, so two are two stores.
#[derive(Provider)]
#[provider(
    SecretProvider,
    config = MemorySettings,
    id = "guacara_secrets_memory",
    name = "Memory",
    crate = ::guacara_api::guatiao
)]
pub struct Memory {
    store: Mutex<Store>,
    can_lock: bool,
    can_act: bool,
}

impl Memory {
    /// An empty instance that is never locked.
    #[must_use]
    pub fn new() -> Self {
        Self {
            store: Mutex::new(Store::empty()),
            can_lock: false,
            can_act: false,
        }
    }

    fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for Memory {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for Memory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Memory")
            .field("can_lock", &self.can_lock)
            .field("can_act", &self.can_act)
            .finish_non_exhaustive()
    }
}

impl TryFrom<MemorySettings> for Memory {
    type Error = ProviderError;

    fn try_from(settings: MemorySettings) -> Result<Self, ProviderError> {
        let store = Store::from_settings(settings)?;
        Ok(Self {
            can_lock: store.can_lock(),
            can_act: store.has_lendable() || store.can_lock(),
            store: Mutex::new(store),
        })
    }
}

impl SecretProvider for Memory {
    fn describe(&self) -> Result<ProviderInfo, ProviderError> {
        let mut info = ProviderInfo::new("Memory");
        info.description = Some("Items kept in this instance's memory".to_owned());
        info.can_list = true;
        info.can_write = true;
        info.can_look = true;
        info.can_lock = self.can_lock;
        info.can_act = self.can_act;
        info.can_place = true;
        info.can_write_places = true;
        info.can_tell_vaults = true;
        info.can_hold = true;
        Ok(info)
    }

    fn read(&self, request: Reading, _host: &dyn Host) -> Result<Value, ProviderError> {
        self.store().read(&request).to_answer()
    }

    fn state(&self, _request: Stating, _host: &dyn Host) -> Result<Lock, ProviderError> {
        Ok(self.store().state())
    }

    fn unlock(&self, request: Unlocking, _host: &dyn Host) -> Result<Value, ProviderError> {
        self.store().unlock(request)?.to_answer()
    }

    fn lock(&self, _request: Locking, _host: &dyn Host) -> Result<Lock, ProviderError> {
        self.store().lock()
    }

    fn list(&self, request: Listing, _host: &dyn Host) -> Result<Listed, ProviderError> {
        Ok(self.store().list(&request))
    }

    fn look(&self, request: Looking, _host: &dyn Host) -> Result<Looked, ProviderError> {
        Ok(self.store().look(&request))
    }

    fn write(&self, request: Writing, _host: &dyn Host) -> Result<Value, ProviderError> {
        self.store().write(request)?.to_answer()
    }

    fn remove(&self, request: Removing, _host: &dyn Host) -> Result<Written, ProviderError> {
        Ok(self.store().remove(&request))
    }

    fn act(&self, request: Acting, _host: &dyn Host) -> Result<Value, ProviderError> {
        if !self.can_act {
            return Err(unsupported("no item of this instance is lent"));
        }
        self.store().act(request)?.to_answer()
    }

    fn places(&self, request: Placing, _host: &dyn Host) -> Result<Placed, ProviderError> {
        Ok(self.store().places(&request))
    }

    fn hold(&self, request: Holding, _host: &dyn Host) -> Result<Value, ProviderError> {
        self.store().hold(&request)?.to_answer()
    }

    /// One vault, with no `id`: nothing else reaches what one instance holds.
    fn vaults(&self, _request: Vaulting, _host: &dyn Host) -> Result<Vaulted, ProviderError> {
        let vault = VaultInfo::new("", self.store().state().state).allowing([
            VaultInfo::READ,
            VaultInfo::USE,
            VaultInfo::ADD,
            VaultInfo::CHANGE,
            VaultInfo::REMOVE,
        ]);
        Ok(Vaulted::of(vec![vault]))
    }
}
