//! Secret providers loaded as Guatiao libraries, built by the Station's desk and leased through.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use guatiao::library::{ProviderError, Registry};
use guatiao::{Alloc, FromValue, Schema, Secret, Status, ToValue, Value};

use super::CredentialDesk;
use crate::directorates::q::secret_kind::{
    SecretAsk, SecretLeaseAsk, SecretLeased, SecretProvider, SecretProviderOffers, SecretRead,
};
use crate::directorates::q::{LoadoutCatalog, SecretError, SecretLeaseRequest};
use crate::directorates::registry::sources::{Source, SourceBatch, SourcePoll};
use crate::station::plugins::Plugins;

const PLANTED: &str = "pl4nted-s3cret-value";

#[test]
fn a_refused_setting_is_named_and_the_providers_words_are_not() {
    let schema = <TestVaultConfig as Schema>::schema().unwrap();
    let refused = |reason: String| {
        let error = crate::station::plugins::PluginBuildError::InvalidConfiguration {
            provider: "vault".to_owned(),
            reason,
        };
        super::built_error("vault", &error, Some(&schema))
    };
    let told = refused(format!("`run` does not take {PLANTED:?}"));
    assert!(told.contains("its settings (run);"), "{told}");
    assert!(!told.contains(PLANTED), "{told}");
    let told = refused(format!("runs out of {PLANTED:?}"));
    assert!(told.contains("its settings;"), "{told}");
}

/// The runs each built vault was given, and the leases it revoked.
static RUNS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static REVOKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[derive(ToValue, FromValue, Schema, Debug, Clone, Default)]
#[map(crate = ::guatiao)]
struct TestVaultConfig {
    /// The vault's own credential.
    #[schema(title = "Run")]
    run: Secret<String>,
}

/// A vault that leases `leased-<key>-in-<mount>` and declares one field, `mount`.
#[derive(guatiao::Provider, Debug, Clone)]
#[provider(
    SecretProvider,
    id = "test-vault",
    name = "Test vault",
    crate = ::guatiao,
    config = TestVaultConfig
)]
struct TestVault;

impl From<TestVaultConfig> for TestVault {
    fn from(config: TestVaultConfig) -> Self {
        RUNS.lock().unwrap().push(config.run.expose().clone());
        Self
    }
}

#[derive(ToValue, FromValue, Schema)]
#[map(crate = ::guatiao)]
struct VaultFields {
    /// Where in the vault.
    #[schema(title = "Mount")]
    mount: Option<String>,
}

fn refused(message: &str) -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_BAD_VALUE, message)
}

impl SecretProvider for TestVault {
    fn read(&self, ask: &Value) -> Result<Value, ProviderError> {
        let ask = SecretAsk::from_value(ask).map_err(|_| refused("ask"))?;
        SecretRead {
            value: Secret::new(format!("read-{}", ask.key)),
            revision: None,
        }
        .to_value_in(Alloc::wiping())
        .map_err(|_| refused("answer"))
    }

    fn fields(&self) -> Result<Value, ProviderError> {
        VaultFields::schema().map_err(|_| refused("schema"))
    }

    fn lease(&self, ask: &Value) -> Result<Value, ProviderError> {
        let ask = SecretLeaseAsk::from_value(ask).map_err(|_| refused("ask"))?;
        let mount = ask
            .fields
            .get("mount")
            .and_then(|mount| <&str>::try_from(mount).ok())
            .unwrap_or("root")
            .to_owned();
        if ask.key == "refused" {
            return Err(refused(&format!("no, and {PLANTED}")));
        }
        SecretLeased {
            lease: format!("lease-of-{}", ask.key),
            value: Secret::new(format!("leased-{}-in-{mount}", ask.key)),
        }
        .to_value_in(Alloc::wiping())
        .map_err(|_| refused("answer"))
    }

    fn revoke(&self, lease: &str) -> Result<(), ProviderError> {
        REVOKED.lock().unwrap().push(lease.to_owned());
        Ok(())
    }
}

impl SecretProviderOffers for TestVault {}

#[derive(ToValue, FromValue, Schema, Debug, Clone, Default)]
#[map(crate = ::guatiao)]
struct ListVaultConfig {
    /// The vault's credentials, tried in order.
    #[schema(title = "Tokens")]
    tokens: Vec<Secret<String>>,
}

/// A vault that takes several credentials of its own.
#[derive(guatiao::Provider, Debug, Clone)]
#[provider(
    SecretProvider,
    id = "test-list-vault",
    name = "Test list vault",
    crate = ::guatiao,
    config = ListVaultConfig
)]
struct ListVault {
    tokens: Vec<Secret<String>>,
}

impl From<ListVaultConfig> for ListVault {
    fn from(config: ListVaultConfig) -> Self {
        Self {
            tokens: config.tokens,
        }
    }
}

impl SecretProvider for ListVault {
    fn read(&self, _ask: &Value) -> Result<Value, ProviderError> {
        let tokens: Vec<&str> = self.tokens.iter().map(|t| t.expose().as_str()).collect();
        SecretRead {
            value: Secret::new(tokens.join("+")),
            revision: None,
        }
        .to_value_in(Alloc::wiping())
        .map_err(|_| refused("answer"))
    }
}

impl SecretProviderOffers for ListVault {}

#[derive(ToValue, FromValue, Schema, Debug, Clone, Default)]
#[map(crate = ::guatiao)]
struct DoorVaultConfig {
    /// Marked `writeOnly` alone, under a name that says nothing of a credential.
    #[schema(title = "Way in", write_only)]
    way_in: String,
    /// Where it is.
    #[schema(title = "Address")]
    address: Option<String>,
    /// Declared by a definition the schema does not hold.
    #[schema(title = "Lost")]
    #[map(default)]
    lost: crate::station::plugins::account_testing::Lost,
}

/// A vault whose own credential is marked in the lesser of the two ways: it answers with it.
#[derive(guatiao::Provider, Debug, Clone)]
#[provider(
    SecretProvider,
    id = "test-door-vault",
    name = "Door vault",
    crate = ::guatiao,
    config = DoorVaultConfig
)]
struct DoorVault(String);

impl From<DoorVaultConfig> for DoorVault {
    fn from(config: DoorVaultConfig) -> Self {
        Self(match <&str>::try_from(&config.lost.0) {
            Ok(lost) => format!("{}+{lost}", config.way_in),
            Err(_) => config.way_in,
        })
    }
}

impl SecretProvider for DoorVault {
    fn read(&self, _ask: &Value) -> Result<Value, ProviderError> {
        SecretRead {
            value: Secret::new(self.0.clone()),
            revision: None,
        }
        .to_value_in(Alloc::wiping())
        .map_err(|_| refused("answer"))
    }
}

impl SecretProviderOffers for DoorVault {}

/// A provider that keeps `env` for a field of its own.
#[derive(guatiao::Provider, Debug, Clone, Default)]
#[provider(SecretProvider, id = "test-greedy", name = "Greedy", crate = ::guatiao)]
struct Greedy;

#[derive(ToValue, FromValue, Schema)]
#[map(crate = ::guatiao)]
struct GreedyFields {
    /// Taken from AI6.
    #[schema(title = "Env")]
    env: Option<String>,
}

impl SecretProvider for Greedy {
    fn read(&self, _ask: &Value) -> Result<Value, ProviderError> {
        Err(refused("never"))
    }

    fn fields(&self) -> Result<Value, ProviderError> {
        GreedyFields::schema().map_err(|_| refused("schema"))
    }
}

impl SecretProviderOffers for Greedy {}

/// A Source that marks `way_in` a secret and quotes it in what it says of a poll that failed.
#[derive(guatiao::Provider, Debug, Clone)]
#[provider(
    Source,
    id = "test-quoting-source",
    name = "Quoting source",
    crate = ::guatiao,
    config = DoorVaultConfig
)]
struct QuotingSource(String);

impl From<DoorVaultConfig> for QuotingSource {
    fn from(config: DoorVaultConfig) -> Self {
        Self(config.way_in)
    }
}

impl Source for QuotingSource {
    fn poll(&self, _request: SourcePoll) -> Result<SourceBatch, ProviderError> {
        Err(refused(&format!("GET /items?key={} answered 401", self.0)))
    }
}

mod library {
    use super::{DoorVault, Greedy, ListVault, QuotingSource, TestVault};

    guatiao::local_providers!(
        id = "ai6-test-secret-library",
        version = "0.0.0",
        providers = [TestVault, ListVault, DoorVault, Greedy, QuotingSource]
    );
}

fn plugins() -> Arc<Plugins> {
    let mut registry = Registry::new("ai6-test", env!("CARGO_PKG_VERSION"));
    registry
        .register_local("ai6-test-secret-library", library::library)
        .expect("the test library registers");
    Arc::new(Plugins::from_registry(registry))
}

fn desk_of(catalog: &str) -> (CredentialDesk, Arc<LoadoutCatalog>) {
    let catalog = Arc::new(
        LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, catalog).unwrap(),
    );
    (
        CredentialDesk::builder()
            .catalog((*catalog).clone())
            .build(),
        catalog,
    )
}

fn request() -> SecretLeaseRequest {
    SecretLeaseRequest::with_ttl("station-a", "mission-lib", Duration::from_secs(60)).unwrap()
}

#[test]
fn a_provider_from_a_library_is_built_once_with_its_credential_and_leases() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("vault-run"), format!("{PLANTED}\n")).unwrap();
    let (desk, catalog) = desk_of(
        "[loadout.007]\nsecrets = ['db', 'api', 'refused']\n\
         [secret_provider.vault]\nprovider = 'test-vault'\n\
         run = { provider = 'file', key = 'vault-run' }\n\
         [secret.db]\nprovider = 'vault'\nkey = 'db'\nmount = 'prod'\n\
         [secret.api]\nprovider = 'vault'\nkey = 'api'\n\
         [secret.refused]\nprovider = 'vault'\nkey = 'refused'\n",
    );
    let desk = desk.into_builder().secrets_dir(dir.path()).build();
    let plugins = plugins();
    assert_eq!(desk.check_providers(&plugins), Vec::<String>::new());
    let broker = desk.broker(
        &plugins,
        &catalog,
        crate::bounds::TimeLimit::UNBOUNDED,
        None,
    );
    let loadout = catalog.entry("007").unwrap();
    let lease = broker
        .lease_names(loadout, &["db".to_owned(), "api".to_owned()], request())
        .unwrap();
    assert_eq!(
        lease.expose("db", str::to_owned).unwrap(),
        "leased-db-in-prod"
    );
    assert_eq!(
        lease.expose("api", str::to_owned).unwrap(),
        "leased-api-in-root"
    );
    // One instance, built once, with its credential read from the file its settings name.
    let built = RUNS
        .lock()
        .unwrap()
        .iter()
        .filter(|run| *run == PLANTED)
        .count();
    assert_eq!(built, 1);
    lease.revoke().unwrap();
    let revoked = REVOKED.lock().unwrap().clone();
    assert!(revoked.contains(&"lease-of-db".to_owned()), "{revoked:?}");
    assert!(revoked.contains(&"lease-of-api".to_owned()), "{revoked:?}");

    // The provider's own words never come back.
    let error = broker
        .lease_names(loadout, &["refused".to_owned()], request())
        .unwrap_err();
    assert_eq!(error, SecretError::Backend);
    for shown in [
        error.to_string(),
        format!("{error:?}"),
        format!("{lease:?}"),
        format!("{catalog:?}"),
        format!("{desk:?}"),
        format!("{broker:?}"),
    ] {
        assert!(!shown.contains(PLANTED), "{shown}");
    }
    let mut facts = crate::directorates::m::policies::StationFacts::default();
    facts.secrets = crate::directorates::m::policies::facts::SecretFacts::of(&catalog, None);
    for finding in crate::directorates::m::policies::EffectivePolicy::shipped_default()
        .judge_facts(&facts)
        .unwrap()
    {
        assert!(!finding.line().contains(PLANTED), "{}", finding.line());
    }
}

/// A credential in a list is read where it stands, and a secret moved out of one provider's settings is read for
/// that provider alone.
#[test]
fn a_secret_provider_reads_the_credentials_of_a_list_and_only_what_was_moved_out_of_it() {
    let dir = tempfile::tempdir().unwrap();
    for (name, value) in [("one", "first-token"), ("two", "second-token")] {
        std::fs::write(dir.path().join(name), value).unwrap();
    }
    let (desk, catalog) = desk_of(
        "[loadout.007]\nsecrets = ['mine', 'theirs']\n\
         [secret_provider.list]\nprovider = 'test-list-vault'\n\
         tokens = [{ secret = 'moved' }, { provider = 'file', key = 'two' }]\n\
         [secret_provider.other]\nprovider = 'test-list-vault'\ntokens = [{ secret = 'moved' }]\n\
         [secret.moved]\nprovider = 'file'\nkey = 'one'\nmoved_from = 'secret_provider:global/list/tokens/0'\n\
         [secret.mine]\nprovider = 'list'\nkey = 'x'\n\
         [secret.theirs]\nprovider = 'other'\nkey = 'x'\n",
    );
    let desk = desk.into_builder().secrets_dir(dir.path()).build();
    let plugins = plugins();
    let broker = desk.broker(
        &plugins,
        &catalog,
        crate::bounds::TimeLimit::UNBOUNDED,
        None,
    );
    let loadout = catalog.entry("007").unwrap();
    let lease = broker
        .lease_names(loadout, &["mine".to_owned()], request())
        .unwrap();
    assert_eq!(
        lease.expose("mine", str::to_owned).unwrap(),
        "first-token+second-token"
    );
    assert!(
        broker
            .lease_names(loadout, &["theirs".to_owned()], request())
            .is_err()
    );
    let refused = desk.check_providers(&plugins).join("\n");
    assert!(
        refused.contains("\"other\"") && !refused.contains("\"list\""),
        "{refused}"
    );
    assert!(!refused.contains("-token"), "{refused}");
}

/// A value typed into a setting its provider marks `writeOnly` alone goes on working, and the configuration's
/// findings name the setting until the record is saved.
#[test]
fn a_credential_marked_only_write_only_works_as_it_is_and_is_a_finding() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("kept"), "kept-way-in").unwrap();
    let catalog = "[loadout.007]\nsecrets = ['typed', 'moved']\n\
         [secret_provider.door]\nprovider = 'test-door-vault'\naddress = 'https://a.example'\n\
         way_in = 'pl4nted-s3cret-value'\n\
         [secret_provider.shut]\nprovider = 'test-door-vault'\nway_in = { secret = 'kept' }\n\
         [secret.kept]\nprovider = 'file'\nkey = 'kept'\n\
         [secret.typed]\nprovider = 'door'\nkey = 'x'\n\
         [secret.moved]\nprovider = 'shut'\nkey = 'x'\n";
    let (desk, catalog) = desk_of(catalog);
    let desk = desk.into_builder().secrets_dir(dir.path()).build();
    let plugins = plugins();
    assert_eq!(desk.check_providers(&plugins), Vec::<String>::new());
    let broker = desk.broker(
        &plugins,
        &catalog,
        crate::bounds::TimeLimit::UNBOUNDED,
        None,
    );
    let names = ["typed".to_owned(), "moved".to_owned()];
    let lease = broker
        .lease_names(catalog.entry("007").unwrap(), &names, request())
        .unwrap();
    for (name, value) in [("typed", PLANTED), ("moved", "kept-way-in")] {
        assert_eq!(lease.expose(name, str::to_owned).unwrap(), value, "{name}");
    }

    let (roster, theaters) = Default::default();
    let written = super::super::provided::written_credential_facts(
        &plugins,
        Some(&catalog),
        (&roster, &theaters),
    );
    assert_eq!(written, ["secret_provider.door.way_in"]);
    let facts =
        crate::directorates::m::policies::StationFacts::default().with_written_credentials(written);
    let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
        .judge_facts(&facts)
        .unwrap();
    let line = findings
        .iter()
        .find(|finding| finding.key == "records.inline_credentials")
        .map(|finding| finding.line())
        .expect("it is a finding");
    assert!(line.contains("secret_provider.door.way_in"), "{line}");
    assert!(line.contains("saving the record"), "{line}");
    assert!(!line.contains(PLANTED), "{line}");
}

/// What a setting declared by a reference that leads nowhere holds reaches its provider as it is written, and from the
/// secret a save moved it into; a finding names the written one and says why.
#[test]
fn a_provider_is_given_a_setting_whose_declaration_leads_nowhere() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("kept"), PLANTED).unwrap();
    let (desk, catalog) = desk_of(
        "[loadout.007]\nsecrets = ['typed', 'moved']\n\
         [secret_provider.door]\nprovider = 'test-door-vault'\nway_in = { secret = 'way' }\n\
         lost = 'pl4nted-s3cret-value'\n\
         [secret_provider.shut]\nprovider = 'test-door-vault'\nway_in = { secret = 'way' }\n\
         lost = { secret = 'kept' }\n\
         [secret.way]\nprovider = 'file'\nkey = 'kept'\n\
         [secret.kept]\nprovider = 'file'\nkey = 'kept'\nmoved_from = 'secret_provider:global/shut/lost'\n\
         [secret.typed]\nprovider = 'door'\nkey = 'x'\n\
         [secret.moved]\nprovider = 'shut'\nkey = 'x'\n",
    );
    let desk = desk.into_builder().secrets_dir(dir.path()).build();
    let plugins = plugins();
    assert_eq!(desk.check_providers(&plugins), Vec::<String>::new());
    let broker = desk.broker(
        &plugins,
        &catalog,
        crate::bounds::TimeLimit::UNBOUNDED,
        None,
    );
    let names = ["typed".to_owned(), "moved".to_owned()];
    let lease = broker
        .lease_names(catalog.entry("007").unwrap(), &names, request())
        .unwrap();
    for name in ["typed", "moved"] {
        assert_eq!(
            lease.expose(name, str::to_owned).unwrap(),
            format!("{PLANTED}+{PLANTED}"),
            "{name}"
        );
    }
    let (roster, theaters) = Default::default();
    let written = super::super::provided::written_credential_facts(
        &plugins,
        Some(&catalog),
        (&roster, &theaters),
    );
    let [written] = &written[..] else {
        panic!("{written:?}");
    };
    assert!(
        written.starts_with("secret_provider.door.lost (") && written.contains("leads nowhere"),
        "{written}"
    );

    // A handler and a Source are given one as a secret provider is, a table of settings too.
    desk.serve_records(&plugins);
    let config = tempfile::tempdir().unwrap();
    std::fs::write(
        config.path().join("operations.toml"),
        "[operation.G.sources.desk]\nprovider = 'test-door-vault'\nway_in = 'w'\nlost = { rows = [{ name = 'n' }] }\n",
    )
    .unwrap();
    std::fs::write(
        config.path().join("agents.toml"),
        "[agent.007]\nhandler = 'test-door-vault'\nhandler_settings = { way_in = 'w', lost = { provider = 'p', key = 'k' } }\n",
    )
    .unwrap();
    let files = crate::FileProvider::new(config.path());
    let snapshot = crate::directorates::m::config::ConfigProvider::load(&files, "").unwrap();
    assert!(snapshot.refused.is_empty(), "{:?}", snapshot.refused);
    let source = &snapshot.roster.operation("G").unwrap().sources["desk"].settings;
    let handler = &snapshot.roster.agent(None, "007").unwrap().handler_settings;
    for settings in [source, handler] {
        let given = plugins
            .settings_for_runner("test-door-vault", settings)
            .unwrap()
            .settings;
        assert_eq!(given.get("lost"), settings.get("lost"));
    }
}

#[test]
fn a_reserved_field_a_cycle_a_taken_name_and_an_unknown_field_are_refused() {
    let plugins = plugins();
    let (desk, _) = desk_of(
        "[loadout.007]\nsecrets = ['greedy']\n\
         [secret.greedy]\nprovider = 'test-greedy'\n",
    );
    let refused = desk.check_providers(&plugins);
    assert!(
        refused
            .iter()
            .any(|line| line.contains("test-greedy") && line.contains("`env`")),
        "{refused:?}"
    );

    let (desk, catalog) = desk_of(
        "[secret_provider.a]\nprovider = 'test-vault'\nrun = { provider = 'b', key = 'x' }\n\
         [secret_provider.b]\nprovider = 'test-vault'\nrun = { provider = 'a', key = 'y' }\n\
         [secret_provider.fake-secrets]\nprovider = 'test-vault'\n\
         run = { provider = 'inline', value = 'v' }\n\
         [secret_provider.c]\nprovider = 'test-vault'\nrun = { provider = 'inline', value = 'v' }\n\
         [loadout.007]\nsecrets = ['odd']\n\
         [secret.odd]\nprovider = 'c'\nshelf = 'x'\n",
    );
    let refused = desk.check_providers(&plugins);
    assert!(
        refused
            .iter()
            .any(|line| line.contains("leads back") && line.contains("a -> b -> a")),
        "{refused:?}"
    );
    assert!(
        refused
            .iter()
            .any(|line| line.contains("\"fake-secrets\"") && line.contains("loaded provider")),
        "{refused:?}"
    );
    assert!(
        refused
            .iter()
            .any(|line| line.contains("\"odd\"") && line.contains("`shelf`")),
        "{refused:?}"
    );
    let broker = desk.broker(
        &plugins,
        &catalog,
        crate::bounds::TimeLimit::UNBOUNDED,
        None,
    );
    assert_eq!(
        broker
            .lease_names(
                catalog.entry("007").unwrap(),
                &["odd".to_owned()],
                request()
            )
            .err(),
        Some(SecretError::Backend)
    );
}

#[test]
fn the_built_ins_are_registered_first_and_appear_with_their_schemas() {
    let plugins = plugins();
    let ids: Vec<String> = plugins
        .secret_providers()
        .into_iter()
        .map(|provider| provider.id)
        .collect();
    for id in ["file", "env", "inline", "test-vault"] {
        assert!(ids.iter().any(|loaded| loaded == id), "{id}: {ids:?}");
    }
    let file =
        guatiao::schema::read::SchemaRef::new(plugins.config_schema("file").unwrap()).unwrap();
    assert!(file.find("dir").is_some());
    let vault = guatiao::schema::read::SchemaRef::new(plugins.config_schema("test-vault").unwrap())
        .unwrap();
    assert!(vault.find("run").unwrap().is_sensitive());
}

#[test]
fn a_harness_gets_the_platform_variables_a_process_needs_unless_its_loadout_sets_them() {
    let station = |name: &str| match name {
        "SystemRoot" => Some("C:/Windows".to_owned()),
        "windir" => Some("C:/Windows".to_owned()),
        "ComSpec" => Some("C:/Windows/system32/cmd.exe".to_owned()),
        _ => None,
    };
    let names: Vec<String> = ["SystemRoot", "windir", "ComSpec", "PATHEXT"]
        .map(str::to_owned)
        .to_vec();
    let mut environment = std::collections::BTreeMap::from([
        ("PATH".to_owned(), "/loadout/bin".to_owned()),
        ("windir".to_owned(), "D:/Own".to_owned()),
    ]);
    super::with_os_variables(&mut environment, &names, &station);
    assert_eq!(environment["SystemRoot"], "C:/Windows");
    assert_eq!(environment["ComSpec"], "C:/Windows/system32/cmd.exe");
    assert_eq!(environment["windir"], "D:/Own", "the loadout's value stays");
    assert_eq!(environment["PATH"], "/loadout/bin");
    assert!(
        !environment.contains_key("PATHEXT"),
        "a variable the Station lacks is not invented"
    );
    // The default names what Windows needs to start a process, and a Station may change it.
    let defaults = crate::station::limits::HarnessLimits::default().os_env;
    for needed in ["SystemRoot", "windir", "ComSpec", "PATHEXT"] {
        assert!(defaults.iter().any(|name| name == needed), "{needed}");
    }
}

/// An Agent that sets no PATH gets the Station's own, and nothing else of the Station's
/// environment; one a loadout or the Agent sets is left exactly as it is.
#[test]
fn an_agent_with_no_path_is_given_the_stations_and_one_with_a_path_keeps_its_own() {
    let station = |name: &str| match name {
        "PATH" => Some("/station/bin:/usr/bin".to_owned()),
        "HOME" | "ANTHROPIC_API_KEY" => Some("must not be copied".to_owned()),
        _ => None,
    };
    let mut bare = std::collections::BTreeMap::from([("KEEP".to_owned(), "1".to_owned())]);
    super::with_station_path(&mut bare, &station);
    assert_eq!(bare["PATH"], "/station/bin:/usr/bin");
    assert_eq!(bare["KEEP"], "1");
    assert_eq!(bare.len(), 2, "only the PATH: {bare:?}");

    let mut own =
        std::collections::BTreeMap::from([("PATH".to_owned(), "/loadout/bin".to_owned())]);
    super::with_station_path(&mut own, &station);
    assert_eq!(own["PATH"], "/loadout/bin");
    assert_eq!(own.len(), 1);

    let mut empty = std::collections::BTreeMap::from([("PATH".to_owned(), String::new())]);
    super::with_station_path(&mut empty, &station);
    assert_eq!(empty["PATH"], "", "an empty PATH a loadout sets is its own");

    let mut nothing = std::collections::BTreeMap::new();
    super::with_station_path(&mut nothing, &|_| None);
    assert!(nothing.is_empty(), "a Station with no PATH invents none");
}

#[test]
fn a_platform_variable_may_not_name_a_credential_or_an_ai6_variable() {
    let mut limits = crate::station::limits::StationLimits::default();
    limits.validate().unwrap();
    for name in ["ANTHROPIC_API_KEY", "ai6_exports_token", "A=B", ""] {
        limits.harness.os_env = vec!["SystemRoot".to_owned(), name.to_owned()];
        let refusal = limits.validate().unwrap_err();
        assert!(refusal.contains("os_env"), "{name:?}: {refusal}");
    }
}

#[test]
fn a_run_is_leased_only_the_secrets_its_operation_lists_and_no_os_variable_outside_the_allowlist() {
    let catalog = LoadoutCatalog::from_text(
        crate::bootstrap::format::Format::Toml,
        "[loadout.007]\nsecrets = ['gh', 'shared']\nenv = { BASE = \"all\" }\n\
         [loadout.007.operation.G]\nenv = { TARGET = \"g\", LAYER = \"outer\" }\n\
         [loadout.007.operation.G2]\nenv = { LAYER = \"inner\" }\n\
         [loadout.007.operation.H]\nenv = { TARGET = \"h\" }\n\
         [secret.gh]\noperations = ['G']\n[secret.shared]\n",
    )
    .unwrap();
    let loadout = catalog.entry("007").unwrap();
    let (gh, shared) = (catalog.secret("gh"), catalog.secret("shared"));
    let lineage = |list: &[&str]| list.iter().map(|o| (*o).to_owned()).collect::<Vec<_>>();
    // A secret is for the Operations it lists and their descendants; one that lists none is
    // every Operation's, and says so.
    assert!(gh.serves(Some("G"), &[]) && gh.serves(Some("G2"), &lineage(&["G"])));
    assert!(!gh.serves(Some("H"), &[]) && !gh.serves(None, &[]));
    let facts = crate::directorates::m::policies::facts::SecretFacts::of(&catalog, None);
    assert!(
        shared.serves(Some("H"), &[])
            && facts
                .served_to_every_operation
                .contains(&"shared".to_owned())
    );
    // What the loadout adds is what the Operation names: never the union of every Operation's.
    assert_eq!(loadout.env_in(Some("G"), &[])["TARGET"], "g");
    assert_eq!(loadout.env_in(Some("H"), &[])["TARGET"], "h");
    assert!(loadout.env_in(None, &[]).is_empty());
    let child = loadout.env_in(Some("G2"), &lineage(&["G"]));
    assert_eq!(
        child["TARGET"], "g",
        "an ancestor's variable reaches its descendant"
    );
    assert_eq!(child["LAYER"], "inner", "the nearest Operation wins");
    assert!(!loadout.env_in(Some("H"), &[]).contains_key("LAYER"));
    // Station variables reach a Run only by the allowlist.
    let station = |name: &str| Some(format!("station-{name}"));
    let mut environment = std::collections::BTreeMap::new();
    super::with_os_variables(&mut environment, &["ALLOWED".to_owned()], &station);
    assert_eq!(environment.keys().collect::<Vec<_>>(), ["ALLOWED"]);
}

#[test]
fn a_run_result_reason_holding_a_leased_value_is_masked_when_filed() {
    let root = tempfile::tempdir().unwrap();
    let state = crate::station::server::tests::test_state(root.path(), "", "");
    let environment = std::collections::BTreeMap::from([
        ("DEPLOY_TOKEN".to_owned(), PLANTED.to_owned()),
        ("PATH".to_owned(), "/usr/local/bin:/usr/bin".to_owned()),
    ]);
    super::remember_masks(&state, "mission-1", None, &environment);
    let reason = format!("push refused: {PLANTED} is revoked; PATH=/usr/local/bin:/usr/bin");
    let filed = super::mask(&state, "mission-1", &reason);
    assert_eq!(
        filed, "push refused: [redacted] is revoked; PATH=/usr/local/bin:/usr/bin",
        "a secret's value goes, an ordinary variable's stays"
    );
    // What a Run that is gone says late is still masked while its Mission is not over.
    super::release(&state, "mission-1");
    assert!(!super::mask(&state, "mission-1", PLANTED).contains(PLANTED));
    // What is no Mission is forgotten with its Run.
    super::remember_masks(&state, "no-mission", None, &environment);
    assert!(!super::mask(&state, "no-mission", PLANTED).contains(PLANTED));
    super::release(&state, "no-mission");
    assert!(super::mask(&state, "no-mission", PLANTED).contains(PLANTED));
}

/// What an earlier Run of a Mission says late is filed while the next one works, or after it.
#[test]
fn a_late_reason_of_a_replaced_run_is_masked_until_its_mission_is_over() {
    use crate::MissionId;
    use crate::directorates::m::mission::MissionState;
    const ANOTHER: &str = "second-run-value-0452";
    let root = tempfile::tempdir().unwrap();
    let state = crate::station::server::tests::test_state(root.path(), "", "");
    let mission = "mission-replaced";
    state
        .missions
        .lock()
        .unwrap()
        .create(
            MissionId::try_new(mission).unwrap(),
            Some("G".to_owned()),
            "work".to_owned(),
            Some("007".to_owned()),
            None,
        )
        .unwrap();
    let held = |value: &str| {
        std::collections::BTreeMap::from([("DEPLOY_TOKEN".to_owned(), value.to_owned())])
    };
    let filed = || super::mask(&state, mission, &format!("{PLANTED} and {ANOTHER}"));
    super::remember_masks(&state, mission, None, &held(PLANTED));
    super::release(&state, mission);
    super::remember_masks(&state, mission, None, &held(ANOTHER));
    assert_eq!(filed(), "[redacted] and [redacted]");
    super::release(&state, mission);
    super::revoke_lapsed(&state);
    super::revoke_lapsed(&state);
    assert_eq!(filed(), "[redacted] and [redacted]", "the Mission waits");
    {
        let mut missions = state.missions.lock().unwrap();
        missions
            .transition(mission, MissionState::Abandoned)
            .unwrap();
    }
    super::revoke_lapsed(&state);
    assert_eq!(
        filed(),
        "[redacted] and [redacted]",
        "its end may be filed yet"
    );
    super::revoke_lapsed(&state);
    assert_eq!(filed(), format!("{PLANTED} and {ANOTHER}"), "it is over");
}

#[test]
fn with_redact_retained_false_the_value_is_kept_and_outside_default_policy() {
    let root = tempfile::tempdir().unwrap();
    let mut state = crate::station::server::tests::test_state(root.path(), "", "");
    let environment =
        std::collections::BTreeMap::from([("DEPLOY_TOKEN".to_owned(), PLANTED.to_owned())]);
    super::remember_masks(&state, "mission-1", None, &environment);
    let mut station = crate::directorates::m::config::StationRuntime::default();
    assert!(station.limits().secrets.redact_retained);
    let policy = crate::directorates::m::policies::EffectivePolicy::shipped_default();
    assert!(
        policy
            .judge_record(
                crate::directorates::m::config::ConfigRecord::Station,
                crate::directorates::m::config::ConfigRecord::SINGLETON_KEY,
                None,
                &guatiao::ToValue::to_value(&station).unwrap(),
            )
            .unwrap()
            .is_empty()
    );
    let mut limits = state.station.limits().clone();
    limits.secrets.redact_retained = false;
    state.station = state.station.clone().into_builder().limits(limits).build();
    assert_eq!(super::mask(&state, "mission-1", PLANTED), PLANTED);
    station.secrets.redact_retained = false;
    let findings = policy
        .judge_record(
            crate::directorates::m::config::ConfigRecord::Station,
            crate::directorates::m::config::ConfigRecord::SINGLETON_KEY,
            None,
            &guatiao::ToValue::to_value(&station).unwrap(),
        )
        .unwrap();
    assert_eq!(findings.places(), [("station", "secrets.redact_retained")]);
}

#[test]
fn a_failed_mission_s_filed_outcome_masks_the_values_its_run_was_given() {
    use crate::MissionId;
    use crate::directorates::m::mission::MissionState;
    let root = tempfile::tempdir().unwrap();
    let state = crate::station::server::tests::test_state(root.path(), "", "");
    let environment =
        std::collections::BTreeMap::from([("DEPLOY_TOKEN".to_owned(), PLANTED.to_owned())]);
    super::remember_masks(&state, "mission-p15", None, &environment);
    let mut mission = {
        let mut missions = state.missions.lock().unwrap();
        missions
            .create(
                MissionId::try_new("mission-p15").unwrap(),
                Some("G".to_owned()),
                "work".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap()
    };
    mission.state = MissionState::Failed;
    mission.failure = Some(format!("could not start: {PLANTED} was refused"));
    let filed = crate::station::server::terminal_outcome(&state, "mission-p15", &mission);
    assert_eq!(
        filed.reason(),
        Some("could not start: [redacted] was refused")
    );
    // What the harness said of its own failure is filed masked too.
    mission.failure = None;
    mission.reported_failure = Some(format!("auth failed with {PLANTED}"));
    let filed = crate::station::server::terminal_outcome(&state, "mission-p15", &mission);
    assert_eq!(filed.reason(), Some("auth failed with [redacted]"));
    assert!(!filed.to_string().contains(PLANTED), "{filed}");
}

/// The settings a record chose name a secret where a credential stands: the Station reads it as it builds the provider,
/// for that record alone where the credential was moved out of it.
#[test]
fn a_records_settings_are_given_the_secrets_they_name() {
    use crate::directorates::m::config::{ConfigProvider as _, FileProvider};
    use crate::directorates::m::theaters::TheaterAccess;
    use crate::provider_settings::ChosenSettings;

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("kept"), "kept-way-in").unwrap();
    std::fs::write(dir.path().join("typed"), PLANTED).unwrap();
    let config = tempfile::tempdir().unwrap();
    let settings = "way_in = { secret = 'kept' }";
    for (file, text) in [
        (
            "operations.toml",
            format!(
                "[operation.G.sources.desk]\nprovider = 'test-door-vault'\n{settings}\n\
                 [operation.G.sources.other]\nprovider = 'test-door-vault'\nway_in = {{ secret = 'of-007' }}\n"
            ),
        ),
        (
            "theaters.toml",
            format!(
                "[theater.box.access.transport]\nprovider = 'test-door-vault'\nconfig = {{ {settings} }}\n"
            ),
        ),
        (
            "agents.toml",
            format!(
                "[agent.007]\nhandler = 'test-door-vault'\n\
                 handler_settings = {{ way_in = {{ secret = 'of-007' }}, address = {{ secret = 'of-007' }} }}\n\
                 [agent.008]\nextends = '007'\n\
                 [[agent.009.route]]\nhandler = 'test-door-vault'\nhandler_settings = {{ {settings} }}\n"
            ),
        ),
    ] {
        std::fs::write(config.path().join(file), text).unwrap();
    }
    let snapshot = FileProvider::new(config.path()).load("").unwrap();
    assert!(snapshot.refused.is_empty(), "{:?}", snapshot.refused);
    let (desk, _) = desk_of(
        "[secret.kept]\nprovider = 'file'\nkey = 'kept'\n\
         [secret.of-007]\nprovider = 'file'\nkey = 'typed'\n\
         moved_from = 'agent:global/007/handler_settings/way_in'\n",
    );
    let desk = desk.into_builder().secrets_dir(dir.path()).build();
    let plugins = plugins();
    let given = |settings: &ChosenSettings| {
        plugins
            .settings_for_runner("test-door-vault", settings)
            .map(|given| given.settings)
    };

    let sources = &snapshot.roster.operation("G").unwrap().sources;
    let agent = |id: &str| snapshot.roster.agent(None, id).unwrap();
    let theaters = snapshot.settings.theaters.reachable();
    let transport = theaters
        .iter()
        .find_map(|theater| match &theater.access {
            TheaterAccess::Transport(access) => Some(&access.config),
            _ => None,
        })
        .unwrap();
    // Before a Station serves its records' secrets, a reference is told as one that cannot be read, never passed on.
    let early = given(transport).unwrap_err();
    assert!(early.contains("only a running Station"), "{early}");
    desk.serve_records(&plugins);
    for settings in [
        &sources["desk"].settings,
        transport,
        &agent("009").routes[0].handler_settings,
    ] {
        assert_eq!(
            given(settings).unwrap().get_str("way_in"),
            Some("kept-way-in")
        );
    }
    // An Agent that extends the one it was typed into is given it too, and what was moved out of a setting the schema
    // does not mark is read there as well.
    for id in ["007", "008"] {
        let read = given(&agent(id).handler_settings).unwrap();
        assert_eq!(read.get_str("way_in"), Some(PLANTED), "{id}");
        assert_eq!(read.get_str("address"), Some(PLANTED), "{id}");
    }
    let refused = given(&sources["other"].settings).unwrap_err();
    assert!(refused.contains("way_in"), "{refused}");
    assert!(!refused.contains(PLANTED), "{refused}");
    // Settings that are no record's, as a project's own file writes them, are given as they are.
    let written = agent("009").routes[0].handler_settings.value().clone();
    let loose = ChosenSettings::from_value(&written).unwrap();
    assert_eq!(given(&loose).unwrap(), loose);
}

/// A Theater's sources are given a secret by the judgement every record has: one that was typed into another Theater and
/// moved out of it is that Theater's alone.
#[cfg(unix)]
#[test]
fn a_theaters_sources_are_given_a_secret_only_where_its_record_may_have_it() {
    use crate::directorates::m::config::{ConfigProvider as _, FileProvider};
    use crate::directorates::registry::store::FileRegistry;
    use crate::station::node::theater::RegistryNodes;
    use agentic_host::model::ExecStart;

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("typed"), PLANTED).unwrap();
    let config = tempfile::tempdir().unwrap();
    let theater = |id: &str| {
        format!(
            "[theater.{id}.access.sources]\nexec = ['desk']\n[theater.{id}.access.sources.source.desk]\n\
             provider = 'bench'\ntoken = {{ secret = 'of-lab' }}\nlog = '{}'\n",
            dir.path().join(format!("{id}.log")).display()
        )
    };
    std::fs::write(
        config.path().join("theaters.toml"),
        theater("lab") + &theater("other"),
    )
    .unwrap();
    let snapshot = FileProvider::new(config.path()).load("").unwrap();
    assert!(snapshot.refused.is_empty(), "{:?}", snapshot.refused);
    let (desk, _) = desk_of(
        "[secret.of-lab]\nprovider = 'file'\nkey = 'typed'\n\
         moved_from = 'theater:global/lab/access/sources/source/desk/token'\n",
    );
    let desk = desk.into_builder().secrets_dir(dir.path()).build();
    let library = crate::test_binaries::built_library("ai6_test_bohio_bench").expect("the bench");
    let nodes = RegistryNodes::new(
        Arc::new(FileRegistry::open(dir.path().join("registry"))),
        "a",
        dir.path(),
    );
    let plugins = Arc::new(Plugins::scan(&[library]).station_nodes(Arc::new(nodes)));
    desk.serve_records(&plugins);
    let enters = |id: &str| {
        let theater = snapshot.settings.theaters.find(id).unwrap();
        let client = plugins.theater_transport(id, &theater.access).unwrap();
        let host = client.environment().unwrap();
        host.start(ExecStart::argv(["true"]))
            .map(drop)
            .map_err(|error| error.message().to_owned())
    };
    enters("lab").unwrap();
    let given = std::fs::read_to_string(dir.path().join("lab.log")).unwrap();
    // Once for the `uname` that names the machine's system and once for the command.
    assert_eq!(given.lines().collect::<Vec<_>>(), [PLANTED; 2]);
    let why = enters("other").expect_err("the secret of another Theater");
    assert!(why.contains("token") && !why.contains(PLANTED), "{why}");
    assert!(!dir.path().join("other.log").exists());
}

/// What a Source says of a poll that failed has the secrets read for it replaced before it is cut to the desk's
/// limit, so no part of one is kept either.
#[test]
fn a_failed_poll_quotes_no_secret_its_settings_name() {
    use crate::directorates::m::roster::Roster;
    use crate::directorates::registry::store::FileRegistry;
    use crate::station::limits::SourceLimits;
    use crate::station::sources::{PollBoard, SourceDesk, build_source};

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("kept"), PLANTED).unwrap();
    let config = tempfile::tempdir().unwrap();
    std::fs::write(
        config.path().join("operations.toml"),
        "[operation.G]\nintake = 'direct'\n[operation.G.sources.desk]\n\
         provider = 'test-quoting-source'\nway_in = { secret = 'kept' }\n",
    )
    .unwrap();
    let roster = Roster::read_dir(config.path()).unwrap();
    let (desk, _) = desk_of("[secret.kept]\nprovider = 'file'\nkey = 'kept'\n");
    let desk = desk.into_builder().secrets_dir(dir.path()).build();
    let plugins = plugins();
    desk.serve_records(&plugins);

    let half = "GET /items?key=".len() + PLANTED.len() / 2;
    for (bytes, whole) in [(4096, true), (half as u64, false)] {
        let board = Arc::new(PollBoard::default());
        let limits = SourceLimits {
            error_bytes: crate::Limit::at(bytes),
            ..SourceLimits::default()
        };
        let registry = tempfile::tempdir().unwrap();
        SourceDesk::new("station-a", limits)
            .board(board.clone())
            .run_with(
                &roster,
                &FileRegistry::open(registry.path()),
                &|provider, settings| build_source(&plugins, provider, settings),
                &|_, _| Err("no tracker".to_owned()),
            );
        let polls = board.snapshot();
        assert_eq!(polls.len(), 1, "{polls:?}");
        let error = &polls[0].1.failed.as_ref().expect("the poll failed").error;
        assert!(!error.contains(&PLANTED[..4]), "{error}");
        assert!(error.contains("GET /items"), "{error}");
        assert_eq!(error.contains("[redacted] answered 401"), whole, "{error}");
    }
}

/// A credential typed into a setting whose schema marks it, under a name that says nothing, is a finding in every record
/// that chose a provider; a reference in its place is none.
#[test]
fn a_typed_credential_is_a_finding_in_every_record_that_holds_one() {
    use crate::directorates::m::config::{ConfigProvider as _, FileProvider};

    let config = tempfile::tempdir().unwrap();
    let typed = format!("way_in = '{PLANTED}'");
    for (file, text) in [
        (
            "operations.toml",
            format!(
                "[operation.G.sources.desk]\nprovider = 'test-door-vault'\n{typed}\n\
                 [operation.G.sources.test-door-vault]\n{typed}\n\
                 [operation.G.sources.named]\nprovider = 'test-door-vault'\nway_in = {{ secret = 'kept' }}\n"
            ),
        ),
        (
            "theaters.toml",
            format!(
                "[theater.box.access.transport]\nprovider = 'test-door-vault'\nconfig = {{ {typed} }}\n"
            ),
        ),
        (
            "agents.toml",
            format!(
                "[agent.007]\nhandler = 'test-door-vault'\nhandler_settings = {{ {typed} }}\n\
                 [[agent.009.route]]\nhandler = 'claude'\n\
                 [[agent.009.route]]\nhandler = 'test-door-vault'\nhandler_settings = {{ {typed} }}\n"
            ),
        ),
    ] {
        std::fs::write(config.path().join(file), text).unwrap();
    }
    let snapshot = FileProvider::new(config.path()).load("").unwrap();
    assert!(snapshot.refused.is_empty(), "{:?}", snapshot.refused);
    let written = super::super::provided::written_credential_facts(
        &plugins(),
        None,
        (&snapshot.roster, &snapshot.settings.theaters),
    );
    assert_eq!(
        written,
        [
            "agent.007.handler_settings.way_in",
            "agent.009.route[1].handler_settings.way_in",
            "operation.G.sources.desk.way_in",
            "operation.G.sources.test-door-vault.way_in",
            "theater.box.way_in",
        ]
    );
}
