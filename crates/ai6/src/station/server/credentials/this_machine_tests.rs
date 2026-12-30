//! A provider that asks another machine, built by the Station's desk with and without its address.

use std::sync::Arc;

use guacara_api::{Host, ProviderInfo, Reading, SecretProvider, SettingUse};
use guatiao::library::{ProviderError, Registry};
use guatiao::{FromValue, Schema, Status, ToValue, Value};

use super::CredentialDesk;
use crate::directorates::q::LoadoutCatalog;
use crate::station::plugins::Plugins;

#[derive(ToValue, FromValue, Schema, Debug, Clone, Default)]
#[map(default, crate = ::guatiao)]
struct FarSettings {
    /// Which machine is asked.
    #[schema(
        title = "Where",
        annotate("x-guacara-use", SettingUse::MACHINE_ADDRESS)
    )]
    place: String,
}

/// Asks another machine, or the usual one when it is given no address.
#[derive(guatiao::Provider, Debug)]
#[provider(
    SecretProvider,
    id = "test-far",
    name = "Another machine",
    crate = ::guatiao,
    config = FarSettings
)]
struct Far;

impl From<FarSettings> for Far {
    fn from(_: FarSettings) -> Self {
        Self
    }
}

impl SecretProvider for Far {
    fn describe(&self) -> Result<ProviderInfo, ProviderError> {
        Ok(ProviderInfo::default())
    }

    fn read(&self, _: Reading, _: &dyn Host) -> Result<Value, ProviderError> {
        Err(ProviderError::new(
            Status::GUATIAO_ERR_INTERNAL,
            "reads nothing",
        ))
    }
}

mod library {
    use super::Far;

    crate::guatiao::local_providers!(id = "ai6-test-far", version = "0.0.0", providers = [Far]);
}

/// Why the desk refuses the provider of a record with `settings`.
fn refused(plugins: &Arc<Plugins>, settings: &str) -> Vec<String> {
    let catalog = LoadoutCatalog::from_text(
        crate::bootstrap::format::Format::Toml,
        &format!("[secret_provider.v]\nprovider = 'test-far'\n{settings}\n"),
    )
    .unwrap();
    CredentialDesk::default()
        .into_builder()
        .catalog(catalog)
        .build()
        .check_providers(plugins)
}

#[test]
fn the_guacara_of_this_machine_is_asked_only_by_a_record_that_says_so() {
    let mut registry = Registry::new("ai6-test-far", env!("CARGO_PKG_VERSION"));
    registry
        .register_local("ai6-test-far", library::library)
        .expect("the provider registers");
    let plugins = Arc::new(Plugins::from_registry(registry));
    for wrong in [
        "",
        "place = ' '",
        "ask_this_machine = false",
        "place = 'unix:/run/vaults.sock'",
        "place = 'pipe://vaults'",
        "place = 'tcp://localhost:7'",
    ] {
        let said = refused(&plugins, wrong);
        assert!(
            matches!(said.as_slice(), [why] if why.contains("\"v\"")),
            "{wrong}: {said:?}"
        );
    }
    for right in [
        "ask_this_machine = true",
        "place = 'pipe://vaults'\nask_this_machine = true",
        "place = 'vaults.example:7'",
        "place = 'vaults.example:7'\nask_this_machine = true",
    ] {
        assert_eq!(refused(&plugins, right), Vec::<String>::new(), "{right}");
    }
}
