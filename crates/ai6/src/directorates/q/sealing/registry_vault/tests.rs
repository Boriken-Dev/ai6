use std::path::Path;

use guacara_api::testing::{NoHost, Setup, suite};
use guacara_api::{Caller, Field, HoldPurpose};

use super::*;
use crate::directorates::q::sealing::{Recipient, Scope, SealingKey, Trust};
use crate::directorates::q::secret_kind::{SecretFields, SecretKeeper};
use crate::directorates::registry::sealed::StationSealingKey;
use crate::directorates::registry::store::FileRegistry;

const NOW: f64 = 1_790_000_000.0;
const PLANTED: &str = "planted-secret-0451";

/// A vault whose key is `name`'s, published in `registry`.
fn vault_of(registry: &Arc<dyn RegistryBackend>, name: &str) -> RegistryVault {
    let key = Arc::new(SealingKey::generate());
    registry
        .publish_sealing_key(&StationSealingKey::new(name, key.public_key().to_text()))
        .unwrap();
    let vault = Vault::builder(registry.clone(), name, key).trust(Trust::unsigned());
    RegistryVault::new(Arc::new(vault.build()))
}

fn files(dir: &Path) -> Arc<dyn RegistryBackend> {
    Arc::new(FileRegistry::open(dir))
}

fn put(
    vault: &RegistryVault,
    id: &str,
    fields: Vec<Field>,
    change: impl FnOnce(&mut Writing),
) -> Written {
    let mut writing = Writing::default();
    writing.item = Some(id.to_owned());
    writing.fields = fields;
    change(&mut writing);
    Written::from_answer(&vault.write(writing, &NoHost).unwrap()).unwrap()
}

fn read(vault: &RegistryVault, id: &str) -> Read {
    let mut reading = Reading::default();
    reading.item = id.to_owned();
    Read::from_answer(&vault.read(reading, &NoHost).unwrap()).unwrap()
}

fn list(vault: &RegistryVault) -> Vec<ItemInfo> {
    vault.list(Listing::default(), &NoHost).unwrap().items
}

fn remove(vault: &RegistryVault, id: &str) -> Outcome {
    let mut removing = Removing::default();
    removing.item = id.to_owned();
    vault.remove(removing, &NoHost).unwrap().outcome
}

fn follows_the_contract(registry: &Arc<dyn RegistryBackend>) {
    let mut setup = Setup::default();
    setup.places = true;
    suite::run_all(&vault_of(registry, "a"), &setup);
}

#[test]
fn the_vault_follows_the_contract_over_files() {
    let dir = tempfile::tempdir().unwrap();
    follows_the_contract(&files(dir.path()));
}

#[cfg(feature = "sqlite")]
#[test]
fn the_vault_follows_the_contract_over_a_database() {
    let dir = tempfile::tempdir().unwrap();
    let location = format!("sqlite:{}", dir.path().join("registry.db").display());
    let registry: Arc<dyn RegistryBackend> = Arc::new(crate::SqlRegistry::open(&location).unwrap());
    follows_the_contract(&registry);
}

#[test]
fn an_item_under_a_key_the_vault_does_not_hold_is_told_and_neither_read_nor_changed() {
    let dir = tempfile::tempdir().unwrap();
    let registry = files(dir.path());
    let (gateway, station) = (vault_of(&registry, "gateway"), vault_of(&registry, "borr"));
    let theirs = Scope::operation("op-1").unwrap();
    let members = [Recipient::named("borr")];
    station.vault.put_scope_key(&theirs, &members, NOW).unwrap();
    let password = || vec![Field::new("password", PLANTED)];
    let mut options = guatiao::Map::new();
    options.set("operation", "op-1");
    let own = put(&station, "theirs", password(), |writing| {
        writing.options = Some(Value::from(options));
    });
    assert!(own.outcome.is_done(), "{own:?}");
    assert!(put(&gateway, "ours", password(), |_| ()).outcome.is_done());

    let listed = list(&gateway);
    let seen: Vec<_> = listed
        .iter()
        .map(|item| (item.id.as_str(), item.sealed_for.clone(), item.fields.len()))
        .collect();
    let borr = vec!["borr".to_owned()];
    assert_eq!(seen, [("ours", vec![], 1), ("theirs", borr, 0)]);
    assert_eq!(listed[1].places, [Place::new(["operation:op-1"])]);
    assert_eq!(read(&gateway, "theirs").outcome, Outcome::Sealed);
    let refused = put(
        &gateway,
        "theirs",
        vec![Field::new("password", "x")],
        |_| (),
    );
    assert_eq!(refused.outcome, Outcome::Sealed);
    assert_eq!(read(&station, "theirs").fields[0].value.expose(), PLANTED);

    // Taking it away needs no key.
    assert_eq!(remove(&gateway, "theirs"), Outcome::Done);
    assert_eq!(read(&station, "theirs").outcome, Outcome::Missing);
}

#[test]
fn a_secret_of_a_loadout_and_an_item_are_the_same_value() {
    let dir = tempfile::tempdir().unwrap();
    let registry = files(dir.path());
    let vault = vault_of(&registry, "a");
    let secrets = SecretKeeper::new(Box::new(RegistrySecrets::new(vault.vault.clone()))).unwrap();
    let none = SecretFields::default();
    secrets.store("key", &none, PLANTED, None).unwrap();
    let held = list(&vault);
    assert_eq!((held[0].kind.as_str(), held[0].fields.len()), ("token", 1));
    assert_eq!(read(&vault, "key").fields[0].value.expose(), PLANTED);

    // The text alone stays the text alone, so what reads values without items reads it too.
    let changed = put(&vault, "key", vec![Field::new("value", "second")], |_| ());
    assert!(changed.outcome.is_done());
    assert_eq!(
        vault.vault.read_value("key").unwrap().value.as_str(),
        "second"
    );

    let mut user = Field::new("username", "ana");
    user.public = true;
    let fields = vec![user, Field::new("password", PLANTED)];
    assert!(put(&vault, "mail", fields, |_| ()).outcome.is_done());
    let field = |name: &str| SecretFields::from_serde(&serde_json::json!({"field": name})).unwrap();
    let text = |fields: &SecretFields| {
        let read = secrets.read("mail", fields);
        read.map(|read| read.value.expose().clone())
    };
    assert_eq!(text(&none).unwrap(), PLANTED);
    assert_eq!(text(&field("username")).unwrap(), "ana");
    assert!(text(&field("other")).is_err());
    secrets.store("mail", &none, "renewed", None).unwrap();
    assert_eq!(text(&none).unwrap(), "renewed");
    assert_eq!(text(&field("username")).unwrap(), "ana");
}

#[test]
fn the_login_of_an_account_is_written_only_over_the_revision_that_was_read() {
    let dir = tempfile::tempdir().unwrap();
    let vault = vault_of(&files(dir.path()), "a");
    let mut kind = Field::new("login_kind", "oauth");
    kind.public = true;
    let made = put(
        &vault,
        "login",
        vec![kind, Field::new("file", PLANTED)],
        |writing| {
            writing.create_only = true;
        },
    );
    let renewed = || vec![Field::new("file", "renewed")];
    assert_eq!(
        put(&vault, "login", renewed(), |_| ()).outcome,
        Outcome::Conflict
    );
    let over = put(&vault, "login", renewed(), |writing| {
        writing.expect = made.revision
    });
    assert!(over.outcome.is_done(), "{over:?}");
}

#[test]
fn what_proves_a_hold_is_in_no_record_and_an_item_made_again_has_no_holds() {
    let dir = tempfile::tempdir().unwrap();
    let registry = files(dir.path());
    let vault = vault_of(&registry, "a");
    let fields = || vec![Field::new("password", PLANTED)];
    put(&vault, "one", fields(), |_| ());
    let mut taking = Holding::new("one", HoldAct::Take, HoldPurpose::Renew);
    taking.caller = Caller::new("Desk");
    let held = Held::from_answer(&vault.hold(taking, &NoHost).unwrap()).unwrap();
    let proof = held.hold.expect("held");
    assert_eq!(
        put(&vault, "one", fields(), |_| ()).outcome,
        Outcome::Waiting
    );
    let record = registry.sealed_value("hold/one").unwrap().unwrap();
    let kept = from_base64(&record.copies[HOLDS].sealed).unwrap();
    let has = |text: &str| kept.windows(text.len()).any(|part| part == text.as_bytes());
    assert!(has(&digest(proof.expose())) && !has(proof.expose()));

    let mut removing = Removing::default();
    removing.item = "one".to_owned();
    removing.hold = Some(proof);
    assert!(vault.remove(removing, &NoHost).unwrap().outcome.is_done());
    assert!(registry.sealed_value("hold/one").unwrap().is_none());
    assert!(put(&vault, "one", fields(), |_| ()).outcome.is_done());
}

#[test]
fn an_item_nobody_can_read_is_listed_and_can_be_taken_away() {
    let dir = tempfile::tempdir().unwrap();
    let registry = files(dir.path());
    let vault = vault_of(&registry, "a");
    put(
        &vault,
        "good",
        vec![Field::new("password", PLANTED)],
        |_| (),
    );
    let broken = BTreeMap::from([(
        "global".to_owned(),
        SealedCopy {
            key: "00".to_owned(),
            sealed: "AAAA".to_owned(),
        },
    )]);
    registry
        .store_sealed("value/bad", &broken, "a", SealedExpect::Absent, NOW)
        .unwrap();
    vault
        .vault
        .write_value(
            "odd",
            &Scope::global(),
            "guacara-item:AAAA",
            SealedExpect::Absent,
            NOW,
        )
        .unwrap();
    let status = |id: &str| {
        let listed = list(&vault);
        let found = listed.iter().find(|item| item.id == id);
        found.map(|item| item.status.clone())
    };
    let unreadable = || Some(Some("unreadable".to_owned()));
    assert_eq!(status("good"), Some(None));
    assert_eq!(status("odd"), unreadable());
    assert_eq!(status("bad"), unreadable());
    let placed = vault.places(Placing::default(), &NoHost).unwrap();
    assert_eq!(placed.outcome, Outcome::Done);
    assert_eq!(remove(&vault, "odd"), Outcome::Done);
    assert_eq!(status("odd"), None);
    assert_eq!(status("good"), Some(None));
}

#[test]
fn a_scope_key_that_is_not_trusted_ends_no_listing() {
    let dir = tempfile::tempdir().unwrap();
    let registry = files(dir.path());
    let vault = vault_of(&registry, "a");
    let fields = vec![Field::new("password", PLANTED)];
    put(&vault, "one", fields.clone(), |_| ());
    put(&vault, "two", fields, |_| ());
    let key = Arc::new(SealingKey::generate());
    let strict = Vault::builder(registry.clone(), "b", key).trust(Trust::strict(Vec::new()));
    let strict = RegistryVault::new(Arc::new(strict.build()));
    let listed = strict.list(Listing::default(), &NoHost).unwrap();
    assert_eq!(listed.outcome, Outcome::Done);
    let rows: Vec<_> = listed
        .items
        .iter()
        .map(|item| (item.id.as_str(), item.status.as_deref()))
        .collect();
    assert_eq!(
        rows,
        [("one", Some("unreadable")), ("two", Some("unreadable"))]
    );
}
