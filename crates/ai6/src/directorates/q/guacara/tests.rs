// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use std::sync::atomic::{AtomicBool, Ordering};

use guacara_api::{EnvVar, Ran, SecretProvider as _};
use guacara_secrets_memory::{Memory, MemorySettings, SeedField, SeedItem};
use guatiao::Map;

use super::super::secret_kind::{SecretFields, SecretKeeper, SecretStoreError};
use super::*;

const PLANTED: &str = "planted-secret-0451";

fn item(id: &str, title: &str, kind: &str, fields: &[(&str, &str)]) -> SeedItem {
    SeedItem {
        id: id.to_owned(),
        title: Some(title.to_owned()),
        kind: kind.to_owned(),
        fields: fields
            .iter()
            .map(|(name, value)| SeedField {
                name: (*name).to_owned(),
                value: (*value).to_owned().into(),
                ..SeedField::default()
            })
            .collect(),
        ..SeedItem::default()
    }
}

fn vault(password: Option<&str>) -> SecretKeeper {
    let items = vec![
        item(
            "i1",
            "forge",
            "login",
            &[("password", PLANTED), ("username", "tom")],
        ),
        item("i2", "twin", "login", &[("password", "a")]),
        item("i3", "twin", "login", &[("password", "b")]),
        item("i4", "browser", "session", &[("password", PLANTED)]),
        // Its title is the ID of another.
        item("i5", "i1", "login", &[("password", "wrong")]),
    ];
    let settings = MemorySettings {
        password: password.map(|password| password.to_owned().into()),
        items,
        ..MemorySettings::default()
    };
    keeper(Memory::try_from(settings).expect("a vault"))
}

fn keeper(provider: impl guacara_api::SecretProvider + 'static) -> SecretKeeper {
    SecretKeeper::new(Box::new(provider))
}

fn field(name: &str) -> SecretFields {
    let mut fields = Map::new();
    fields.set("field", name.to_owned());
    SecretFields::new(&fields).expect("fields")
}

fn status(keeper: &SecretKeeper, key: &str, fields: &SecretFields) -> Status {
    let error = keeper.read(key, fields).err().expect("refused");
    assert!(!error.message().contains(PLANTED));
    error.status
}

#[test]
fn an_item_is_read_by_its_id_or_its_title_and_a_field_by_its_name() {
    let vault = vault(None);
    assert_eq!(vault.fields(), ["field"]);
    let none = SecretFields::default();
    assert_eq!(vault.read("i1", &none).unwrap().value.expose(), PLANTED);
    assert_eq!(vault.read("forge", &none).unwrap().value.expose(), PLANTED);
    let named = vault.read("forge", &field("username")).unwrap();
    assert_eq!(named.value.expose(), "tom");
}

#[test]
fn what_is_not_there_is_an_error_and_never_an_empty_value() {
    let vault = vault(None);
    let none = SecretFields::default();
    assert_eq!(
        status(&vault, "nobody", &none),
        Status::GUATIAO_ERR_NOT_FOUND
    );
    assert_eq!(
        status(&vault, "forge", &field("pin")),
        Status::GUATIAO_ERR_NOT_FOUND
    );
    assert_eq!(status(&vault, "", &none), Status::GUATIAO_ERR_BAD_VALUE);
    assert_eq!(status(&vault, "twin", &none), Status::GUATIAO_ERR_BAD_VALUE);
}

#[test]
fn a_browsers_session_and_a_locked_vault_give_nothing() {
    let none = SecretFields::default();
    let open = vault(None);
    assert_eq!(status(&open, "i4", &none), Status::GUATIAO_ERR_REFUSED);
    assert_eq!(status(&open, "browser", &none), Status::GUATIAO_ERR_REFUSED);
    let locked = vault(Some("open sesame"));
    assert_eq!(status(&locked, "i1", &none), Status::GUATIAO_ERR_REFUSED);
}

#[test]
fn a_store_replaces_only_the_revision_it_names() {
    let vault = vault(None);
    let none = SecretFields::default();
    let held = vault.read("forge", &none).unwrap().revision;
    let stored = vault.store("forge", &none, "new", held.as_deref()).unwrap();
    assert_ne!(stored.revision, held);
    assert_eq!(vault.read("i1", &none).unwrap().value.expose(), "new");
    assert_eq!(
        vault.read("i1", &field("username")).unwrap().value.expose(),
        "tom"
    );
    let refused = vault.store("forge", &none, "older", held.as_deref());
    assert!(matches!(refused, Err(SecretStoreError::Conflict)));
}

/// A vault that lends `shared`, seen from outside too, whose check out answers only once it is not `slow`.
#[derive(Clone)]
struct Lends {
    vault: Arc<Memory>,
    slow: Arc<AtomicBool>,
}

impl Lends {
    fn new() -> Self {
        let lent = SeedItem {
            lendable: true,
            ..item("l1", "shared", "login", &[("password", PLANTED)])
        };
        let settings = MemorySettings {
            items: vec![lent, item("i1", "forge", "login", &[("password", "own")])],
            ..MemorySettings::default()
        };
        Self {
            vault: Arc::new(Memory::try_from(settings).expect("a vault")),
            slow: Arc::default(),
        }
    }

    /// What somebody else who wants the item is answered. Whoever gets it gives it back.
    fn for_another(&self) -> Outcome {
        let act = |action: &str| {
            let mut acting = Acting::default();
            acting.item = Some("l1".to_owned());
            action.clone_into(&mut acting.action);
            acting.caller = Caller::new("another");
            Acted::from_answer(&self.vault.act(acting, &StationHost).unwrap())
                .unwrap()
                .outcome
        };
        let outcome = act(CHECK_OUT);
        if outcome.is_done() {
            assert!(act(CHECK_IN).is_done());
        }
        outcome
    }
}

impl guacara_api::SecretProvider for Lends {
    fn describe(&self) -> Result<ProviderInfo, ProviderError> {
        self.vault.describe()
    }

    fn read(&self, request: Reading, host: &dyn Host) -> Result<Value, ProviderError> {
        self.vault.read(request, host)
    }

    fn look(
        &self,
        request: Looking,
        host: &dyn Host,
    ) -> Result<guacara_api::Looked, ProviderError> {
        self.vault.look(request, host)
    }

    fn list(
        &self,
        request: Listing,
        host: &dyn Host,
    ) -> Result<guacara_api::Listed, ProviderError> {
        self.vault.list(request, host)
    }

    fn act(&self, request: Acting, host: &dyn Host) -> Result<Value, ProviderError> {
        let late = request.action == CHECK_OUT;
        let acted = self.vault.act(request, host);
        while late && self.slow.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(5));
        }
        acted
    }
}

fn leased(keeper: &SecretKeeper, key: &str, seconds: f64) -> SecretLeased {
    keeper
        .lease(key, &SecretFields::default(), seconds, "m1")
        .unwrap()
        .expect("a lease")
}

#[test]
fn a_lent_item_is_checked_out_for_the_lease_and_given_back_with_it() {
    let lends = Lends::new();
    let keeper = keeper(lends.clone());
    let held = leased(&keeper, "shared", 60.0);
    assert_eq!(held.value.expose(), PLANTED);
    assert_eq!(lends.for_another(), Outcome::Waiting);
    keeper.revoke(&held.lease).unwrap();
    assert_eq!(lends.for_another(), Outcome::Done);
    keeper.revoke(&held.lease).expect("it has ended already");
}

#[test]
fn an_item_that_is_not_lent_is_read_and_one_somebody_has_is_refused() {
    let lends = Lends::new();
    let keeper = keeper(lends.clone());
    let none = SecretFields::default();
    assert!(keeper.lease("forge", &none, 60.0, "m1").unwrap().is_none());
    assert!(
        vault(None)
            .lease("forge", &none, 60.0, "m1")
            .unwrap()
            .is_none()
    );
    let mut acting = Acting::default();
    acting.item = Some("l1".to_owned());
    CHECK_OUT.clone_into(&mut acting.action);
    acting.caller = Caller::new("another");
    lends.vault.act(acting, &StationHost).unwrap();
    let refused = keeper.lease("shared", &none, 60.0, "m1");
    assert_eq!(
        refused.err().map(|error| error.status),
        Some(Status::GUATIAO_ERR_REFUSED)
    );
}

#[test]
fn two_leases_of_one_check_out_end_it_with_the_last_and_last_as_long_as_the_longer() {
    let lends = Lends::new();
    let keeper = keeper(lends.clone());
    let long = leased(&keeper, "shared", 60.0);
    let short = leased(&keeper, "l1", 1.0);
    assert_ne!(long.lease, short.lease);
    keeper.revoke(&short.lease).unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(lends.for_another(), Outcome::Waiting);
    keeper.revoke(&long.lease).unwrap();
    assert_eq!(lends.for_another(), Outcome::Done);
}

#[test]
fn a_check_out_nobody_gets_the_value_of_is_given_back() {
    let lends = Lends::new();
    let unread = keeper(lends.clone()).lease("shared", &field("pin"), 60.0, "m1");
    assert_eq!(
        unread.err().map(|error| error.status),
        Some(Status::GUATIAO_ERR_NOT_FOUND)
    );
    assert_eq!(lends.for_another(), Outcome::Done);

    lends.slow.store(true, Ordering::Release);
    let late = GuacaraSecrets::new(Box::new(lends.clone())).deadline(Duration::from_secs(2));
    let running = late.running.clone();
    let late = SecretKeeper::of(late);
    let refused = late.lease("shared", &SecretFields::default(), 60.0, "m1");
    assert_eq!(
        refused.err().map(|error| error.status),
        Some(Status::GUATIAO_ERR_BUSY)
    );
    assert_eq!(lends.for_another(), Outcome::Waiting);
    lends.slow.store(false, Ordering::Release);
    let until = Instant::now() + Duration::from_secs(20);
    while *running.now.lock().unwrap() != 0 {
        assert!(Instant::now() < until, "the late call does not end");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(lends.for_another(), Outcome::Done);
}

/// Answers nothing until it is let go.
struct Hangs(std::sync::Mutex<mpsc::Receiver<()>>);

impl guacara_api::SecretProvider for Hangs {
    fn describe(&self) -> Result<ProviderInfo, ProviderError> {
        let _ = self.0.lock().unwrap().recv();
        Ok(ProviderInfo::default())
    }

    fn read(&self, _: Reading, _: &dyn Host) -> Result<Value, ProviderError> {
        Err(internal("not reached"))
    }
}

#[test]
fn a_provider_that_hangs_ends_at_the_deadline_and_is_not_asked_without_end() {
    let (let_go, held) = mpsc::channel::<()>();
    let hangs: Provider = Box::new(Hangs(std::sync::Mutex::new(held)));
    let secrets = GuacaraSecrets::new(hangs).deadline(Duration::from_millis(50));
    let running = secrets.running.clone();
    let keeper = SecretKeeper::of(secrets);
    let none = SecretFields::default();
    for _ in 0..RUNNING {
        assert_eq!(status(&keeper, "k", &none), Status::GUATIAO_ERR_BUSY);
    }
    assert_eq!(*running.now.lock().unwrap(), RUNNING);
    let refused = keeper.read("k", &none).err().unwrap();
    assert!(refused.message().contains("earlier calls"));
    drop(let_go);
    let until = Instant::now() + Duration::from_secs(20);
    while *running.now.lock().unwrap() != 0 {
        assert!(Instant::now() < until, "a call that ended keeps its place");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn more_calls_at_once_than_may_run_wait_their_turn() {
    let vault = Arc::new(vault(None));
    let calls: Vec<_> = (0..RUNNING * 8)
        .map(|_| {
            let vault = vault.clone();
            std::thread::spawn(move || vault.read("forge", &SecretFields::default()).is_ok())
        })
        .collect();
    assert!(calls.into_iter().all(|call| call.join().unwrap()));
}

#[test]
fn a_program_a_provider_starts_sees_only_what_it_was_given() {
    // Cargo sets this one for every test; it stands for the Station's own.
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    let mut run = Run::default();
    if cfg!(windows) {
        run.program = "cmd".to_owned();
        run.args = vec!["/d".to_owned(), "/c".to_owned(), "set".to_owned()];
    } else {
        run.program = "env".to_owned();
    }
    run.env = vec![EnvVar::new("GIVEN_TO_IT", "yes")];
    let ran = Ran::from_answer(&StationHost.run(run).unwrap()).unwrap();
    let seen = ran.output.expose();
    assert_eq!(ran.status, Some(0));
    assert!(seen.contains("GIVEN_TO_IT=yes"));
    assert!(!seen.contains("CARGO_MANIFEST_DIR"));
}

#[test]
fn nothing_that_writes_the_log_crates_records_is_built_in() {
    // The HTTP client hands every byte it sends and receives, credentials too, to that crate at its finest level.
    let lock = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock");
    let lock = std::fs::read_to_string(lock).expect("the lock file");
    for name in ["tracing-log", "env_logger", "simple_logger", "fern"] {
        assert!(
            !lock.contains(&format!("name = \"{name}\"")),
            "{name} is built in"
        );
    }
}
