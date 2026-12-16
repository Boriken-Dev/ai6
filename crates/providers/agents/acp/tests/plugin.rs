//! Loads the built handler library through the Station's plugin host.

mod support;
use ai6::station::plugins::Plugins;
use support::built;

/// The cdylib Cargo built.
fn plugins() -> Plugins {
    Plugins::scan(&[built("ai6-agent-acp")])
}

#[test]
fn the_built_library_loads_and_builds_without_settings() {
    let plugins = plugins();
    assert!(
        plugins
            .handlers()
            .iter()
            .any(|provider| provider.id == "acp" && provider.unavailable.is_none()),
        "{:?}",
        plugins.scan_summary()
    );
    plugins
        .handler("acp", None)
        .expect("the acp handler builds without settings");
}
