use super::{SecretBroker, SecretError, SecretLeaseRequest, SecretValue};
use crate::directorates::q::LoadoutCatalog;
use crate::directorates::q::secret_kind::builtin::{EnvSecrets, FileSecrets, InlineSecrets};
use crate::directorates::q::secret_kind::{
    SecretKeeper, SecretLeaseAsk, SecretLeased, SecretProvider, SecretProviderOffers,
    SecretProviderWrapper, SecretRead,
};
use guatiao::library::ProviderError;
use guatiao::{Alloc, FromValue, Map, Secret, Status, ToValue, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TEST_TTL: Duration = Duration::from_secs(300);
const PLANTED: &str = "pl4nted-s3cret-value";

#[derive(Default)]
struct VaultState {
    leased: Vec<SecretLeaseAsk>,
    revoked: Vec<String>,
    fail_lease: bool,
    fail_revoke: bool,
    empty: bool,
}

/// A provider that leases [`PLANTED`] and remembers what it leased and revoked.
#[derive(Clone, Default)]
struct Vault(Arc<Mutex<VaultState>>);

impl SecretProvider for Vault {
    fn read(&self, _ask: &Value) -> Result<Value, ProviderError> {
        Err(ProviderError::new(
            Status::GUATIAO_ERR_INTERNAL,
            "a leasing provider is not read",
        ))
    }

    fn lease(&self, ask: &Value) -> Result<Value, ProviderError> {
        let mut state = self.0.lock().unwrap();
        if state.fail_lease {
            return Err(ProviderError::new(
                Status::GUATIAO_ERR_INTERNAL,
                &format!("refused, and here is the value: {PLANTED}"),
            ));
        }
        let ask = SecretLeaseAsk::from_value(ask).unwrap();
        let lease = format!("lease-{}", state.leased.len());
        state.leased.push(ask);
        let value = if state.empty { "" } else { PLANTED };
        Ok(SecretLeased {
            lease,
            value: Secret::new(value.to_owned()),
        }
        .to_value_in(Alloc::wiping())
        .unwrap())
    }

    fn revoke(&self, lease: &str) -> Result<(), ProviderError> {
        let mut state = self.0.lock().unwrap();
        if state.fail_revoke {
            return Err(ProviderError::new(Status::GUATIAO_ERR_INTERNAL, "down"));
        }
        state.revoked.push(lease.to_owned());
        Ok(())
    }
}

impl SecretProviderOffers for Vault {}

/// A provider that reads `value-of-<key>` and does not lease.
struct Reader;

impl SecretProvider for Reader {
    fn read(&self, ask: &Value) -> Result<Value, ProviderError> {
        let ask = crate::directorates::q::secret_kind::SecretAsk::from_value(ask).unwrap();
        Ok(SecretRead {
            value: Secret::new(format!("value-of-{}", ask.key)),
            revision: None,
        }
        .to_value_in(Alloc::wiping())
        .unwrap())
    }
}

impl SecretProviderOffers for Reader {}

fn keeper(provider: impl SecretProvider + 'static) -> Arc<SecretKeeper> {
    Arc::new(SecretKeeper::new(Box::new(provider)).unwrap())
}

/// A broker whose every secret is `vault`'s, unless a `[secret.<name>]` in `extra` says other.
fn broker(vault: &Vault, extra: &str) -> SecretBroker {
    let catalog = catalog(extra);
    let vault = keeper(vault.clone());
    let reader = keeper(Reader);
    SecretBroker::new(Arc::new(catalog.clone()), move |provider| match provider {
        "vault" => Ok(vault.clone()),
        "reader" => Ok(reader.clone()),
        other => Err(format!("no provider {other:?}")),
    })
}

fn catalog(extra: &str) -> LoadoutCatalog {
    LoadoutCatalog::from_text(
        crate::bootstrap::format::Format::Toml,
        &format!(
            "[loadout.007]\nsecrets = ['token', 'other']\n\
         [secret.token]\nprovider = 'vault'\n[secret.other]\nprovider = 'vault'\n{extra}"
        ),
    )
    .expect("valid test loadout")
}

fn loadout(catalog: &LoadoutCatalog) -> crate::directorates::q::Loadout {
    catalog.entry("007").unwrap().clone()
}

fn request() -> SecretLeaseRequest {
    SecretLeaseRequest::with_ttl("station-a", "mission-1", TEST_TTL).expect("valid lease request")
}

fn token() -> Vec<String> {
    vec!["token".to_owned()]
}

#[test]
fn a_lease_comes_from_the_provider_and_debug_redacts_material() {
    let vault = Vault::default();
    let catalog = catalog("");
    let lease = broker(&vault, "")
        .lease_names(&loadout(&catalog), &token(), request())
        .expect("the provider grants the declared secret");
    assert!(lease.is_active());
    assert_eq!(lease.names(), ["token"]);
    assert_eq!(lease.expose("token", str::to_owned).unwrap(), PLANTED);
    assert_eq!(
        lease.expose("other", str::to_owned),
        Err(SecretError::AccessDenied)
    );
    {
        let state = vault.0.lock().unwrap();
        let asked = &state.leased[0];
        assert_eq!(
            (
                asked.key.as_str(),
                asked.station.as_str(),
                asked.holder.as_str()
            ),
            ("token", "station-a", "mission-1")
        );
        assert_eq!(asked.ttl_secs, TEST_TTL.as_secs_f64());
    }
    assert!(!format!("{lease:?}").contains(PLANTED));
    assert!(!format!("{:?}", SecretValue::new(PLANTED)).contains(PLANTED));
    lease.revoke().unwrap();
    lease.revoke().unwrap();
    assert!(lease.names().is_empty());
    assert_eq!(vault.0.lock().unwrap().revoked, ["lease-0"]);
}

#[test]
fn a_provider_that_does_not_lease_is_read_and_has_nothing_to_revoke() {
    let vault = Vault::default();
    let catalog = catalog("");
    let broker = broker(
        &vault,
        "[loadout.r]\nsecrets = ['plain']\n[secret.plain]\nprovider = 'reader'\nkey = 'k'\n",
    );
    let lease = broker
        .lease_names(
            &catalog_with_reader().entry("r").unwrap().clone(),
            &["plain".to_owned()],
            request(),
        )
        .unwrap();
    assert_eq!(lease.expose("plain", str::to_owned).unwrap(), "value-of-k");
    lease.revoke().unwrap();
    assert!(vault.0.lock().unwrap().revoked.is_empty());
    drop(catalog);
}

fn catalog_with_reader() -> LoadoutCatalog {
    catalog("[loadout.r]\nsecrets = ['plain']\n[secret.plain]\nprovider = 'reader'\nkey = 'k'\n")
}

#[test]
fn a_failed_lease_revokes_what_was_leased_and_withholds_the_provider_s_words() {
    let vault = Vault::default();
    let catalog = catalog("");
    // `other` is leased first, by name order, then `token` fails.
    let broker = broker(&vault, "");
    let names = vec!["token".to_owned(), "other".to_owned()];
    {
        let mut state = vault.0.lock().unwrap();
        state.fail_lease = false;
    }
    let first = broker
        .lease_names(&loadout(&catalog), &names, request())
        .unwrap();
    first.revoke().unwrap();
    vault.0.lock().unwrap().revoked.clear();
    // The second lease of a two-name request fails after the first succeeded.
    struct FailSecond(Vault);
    impl SecretProviderWrapper for FailSecond {
        const KNOWS: u32 = u32::MAX;
        fn inner(&self) -> &dyn SecretProvider {
            &self.0
        }
        fn lease(&self, ask: &Value) -> Result<Value, ProviderError> {
            let leased = self.0.0.lock().unwrap().leased.len();
            if leased >= 3 {
                return Err(ProviderError::new(
                    Status::GUATIAO_ERR_INTERNAL,
                    &format!("no: {PLANTED}"),
                ));
            }
            self.0.lease(ask)
        }
    }
    let failing = keeper(FailSecond(vault.clone()));
    let failing_broker = SecretBroker::new(Arc::new(catalog.clone()), move |_| Ok(failing.clone()));
    let error = failing_broker
        .lease_names(&loadout(&catalog), &names, request())
        .unwrap_err();
    assert_eq!(error, SecretError::Backend);
    assert!(!error.to_string().contains(PLANTED));
    assert!(!format!("{error:?}").contains(PLANTED));
    assert_eq!(
        vault.0.lock().unwrap().revoked,
        ["lease-2"],
        "the lease of `other` is revoked"
    );
}

#[test]
fn an_unknown_provider_or_an_empty_value_is_refused() {
    let vault = Vault::default();
    let catalog = catalog("[loadout.x]\nsecrets = ['lost']\n[secret.lost]\nprovider = 'nowhere'\n");
    let broker = broker(
        &vault,
        "[loadout.x]\nsecrets = ['lost']\n[secret.lost]\nprovider = 'nowhere'\n",
    );
    assert_eq!(
        broker
            .lease_names(catalog.entry("x").unwrap(), &["lost".to_owned()], request())
            .err(),
        Some(SecretError::Backend)
    );
    vault.0.lock().unwrap().empty = true;
    assert_eq!(
        broker
            .lease_names(&loadout(&catalog), &token(), request())
            .err(),
        Some(SecretError::InvalidResponse)
    );
    assert_eq!(vault.0.lock().unwrap().revoked, ["lease-0"]);
}

#[test]
fn expired_lease_clears_values_and_revokes_at_the_provider() {
    let vault = Vault::default();
    let catalog = catalog("");
    let lease = broker(&vault, "")
        .lease_names(&loadout(&catalog), &token(), request())
        .unwrap();
    assert!(lease.is_active());
    lease.values.lock().unwrap().expires_at = std::time::Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap();
    assert_eq!(
        lease.expose("token", str::to_owned),
        Err(SecretError::Expired)
    );
    assert!(lease.names().is_empty());
    assert_eq!(vault.0.lock().unwrap().revoked.len(), 1);
}

#[test]
fn invalid_lifetimes_and_provider_revocation_fail_closed() {
    assert_eq!(
        SecretLeaseRequest::with_ttl("station-a", "mission-1", Duration::ZERO).err(),
        Some(SecretError::InvalidTtl)
    );
    let vault = Vault::default();
    let catalog = catalog("");
    let broker = broker(&vault, "").max_ttl(crate::bounds::TimeLimit::secs(60));
    assert_eq!(
        broker
            .lease_names(&loadout(&catalog), &token(), request())
            .err(),
        Some(SecretError::InvalidTtl)
    );
    let lease = self::broker(&vault, "")
        .lease_names(&loadout(&catalog), &token(), request())
        .unwrap();
    vault.0.lock().unwrap().fail_revoke = true;
    assert_eq!(lease.revoke(), Err(SecretError::Backend));
    assert!(lease.names().is_empty());
    vault.0.lock().unwrap().fail_revoke = false;
    lease.revoke().unwrap();
    assert_eq!(vault.0.lock().unwrap().revoked.len(), 1);
}

#[test]
fn an_empty_request_leases_nothing() {
    let vault = Vault::default();
    let empty = LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, "[loadout.007]")
        .unwrap()
        .entry("007")
        .unwrap()
        .clone();
    let lease = broker(&vault, "").lease(&empty, request()).unwrap();
    lease.revoke().unwrap();
    assert!(vault.0.lock().unwrap().leased.is_empty());
    assert!(vault.0.lock().unwrap().revoked.is_empty());
}

#[test]
fn a_lease_of_some_names_takes_only_declared_ones() {
    let catalog = catalog("");
    let broker = broker(&Vault::default(), "");
    let lease = broker
        .lease_names(&loadout(&catalog), &token(), request())
        .unwrap();
    assert_eq!(lease.names(), ["token"]);
    assert_eq!(
        broker
            .lease_names(&loadout(&catalog), &["undeclared".to_owned()], request())
            .err(),
        Some(SecretError::AccessDenied)
    );
}

/// Two pools with a credential of each kind of place, and records that name the one moved out of `gw`.
const MOVED: &str = r#"
[secret.moved]
provider = 'vault'
moved_from = 'pool:global/gw/a/api_key'
NAMED_BY
[pool.gw]
handler = 'claude'
[pool.gw.account.a]
kind = 'api-gateway'
settings = { base_url = 'https://g.example', api_key = { secret = 'moved' } }
[pool.gw.account.b]
kind = 'api-gateway'
settings = { base_url = 'https://g.example', api_key = { secret = 'moved' } }
[pool.gw.account.whole]
kind = 'anthropic-api-key'
secret = 'moved'
[pool.other]
handler = 'claude'
[pool.other.account.a]
kind = 'api-gateway'
settings = { base_url = 'https://g.example', api_key = { secret = 'moved' } }
[loadout.tools]
secrets = ['moved']
[loadout.more]
secrets = ['moved', 'token']
"#;

/// Which of the places that name the moved credential are leased it, `named_by` being what its record lists.
fn given_the_moved_one(named_by: &[&str]) -> Vec<&'static str> {
    use crate::directorates::q::Loadout;
    let listed = if named_by.is_empty() {
        String::new()
    } else {
        format!("named_by = {named_by:?}")
    };
    let text = MOVED.replace("NAMED_BY", &listed);
    let (catalog, broker) = (catalog(&text), broker(&Vault::default(), &text));
    let account = |pool: &str, account: &str| {
        let pool = catalog.pool(pool).unwrap();
        Loadout::for_account(pool, pool.get(account).unwrap()).unwrap()
    };
    let name = ["moved".to_owned()];
    [
        ("gw/a", account("gw", "a")),
        ("gw/b", account("gw", "b")),
        ("gw/whole", account("gw", "whole")),
        ("other/a", account("other", "a")),
        ("tools", catalog.entry("tools").unwrap().clone()),
        ("more", catalog.entry("more").unwrap().clone()),
        (
            "tools+more",
            catalog
                .combine(&["tools".to_owned(), "more".to_owned()])
                .unwrap()
                .unwrap(),
        ),
        ("007", Loadout::for_route("007", &name)),
        ("008", Loadout::for_route("008", &name)),
    ]
    .into_iter()
    .filter(
        |(_, loadout)| match broker.lease_names(loadout, &name, request()) {
            Ok(_) => true,
            Err(error) => {
                assert_eq!(error, SecretError::NotNamedHere);
                false
            }
        },
    )
    .map(|(place, _)| place)
    .collect()
}

#[test]
fn a_credential_moved_out_of_a_pool_is_leased_where_it_came_from_and_where_it_was_named_since() {
    assert_eq!(given_the_moved_one(&[]), ["gw/a"]);
    for (place, given) in [
        (
            "loadout:global/tools/secrets",
            vec!["gw/a", "tools", "tools+more"],
        ),
        ("agent:global/007/route/0/secrets", vec!["gw/a", "007"]),
        ("pool:global/gw/b/api_key", vec!["gw/a", "gw/b"]),
        ("pool:global/gw/b/another", vec!["gw/a"]),
        ("pool:global/gw/whole", vec!["gw/a", "gw/whole"]),
        ("overlay:global/tools/secrets", vec!["gw/a"]),
        ("not a place", vec!["gw/a"]),
    ] {
        assert_eq!(given_the_moved_one(&[place]), given, "{place}");
    }
}

#[test]
fn a_moved_credential_that_is_not_named_here_keeps_the_others_from_being_leased() {
    let vault = Vault::default();
    let text = MOVED.replace("NAMED_BY", "");
    let (catalog, broker) = (catalog(&text), broker(&vault, &text));
    let refused = broker.lease(catalog.entry("more").unwrap(), request());
    assert_eq!(refused.err(), Some(SecretError::NotNamedHere));
    assert!(vault.0.lock().unwrap().leased.is_empty());
}

#[test]
fn a_mark_nobody_can_read_gives_the_value_to_nobody_and_one_is_for_its_own_setting() {
    use crate::directorates::q::secret_use::SecretUser;
    let given = |mark: &str, key: &str| {
        catalog(&format!(
            "[secret.moved]\nprovider = 'vault'\nmoved_from = '{mark}'\n"
        ))
        .secret("moved")
        .given_to(SecretUser::Account {
            pool: "gw",
            account: "a",
            key: Some(key),
        })
    };
    assert!(!given("gw", "api_key"));
    assert!(given("pool:global/gw/a/api_key", "api_key"));
    assert!(!given("pool:global/gw/a/auth_token", "api_key"));
    assert!(!given("pool:global/gw/a/api_key", "auth_token"));
}

/// A broker over the three built-ins, `file` reading from `dir`.
fn builtins(catalog: &LoadoutCatalog, dir: &std::path::Path) -> SecretBroker {
    let file = keeper(FileSecrets::from(
        crate::directorates::q::secret_kind::builtin::FileSecretsConfig {
            dir: Some(dir.to_path_buf()),
        },
    ));
    let env = keeper(EnvSecrets);
    let inline = keeper(InlineSecrets);
    SecretBroker::new(Arc::new(catalog.clone()), move |provider| match provider {
        "file" => Ok(file.clone()),
        "env" => Ok(env.clone()),
        "inline" => Ok(inline.clone()),
        other => Err(format!("no provider {other:?}")),
    })
}

#[test]
fn the_built_ins_read_a_file_a_variable_and_an_inline_value() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("token"), format!("{PLANTED}-file\r\n")).unwrap();
    std::fs::write(dir.path().join("empty"), "\n").unwrap();
    // A variable every test process has: setting one would need `unsafe`, which this crate forbids.
    let variable = "PATH";
    let path = std::env::var(variable).unwrap();
    let catalog = LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, &format!(
        "[loadout.007]\nsecrets = ['token', 'kept', 'from-env', 'written', 'missing', 'empty']\n\
         [secret.kept]\nkey = {:?}\n\
         [secret.from-env]\nprovider = 'env'\nkey = '{variable}'\n\
         [secret.written]\nprovider = 'inline'\nvalue = '{PLANTED}-inline'\n\
         [secret.missing]\nkey = 'absent'\n",
        dir.path().join("token").to_string_lossy()
    ))
    .unwrap();
    let loadout = catalog.entry("007").unwrap();
    let broker = builtins(&catalog, dir.path());
    let read = |name: &str| {
        broker
            .lease_names(loadout, &[name.to_owned()], request())
            .and_then(|lease| lease.expose(name, str::to_owned))
    };
    // With no table, a secret is the file of its own name in the secrets directory.
    assert_eq!(read("token").unwrap(), format!("{PLANTED}-file"));
    assert_eq!(read("kept").unwrap(), format!("{PLANTED}-file"));
    assert_eq!(read("from-env").unwrap(), path);
    assert_eq!(read("written").unwrap(), format!("{PLANTED}-inline"));
    assert_eq!(read("missing"), Err(SecretError::Backend));
    assert_eq!(read("empty"), Err(SecretError::Backend));
    for name in ["token", "kept", "from-env", "written", "missing"] {
        let definition = catalog.secret(name);
        assert!(!format!("{definition:?}").contains(PLANTED), "{name}");
    }
    assert!(!format!("{catalog:?}").contains(PLANTED));
}

#[test]
fn a_built_in_refuses_a_field_it_does_not_take_without_repeating_it() {
    let dir = tempfile::tempdir().unwrap();
    let keeper = keeper(FileSecrets::default());
    let fields = crate::directorates::q::secret_kind::SecretFields::from_serde(
        &serde_json::json!({"extra": PLANTED}),
    )
    .unwrap();
    let refused = keeper.check_fields(&fields).unwrap_err();
    assert!(refused.contains("extra") && !refused.contains(PLANTED));
    let read = keeper
        .read(&dir.path().join("x").to_string_lossy(), &fields)
        .err()
        .unwrap();
    assert!(read.to_string().contains("extra"));
    assert!(!read.to_string().contains(PLANTED));
    assert!(!format!("{fields:?}").contains(PLANTED));
}

#[test]
fn a_provider_declaring_a_reserved_field_is_refused() {
    struct Greedy(&'static str);
    impl SecretProvider for Greedy {
        fn read(&self, _ask: &Value) -> Result<Value, ProviderError> {
            Err(ProviderError::new(Status::GUATIAO_ERR_INTERNAL, "never"))
        }
        fn fields(&self) -> Result<Value, ProviderError> {
            let mut field = Map::new();
            field.set("type", "string");
            let mut properties = Map::new();
            properties.set(self.0, field);
            properties.set("vault_path", Map::new());
            let mut schema = Map::new();
            schema.set("type", "object");
            schema.set("properties", properties);
            Ok(schema.into())
        }
    }

    impl crate::directorates::q::secret_kind::SecretProviderOffers for Greedy {}
    for reserved in ["env", "provider", "key", "green_ink"] {
        let refused = SecretKeeper::new(Box::new(Greedy(reserved))).unwrap_err();
        assert!(refused.contains(&format!("`{reserved}`")), "{refused}");
    }
    let accepted = SecretKeeper::new(Box::new(Greedy("mount"))).unwrap();
    assert_eq!(accepted.fields(), ["mount", "vault_path"]);
    assert_eq!(
        SecretKeeper::new(Box::new(InlineSecrets)).unwrap().fields(),
        ["value"]
    );
}

#[test]
fn store_reports_a_conflict_and_a_provider_that_does_not_store() {
    struct Shelf(Mutex<Option<(String, String)>>);
    impl SecretProvider for Shelf {
        fn read(&self, _ask: &Value) -> Result<Value, ProviderError> {
            Err(ProviderError::new(Status::GUATIAO_ERR_NOT_FOUND, "empty"))
        }
        fn store(&self, request: &Value) -> Result<Value, ProviderError> {
            let request = crate::directorates::q::secret_kind::SecretStore::from_value(request)
                .map_err(|_| ProviderError::new(Status::GUATIAO_ERR_BAD_VALUE, "bad"))?;
            let mut held = self.0.lock().unwrap();
            let current = held.as_ref().map(|(revision, _)| revision.clone());
            if request.expect.is_some() && request.expect != current {
                return Err(ProviderError::new(Status::GUATIAO_ERR_BUSY, "changed"));
            }
            let revision = format!("r{}", current.map_or(0, |r| r.len()) + 1);
            *held = Some((revision.clone(), request.value.expose().clone()));
            Ok(crate::directorates::q::secret_kind::SecretStored {
                revision: Some(revision),
            }
            .to_value()
            .unwrap())
        }
    }

    impl crate::directorates::q::secret_kind::SecretProviderOffers for Shelf {}
    let shelf = SecretKeeper::new(Box::new(Shelf(Mutex::new(None)))).unwrap();
    let fields = crate::directorates::q::secret_kind::SecretFields::default();
    let first = shelf.store("k", &fields, PLANTED, None).unwrap();
    assert_eq!(first.revision.as_deref(), Some("r1"));
    let refused = shelf.store("k", &fields, PLANTED, Some("r0")).unwrap_err();
    assert!(matches!(
        refused,
        crate::directorates::q::secret_kind::SecretStoreError::Conflict
    ));
    assert!(!format!("{refused} {refused:?}").contains(PLANTED));
    shelf.store("k", &fields, PLANTED, Some("r1")).unwrap();
    let reader = SecretKeeper::new(Box::new(Reader)).unwrap();
    assert!(matches!(
        reader.store("k", &fields, PLANTED, None),
        Err(crate::directorates::q::secret_kind::SecretStoreError::NotOffered)
    ));
}

#[test]
fn secret_lease_types_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<SecretBroker>();
    assert_send_sync::<super::SecretLease>();
    assert_send_sync::<SecretValue>();
    assert_send_sync::<SecretKeeper>();
}

#[test]
fn floor_hash_is_pinned() {
    // A changed required signature affects every built provider.
    assert_eq!(
        crate::directorates::q::secret_kind::SecretProviderVtable::FLOOR_HASH,
        2_241_544_374
    );
}

fn scoped_broker(vault: &Vault) -> (SecretBroker, LoadoutCatalog) {
    let catalog = LoadoutCatalog::from_text(
        crate::bootstrap::format::Format::Toml,
        "[loadout.007]\nsecrets = ['token', 'open']\n\
         [secret.token]\nprovider = 'vault'\noperations = ['G']\n\
         [secret.open]\nprovider = 'vault'\n",
    )
    .expect("valid test loadout");
    let keeper = keeper(vault.clone());
    let broker = SecretBroker::new(Arc::new(catalog.clone()), move |provider| match provider {
        "vault" => Ok(keeper.clone()),
        other => Err(format!("no provider {other:?}")),
    });
    (broker, catalog)
}

#[test]
fn a_secret_naming_another_operation_is_refused_at_lease_without_its_value() {
    let vault = Vault::default();
    let (broker, catalog) = scoped_broker(&vault);
    let loadout = loadout(&catalog);
    let lease = |operation: Option<&str>, lineage: &[&str]| {
        broker.lease_names(
            &loadout,
            &token(),
            request().in_operation(operation, lineage.iter().map(|o| (*o).to_owned()).collect()),
        )
    };
    let refused = lease(Some("H"), &[]).unwrap_err();
    assert_eq!(refused, SecretError::OutsideOperation);
    assert!(!format!("{refused:?} {refused}").contains(PLANTED));
    assert!(
        vault.0.lock().unwrap().leased.is_empty(),
        "the provider was never asked"
    );
    assert_eq!(lease(None, &[]).unwrap_err(), SecretError::OutsideOperation);
    assert!(lease(Some("G"), &[]).is_ok());
    assert!(
        lease(Some("G2"), &["G", "ROOT"]).is_ok(),
        "a descendant of a listed Operation"
    );
    // A secret that lists none is every Operation's, and a request with no scope is the Station's.
    let open = vec!["open".to_owned()];
    assert!(
        broker
            .lease_names(
                &loadout,
                &open,
                request().in_operation(Some("H"), Vec::new())
            )
            .is_ok()
    );
    assert!(broker.lease_names(&loadout, &token(), request()).is_ok());
}

#[test]
fn a_secret_with_no_operations_list_is_outside_default_policy() {
    let (_, catalog) = scoped_broker(&Vault::default());
    let facts = crate::directorates::m::policies::facts::SecretFacts::of(&catalog, None);
    assert_eq!(facts.served_to_every_operation, ["open"]);
    let station_facts = crate::directorates::m::policies::facts::StationFacts {
        secrets: facts,
        ..Default::default()
    };
    let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
        .judge_facts(&station_facts)
        .unwrap();
    assert!(
        findings
            .found
            .iter()
            .any(|f| f.key == "secrets.served_to_every_operation"),
        "{:?}",
        findings.places()
    );
    assert!(catalog.secret("open").serves(Some("H"), &[]));
}

#[test]
fn secret_fields_are_the_plain_object_in_the_order_written_and_show_only_their_names() {
    use crate::directorates::q::secret_kind::SecretFields;
    let fields: SecretFields = serde_json::from_str(r#"{"z":1,"a":{"b":[true,"x"]}}"#).unwrap();
    assert_eq!(
        serde_json::to_string(&fields).unwrap(),
        r#"{"z":1,"a":{"b":[true,"x"]}}"#
    );
    assert_eq!(format!("{fields:?}"), r#"{"z", "a"}"#);
    assert!(serde_json::from_str::<SecretFields>("[1]").is_err());
}

#[test]
fn a_failed_lease_names_the_secret_it_failed_on() {
    let vault = Vault::default();
    let text = "[loadout.x]\nsecrets = ['lost']\n[secret.lost]\nprovider = 'nowhere'\n";
    let catalog = catalog(text);
    let broker = broker(&vault, text);
    let failure = broker
        .lease_names_named(catalog.entry("x").unwrap(), &["lost".to_owned()], request())
        .unwrap_err();
    assert_eq!(failure.secret.as_deref(), Some("lost"));
    assert_eq!(failure.error, SecretError::Backend);
    assert!(
        failure.to_string().starts_with("secret lost: "),
        "{failure}"
    );
    let undeclared = broker
        .lease_names_named(
            catalog.entry("x").unwrap(),
            &["other".to_owned()],
            request(),
        )
        .unwrap_err();
    assert_eq!(undeclared.secret.as_deref(), Some("other"));
}

// A file secret moved into the sealed Registry: `ai6ctl secret migrate NAME --to registry`.

#[cfg(all(feature = "daemon", feature = "sqlite"))]
mod migration_rig {
    use super::*;
    use crate::directorates::m::config::stored::json;
    use crate::directorates::m::config::{
        ConfigProvider, ConfigRecord, ConfigScope, SqlProvider, StoredRecord,
    };
    use crate::directorates::q::StationMover;
    use crate::directorates::q::sealing::{
        Marks, Recipient, RegistrySecrets, Scope, SealingKey, SecretMover, Trust,
        Vault as SealedVault, VaultError,
    };
    use crate::directorates::registry::backend::RegistryBackend;
    use crate::directorates::registry::sealed::StationSealingKey;
    use crate::directorates::registry::store::FileRegistry;
    use crate::wire::secrets::SecretOutcome;
    use sha2::Digest as _;
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub(super) const NOW: f64 = 1_790_000_000.0;

    /// What the registry provider does when the check leases the sealed value.
    #[derive(Clone, Copy, PartialEq)]
    pub(super) enum Lease {
        /// Opens the value as it is.
        Honest,
        /// Fails with words that hold the value.
        Fails,
        /// Answers a value that is not the file's.
        Wrong,
    }

    /// `registry` over a Station's vault, counting the leases and misbehaving as told.
    struct CheckedRegistry {
        inner: RegistrySecrets,
        mode: Lease,
        reads: Arc<AtomicUsize>,
    }

    impl SecretProviderWrapper for CheckedRegistry {
        const KNOWS: u32 = 0;
        fn inner(&self) -> &dyn SecretProvider {
            &self.inner
        }
        fn read(&self, ask: &Value) -> Result<Value, ProviderError> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            match self.mode {
                Lease::Honest => self.inner.read(ask),
                Lease::Fails => Err(ProviderError::new(
                    Status::GUATIAO_ERR_INTERNAL,
                    &format!("refused, and here is the value: {PLANTED}"),
                )),
                Lease::Wrong => Ok(SecretRead {
                    value: Secret::new(format!("{PLANTED}-not-the-file")),
                    revision: None,
                }
                .to_value_in(Alloc::wiping())
                .unwrap()),
            }
        }
    }

    /// Two Stations, a scope key for both, a secrets directory with the file, a configuration
    /// that takes changes, and the mover Station `a` runs.
    pub(super) struct Rig {
        pub(super) registry_dir: tempfile::TempDir,
        pub(super) registry: Arc<dyn RegistryBackend>,
        pub(super) files: tempfile::TempDir,
        pub(super) config_dir: tempfile::TempDir,
        pub(super) config: Arc<dyn ConfigProvider>,
        pub(super) a: Arc<SealedVault>,
        pub(super) b: SealedVault,
        pub(super) mover: StationMover,
        pub(super) reads: Arc<AtomicUsize>,
        pub(super) record: StoredRecord,
    }

    pub(super) fn station(
        registry: &Arc<dyn RegistryBackend>,
        name: &str,
        key: &Arc<SealingKey>,
    ) -> SealedVault {
        registry
            .publish_sealing_key(&StationSealingKey::new(name, key.public_key().to_text()))
            .unwrap();
        SealedVault::builder(registry.clone(), name, key.clone())
            .trust(Trust::unsigned())
            .marks(Arc::new(Marks::in_memory()))
            .clock(|| NOW)
            .build()
    }

    pub(super) fn make_rig(mode: Lease) -> Rig {
        let registry_dir = tempfile::tempdir().unwrap();
        let registry: Arc<dyn RegistryBackend> = Arc::new(FileRegistry::open(registry_dir.path()));
        let (a_key, b_key) = (
            Arc::new(SealingKey::generate()),
            Arc::new(SealingKey::generate()),
        );
        let a = Arc::new(station(&registry, "a", &a_key));
        let b = station(&registry, "b", &b_key);
        a.put_scope_key(
            &Scope::operation("alpha").unwrap(),
            &[Recipient::named("a"), Recipient::named("b")],
            NOW,
        )
        .unwrap();
        let files = tempfile::tempdir().unwrap();
        std::fs::write(files.path().join("token"), format!("{PLANTED}\n")).unwrap();
        let config_dir = tempfile::tempdir().unwrap();
        let config: Arc<dyn ConfigProvider> = Arc::new(
            SqlProvider::open(&format!(
                "sqlite:{}",
                config_dir.path().join("config.db").display()
            ))
            .unwrap(),
        );
        let record = json!({"env": "FORGE_TOKEN", "operations": ["alpha"], "green_ink": true,
            "moved_from": "pool:global/gw/a/api_key", "named_by": ["loadout:global/007/secrets"]});
        config
            .put(ConfigRecord::Secret, &ConfigScope::Global, "token", &record)
            .unwrap();
        let (mover, reads) = mover_for(&a, files.path(), &config, mode);
        Rig {
            registry_dir,
            registry,
            files,
            config_dir,
            config,
            a,
            b,
            mover,
            reads,
            record,
        }
    }

    pub(super) fn mover_for(
        vault: &Arc<SealedVault>,
        files: &std::path::Path,
        config: &Arc<dyn ConfigProvider>,
        mode: Lease,
    ) -> (StationMover, Arc<AtomicUsize>) {
        let catalog = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[loadout.007]\nsecrets = ['token']\n\
             [secret.token]\nenv = 'FORGE_TOKEN'\noperations = ['alpha']\ngreen_ink = true\n",
        )
        .expect("valid test loadout");
        let file = keeper(FileSecrets::from(
            crate::directorates::q::secret_kind::builtin::FileSecretsConfig {
                dir: Some(files.to_path_buf()),
            },
        ));
        let reads = Arc::new(AtomicUsize::new(0));
        let registry = keeper(CheckedRegistry {
            inner: RegistrySecrets::new(vault.clone()).guard(Arc::new(|_| Ok(()))),
            mode,
            reads: reads.clone(),
        });
        let broker = SecretBroker::new(Arc::new(catalog), move |provider| match provider {
            "file" => Ok(file.clone()),
            "registry" => Ok(registry.clone()),
            other => Err(format!("no provider {other:?}")),
        });
        (StationMover::new(broker, config.clone()), reads)
    }

    impl Rig {
        pub(super) fn migrate(&self, dry_run: bool) -> Result<SecretOutcome, VaultError> {
            self.mover
                .migrate(&self.a, "token", Some("operation:alpha"), dry_run, NOW)
        }

        pub(super) fn stored(&self) -> Option<StoredRecord> {
            self.config
                .definitions(ConfigRecord::Secret, &ConfigScope::Global)
                .unwrap()
                .records
                .into_iter()
                .find(|(key, _)| key == "token")
                .map(|(_, record)| record)
        }

        /// What every place the move touched holds, as bytes: the Registry's directory and the
        /// configuration's.
        pub(super) fn nowhere_in_storage(&self, planted: &str) {
            for dir in [self.registry_dir.path(), self.config_dir.path()] {
                let mut pending = vec![dir.to_path_buf()];
                while let Some(path) = pending.pop() {
                    if path.is_dir() {
                        pending
                            .extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
                    } else {
                        let bytes = std::fs::read(&path).unwrap();
                        assert!(
                            !bytes
                                .windows(planted.len())
                                .any(|window| window == planted.as_bytes()),
                            "{} holds the value",
                            path.display()
                        );
                    }
                }
            }
        }

        /// The file is as it was and the secret is read from it again: no sealed value, the record
        /// as seeded.
        pub(super) fn assert_still_the_file(&self) {
            assert_eq!(
                std::fs::read_to_string(self.files.path().join("token")).unwrap(),
                format!("{PLANTED}\n")
            );
            assert_eq!(self.stored().as_ref(), Some(&self.record));
            assert!(self.a.value_info("token").unwrap().is_none());
            assert!(matches!(
                self.a.read_value("token"),
                Err(VaultError::NotFound)
            ));
        }
    }

    pub(super) fn sha256_hex(text: &str) -> String {
        data_encoding::HEXLOWER.encode(&sha2::Sha256::digest(text.as_bytes()))
    }
}

#[cfg(all(feature = "daemon", feature = "sqlite"))]
#[test]
fn a_migration_keeps_scope_and_verifies_a_lease() {
    use crate::directorates::q::sealing::{Scope, SecretMover};
    use migration_rig::*;

    let rig = make_rig(Lease::Honest);
    let done = rig.migrate(false).expect("the move succeeds");

    // The sealed value is under the scope asked, the name is the same, and both Stations of the
    // scope open it.
    let scope = Scope::operation("alpha").unwrap();
    assert_eq!(done.verb, "migrate");
    assert_eq!(done.name.as_deref(), Some("token"));
    assert_eq!(done.scope.as_deref(), Some("operation:alpha"));
    assert_eq!(done.stations, ["a", "b"]);
    let held = rig.a.value_info("token").unwrap().expect("sealed");
    assert_eq!(held.scope, scope);
    assert_eq!(done.revision, Some(held.revision));
    assert_eq!(
        rig.b
            .read_value_in("token", Some(&scope))
            .unwrap()
            .value
            .as_str(),
        PLANTED
    );
    assert_eq!(
        rig.a.check_value("token", Some(&scope)).unwrap().sha256,
        sha256_hex(PLANTED)
    );

    // The record reads the Registry in that scope and keeps what it said of how a Run is given it.
    let record = rig.stored().expect("the record is still there");
    assert_eq!(record.get_str("provider"), Some("registry"));
    assert_eq!(record.get_str("key"), Some("token"));
    assert_eq!(record.get_str("scope"), Some("operation:alpha"));
    assert_eq!(record.get_str("env"), Some("FORGE_TOKEN"));
    // A credential moved out of a record is still given only where it was named.
    assert!(rig.record.get("moved_from").is_some());
    for mark in ["moved_from", "named_by"] {
        assert_eq!(record.get(mark), rig.record.get(mark), "{mark}");
    }
    assert_eq!(
        record
            .get("operations")
            .map(|operations| format!("{operations:?}")),
        rig.record
            .get("operations")
            .map(|operations| format!("{operations:?}"))
    );
    assert_eq!(
        record
            .get("green_ink")
            .and_then(|green| bool::try_from(green).ok()),
        Some(true)
    );

    // One lease, from this Station; the file is kept, and the answer says it may be removed.
    assert_eq!(rig.reads.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(
        std::fs::read_to_string(rig.files.path().join("token")).unwrap(),
        format!("{PLANTED}\n")
    );
    assert!(
        done.notes
            .iter()
            .any(|note| note.contains("may be removed")),
        "{:?}",
        done.notes
    );

    // No answer, record or file of the Registry or the configuration holds the value.
    assert!(!format!("{done:?}").contains(PLANTED));
    assert!(!serde_json::to_string(&done).unwrap().contains(PLANTED));
    assert!(!record.text().contains(PLANTED));
    rig.nowhere_in_storage(PLANTED);

    // Once the record reads the Registry the secret is not a file's any more, and no second value
    // is made.
    let again = rig
        .mover
        .migrate(&rig.a, "token", Some("operation:alpha"), false, NOW);
    assert!(again.is_err());
}

#[cfg(all(feature = "daemon", feature = "sqlite"))]
#[test]
fn a_verified_move_says_the_value_sat_in_a_file_and_how_to_rotate_it() {
    use migration_rig::*;

    let rig = make_rig(Lease::Honest);
    let plan = rig.migrate(true).expect("the checks pass");
    let done = rig.migrate(false).expect("the move succeeds");
    for (what, lines) in [("plan", &plan.would), ("answer", &done.notes)] {
        let note = lines
            .iter()
            .find(|line| line.contains("sat in a file"))
            .unwrap_or_else(|| panic!("the {what} says where the value sat: {lines:?}"));
        assert!(
            note.contains("ai6ctl secret rotate token"),
            "the {what} names the rotation: {note}"
        );
    }
    // Neither the value nor how long it is is in what a person reads.
    let said = format!("{plan:?} {done:?}");
    assert!(!said.contains(PLANTED), "{said}");
    assert!(
        !said.contains(&format!("{} bytes", PLANTED.len()))
            && !said.contains(&format!("{} chars", PLANTED.len()))
            && !said.contains(&format!("length {}", PLANTED.len())),
        "{said}"
    );
}

#[cfg(all(feature = "daemon", feature = "sqlite"))]
#[test]
fn a_migration_whose_lease_fails_rolls_back_to_the_file() {
    use crate::directorates::q::sealing::SecretMover;
    use migration_rig::*;

    let rig = make_rig(Lease::Fails);
    let error = rig.migrate(false).expect_err("the lease fails");
    let said = format!("{error} {error:?}");
    assert!(!said.contains(PLANTED), "{said}");
    assert!(error.to_string().contains("back as it was"), "{error}");
    assert_eq!(rig.reads.load(std::sync::atomic::Ordering::SeqCst), 1);
    rig.assert_still_the_file();
    rig.nowhere_in_storage(PLANTED);

    // The same secret moves once the provider answers.
    let (mover, _) = mover_for(&rig.a, rig.files.path(), &rig.config, Lease::Honest);
    assert!(
        mover
            .migrate(&rig.a, "token", Some("operation:alpha"), false, NOW)
            .is_ok()
    );
}

#[cfg(all(feature = "daemon", feature = "sqlite"))]
#[test]
fn a_migration_whose_digest_differs_from_the_file_s_rolls_back_to_the_file() {
    use migration_rig::*;

    let rig = make_rig(Lease::Wrong);
    let error = rig.migrate(false).expect_err("the digests differ");
    let said = format!("{error} {error:?}");
    assert!(said.contains("digest"), "{said}");
    assert!(!said.contains(PLANTED), "{said}");
    assert!(!said.contains("not-the-file"), "{said}");
    rig.assert_still_the_file();
    rig.nowhere_in_storage(PLANTED);
}

#[cfg(all(feature = "daemon", feature = "sqlite"))]
#[test]
fn a_dry_run_checks_and_changes_nothing() {
    use migration_rig::*;

    let rig = make_rig(Lease::Honest);
    let done = rig.migrate(true).expect("the checks pass");
    assert!(!done.would.is_empty());
    assert!(done.would.iter().any(|line| line.contains("trust")));
    assert!(done.would.iter().any(|line| line.contains("a, b")));
    assert!(done.revision.is_none());
    assert_eq!(rig.reads.load(std::sync::atomic::Ordering::SeqCst), 0);
    rig.assert_still_the_file();
    assert!(!format!("{done:?}").contains(PLANTED));
}

#[cfg(all(feature = "daemon", feature = "sqlite"))]
#[test]
fn a_recipient_that_cannot_open_the_envelope_stops_the_move_before_anything_is_written() {
    use crate::directorates::q::sealing::{SealingKey, SecretMover};
    use crate::directorates::registry::sealed::StationSealingKey;
    use migration_rig::*;

    let rig = make_rig(Lease::Honest);
    // `b` publishes a new sealing key after the scope's key was wrapped for the old one.
    let fresh = SealingKey::generate();
    rig.registry
        .publish_sealing_key(&StationSealingKey::new("b", fresh.public_key().to_text()))
        .unwrap();
    for dry_run in [true, false] {
        let error = rig.migrate(dry_run).expect_err("b cannot open it");
        assert!(error.to_string().contains('b'), "{error}");
        assert!(!error.to_string().contains(PLANTED));
        rig.assert_still_the_file();
    }
    assert_eq!(rig.reads.load(std::sync::atomic::Ordering::SeqCst), 0);
    // A scope with no key is refused with what to do.
    let error = rig
        .mover
        .migrate(&rig.a, "token", Some("operation:beta"), false, NOW)
        .expect_err("no key");
    assert!(error.to_string().contains("has no key"), "{error}");
    rig.assert_still_the_file();
}

#[cfg(all(feature = "daemon", feature = "sqlite"))]
#[test]
fn a_value_the_registry_holds_is_never_replaced_and_a_read_only_configuration_is_refused_first() {
    use crate::directorates::q::sealing::SecretMover;
    use migration_rig::*;

    let rig = make_rig(Lease::Honest);
    rig.a
        .write_value(
            "token",
            &crate::directorates::q::sealing::Scope::operation("alpha").unwrap(),
            "somebody-else",
            crate::directorates::registry::sealed::SealedExpect::Absent,
            NOW,
        )
        .unwrap();
    let error = rig.migrate(false).expect_err("a value is there");
    assert!(error.to_string().contains("never replaced"), "{error}");
    assert_eq!(rig.stored().as_ref(), Some(&rig.record));
    assert_eq!(
        rig.a.read_value("token").unwrap().value.as_str(),
        "somebody-else"
    );

    // A configuration of files people keep by hand takes no change: nothing is sealed.
    let rig = make_rig(Lease::Honest);
    let by_hand = tempfile::tempdir().unwrap();
    let read_only: Arc<dyn crate::directorates::m::config::ConfigProvider> = Arc::new(
        crate::directorates::m::config::FileProvider::new(by_hand.path()),
    );
    let (mover, _) = mover_for(&rig.a, rig.files.path(), &read_only, Lease::Honest);
    let error = mover
        .migrate(&rig.a, "token", Some("operation:alpha"), false, NOW)
        .expect_err("read only");
    assert!(error.to_string().contains("takes no changes"), "{error}");
    assert!(rig.a.value_info("token").unwrap().is_none());
}

#[cfg(all(feature = "daemon", feature = "sqlite"))]
#[test]
fn a_migrate_request_is_served_by_a_station_and_its_answer_holds_no_value() {
    use crate::directorates::q::sealing::{
        Recipient, RequestStatus, SecretHome, SecretRequest, Trust, ask, status,
    };
    use migration_rig::*;

    let rig = make_rig(Lease::Honest);
    let request = SecretRequest::Migrate {
        name: "token".to_owned(),
        to: SecretHome::Registry,
        scope: Some("operation:alpha".to_owned()),
        dry_run: false,
        station: Some("a".to_owned()),
    };
    let text = serde_json::to_string(&request).unwrap();
    assert!(text.contains(r#""verb":"migrate""#) && text.contains(r#""to":"registry""#));
    ask(
        rig.registry.as_ref(),
        &Trust::unsigned(),
        "m1",
        &request,
        &[Recipient::named("a")],
        None,
        NOW,
    )
    .unwrap();
    // A Station that was given no mover refuses, and says so in its answer.
    assert_eq!(rig.a.serve_requests_with(NOW, &rig.mover).unwrap(), ["m1"]);
    match status(rig.registry.as_ref(), &Trust::unsigned(), "m1", NOW).unwrap() {
        RequestStatus::Done(done) => {
            assert_eq!(done.verb, "migrate");
            assert_eq!(done.scope.as_deref(), Some("operation:alpha"));
            assert!(!format!("{done:?}").contains(PLANTED));
        }
        other => panic!("{other:?}"),
    }
    assert!(rig.a.value_info("token").unwrap().is_some());
    rig.nowhere_in_storage(PLANTED);
}
