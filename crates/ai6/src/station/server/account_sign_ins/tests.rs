//! What a sign-in run for somebody at the gateway keeps, what every other end leaves, and where what was typed is.
//!
//! The harnesses' own programs are the `fake_sign_in` example; the Open WebUI server is the one its provider ships.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::thread::JoinHandle;

use cabuya::mux::StreamLife;
use coqui_acp_openwebui::standin::{EMAIL, OpenWebUi, PASSWORD, Switches};
use coqui_transport::{Channel, Failure};
use guatiao::Secret;

use super::super::logins::LoginDesk;
use super::super::reload::LiveConfig;
use super::super::test_support::{files_holding, limited_state};
use super::*;
use crate::directorates::m::config::SqlProvider;
use crate::directorates::q::CODEX_LOGIN_FILE;
use crate::directorates::q::login_admin::{Source, add_login};
use crate::directorates::q::login_standing::sealed_name;
use crate::directorates::q::sealing::{
    Certificate, Purpose, SealingKey, Signer, SigningKey, StationCertificate, Trust,
    publish_station_certificate,
};
use crate::directorates::registry::sealed::StationSealingKey;
use crate::directorates::registry::store::AuditRecord;
use crate::station::limits::StationLimits;

const START: i64 = 1_790_000_000;
const AGENTS: &str = "[agent.007]\nhandler = \"mock-recorder\"\n";
/// What a person pastes; the CLI is given it whole.
const CODE: &str = "pasted-0451#state-0451";
const REFUSED: &str = "refused-0451#state-0451";
const KEY: &str = "sk-typed-0451";
/// What the stand-in's login holds.
const MADE: [&str; 2] = ["stand-in-access-1", "stand-in-refresh-1"];
/// How long a test waits for something that takes well under a second.
const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Queues {
    words: VecDeque<Vec<u8>>,
    states: Vec<SignInState>,
    sent: Vec<u8>,
    gone: bool,
}

/// The stream to the gateway, both ends in this process.
#[derive(Default)]
struct Pipe {
    held: Mutex<Queues>,
    changed: Condvar,
}

impl Pipe {
    fn lock(&self) -> MutexGuard<'_, Queues> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Hands the Station the first message or a word.
    fn put(&self, bytes: Vec<u8>) {
        self.lock().words.push_back(bytes);
        self.changed.notify_all();
    }

    fn say(&self, word: &SignInWord) {
        self.put(encode(word).unwrap());
    }

    fn type_in(&self, form: u64, values: Value, field: &str, typed: &str) {
        self.say(&SignInWord::Answer {
            form,
            values,
            secrets: Secret::new([(field, typed)].into_iter().collect()),
        });
    }

    fn drop_link(&self) {
        self.lock().gone = true;
        self.changed.notify_all();
    }

    /// The first state that `wanted` holds for.
    fn until(&self, what: &str, wanted: impl Fn(&SignInState) -> bool) -> SignInState {
        let deadline = Instant::now() + PATIENCE;
        let mut held = self.lock();
        loop {
            if let Some(state) = held.states.iter().find(|state| wanted(state)) {
                return state.clone();
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "no state {what}: {:?}", held.states.last());
            held = self.changed.wait_timeout(held, left).unwrap().0;
        }
    }
}

impl Channel for Pipe {
    fn send(&self, message: &[u8]) -> Result<(), Failure> {
        let mut held = self.lock();
        if held.gone {
            return Err(Failure::PathLost);
        }
        held.sent.extend_from_slice(message);
        held.states
            .push(decode(message).expect("the Station sends states"));
        self.changed.notify_all();
        Ok(())
    }

    fn receive(&self, timeout: Option<Duration>) -> Result<Option<Vec<u8>>, Failure> {
        let deadline = Instant::now() + timeout.unwrap_or(PATIENCE);
        let mut held = self.lock();
        loop {
            if held.gone {
                return Ok(None);
            }
            if let Some(word) = held.words.pop_front() {
                return Ok(Some(word));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Failure::Timeout);
            }
            held = self.changed.wait_timeout(held, left).unwrap().0;
        }
    }

    fn close(&self) {
        self.drop_link();
    }
}

impl LinkStream for Pipe {
    fn life(&self) -> StreamLife {
        if self.lock().gone {
            StreamLife::Gone
        } else {
            StreamLife::Open
        }
    }

    fn finish(&self) -> Result<(), Failure> {
        self.drop_link();
        Ok(())
    }

    fn close_with(&self, _reason: CloseReason, _detail: &str) {
        self.drop_link();
    }
}

/// Two certified Stations of one Registry, the first with records it can change.
struct Rig {
    root: tempfile::TempDir,
    state: DaemonState,
    records: Arc<SqlProvider>,
    own: Arc<Vault>,
    other: Arc<Vault>,
}

fn rig(limits: StationLimits) -> Rig {
    let root = tempfile::tempdir().unwrap();
    let (mut state, _now) = limited_state(root.path(), "", AGENTS, START);
    let signer = SigningKey::generate();
    // M's key, which signs the record of the key a typed secret is sealed under.
    let m = Arc::new(SigningKey::generate());
    let at = START as f64;
    let days = (at - 86_400.0, at + 86_400.0);
    let purposes = [Purpose::ScopeKeyRecords].into();
    let certificate_of_m = Certificate::issue(&signer, "m", &m.public_key(), purposes, 1, days);
    let vault = |name: &str, serial: u64| {
        let key = Arc::new(SealingKey::generate());
        let public = key.public_key().to_text();
        state
            .intake
            .publish_sealing_key(&StationSealingKey::new(name, public.clone()))
            .unwrap();
        let certificate = StationCertificate {
            certificate: Certificate::issue_station(
                &signer,
                name,
                &public,
                &SigningKey::generate().public_key(),
                false,
                serial,
                days,
            ),
            issuer: None,
        };
        publish_station_certificate(state.intake.as_ref(), &certificate, "test", at).unwrap();
        Arc::new(
            Vault::builder(state.intake.clone(), name, key)
                .trust(Trust::strict(vec![signer.public_key()]))
                .signer(Signer::new(m.clone(), certificate_of_m.clone()))
                .clock(move || at)
                .build(),
        )
    };
    let (own, other) = (vault("test", 1), vault("other", 2));
    let location = format!("sqlite:{}", root.path().join("records.db").display());
    let records = Arc::new(SqlProvider::open(&location).unwrap());
    let snapshot = records.load(&state.station_id).unwrap();
    state.config = Arc::new(LiveConfig::new(
        records.clone(),
        &state.station_id,
        snapshot,
        state.roster.clone(),
        None,
    ));
    state.station = state
        .station
        .clone()
        .into_builder()
        .limits(limits)
        .account_homes(root.path().join("homes"))
        .build();
    let program = crate::test_binaries::built("fake_sign_in", "examples")
        .expect("cargo builds the examples with the tests")
        .to_string_lossy()
        .into_owned();
    state.station.credentials.accounts.logins = LoginDesk::builder()
        .vault(own.clone())
        .programs(
            HarnessPrograms::DEFAULT
                .claude(program.clone())
                .codex(program),
        )
        .build();
    Rig {
        root,
        state,
        records,
        own,
        other,
    }
}

fn order(service: &str, method: &str) -> SignInOrder {
    SignInOrder {
        id: uuid::Uuid::new_v4().to_string(),
        by: "ada".to_owned(),
        service: service.to_owned(),
        method: method.to_owned(),
        inputs: Value::from(Map::new()),
        pool: "team".to_owned(),
        account: "work".to_owned(),
        operation: "G".to_owned(),
        operations: vec!["G".to_owned()],
        outside_operations: false,
        judged: None,
        judged_outside: false,
        stations: Vec::new(),
        runs: Some(2),
        again: false,
        may_keep_secrets: false,
    }
}

fn claude() -> SignInOrder {
    order("claude", "subscription")
}

fn codex() -> SignInOrder {
    order("codex", "chatgpt-device")
}

fn gateway_key() -> SignInOrder {
    let mut order = order("api_gateway_accounts", "api-gateway");
    order.inputs = Value::from(Map::from_iter([
        ("base_url", "https://llm.example"),
        ("standards", "anthropic-api"),
    ]));
    order.may_keep_secrets = true;
    order
}

fn nothing() -> Value {
    Value::from(Map::new())
}

/// A sign-in that runs, and the gateway's end of it.
struct Running {
    pipe: Arc<Pipe>,
    station: JoinHandle<Option<AccountRef>>,
}

impl Running {
    /// How it ended, and the account whose login the other Stations are to be told of.
    fn end(self) -> (SignInStage, Option<AccountRef>) {
        let last = self.pipe.until("that ends it", SignInState::ended);
        assert!(last.page.is_none() && last.form.is_none(), "{last:?}");
        (last.stage, self.station.join().unwrap())
    }

    /// The number of the form it waits for.
    fn form(&self) -> u64 {
        self.pipe
            .until("with a form", |state| state.form.is_some())
            .form
            .unwrap()
            .number
    }
}

fn failed(stage: &SignInStage) -> &str {
    match stage {
        SignInStage::Failed { reason } => reason,
        other => panic!("it should have failed: {other:?}"),
    }
}

fn reference() -> AccountRef {
    AccountRef::new("team", "work")
}

impl Rig {
    fn new() -> Self {
        rig(StationLimits::default())
    }

    fn start(&self, order: &SignInOrder) -> Running {
        let pipe = Arc::new(Pipe::default());
        pipe.put(encode(order).unwrap());
        let (state, stream) = (self.state.clone(), pipe.clone());
        Running {
            pipe,
            station: std::thread::spawn(move || serve(&state, stream.as_ref())),
        }
    }

    fn pool(&self) -> Option<StoredRecord> {
        self.records
            .definitions(ConfigRecord::Pool, &ConfigScope::Global)
            .unwrap()
            .records
            .into_iter()
            .find(|(id, _)| id == "team")
            .map(|(_, record)| record)
    }

    fn write_pool(&self, pool: StoredRecord) {
        self.records
            .put_all(
                &ConfigScope::Global,
                &[(ConfigRecord::Pool, "team".to_owned(), pool)],
            )
            .unwrap();
    }

    /// The audit records of the sign-ins, the start first.
    fn audited(&self) -> Vec<AuditRecord> {
        let mut found: Vec<AuditRecord> = self
            .state
            .intake
            .audit_records()
            .unwrap()
            .into_iter()
            .filter(|record| record.action.starts_with("pool.sign_in."))
            .collect();
        found.sort_by_key(|record| record.action != "pool.sign_in.start");
        found
    }

    fn homes(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.root.path().join("homes"))
            .map(|found| found.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default()
    }

    fn nowhere_on_disk(&self, secret: &str, when: &str) {
        let found = files_holding(self.root.path(), secret);
        assert!(found.is_empty(), "{when}: {secret} is in {found:?}");
    }

    /// Nothing of the sign-in is in the Registry, the records or on disk, and the account's name is free.
    fn assert_nothing_left(&self, when: &str) {
        assert!(self.homes().is_empty(), "{when}: {:?}", self.homes());
        assert!(self.pool().is_none(), "{when}: a pool");
        let sealed = self.state.intake.sealed_revisions().unwrap();
        assert!(
            !sealed.keys().any(|name| name.contains("team")),
            "{when}: {sealed:?}"
        );
        let known = self.state.intake.accounts().unwrap();
        assert!(
            !known.iter().any(|state| state.account == reference()),
            "{when}: {known:?}"
        );
        let every = self.state.intake.logins_of_every_station().unwrap();
        assert!(every.is_empty(), "{when}: {every:?}");
        let secrets = self
            .records
            .definitions(ConfigRecord::Secret, &ConfigScope::Global)
            .unwrap();
        assert!(secrets.records.is_empty(), "{when}: a secret");
        for secret in [CODE, REFUSED, KEY, MADE[0], MADE[1]] {
            self.nowhere_on_disk(secret, when);
        }
        let name = format!("account-sign-in:{}", reference());
        let hold = self
            .state
            .intake
            .lease_acquire(&name, "a test", Duration::from_secs(1), &|_| false)
            .unwrap();
        assert!(hold.is_some(), "{when}: the account is still held");
        self.state.intake.lease_release(&name, "a test").unwrap();
    }
}

#[test]
fn a_device_sign_in_makes_the_pool_the_account_and_a_login_every_station_opens() {
    let rig = Rig::new();
    let running = rig.start(&codex());
    let shown = running
        .pipe
        .until("with a page", |state| state.page.is_some());
    let page = shown.page.unwrap();
    assert_eq!(page.url, "https://auth.openai.com/codex/device");
    assert_eq!(page.code.as_deref(), Some("ABCD-12345"));
    let (stage, told) = running.end();
    assert_eq!(stage, SignInStage::Done);
    assert_eq!(told, Some(reference()), "the other Stations are told");

    let pool = rig.pool().expect("the pool is recorded");
    assert_eq!(pool.get_str("handler"), Some("codex"));
    assert_eq!(pool_sealing(&pool).unwrap().operations, ["G"]);
    let read = rig.records.load("test").unwrap().settings.loadouts;
    let account = read.pool("team").unwrap().get("work").unwrap().clone();
    assert!(Harness::of(&account).is_some(), "{account:?}");

    // What each Station opens is what `add-login` seals from a folder with the same file.
    let name = sealed_name(&reference());
    let opened = rig.own.open(&name).unwrap();
    assert_eq!(opened.value, rig.other.open(&name).unwrap().value);
    let every = rig.state.intake.logins_of_every_station().unwrap();
    assert!(every.contains(&reference()));
    let folder = tempfile::tempdir().unwrap();
    crate::directorates::q::logins::LoginFiles::from_value(&opened.value)
        .unwrap()
        .write(folder.path())
        .unwrap();
    let by_hand = AccountRef::new("team", "by-hand");
    let source = Source {
        from: folder.path(),
        holders: Holders::Every,
        replace: false,
    };
    add_login(&rig.own, "ada", &by_hand, &account, source, START as f64).unwrap();
    let by_hand = rig.own.open(&sealed_name(&by_hand)).unwrap();
    assert_eq!(opened.value, by_hand.value);

    let audited = rig.audited();
    let actions: Vec<&str> = audited
        .iter()
        .map(|record| record.action.as_str())
        .collect();
    assert_eq!(actions, ["pool.sign_in.start", "pool.sign_in.done"]);
    for record in &audited {
        assert_eq!(record.actor, "ada");
        assert_eq!(record.operation, "G");
        assert!(record.target.contains("team/work"), "{record:?}");
        assert!(record.target.contains("service=codex"), "{record:?}");
    }
    assert!(rig.homes().is_empty(), "its home is gone");
}

#[test]
fn what_was_pasted_and_what_the_login_made_are_in_nothing_but_the_sealed_login() {
    #[cfg(feature = "cli")]
    let logged = super::super::model_checks::gateway_tests::logged();
    let rig = Rig::new();
    let running = rig.start(&claude());
    let form = running.form();
    let shown = running
        .pipe
        .until("with a page", |state| state.page.is_some());
    let page = shown.page.clone().unwrap().url;
    assert!(!format!("{shown:?}").contains(&page));
    running.pipe.type_in(form, nothing(), "code", CODE);
    let pipe = running.pipe.clone();
    let (stage, _) = running.end();
    assert_eq!(stage, SignInStage::Done);

    let sent = String::from_utf8_lossy(&pipe.lock().sent).into_owned();
    let audited = format!("{:?}", rig.audited());
    let opened = format!("{:?}", rig.own.open(&sealed_name(&reference())).unwrap());
    #[cfg(feature = "cli")]
    let logged = logged.text();
    for secret in [CODE, "pasted-0451", MADE[0], MADE[1]] {
        assert!(!sent.contains(secret), "{secret} was sent back");
        assert!(!audited.contains(secret), "{secret} was audited");
        assert!(!opened.contains(secret), "{secret} is in a Debug");
        rig.nowhere_on_disk(secret, "done");
        #[cfg(feature = "cli")]
        assert!(!logged.contains(secret), "{secret} was logged");
    }
    assert!(!audited.contains(&page), "the page was audited");
    #[cfg(feature = "cli")]
    assert!(!logged.contains(&page), "the page was logged");
}

#[test]
fn a_provider_that_repeats_what_was_typed_shows_none_of_it() {
    let screen = Arc::new(Screen::new(
        SignInState {
            id: "s".to_owned(),
            revision: 1,
            station: "test".to_owned(),
            service: "x".to_owned(),
            method: "x".to_owned(),
            pool: "team".to_owned(),
            account: "work".to_owned(),
            ends: 0.0,
            said: Vec::new(),
            page: None,
            form: Some(SignInForm {
                number: 1,
                title: String::new(),
                schema: nothing(),
            }),
            stage: SignInStage::Running,
        },
        PATIENCE,
    ));
    screen.word(SignInWord::Answer {
        form: 1,
        values: nothing(),
        secrets: Secret::new([("code", KEY)].into_iter().collect()),
    });
    Person(screen.clone())
        .say(&format!("you typed {KEY}"))
        .unwrap();
    screen.end(SignInStage::Failed {
        reason: format!("{KEY} is not one of ours"),
    });
    let shown = screen.newer(None);
    assert_eq!(shown.said, ["you typed [typed]"]);
    assert_eq!(failed(&shown.stage), "[typed] is not one of ours");
}

#[test]
fn a_cancelled_sign_in_leaves_nothing() {
    let rig = Rig::new();
    let running = rig.start(&claude());
    running.form();
    running.pipe.say(&SignInWord::Cancel);
    assert_eq!(running.end(), (SignInStage::Cancelled, None));
    rig.assert_nothing_left("cancelled");
    assert_eq!(rig.audited()[1].action, "pool.sign_in.cancelled");
}

#[test]
fn a_refused_code_leaves_nothing() {
    let rig = Rig::new();
    let running = rig.start(&claude());
    let form = running.form();
    running.pipe.type_in(form, nothing(), "code", REFUSED);
    let (stage, _) = running.end();
    assert!(!failed(&stage).contains("0451"), "{stage:?}");
    rig.assert_nothing_left("a refused code");
    assert_eq!(rig.audited()[1].action, "pool.sign_in.failed");
}

#[test]
fn a_person_who_stays_away_and_a_link_that_ends_leave_nothing() {
    let rig = Rig::new();
    let running = rig.start(&claude());
    running.form();
    running.pipe.say(&SignInWord::Away { seconds: 300 });
    let (stage, _) = running.end();
    assert_eq!(failed(&stage), "nobody came back to it for 300 seconds");
    rig.assert_nothing_left("away");

    let running = rig.start(&claude());
    running.form();
    running.pipe.drop_link();
    assert_eq!(running.station.join().unwrap(), None);
    rig.assert_nothing_left("the link lost");
    assert_eq!(rig.audited().len(), 4, "each end is audited");
}

#[test]
fn a_sign_in_that_runs_out_of_time_leaves_nothing() {
    let mut limits = StationLimits::default();
    limits.accounts.sign_in_timeout = crate::Seconds(Duration::from_secs(2));
    let rig = rig(limits);
    let running = rig.start(&claude());
    let (stage, _) = running.end();
    assert_eq!(failed(&stage), "it was not finished within 2 seconds");
    rig.assert_nothing_left("out of time");
}

#[test]
fn one_sign_in_at_a_time_for_one_account() {
    let rig = Rig::new();
    let first = rig.start(&claude());
    first.form();
    let (stage, _) = rig.start(&claude()).end();
    assert!(failed(&stage).contains("one at a time"), "{stage:?}");
    let mut beside = claude();
    beside.account = "home".to_owned();
    let beside = rig.start(&beside);
    beside.form();
    beside.pipe.say(&SignInWord::Cancel);
    assert_eq!(beside.end().0, SignInStage::Cancelled);
    first.pipe.say(&SignInWord::Cancel);
    assert_eq!(first.end().0, SignInStage::Cancelled);
    rig.assert_nothing_left("both cancelled");
}

#[test]
fn a_refused_audit_record_refuses_the_start() {
    let rig = Rig::new();
    // A file where the Registry keeps its audit records.
    let audit = rig.root.path().join("registry").join("audit");
    let _ = std::fs::remove_dir_all(&audit);
    std::fs::write(&audit, "").unwrap();
    let running = rig.start(&claude());
    let pipe = running.pipe.clone();
    let (stage, _) = running.end();
    assert!(failed(&stage).contains("audit"), "{stage:?}");
    assert!(
        pipe.lock().states.iter().all(|state| state.page.is_none()),
        "nothing ran"
    );
    rig.assert_nothing_left("a refused audit record");
}

#[test]
fn signing_in_again_uses_the_accounts_own_settings_and_replaces_only_its_login() {
    let server = OpenWebUi::start(Switches::default());
    let rig = Rig::new();
    let sign_in = |order: &SignInOrder| {
        let running = rig.start(order);
        let form = running.form();
        let who = Value::from(Map::from_iter([("user", EMAIL)]));
        running.pipe.type_in(form, who, "password", PASSWORD);
        running.end().0
    };
    let mut first = order("openwebui_accounts", "openwebui-password");
    first.inputs = Value::from(Map::from_iter([("base_url", server.address.as_str())]));
    assert_eq!(sign_in(&first), SignInStage::Done);
    let recorded = rig.pool().unwrap();
    assert!(!format!("{recorded:?}").contains(PASSWORD));
    let name = sealed_name(&reference());
    let held = rig.own.open(&name).unwrap();
    let login = || {
        let accounts = rig.state.intake.accounts().unwrap();
        let known = accounts
            .into_iter()
            .find(|state| state.account == reference());
        known.unwrap().login.unwrap()
    };

    rig.state
        .intake
        .change_login(&reference(), &mut |state| {
            if let Some(state) = state {
                state.needs_person = Some("it lapsed".to_owned());
            }
        })
        .unwrap();
    assert!(login().needs_person.is_some());
    // It is given no address, so only the account's record can have named the server.
    let mut again = order("openwebui_accounts", "openwebui-password");
    again.again = true;
    again.judged = Some(vec!["G".to_owned()]);
    assert_eq!(sign_in(&again), SignInStage::Done);
    assert_eq!(rig.pool().unwrap(), recorded, "the record is as it was");
    let now = rig.own.open(&name).unwrap();
    assert_eq!(now.revision, held.revision + 1);
    assert_eq!(now.stations, held.stations);
    assert_eq!(login().needs_person, None);

    // One that is ended leaves the login there is.
    let running = rig.start(&again);
    running.form();
    running.pipe.say(&SignInWord::Cancel);
    assert_eq!(running.end().0, SignInStage::Cancelled);
    assert_eq!(rig.own.open(&name).unwrap().revision, now.revision);
    assert!(rig.homes().is_empty());
}

#[test]
fn signing_in_again_to_a_login_the_machine_held_makes_it_one_every_station_opens() {
    let rig = Rig::new();
    let account = Map::from_iter([
        ("kind", Value::from("harness-login")),
        ("max_concurrent", Value::from(2_i64)),
    ]);
    let mut pool = StoredRecord::new();
    pool.insert("handler", Value::from("codex"));
    pool.insert("operations", Value::from(List::from_iter(["G"])));
    pool.insert(
        "account",
        Value::from(Map::from_iter([("work", Value::from(account))])),
    );
    rig.write_pool(pool);
    let kept = || {
        let read = rig.records.load("test").unwrap().settings.loadouts;
        read.pool("team").unwrap().get("work").unwrap().clone()
    };
    let before = kept();
    assert!(before.login_files().is_empty());

    let mut again = codex();
    again.again = true;
    again.judged = Some(vec!["G".to_owned()]);
    assert_eq!(rig.start(&again).end().0, SignInStage::Done);
    assert_eq!(kept(), before.files([CODEX_LOGIN_FILE]));
    let name = sealed_name(&reference());
    let opened = rig.own.open(&name).unwrap();
    assert_eq!(opened.value, rig.other.open(&name).unwrap().value);
    assert!(rig.homes().is_empty());

    // Another harness's sign-in is not this account's.
    let mut other = claude();
    other.again = true;
    other.judged = again.judged.clone();
    assert!(failed(&rig.start(&other).end().0).contains("another service"));
}

#[test]
fn a_typed_key_is_a_sealed_secret_the_account_names_and_takes_the_right_to_store_one() {
    let rig = Rig::new();
    let mut refused = gateway_key();
    refused.may_keep_secrets = false;
    let (stage, _) = rig.start(&refused).end();
    assert!(failed(&stage).contains("not allowed"), "{stage:?}");
    rig.assert_nothing_left("no right to store a secret");

    let running = rig.start(&gateway_key());
    let form = running.form();
    running.pipe.type_in(form, nothing(), "api_key", KEY);
    assert_eq!(running.end(), (SignInStage::Done, None));
    let secrets = rig
        .records
        .definitions(ConfigRecord::Secret, &ConfigScope::Global)
        .unwrap()
        .records;
    let [(name, secret)] = secrets.as_slice() else {
        panic!("one secret: {secrets:?}");
    };
    assert_eq!(secret.get_str("provider"), Some(REGISTRY_PROVIDER));
    let place = SecretPlace::parse(secret.get_str("moved_from").unwrap()).unwrap();
    assert!(place.is_sealed_name(name), "{place} made {name:?}");
    assert_eq!(place.steps.last().map(String::as_str), Some("api_key"));
    let written = |record: &StoredRecord| serde_json::to_string(record).unwrap();
    assert!(written(&rig.pool().unwrap()).contains(name.as_str()));
    assert_eq!(rig.own.read_value(name).unwrap().value.as_str(), KEY);
    assert_eq!(rig.other.read_value(name).unwrap().value.as_str(), KEY);
    rig.nowhere_on_disk(KEY, "done");
    assert!(!written(secret).contains(KEY));
    assert!(!format!("{:?}", rig.audited()).contains(KEY));
}

#[test]
fn a_pool_that_changed_meanwhile_takes_no_account_and_the_login_is_taken_back() {
    let rig = Rig::new();
    let made_by_another = |operations: &[&str], account: &str| {
        let operations: Vec<String> = operations.iter().map(|id| (*id).to_owned()).collect();
        let account = AccountRef::new("team", account);
        let pool = pool_with(
            None,
            &account,
            "claude",
            &operations,
            false,
            None,
            stand_in("claude"),
        )
        .unwrap();
        rig.write_pool(pool);
        rig.pool()
    };
    let finish = |order: &SignInOrder, operations: &[&str], account: &str| {
        let running = rig.start(order);
        let form = running.form();
        let theirs = made_by_another(operations, account);
        running.pipe.type_in(form, nothing(), "code", CODE);
        let (stage, told) = running.end();
        assert_eq!(told, None);
        assert_eq!(rig.pool(), theirs, "their record is as they wrote it");
        assert!(rig.own.open(&sealed_name(&reference())).is_err());
        assert!(rig.homes().is_empty());
        failed(&stage).to_owned()
    };
    // Made by another person, for an Operation the starter's right was never judged on.
    let why = finish(&claude(), &["P"], "theirs");
    assert!(why.contains("start again"), "{why}");
    // Opened to one more.
    let mut there = claude();
    there.judged = Some(vec!["P".to_owned()]);
    let why = finish(&there, &["P", "Q"], "theirs");
    assert!(why.contains("start again"), "{why}");
    // The name is taken.
    there.judged = Some(vec!["P".to_owned(), "Q".to_owned()]);
    let why = finish(&there, &["P", "Q"], "work");
    assert!(why.contains("there already"), "{why}");
}

#[test]
fn a_station_that_stopped_between_sealing_and_recording_takes_the_login_back() {
    let rig = Rig::new();
    let left = |account: &str| {
        let name = sealed_name(&AccountRef::new("team", account));
        let holders = [Recipient::named("test")];
        rig.own
            .seal_to(&name, MADE[1], &holders, SealedExpect::Any, START as f64)
            .unwrap();
        let home = rig.root.path().join("homes");
        let home = home.join(format!("{HOME_PREFIX}{account}"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join(UNDO), format!("team\n{account}\n")).unwrap();
        std::fs::write(home.join("auth.json"), MADE[1]).unwrap();
        name
    };
    let (never, kept) = (left("never-recorded"), left("recorded"));
    let recorded = AccountRef::new("team", "recorded");
    let operations = ["G".to_owned()];
    let pool = pool_with(
        None,
        &recorded,
        "codex",
        &operations,
        false,
        None,
        stand_in("codex"),
    );
    rig.write_pool(pool.unwrap());
    super::super::logins::recover(&rig.state);
    assert!(rig.own.open(&never).is_err(), "no record names it");
    assert!(rig.own.open(&kept).is_ok(), "it was recorded in time");
    assert!(rig.homes().is_empty());
    rig.nowhere_on_disk(MADE[1], "after the start");
}

#[cfg(unix)]
#[test]
fn the_folder_of_a_sign_in_is_for_the_stations_user_alone() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("accounts");
    let home = super::sign_in_home(&root).unwrap();
    for made in [root.as_path(), home.path()] {
        let mode = std::fs::metadata(made).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "{}", made.display());
    }
}
