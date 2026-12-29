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
use crate::station::plugins::Plugins;

const PLANTED: &str = "pl4nted-s3cret-value";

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
        Self(config.way_in)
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

mod library {
    use super::{DoorVault, Greedy, ListVault, TestVault};

    guatiao::local_providers!(
        id = "ai6-test-secret-library",
        version = "0.0.0",
        providers = [TestVault, ListVault, DoorVault, Greedy]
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

    let written = super::super::provided::written_credential_facts(&plugins, Some(&catalog));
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
    assert!(line.contains("saving a secret provider's record"), "{line}");
    assert!(!line.contains(PLANTED), "{line}");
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
    // A Run that is gone masks only what is shaped like a credential.
    super::release(&state, "mission-1");
    assert!(super::mask(&state, "mission-1", PLANTED).contains(PLANTED));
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
