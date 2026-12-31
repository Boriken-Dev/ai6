//! What a person can do with a sign-in at the gateway, and what nobody else can.
//!
//! The Station is a scripted one at the other end of a real link: it shows a page, a code and a form, and ends as the
//! first word it is given says.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ai6::directorates::q::pool_draft::{pool_with, stand_in};
use ai6::directorates::registry::accounts::{AccountStore as _, LoginState};
use ai6::directorates::registry::store::StationStore as _;
use ai6::guatiao::library::ProviderError;
use ai6::wire::link::{
    DIPTEL, Done, GUATIAO_MEDIA_TYPE, Handed, ORDERS, Order, Publish, Reply, decode, encode,
};
use ai6::wire::sign_in::{
    OFFERS_PATH, SIGN_IN, SOCKET_PATH, SignInAsk, SignInForm, SignInHello, SignInOffers,
    SignInOrder, SignInPage, SignInStage, SignInStart, SignInState, SignInTold, SignInWord,
};
use ai6::{
    AccountRef, AuthorizationDecision, AuthorizationRequest, Authorizer, ConfigProvider as _,
    ConfigRecord, ConfigScope, SqlProvider, UnexLimits, access_from_text,
};
use cabuya::link::{self, Host, Options, Services};
use cabuya::mux::{LinkState, LinkStream, Side};
use cabuya::peers::{NoEvents, PeerRecord, PeerStore};
use coqui_transport_web::Channel as _;
use futures_util::{SinkExt as _, StreamExt as _};
use guatiao::{Map, Secret, Value};
use tokio_tungstenite::tungstenite::Message;

use crate::AccessProviders;
use crate::controls::tests::{
    CaseDir, People, Restarted, Served, restarted_configured, served_configured,
};
use crate::station_link_tests::{connect, identity, offer};

mod command_line;

const WAIT: Duration = Duration::from_secs(20);
const PAGE: &str = "https://auth.example/device?user=0451";
const CODE: &str = "ABCD-0451";
const TYPED: &str = "pasted-0451";

/// `operator-007` manages the pools of `G`, `viewer-007` everything everywhere, `ortiz-007` nothing.
const ROLES: &str = r#"
    [role.pools]
    actions = ["pool.manage", "pool.read"]

    [role.stations]
    actions = ["station.read"]

    [role.keeper]
    actions = ["pool.manage", "pool.read", "station.read", "config.read", "config.manage"]

    [[rule]]
    subject = "person:operator-007"
    scope = "operation:G"
    role = "pools"

    [[rule]]
    subject = "person:operator-007"
    scope = "station:worker"
    role = "stations"

    [[rule]]
    subject = "person:viewer-007"
    scope = "*"
    role = "keeper"
"#;

/// The policy, which a test may turn off for everybody.
struct Switched {
    inner: Arc<dyn Authorizer>,
    off: Arc<AtomicBool>,
}

impl Authorizer for Switched {
    fn authorize(
        &self,
        request: AuthorizationRequest,
    ) -> Result<AuthorizationDecision, ProviderError> {
        if self.off.load(Ordering::SeqCst) {
            return Ok(AuthorizationDecision::default());
        }
        self.inner.authorize(request)
    }
}

struct Site {
    served: Served,
    source: Arc<SqlProvider>,
    key: std::path::PathBuf,
    limits: UnexLimits,
    /// Takes everybody's rights away.
    off: Arc<AtomicBool>,
    _directory: CaseDir,
}

fn access(off: &Arc<AtomicBool>) -> AccessProviders {
    let policy = access_from_text(
        ai6::bootstrap::format::Format::Toml,
        ROLES,
        ai6::Limit::UNBOUNDED,
    )
    .unwrap();
    AccessProviders::new(
        Arc::new(People),
        Arc::new(People),
        Arc::new(Switched {
            inner: Arc::new(policy),
            off: Arc::clone(off),
        }),
    )
}

async fn site(change: impl FnOnce(&mut UnexLimits)) -> Site {
    let directory = CaseDir::new();
    let location = format!("sqlite:{}", directory.path().join("records.db").display());
    let source = Arc::new(SqlProvider::open(&location).unwrap());
    let key = directory.path().join("link-key");
    let mut limits = UnexLimits::default();
    change(&mut limits);
    let off = Arc::new(AtomicBool::new(false));
    let (opens, tested) = (key.clone(), access(&off));
    let served = served_configured(
        ROLES,
        Some(source.clone()),
        Some(limits.clone()),
        move |gateway| {
            gateway
                .access_providers(tested)
                .browser_links(&opens, false)
                .unwrap()
        },
    )
    .await;
    // What Station `worker` says it can sign people in to.
    let method = |id: &str, keeps: &str, unavailable: Option<&str>| {
        let mut entry = serde_json::json!({
            "id": id, "title": id, "kind": "login", "handlers": ["codex"], "keeps": keeps,
            "steps": ["open_url", "user_code"],
        });
        if let Some(why) = unavailable {
            entry["unavailable"] = why.into();
        }
        entry
    };
    let provider = |id: &str, methods: Vec<serde_json::Value>| {
        serde_json::json!({
            "id": id, "name": id, "version": "1", "kinds": ["ai6_agent_handler"],
            "sign_ins": methods, "digest": "sha256:00",
        })
    };
    let report = serde_json::json!({
        "operations": ["G", "L"],
        "providers": [
            provider("codex", vec![
                method("device", "login", None),
                method("browser", "login", Some("it needs a browser there")),
            ]),
            provider("keys", vec![method("key", "secret", None)]),
        ],
    });
    served
        .registry
        .check_in("worker", serde_json::from_value(report).unwrap())
        .unwrap();
    Site {
        served,
        source,
        key,
        limits,
        off,
        _directory: directory,
    }
}

impl Site {
    /// Another gateway of the site.
    async fn second(&self) -> Restarted {
        let (key, tested, source) = (self.key.clone(), access(&self.off), self.source.clone());
        restarted_configured(&self.served, self.limits.clone(), move |gateway| {
            gateway
                .roster(source)
                .access_providers(tested)
                .browser_links(&key, false)
                .unwrap()
        })
        .await
    }

    fn pool(&self, id: &str, operations: &[&str]) {
        let operations: Vec<String> = operations.iter().map(|id| (*id).to_owned()).collect();
        let account = AccountRef::new(id, "first");
        let body = stand_in("codex");
        let record = pool_with(None, &account, "codex", &operations, false, None, body).unwrap();
        self.source
            .put_all(
                &ConfigScope::Global,
                &[(ConfigRecord::Pool, id.to_owned(), record)],
            )
            .unwrap();
    }

    /// What `token` is offered at `base`.
    async fn offers(&self, base: &str, token: &str) -> Result<SignInOffers, u16> {
        let answer = reqwest::Client::new()
            .get(format!("{base}/{OFFERS_PATH}"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        if answer.status() != 200 {
            return Err(answer.status().as_u16());
        }
        assert_eq!(answer.headers()["content-type"], GUATIAO_MEDIA_TYPE);
        assert_eq!(answer.headers()["cache-control"], "no-store");
        Ok(decode(&answer.bytes().await.unwrap()).expect("offers"))
    }

    /// Waits until the gateway at `base` can start a sign-in at `worker`.
    async fn linked(&self, base: &str) {
        let deadline = std::time::Instant::now() + WAIT;
        loop {
            let offers = self.offers(base, &self.served.viewer).await.unwrap();
            if offers.services[0].methods[0].stations == ["worker"] {
                return;
            }
            assert!(std::time::Instant::now() < deadline, "{offers:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Waits until the gateway at `base` knows that the link of `worker` is gone.
    async fn unlinked(&self, base: &str) {
        let deadline = std::time::Instant::now() + WAIT;
        loop {
            let offers = self.offers(base, &self.served.viewer).await.unwrap();
            if offers.services[0].methods[0].stations.is_empty() {
                return;
            }
            assert!(std::time::Instant::now() < deadline, "{offers:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Whether any file of the Registry holds `text`.
    fn holds(&self, text: &str) -> bool {
        let mut pending = vec![self.served.directory.path().to_path_buf()];
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    pending.push(path);
                } else if std::fs::read(&path)
                    .is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains(text))
                {
                    return true;
                }
            }
        }
        false
    }
}

/// What a Station grants its gateway.
struct Grants(String);

impl PeerStore for Grants {
    fn get(&self, peer: &str) -> Result<Option<PeerRecord>, cabuya::Error> {
        Ok((peer == self.0).then(|| PeerRecord::new(peer).granting(ORDERS).granting(SIGN_IN)))
    }

    fn put(&self, _: &PeerRecord) -> Result<(), cabuya::Error> {
        Ok(())
    }

    fn remove(&self, _: &str) -> Result<(), cabuya::Error> {
        Ok(())
    }
}

/// A linked Station, and what the gateway asked of it.
struct Station {
    orders: Receiver<SignInOrder>,
    words: Receiver<SignInWord>,
    moved: Receiver<AccountRef>,
    /// Logins it says it wrote.
    wrote: Sender<AccountRef>,
    answered: Receiver<u16>,
    stop: Arc<AtomicBool>,
    link: tokio::task::JoinHandle<Option<()>>,
}

fn sign_in(
    stream: &dyn LinkStream,
    asks: &Value,
    orders: &Sender<SignInOrder>,
    words: &Sender<SignInWord>,
) {
    let Some(order) = stream
        .receive(Some(WAIT))
        .ok()
        .flatten()
        .and_then(|bytes| decode::<SignInOrder>(&bytes))
    else {
        return;
    };
    let mut state = SignInState {
        id: order.id.clone(),
        revision: 1,
        station: "worker".to_owned(),
        service: order.service.clone(),
        method: order.method.clone(),
        pool: order.pool.clone(),
        account: order.account.clone(),
        ends: crate::relay::unix_now() + 900.0,
        said: vec!["Waiting for the page".to_owned()],
        page: Some(SignInPage {
            url: PAGE.to_owned(),
            code: Some(CODE.to_owned()),
            ends: None,
        }),
        form: Some(SignInForm {
            number: 1,
            title: "Paste the code".to_owned(),
            schema: asks.clone(),
        }),
        stage: SignInStage::Running,
    };
    orders.send(order).unwrap();
    stream.send(&encode(&state).unwrap()).unwrap();
    while let Ok(Some(bytes)) = stream.receive(None) {
        let word: SignInWord = decode(&bytes).unwrap();
        words.send(word.clone()).unwrap();
        state.end(match word {
            SignInWord::Answer { .. } => SignInStage::Done,
            SignInWord::Cancel => SignInStage::Cancelled,
            SignInWord::Away { .. } => SignInStage::Failed {
                reason: "away".to_owned(),
            },
            SignInWord::Here => panic!("the gateway keeps that to itself"),
        });
        stream.send(&encode(&state).unwrap()).unwrap();
        break;
    }
    stream.close();
}

async fn station(base: &str, name: &'static str) -> Station {
    station_asking(base, name, Value::from(Map::new())).await
}

/// As [`station`], with a form that asks what the schema `asks` says.
async fn station_asking(base: &str, name: &'static str, asks: Value) -> Station {
    let key = identity();
    let offer = offer(base, name, &key).await;
    let (order_tell, orders) = mpsc::channel();
    let (word_tell, words) = mpsc::channel();
    let (moved_tell, moved) = mpsc::channel();
    let (wrote, writes) = mpsc::channel::<AccountRef>();
    let (answer_tell, answered) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let (stopping, base) = (Arc::clone(&stop), base.to_owned());
    let writes = Mutex::new(writes);
    let link = tokio::task::spawn_blocking(move || {
        connect(&base, &offer, &key, name, |sealed| {
            let services = Services::default()
                .with(
                    ORDERS,
                    Box::new(move |stream, _| {
                        while let Ok(Some(bytes)) = stream.receive(None) {
                            let handed: Handed = decode(&bytes).unwrap();
                            let Order::LoginMoved(account) = handed.order else {
                                panic!("another order: {:?}", handed.order);
                            };
                            moved_tell.send(account).unwrap();
                            if stream.send(&encode(&Done::LoginMoved).unwrap()).is_err() {
                                break;
                            }
                        }
                    }),
                )
                .with(
                    SIGN_IN,
                    Box::new(move |stream, _| sign_in(stream, &asks, &order_tell, &word_tell)),
                );
            let store = Grants(offer.peer.clone());
            let host = Host {
                store: &store,
                services: &services,
                events: &NoEvents,
            };
            let mut options = Options::default();
            options.limits.max_message = offer.max_message;
            link::serve_with(
                sealed,
                Side::Dialed,
                options,
                None,
                &offer.peer,
                &host,
                |mux| {
                    while !stopping.load(Ordering::SeqCst)
                        && matches!(mux.link_state(), LinkState::Up)
                    {
                        let next = writes
                            .lock()
                            .unwrap()
                            .recv_timeout(Duration::from_millis(20));
                        if let Ok(account) = next {
                            let stream = mux.open(DIPTEL).unwrap();
                            let told = encode(&Publish::LoginMoved(account)).unwrap();
                            stream.send(&told).unwrap();
                            let reply = stream.receive(Some(WAIT)).unwrap().unwrap();
                            let reply: Reply = decode(&reply).unwrap();
                            answer_tell.send(reply.status).unwrap();
                        }
                    }
                    sealed.close();
                },
            );
        })
    });
    Station {
        orders,
        words,
        moved,
        wrote,
        answered,
        stop,
        link,
    }
}

impl Station {
    async fn stop(self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.link.await;
    }
}

fn next<T>(from: &Receiver<T>, what: &str) -> T {
    tokio::task::block_in_place(|| from.recv_timeout(WAIT))
        .unwrap_or_else(|_| panic!("the Station was never told {what}"))
}

/// A person's connection.
struct Screen(
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
);

impl Screen {
    async fn open(base: &str, token: &str, ask: SignInAsk) -> Self {
        let url = format!("{}/{SOCKET_PATH}", base.replacen("http", "ws", 1));
        let (socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        let mut screen = Self(socket);
        let hello = SignInHello {
            token: token.to_owned(),
            ask,
        };
        screen.send(encode(&hello).unwrap()).await;
        screen
    }

    async fn start(base: &str, token: &str, start: SignInStart) -> Self {
        Self::open(base, token, SignInAsk::Start(start)).await
    }

    async fn resume(base: &str, token: &str, id: &str) -> Self {
        Self::open(base, token, SignInAsk::Resume { id: id.to_owned() }).await
    }

    async fn send(&mut self, bytes: Vec<u8>) {
        self.0.send(Message::Binary(bytes.into())).await.unwrap();
    }

    async fn say(&mut self, word: &SignInWord) {
        self.send(encode(word).unwrap()).await;
    }

    async fn told(&mut self) -> SignInTold {
        loop {
            let message = tokio::time::timeout(WAIT, self.0.next())
                .await
                .expect("the gateway says something")
                .expect("the connection is open")
                .unwrap();
            match message {
                Message::Binary(bytes) => return decode(&bytes).expect("a told"),
                Message::Close(close) => panic!("closed: {close:?}"),
                _ => {}
            }
        }
    }

    /// The first state `wanted` holds for.
    async fn until(&mut self, wanted: impl Fn(&SignInState) -> bool) -> SignInState {
        loop {
            match self.told().await {
                SignInTold::State(state) if wanted(&state) => return state,
                SignInTold::State(_) => {}
                other @ SignInTold::Refused { .. } => panic!("{other:?}"),
            }
        }
    }

    /// The word of the refusal, past any state.
    async fn refused(&mut self) -> String {
        loop {
            if let SignInTold::Refused { code, .. } = self.told().await {
                return code;
            }
        }
    }
}

fn device() -> SignInStart {
    SignInStart::new("codex", "device")
}

fn answer() -> SignInWord {
    SignInWord::Answer {
        form: 1,
        values: Value::from(Map::new()),
        secrets: Secret::new([("code", TYPED)].into_iter().collect()),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_comes_back_to_their_sign_in_at_another_gateway_and_nobody_else_sees_it() {
    let site = site(|_| ()).await;
    let base = site.served.base.clone();
    let worker = station(&base, "worker").await;
    site.linked(&base).await;
    let (person, other) = (&site.served.operator, &site.served.viewer);

    let mut screen = Screen::start(&base, person, device()).await;
    let shown = screen.until(|state| state.page.is_some()).await;
    let page = shown.page.clone().unwrap();
    assert_eq!(
        (page.url.as_str(), page.code.as_deref()),
        (PAGE, Some(CODE))
    );
    // Every default is settled before the Station is asked.
    let order = next(&worker.orders, "to sign in");
    assert_eq!(
        (order.pool.as_str(), order.account.as_str()),
        ("codex", "codex")
    );
    assert_eq!(order.operations, ["G"], "what the person manages");
    assert_eq!(order.operation, "G");
    assert_eq!(order.judged, None);
    assert!(order.stations.is_empty(), "every Station");
    assert!(order.by.contains("operator-007"), "{}", order.by);

    // The connection drops, and the sign-in is there at the other gateway, whole.
    drop(screen);
    let second = site.second().await;
    let mine = site.offers(&second.base, person).await.unwrap().under_way;
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].id, shown.id);
    let mut back = Screen::resume(&second.base, person, &shown.id).await;
    assert_eq!(back.until(|state| state.revision > 0).await, shown);

    // Somebody else, whatever they may do, is told what one who asks for no sign-in at all is.
    let theirs = site.offers(&base, other).await.unwrap().under_way;
    assert!(theirs.is_empty(), "{theirs:?}");
    for id in [shown.id.as_str(), "none"] {
        let mut screen = Screen::resume(&base, other, id).await;
        assert_eq!(screen.refused().await, "not_found");
    }
    for secret in [PAGE, CODE] {
        assert!(!site.holds(secret), "{secret} is readable in the Registry");
    }

    back.say(&answer()).await;
    match next(&worker.words, "what was typed") {
        SignInWord::Answer {
            form: 1, secrets, ..
        } => {
            assert_eq!(secrets.into_inner().get("code"), Some(TYPED));
        }
        word => panic!("{word:?}"),
    }
    let ended = back.until(SignInState::ended).await;
    assert_eq!(ended.stage, SignInStage::Done);
    assert!(ended.page.is_none());
    assert!(
        !site.holds(TYPED),
        "what was typed is readable in the Registry"
    );
    assert!(!format!("{:?}{:?}", answer(), order).contains(TYPED));

    // How it ended can still be read, and it is under way no more.
    let mut late = Screen::resume(&base, person, &shown.id).await;
    let late = late.until(SignInState::ended).await;
    assert_eq!(late.stage, SignInStage::Done);
    assert!(
        site.offers(&base, person)
            .await
            .unwrap()
            .under_way
            .is_empty()
    );
    worker.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_goes_only_to_a_pool_whose_every_operation_the_person_manages() {
    let site = site(|_| ()).await;
    let base = site.served.base.clone();
    let worker = station(&base, "worker").await;
    site.linked(&base).await;
    site.pool("ours", &["G"]);
    site.pool("shared", &["G", "L"]);
    site.pool("every", &["*"]);
    let (person, chief) = (&site.served.operator, &site.served.viewer);

    let offers = site.offers(&base, person).await.unwrap();
    let may: Vec<(&str, bool)> = offers
        .pools
        .iter()
        .map(|pool| (pool.id.as_str(), pool.may_add))
        .collect();
    assert_eq!(may, [("every", false), ("ours", true), ("shared", false)]);
    assert_eq!(offers.operations, ["G"]);
    assert!(!offers.everywhere && !offers.may_keep_secrets);
    // One that takes a browser on the Station says why it is not offered there.
    let codex = &offers.services[0];
    assert_eq!(codex.id, "codex");
    assert_eq!(codex.methods[0].stations, ["worker"]);
    assert!(codex.methods[1].stations.is_empty());
    assert_eq!(codex.unavailable[0].why, "it needs a browser there");
    let all = site.offers(&base, chief).await.unwrap();
    assert!(all.everywhere && all.may_keep_secrets);
    assert!(all.pools.iter().all(|pool| pool.may_add));

    let into = |pool: &str| {
        let mut start = device();
        start.pool = Some(pool.to_owned());
        start
    };
    let again = |pool: &str| {
        let mut start = into(pool);
        start.account = Some("first".to_owned());
        start.again = true;
        start
    };
    let new_for = |operations: &[&str]| {
        let mut start = into("new");
        start.operations = operations.iter().map(|id| (*id).to_owned()).collect();
        start
    };
    let mut taken = into("shared");
    taken.account = Some("first".to_owned());
    let refusals = [
        (into("shared"), "forbidden"),
        (into("every"), "forbidden"),
        (again("shared"), "forbidden"),
        (new_for(&["L"]), "forbidden"),
        (new_for(&["*"]), "forbidden"),
        // Nothing of a pool is told before the right to it is judged.
        (taken, "forbidden"),
        (SignInStart::new("keys", "key"), "forbidden"),
        (SignInStart::new("codex", "browser"), "unavailable"),
        (SignInStart::new("codex", "nothing"), "not_found"),
    ];
    for (start, code) in refusals {
        let what = format!("{start:?}");
        let mut screen = Screen::start(&base, person, start).await;
        assert_eq!(screen.refused().await, code, "{what}");
    }
    assert!(worker.orders.try_recv().is_err(), "nothing was started");

    let mut taken = into("ours");
    taken.account = Some("first".to_owned());
    let mut screen = Screen::start(&base, person, taken).await;
    assert_eq!(screen.refused().await, "taken");

    // Where they hold it, the Station is told what the right was judged on.
    for (token, start, judged) in [
        (person, into("ours"), vec!["G"]),
        (person, again("ours"), vec!["G"]),
        (chief, into("every"), vec![]),
    ] {
        let mut screen = Screen::start(&base, token, start).await;
        let order = next(&worker.orders, "to sign in");
        assert_eq!(order.judged.as_deref().unwrap(), judged, "{order:?}");
        screen.until(|state| state.form.is_some()).await;
        screen.say(&SignInWord::Cancel).await;
        let ended = screen.until(SignInState::ended).await;
        assert_eq!(ended.stage, SignInStage::Cancelled);
        next(&worker.words, "that it was cancelled");
    }
    worker.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_who_may_no_longer_ends_the_sign_in() {
    let site = site(|limits| {
        limits.attach.recheck_every = ai6::Seconds(Duration::from_millis(100));
    })
    .await;
    let base = site.served.base.clone();
    let worker = station(&base, "worker").await;
    site.linked(&base).await;
    let mut screen = Screen::start(&base, &site.served.operator, device()).await;
    screen.until(|state| state.form.is_some()).await;
    site.off.store(true, Ordering::SeqCst);
    // The gateway of the screen and the one of the Station's link both look: whichever is first ends it.
    loop {
        match screen.told().await {
            SignInTold::Refused { code, .. } => {
                assert_eq!(code, "forbidden");
                break;
            }
            SignInTold::State(state) if state.ended() => {
                assert_eq!(state.stage, SignInStage::Cancelled);
                break;
            }
            SignInTold::State(_) => {}
        }
    }
    assert_eq!(next(&worker.words, "to end it"), SignInWord::Cancel);
    // Nor is one started.
    let mut screen = Screen::start(&base, &site.served.operator, device()).await;
    assert_ne!(screen.refused().await, "");
    worker.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_ends_once_its_person_has_been_away_for_as_long_as_the_setting_says() {
    let away = Duration::from_millis(1_500);
    let site = site(|limits| {
        limits.account_sign_ins.away = ai6::TimeLimit::at(away);
    })
    .await;
    let base = site.served.base.clone();
    let worker = station(&base, "worker").await;
    site.linked(&base).await;
    let mut screen = Screen::start(&base, &site.served.operator, device()).await;
    let shown = screen.until(|state| state.form.is_some()).await;
    // Reading the page is no absence.
    tokio::time::sleep(away * 2).await;
    assert!(
        worker.words.try_recv().is_err(),
        "it goes on while they are there"
    );
    drop(screen);
    let word = next(&worker.words, "that they are away");
    assert!(matches!(word, SignInWord::Away { .. }), "{word:?}");
    let mut late = Screen::resume(&base, &site.served.operator, &shown.id).await;
    let ended = late.until(SignInState::ended).await;
    assert!(
        matches!(ended.stage, SignInStage::Failed { .. }),
        "{ended:?}"
    );
    worker.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_station_that_loses_the_gateway_ends_its_sign_ins_and_starts_none() {
    let site = site(|_| ()).await;
    let base = site.served.base.clone();
    let worker = station(&base, "worker").await;
    site.linked(&base).await;
    let mut screen = Screen::start(&base, &site.served.operator, device()).await;
    screen.until(|state| state.form.is_some()).await;
    worker.stop().await;
    let ended = screen.until(SignInState::ended).await;
    let SignInStage::Failed { reason } = ended.stage else {
        panic!("{ended:?}");
    };
    assert!(reason.contains("link"), "{reason}");
    site.unlinked(&base).await;
    let mut screen = Screen::start(&base, &site.served.operator, device()).await;
    assert_eq!(screen.refused().await, "unavailable");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_other_holders_of_a_login_are_told_at_once_and_only_a_holder_may_say_so() {
    let site = site(|_| ()).await;
    let base = site.served.base.clone();
    let second = site.second().await;
    let (worker, hq) = (
        station(&base, "worker").await,
        station(&second.base, "hq").await,
    );
    site.linked(&base).await;
    let holds = |account: &AccountRef, stations: &[&str]| {
        let stations: Vec<String> = stations.iter().map(|id| (*id).to_owned()).collect();
        site.served
            .registry
            .change_login(account, &mut |state| {
                let mut held = LoginState::default();
                held.stations.clone_from(&stations);
                held.revision = 1;
                *state = Some(held);
            })
            .unwrap();
    };
    let (shared, theirs) = (
        AccountRef::new("p", "shared"),
        AccountRef::new("p", "theirs"),
    );
    holds(&shared, &["hq", "worker"]);
    holds(&theirs, &["hq"]);
    // The link of `hq` is at the other gateway, which notes it a moment after it is up.
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        worker.wrote.send(shared.clone()).unwrap();
        assert_eq!(next(&worker.answered, "the answer"), 202);
        let told = tokio::task::block_in_place(|| hq.moved.recv_timeout(Duration::from_secs(1)));
        if told.is_ok_and(|account| account == shared) {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "hq was never told");
    }
    worker.wrote.send(theirs).unwrap();
    assert_eq!(next(&worker.answered, "the answer"), 403);
    assert!(
        worker.moved.try_recv().is_err(),
        "whoever wrote it is not told of it"
    );
    worker.stop().await;
    hq.stop().await;
}

#[test]
fn mail_shows_nothing_of_what_it_carries() {
    let bytes = encode(&answer()).unwrap();
    // Its length alone, neither as text nor as the numbers of its bytes.
    let told = format!("word: [{} bytes] }}", bytes.len());
    let word = crate::relay::Sealed::new(bytes);
    let mail = crate::relay::MailBody::SignInWord {
        id: "s".to_owned(),
        word,
    };
    let shown = format!("{mail:?}");
    assert!(shown.ends_with(&told) && !shown.contains(TYPED), "{shown}");
}
