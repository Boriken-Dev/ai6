//! Two gateways over one Registry: what each leaves for the other through it.
//!
//! Every case runs on the file Registry and SQLite, and on PostgreSQL when `AI6_TEST_POSTGRES_URL`
//! names a server (each case in a schema of its own, dropped afterwards); without it the
//! PostgreSQL legs pass without running and `skipped` says how many. `--lib ha_` runs them all.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use ai6::UnexLimits;
use ai6::directorates::registry::backend::*;
use ai6::{TimeLimit, access_from_text};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};

use crate::controls::tests::People;
use crate::relay::{MailBody, Presence, Relay, RelayError, RelayKey};
use crate::{AccessProviders, Gateway, GatewayConfig, GatewayLimits, issue_access_token_record};

/// The roles the cases use: the operator may read the gateway's settings and control and read
/// Operation G, the viewer may do neither.
pub(crate) const ROLES: &str = r#"
    [role.settings-reader]
    actions = ["config.read"]

    [[rule]]
    subject = "person:operator-007"
    scope = "config:unex"
    role = "settings-reader"

    [role.operator]
    actions = ["mission.read", "mission.create", "mission.control", "run.read", "run.input", "charge.converse"]

    [[rule]]
    subject = "person:operator-007"
    scope = "operation:G"
    role = "operator"

    [role.retaker]
    actions = ["mission.create"]

    [[rule]]
    subject = "person:viewer-007"
    scope = "operation:G"
    role = "retaker"

    [role.mcp-reader]
    actions = ["config.read"]

    [[rule]]
    subject = "person:operator-007"
    scope = "config:mcp"
    role = "mcp-reader"

    [role.outside-assistant]
    actions = ["assistant.external"]

    [[rule]]
    subject = "person:operator-007"
    scope = "config:assistant"
    role = "outside-assistant"

    [role.enroller]
    actions = ["station.read", "station.enroll"]

    [[rule]]
    subject = "person:operator-007"
    scope = "station:x"
    role = "enroller"

    [[rule]]
    subject = "person:operator-007"
    scope = "station:y"
    role = "enroller"
"#;

/// The Registry a pair shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Backing {
    File,
    Sqlite,
    Postgres,
}

impl Backing {
    fn name(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Sqlite => "sqlite",
            Self::Postgres => "postgres",
        }
    }
}

/// How many pairs may use the PostgreSQL server at once. Each case keeps two gateways polling it, so
/// the cases of a run are let in three at a time and none is slowed by the rest.
static POSTGRES_PAIRS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);

/// A schema of a test's own on the PostgreSQL server `AI6_TEST_POSTGRES_URL` names, gone when this
/// is dropped although a gateway of the test may still be reading it.
pub(crate) struct OwnSchema {
    schema: coqui_db::testing::TestSchema,
    server: coqui_db::Location,
}

impl OwnSchema {
    /// `None` when no server is named.
    pub(crate) fn new() -> Option<Self> {
        let server = std::env::var("AI6_TEST_POSTGRES_URL")
            .ok()
            .filter(|url| !url.trim().is_empty())?;
        let made = coqui_db::Location::parse(&server).and_then(|location| {
            Ok(Self {
                schema: coqui_db::testing::TestSchema::create(&server)?,
                server: location,
            })
        });
        Some(made.unwrap_or_else(|error| panic!("AI6_TEST_POSTGRES_URL cannot be used: {error}")))
    }

    pub(crate) fn location(&self) -> String {
        self.schema.location().as_str().to_owned()
    }
}

impl Drop for OwnSchema {
    fn drop(&mut self) {
        // The relay reads several tables at once, in another order than the drop locks them:
        // PostgreSQL then ends one of the two as deadlocked, and it may be the drop.
        let drop = format!("DROP SCHEMA IF EXISTS {} CASCADE", self.schema.name());
        for _ in 0..20 {
            match coqui_db::testing::admin(&self.server, &drop) {
                Ok(()) => return,
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        eprintln!("the schema {} is still there", self.schema.name());
    }
}

/// What keeps a pair's Registry alive and drops it afterwards.
#[allow(dead_code)]
enum Keep {
    Directory(crate::controls::tests::CaseDir),
    Schema(OwnSchema),
}

/// One gateway process: its address, and the gateway itself.
pub(crate) struct Node {
    pub(crate) base: String,
    pub(crate) gateway: Gateway,
    server: tokio::task::JoinHandle<()>,
    /// The directory its roster is read from, which goes with it.
    _roster: Option<crate::controls::tests::CaseDir>,
}

impl Node {
    pub(crate) fn relay(&self) -> &Arc<Relay> {
        self.gateway.relay().expect("a gateway with a Registry")
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// Two gateways, each with a handle of its own on one Registry, as two processes would have.
pub(crate) struct Pair {
    pub(crate) backing: Backing,
    pub(crate) a: Node,
    pub(crate) b: Node,
    /// A third handle on the Registry, to look at what the gateways left.
    pub(crate) registry: Arc<dyn RegistryBackend>,
    /// May read the gateway's settings.
    pub(crate) operator: String,
    /// May not.
    pub(crate) viewer: String,
    /// What the pair runs by.
    pub(crate) limits: UnexLimits,
    _keep: Keep,
    _turn: Option<tokio::sync::SemaphorePermit<'static>>,
}

/// How long a case waits for something that is to happen before it gives up: no bound on how
/// fast it happens, so a busy machine never reaches it.
const GUARD: Duration = Duration::from_secs(60);

/// The settings the cases run by: the relay asks every 50 ms and says it is up every 100 ms. A
/// gateway is taken for gone after ten seconds, which one that is up does not reach on a busy
/// machine.
pub(crate) fn test_limits() -> UnexLimits {
    let mut limits = UnexLimits::default();
    limits.relay.poll = ai6::Seconds(Duration::from_millis(50));
    limits.relay.presence_every = ai6::Seconds(Duration::from_millis(100));
    limits.relay.presence_ttl = ai6::Seconds(Duration::from_secs(10));
    limits.relay.frames_flush = ai6::Seconds(Duration::from_millis(50));
    limits
}

fn key() -> RelayKey {
    key_of(7)
}

fn key_of(byte: u8) -> RelayKey {
    RelayKey::parse(&URL_SAFE_NO_PAD.encode([byte; 32])).unwrap()
}

async fn node(
    registry: Arc<dyn RegistryBackend>,
    limits: &UnexLimits,
    key: impl Into<Option<RelayKey>>,
) -> Node {
    let authorizer = access_from_text(
        ai6::bootstrap::format::Format::Toml,
        ROLES,
        ai6::Limit::UNBOUNDED,
    )
    .unwrap();
    // The roster the MCP servers are configured in, which a case keeps to its end.
    let directory = crate::controls::tests::CaseDir::new();
    std::fs::write(
        directory.path().join("loadouts.toml"),
        "[mcp.files]\ncommand = [\"mcp-files\"]\n",
    )
    .unwrap();
    let roster = Arc::new(ai6::FileProvider::new(directory.path()));
    let gateway = Gateway::with_registry(
        GatewayConfig::new(
            "https://localhost",
            crate::controls::tests::STATION_TOKEN,
            GatewayLimits {
                max_input_frames_per_second: 1_000,
                // A burst of a hundred frames is kept for a viewer that falls behind.
                scrollback_events: 256,
                max_frame_bytes: 64 * 1024,
                ..GatewayLimits::default()
            },
            Duration::from_secs(30),
            Duration::from_secs(30),
        )
        .unwrap()
        .unex_limits(limits.clone()),
        registry,
    )
    .access_providers(AccessProviders::new(
        Arc::new(People),
        Arc::new(People),
        Arc::new(authorizer),
    ))
    .roster(roster)
    .assistant_config(crate::AssistantConfig::default())
    .station_auth(
        crate::SharedStationToken::Allowed,
        crate::DEFAULT_REPLAY_ENTRIES,
    );
    let gateway = match key.into() {
        Some(key) => gateway.relay_key(key),
        None => gateway,
    };
    let mut node = serve_node(gateway).await;
    node._roster = Some(directory);
    node
}

async fn serve_node(gateway: Gateway) -> Node {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router = gateway.clone().router();
    let server = tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    Node {
        base,
        gateway,
        server,
        _roster: None,
    }
}

/// A pair over `backing` running by `limits`, or `None` when PostgreSQL is asked for and no
/// server is named.
pub(crate) async fn pair(backing: Backing, limits: UnexLimits) -> Option<Pair> {
    pair_keyed(backing, limits, 7).await
}

/// As [`pair`], with the second gateway holding the key made of `key_b`'s byte, which differs from
/// the first's when it is not 7.
pub(crate) async fn pair_keyed(backing: Backing, limits: UnexLimits, key_b: u8) -> Option<Pair> {
    let (open, keep): (Box<dyn Fn() -> Arc<dyn RegistryBackend>>, Keep) = match backing {
        Backing::File => {
            let directory = crate::controls::tests::CaseDir::new();
            let path = directory.path().to_path_buf();
            (
                Box::new(move || Arc::new(ai6::FileRegistry::open(&path))),
                Keep::Directory(directory),
            )
        }
        Backing::Sqlite => {
            let directory = crate::controls::tests::CaseDir::new();
            let location = format!("sqlite:{}", directory.path().join("registry.db").display());
            (
                Box::new(move || Arc::new(ai6::SqlRegistry::open(&location).unwrap())),
                Keep::Directory(directory),
            )
        }
        Backing::Postgres => {
            // A schema of its own, so what another case leaves, or is doing, is not counted.
            let schema = OwnSchema::new()?;
            let location = schema.location();
            (
                Box::new(move || Arc::new(ai6::SqlRegistry::open(&location).unwrap())),
                Keep::Schema(schema),
            )
        }
    };
    let turn = if backing == Backing::Postgres {
        POSTGRES_PAIRS.acquire().await.ok()
    } else {
        None
    };
    let registry = open();
    let a = node(open(), &limits, key()).await;
    let b = node(open(), &limits, key_of(key_b)).await;
    let operator = issue_access_token_record(
        registry.clone(),
        "operator-007".to_owned(),
        Duration::from_secs(600),
        TimeLimit::UNBOUNDED,
    )
    .await
    .ok()
    .unwrap()
    .token;
    let viewer = issue_access_token_record(
        registry.clone(),
        "viewer-007".to_owned(),
        Duration::from_secs(600),
        TimeLimit::UNBOUNDED,
    )
    .await
    .ok()
    .unwrap()
    .token;
    Some(Pair {
        backing,
        a,
        b,
        registry,
        operator,
        viewer,
        limits,
        _keep: keep,
        _turn: turn,
    })
}

/// A pair over each Registry this build can reach, and a line saying what was skipped.
pub(crate) async fn pairs(limits: UnexLimits) -> Vec<Pair> {
    let mut all = Vec::new();
    for backing in [Backing::File, Backing::Sqlite, Backing::Postgres] {
        match pair(backing, limits.clone()).await {
            Some(pair) => all.push(pair),
            None => eprintln!(
                "skipped the {} case of a two-gateway test: AI6_TEST_POSTGRES_URL is not set",
                backing.name()
            ),
        }
    }
    all
}

/// As [`pairs`], the second gateway of each holding the key made of `key_b`'s byte.
pub(crate) async fn pairs_keyed(limits: UnexLimits, key_b: u8) -> Vec<Pair> {
    let mut all = Vec::new();
    for backing in [Backing::File, Backing::Sqlite, Backing::Postgres] {
        if let Some(pair) = pair_keyed(backing, limits.clone(), key_b).await {
            all.push(pair);
        }
    }
    all
}

async fn gateways(node: &Node, token: &str) -> reqwest::Response {
    reqwest::Client::new()
        .get(format!("{}/v1/user/gateways", node.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
}

/// The key fingerprints the first gateway lists, once it lists both gateways (a gateway whose
/// presence is late is not listed for a moment, which is not what is looked at here).
async fn fingerprints(pair: &Pair) -> Vec<String> {
    let started = Instant::now();
    loop {
        let body: Value = gateways(&pair.a, &pair.operator)
            .await
            .json()
            .await
            .unwrap();
        let prints: Vec<String> = body["gateways"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["key_fingerprint"].as_str().map(str::to_owned))
            .collect();
        if prints.len() >= 2 || started.elapsed() > Duration::from_secs(30) {
            return prints;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn instances(node: &Node, token: &str) -> Vec<String> {
    let body: Value = gateways(node, token).await.json().await.unwrap();
    let mut found: Vec<String> = body["gateways"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["instance"].as_str().unwrap().to_owned())
        .collect();
    found.sort();
    found
}

fn note(text: &str) -> MailBody {
    MailBody::Probe {
        note: text.to_owned(),
    }
}

fn said(delivered: &crate::relay::Delivered) -> &str {
    match &delivered.body {
        MailBody::Probe { note, .. } | MailBody::Echo { note } => note,
        other => panic!("a case sent no {}", other.kind()),
    }
}

#[tokio::test]
async fn ha_relay_presence() {
    for pair in pairs(test_limits()).await {
        let started = Instant::now();
        let mut want = vec![
            pair.a.relay().instance().to_owned(),
            pair.b.relay().instance().to_owned(),
        ];
        want.sort();
        loop {
            let (seen_by_a, seen_by_b) = (
                instances(&pair.a, &pair.operator).await,
                instances(&pair.b, &pair.operator).await,
            );
            if seen_by_a == want && seen_by_b == want {
                break;
            }
            // A second on files and SQLite; a PostgreSQL server shared with the other cases (and
            // with other runs) is given up to fifteen.
            let allowed = if pair.backing == Backing::Postgres {
                Duration::from_secs(15)
            } else {
                Duration::from_secs(1)
            };
            assert!(
                started.elapsed() < allowed,
                "{}: A lists {seen_by_a:?}, B lists {seen_by_b:?}, wanted {want:?}",
                pair.backing.name()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let body: Value = gateways(&pair.a, &pair.operator)
            .await
            .json()
            .await
            .unwrap();
        let this: Vec<&Value> = body["gateways"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["this"] == true)
            .collect();
        assert_eq!(this.len(), 1, "one entry is the gateway that answered");
        assert_eq!(this[0]["instance"], pair.a.relay().instance());
        assert_eq!(this[0]["public_origin"], "https://localhost");
        // Whoever may not read the gateway's settings does not read who runs it.
        for node in [&pair.a, &pair.b] {
            let refused = gateways(node, &pair.viewer).await;
            assert_eq!(refused.status(), 403, "{}", pair.backing.name());
        }
        let nobody = reqwest::Client::new()
            .get(format!("{}/v1/user/gateways", pair.a.base))
            .send()
            .await
            .unwrap();
        assert_eq!(nobody.status(), 401);
    }
}

#[tokio::test]
async fn ha_relay_a_gateway_that_stops_saying_it_is_up_is_no_longer_listed() {
    let mut limits = test_limits();
    limits.relay.presence_ttl = ai6::Seconds(Duration::from_millis(1_500));
    for pair in pairs(limits).await {
        let gone = pair.b.relay().instance().to_owned();
        let kept = pair.a.relay().instance().to_owned();
        let started = Instant::now();
        while instances(&pair.a, &pair.operator).await.len() < 2 {
            assert!(started.elapsed() < GUARD, "B never listed");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // The second gateway ends: its poller stops with the last handle on its relay.
        let Pair {
            a,
            b,
            operator,
            backing,
            _keep,
            ..
        } = pair;
        drop(b);
        let pair = (a, operator, backing, _keep);
        let started = Instant::now();
        loop {
            let listed = instances(&pair.0, &pair.1).await;
            if listed == [kept.clone()] {
                break;
            }
            assert!(
                started.elapsed() < GUARD,
                "{}: still lists {listed:?}, which should not hold {gone}",
                pair.2.name()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

#[tokio::test]
async fn ha_relay_mail_wakes_the_other_gateway() {
    for pair in pairs(test_limits()).await {
        let poll = pair.limits.relay.poll.0;
        let name = pair.backing.name();
        // Two takers wait at B: of one piece of mail sent at A, exactly one gets it.
        // They look in turns of a third of a second, until one of them has it.
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let takers: Vec<_> = (0..2)
            .map(|_| {
                let relay = pair.b.relay().clone();
                let done = done.clone();
                tokio::spawn(async move {
                    let deadline = Instant::now() + Duration::from_secs(30);
                    loop {
                        let taken = relay
                            .take(
                                "station:worker",
                                MailBody::KINDS,
                                Duration::from_millis(300),
                            )
                            .await;
                        let found = matches!(taken, Ok(Some(_)));
                        if found
                            || done.load(std::sync::atomic::Ordering::SeqCst)
                            || Instant::now() > deadline
                        {
                            if found {
                                done.store(true, std::sync::atomic::Ordering::SeqCst);
                            }
                            return (taken, Instant::now());
                        }
                    }
                })
            })
            .collect();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let sent = Instant::now();
        pair.a
            .relay()
            .send("station:worker", &note("hello"))
            .await
            .unwrap();
        let mut got = Vec::new();
        for taker in takers {
            let (taken, at) = taker.await.unwrap();
            if let Some(delivered) = taken.unwrap() {
                got.push((delivered, at.duration_since(sent)));
            }
        }
        assert_eq!(got.len(), 1, "{name}: exactly one taker gets it");
        assert_eq!(said(&got[0].0), "hello");
        // Within four polls (and what a scheduler needs): the best of a few rounds, since a database
        // shared with other cases is sometimes slow for a moment, and that is not the relay's delay.
        // Four polls on files and SQLite; a PostgreSQL server that other cases (and other runs) hold
        // up for seconds at a time is given a few more.
        let slack = if pair.backing == Backing::Postgres {
            Duration::from_secs(3)
        } else {
            Duration::from_millis(150)
        };
        let mut best = got[0].1;
        let mut round = 0;
        let rounding = Instant::now();
        // Six rounds, and more while none came in time: on a busy machine every one of six may
        // wait for a processor.
        while round < 5 || (best > 4 * poll + slack && rounding.elapsed() < GUARD) {
            let taker = tokio::spawn({
                let b = pair.b.relay().clone();
                async move {
                    let taken = b
                        .take("station:latency", MailBody::KINDS, Duration::from_secs(20))
                        .await;
                    (taken, Instant::now())
                }
            });
            tokio::time::sleep(Duration::from_millis(100)).await;
            let sent = Instant::now();
            pair.a
                .relay()
                .send("station:latency", &note(&round.to_string()))
                .await
                .unwrap();
            let (taken, at) = taker.await.unwrap();
            assert!(taken.unwrap().is_some(), "{name}: round {round}");
            best = best.min(at.duration_since(sent));
            round += 1;
        }
        eprintln!(
            "{name}: the quickest of {} rounds took {best:?} (4 polls are {:?})",
            round + 1,
            4 * poll
        );
        assert!(
            best <= 4 * poll + slack,
            "{name}: the quickest was taken after {best:?}, more than 4 polls of {poll:?}"
        );
        assert_eq!(
            pair.registry
                .mail_take_next("station:worker", MailBody::KINDS)
                .unwrap(),
            None,
            "{name}: and it is gone from the Registry"
        );
    }
}

#[tokio::test]
async fn ha_relay_mail_keeps_its_order_and_each_piece_goes_to_one_taker() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        for number in 0..30 {
            pair.a
                .relay()
                .send("station:worker", &note(&format!("{number:02}")))
                .await
                .unwrap();
        }
        let taking: Vec<_> = [pair.a.relay().clone(), pair.b.relay().clone()]
            .into_iter()
            .map(|relay| {
                tokio::spawn(async move {
                    let mut got = Vec::new();
                    while let Some(delivered) = relay
                        .take(
                            "station:worker",
                            MailBody::KINDS,
                            Duration::from_millis(300),
                        )
                        .await
                        .unwrap()
                    {
                        got.push(said(&delivered).to_owned());
                    }
                    got
                })
            })
            .collect();
        let mut all = Vec::new();
        for taker in taking {
            let got = taker.await.unwrap();
            assert!(
                got.windows(2).all(|pair| pair[0] < pair[1]),
                "{name}: one taker sees the order sent: {got:?}"
            );
            all.extend(got);
        }
        all.sort();
        let wanted: Vec<String> = (0..30).map(|number| format!("{number:02}")).collect();
        assert_eq!(all, wanted, "{name}: every piece once between the two");
    }
}

#[tokio::test]
async fn ha_relay_an_answer_comes_back_and_the_whole_body_is_sealed_in_the_registry() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (pair.a.relay().clone(), pair.b.relay().clone());
        let answering = tokio::spawn({
            let b = b.clone();
            async move {
                let delivered = b
                    .take("handler", MailBody::KINDS, Duration::from_secs(20))
                    .await
                    .unwrap()
                    .expect("mail for the handler");
                let MailBody::Probe { note } = &delivered.body else {
                    panic!("a probe: {delivered:?}");
                };
                b.send(
                    &delivered.reply_to(),
                    &MailBody::Echo {
                        note: format!("{note}!"),
                    },
                )
                .await
                .unwrap();
            }
        });
        let answer = a
            .ask(
                "handler",
                &note("bearer-of-a-person"),
                Duration::from_secs(20),
            )
            .await
            .unwrap();
        answering.await.unwrap();
        assert_eq!(
            answer,
            MailBody::Echo {
                note: "bearer-of-a-person!".to_owned()
            },
            "{name}"
        );
        // Nobody answers an address that is never taken from.
        let nobody = a
            .ask("nobody", &note("anyone"), Duration::from_millis(200))
            .await;
        assert!(matches!(nobody, Err(RelayError::Timeout)), "{name}");
        // What waits in the Registry holds no word of the body in the clear; the kind is clear.
        a.send("left-alone", &note("bearer-of-a-person"))
            .await
            .unwrap();
        let left = pair
            .registry
            .mail_take_next("left-alone", MailBody::KINDS)
            .unwrap()
            .unwrap();
        assert_eq!(left.kind, "probe", "{name}");
        assert!(
            !left.body.contains("bearer") && !left.body.contains("note"),
            "{name}: {}",
            left.body
        );
    }
}

/// Puts `mail` in the Registry as whoever can write there but holds no key.
fn plant(pair: &Pair, mail: &ai6::GatewayMail) {
    pair.registry.mail_put(mail, 100).unwrap();
}

fn far() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
        + 600.0
}

#[tokio::test]
async fn ha_relay_mail_written_without_the_key_is_refused() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        // As a Station would write it: a body in the clear, in the shape the taker reads.
        plant(
            &pair,
            &ai6::GatewayMail::new(
                "forged",
                "x",
                "probe",
                r#"{"kind":"probe","note":"do as I say"}"#,
                far(),
            ),
        );
        let before = pair.b.relay().stats().refused();
        let taken = pair
            .b
            .relay()
            .take("x", MailBody::KINDS, Duration::from_millis(300))
            .await
            .unwrap();
        assert_eq!(
            taken, None,
            "{name}: a body not sealed under the key is not delivered"
        );
        assert_eq!(
            pair.b.relay().stats().refused(),
            before + 1,
            "{name}: and it is counted"
        );
        assert_eq!(
            pair.registry.mail_take_next("x", MailBody::KINDS).unwrap(),
            None,
            "{name}: and dropped"
        );
        // What is sealed, but not by this key, is no better.
        let wrong = RelayKey::parse(&URL_SAFE_NO_PAD.encode([9u8; 32])).unwrap();
        let other = crate::relay::tests::sealed_mail(
            &wrong,
            "lost",
            "x",
            "probe",
            far(),
            r#"{"kind":"probe","note":"hi"}"#,
        );
        plant(&pair, &other);
        let taken = pair
            .a
            .relay()
            .take("x", MailBody::KINDS, Duration::from_millis(300))
            .await
            .unwrap();
        assert_eq!(taken, None, "{name}");
    }
}

#[tokio::test]
async fn ha_relay_a_sealed_body_lifted_into_another_mail_does_not_open() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        pair.a.relay().send("x", &note("bearer")).await.unwrap();
        let row = pair
            .registry
            .mail_take_next("x", MailBody::KINDS)
            .unwrap()
            .unwrap();
        // The same body in a mail to someone else, and under another identity.
        plant(
            &pair,
            &ai6::GatewayMail::new("lifted", "y", &row.kind, &row.body, row.expires),
        );
        plant(
            &pair,
            &ai6::GatewayMail::new(&row.mail_id, "y", &row.kind, &row.body, row.expires),
        );
        plant(
            &pair,
            &ai6::GatewayMail::new("longer", "x", &row.kind, &row.body, row.expires + 1.0e6),
        );
        for to in ["y", "x"] {
            let taken = pair
                .b
                .relay()
                .take(to, MailBody::KINDS, Duration::from_millis(300))
                .await
                .unwrap();
            assert_eq!(taken, None, "{name}: lifted to {to}");
        }
        // Put back as it was, it is the mail it was.
        plant(&pair, &row);
        let taken = pair
            .b
            .relay()
            .take("x", MailBody::KINDS, Duration::from_secs(15))
            .await
            .unwrap();
        assert_eq!(
            taken.map(|delivered| said(&delivered).to_owned()),
            Some("bearer".to_owned()),
            "{name}"
        );
    }
}

#[tokio::test]
async fn ha_relay_a_mail_put_back_after_it_was_taken_is_refused() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        pair.a.relay().send("x", &note("once")).await.unwrap();
        let row = pair
            .registry
            .mail_take_next("x", MailBody::KINDS)
            .unwrap()
            .unwrap();
        plant(&pair, &row);
        let first = pair
            .b
            .relay()
            .take("x", MailBody::KINDS, Duration::from_secs(15))
            .await
            .unwrap();
        assert!(first.is_some(), "{name}: the mail itself is delivered");
        // Put back once more, and taken at either gateway.
        plant(&pair, &row);
        let again = pair
            .a
            .relay()
            .take("x", MailBody::KINDS, Duration::from_millis(300))
            .await
            .unwrap();
        assert_eq!(again, None, "{name}: delivered before");
        plant(&pair, &row);
        let again = pair
            .b
            .relay()
            .take("x", MailBody::KINDS, Duration::from_millis(300))
            .await
            .unwrap();
        assert_eq!(again, None, "{name}");
        assert_eq!(
            pair.registry.mail_take_next("x", MailBody::KINDS).unwrap(),
            None,
            "{name}"
        );
    }
}

#[tokio::test]
async fn ha_relay_mail_of_a_kind_this_gateway_does_not_know_stays_in_the_post() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        plant(
            &pair,
            &ai6::GatewayMail::new("future", "x", "later_kind", "opaque", far()),
        );
        let taken = pair
            .b
            .relay()
            .take("x", MailBody::KINDS, Duration::from_millis(300))
            .await
            .unwrap();
        assert_eq!(taken, None, "{name}");
        let left = pair.registry.mail_take_next("x", &["later_kind"]).unwrap();
        assert_eq!(
            left.map(|mail| mail.mail_id),
            Some("future".to_owned()),
            "{name}: still there"
        );
    }
}

#[tokio::test]
async fn ha_relay_frames_reach_a_watcher() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (pair.a.relay().clone(), pair.b.relay().clone());
        // Some frames are kept before anyone watches.
        for seq in 1..=3u64 {
            a.publish("run:one", seq, vec![seq as u8; 8]);
        }
        let mut watch = b.watch("run:one");
        for seq in 4..=9u64 {
            a.publish("run:one", seq, vec![seq as u8; 8]);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut seen = Vec::new();
        while seen.len() < 9 {
            let frame = tokio::time::timeout(Duration::from_secs(20), watch.next())
                .await
                .unwrap_or_else(|_| panic!("{name}: the frames stopped at {seen:?}"))
                .unwrap();
            assert_eq!(frame.stream, "run:one");
            assert_eq!(frame.frame, vec![frame.seq as u8; 8]);
            seen.push(frame.seq);
        }
        assert_eq!(
            seen,
            (1..=9).collect::<Vec<u64>>(),
            "{name}: in sequence order"
        );
        // A stream nobody asked for is not written.
        a.publish("run:other", 1, vec![1]);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            pair.registry
                .frames_since(&["run:other"], 0, 100)
                .unwrap()
                .is_empty(),
            "{name}"
        );
        // Ending the watch ends what is written.
        drop(watch);
        // The publisher learns it from the Registry, which takes a poll or two.
        let started = Instant::now();
        while a.watchers_of("run:one") > 0 {
            assert!(started.elapsed() < GUARD, "{name}: the watch never ended");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        a.publish("run:one", 10, vec![10; 8]);
        tokio::time::sleep(Duration::from_millis(400)).await;
        let held = pair.registry.frames_since(&["run:one"], 0, 100).unwrap();
        assert!(
            held.iter().all(|row| row.seq <= 9),
            "{name}: nothing after the watch ended: {:?}",
            held.iter().map(|row| row.seq).collect::<Vec<_>>()
        );
    }
}

#[tokio::test]
async fn ha_relay_alone_writes_no_frames() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        // The pair's second gateway is not watching, so no gateway has a reason to write.
        let relay = pair.a.relay();
        for seq in 1..=100u64 {
            relay.publish("run:alone", seq, vec![0u8; 64]);
        }
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(
            pair.registry
                .frames_since(&["run:alone"], 0, 1_000)
                .unwrap()
                .len(),
            0,
            "{name}: 100 frames published, 0 rows written"
        );
    }
}

#[tokio::test]
async fn ha_relay_what_the_registry_is_asked_does_not_follow_the_traffic() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let relay = pair.a.relay();
        tokio::time::sleep(Duration::from_millis(200)).await;
        // What is asked per second, over however long the window really lasted.
        let measure = |reads: u64, writes: u64, since: Instant, sends: u64| {
            let seconds = since.elapsed().as_secs_f64();
            (
                (relay.stats().reads() - reads) as f64 / seconds,
                (relay.stats().writes() - writes - sends) as f64 / seconds,
            )
        };
        let (reads, writes, started) = (
            relay.stats().reads(),
            relay.stats().writes(),
            Instant::now(),
        );
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        let idle = measure(reads, writes, started, 0);
        // A burst of mail for an addressee nobody takes for, and frames nobody watches.
        let (reads, writes, started) = (
            relay.stats().reads(),
            relay.stats().writes(),
            Instant::now(),
        );
        let busy = tokio::spawn({
            let relay = relay.clone();
            async move {
                for number in 0..150 {
                    relay.send("far", &note(&number.to_string())).await.ok();
                }
                for seq in 1..=500u64 {
                    relay.publish("run:busy", seq, vec![0u8; 32]);
                }
            }
        });
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        busy.await.unwrap();
        let traffic = measure(reads, writes, started, 150);
        // At poll 50 ms and presence every 100 ms a second holds 20 mail reads, 10 presence writes
        // and 10 presence reads; the burst adds its own sends, and reads for the watches while it
        // publishes.
        for (what, (reads, writes)) in [("idle", idle), ("busy", traffic)] {
            assert!(
                (0.0..=70.0).contains(&reads),
                "{name} {what}: {reads:.1} reads a second"
            );
            assert!(writes <= 15.0, "{name} {what}: {writes:.1} writes a second");
        }
        // However the traffic goes, what is asked a second stays within what the settings allow: the
        // mail read, the presence read and write, and the watch read while frames are offered.
        let allowed = 1.0 / 0.05 + 2.0 / 0.1 + 1.0 / 0.05;
        assert!(
            traffic.0 <= allowed * 1.5,
            "{name}: {:.1} reads a second busy, {:.1} idle, {allowed} allowed",
            traffic.0,
            idle.0
        );
    }
}

#[tokio::test]
async fn ha_relay_a_mirror_follows_a_family_and_sees_a_removal_at_the_resync() {
    let mut limits = test_limits();
    limits.relay.resync = ai6::Seconds(Duration::from_millis(400));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let mirror = pair.b.relay().mirror::<Presence>("elsewhere", None);
        let document = |note: &str| Presence {
            instance: note.to_owned(),
            started_at: 1.0,
            seen: 2.0,
            public_origin: "https://x".to_owned(),
            key_fingerprint: None,
        };
        let put = |key: &str, doc: &Presence| {
            let text = serde_json::to_string(doc).unwrap();
            pair.registry
                .factor_update("elsewhere", key, &mut |_| {
                    Ok(ai6::directorates::registry::factors::FactorChange::Put(
                        text.clone(),
                    ))
                })
                .unwrap();
        };
        put("one", &document("first"));
        let started = Instant::now();
        while mirror.get("one").is_none() {
            assert!(started.elapsed() < GUARD, "{name}: never saw it");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        put("one", &document("second"));
        while mirror.get("one").map(|doc| doc.instance) != Some("second".to_owned()) {
            assert!(started.elapsed() < GUARD, "{name}: never saw the change");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        pair.registry
            .factor_update("elsewhere", "one", &mut |_| {
                Ok(ai6::directorates::registry::factors::FactorChange::Remove)
            })
            .unwrap();
        while mirror.get("one").is_some() {
            assert!(started.elapsed() < GUARD, "{name}: never saw the removal");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(mirror.ready());
    }
}

#[tokio::test]
async fn ha_relay_mail_past_the_waiting_limit_is_refused() {
    let mut limits = test_limits();
    limits.relay.mail_per_addressee = 3;
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        for number in 0..3 {
            pair.a
                .relay()
                .send("full", &note(&number.to_string()))
                .await
                .unwrap();
        }
        let refused = pair.b.relay().send("full", &note("one more")).await;
        assert!(
            matches!(refused, Err(RelayError::Full)),
            "{name}: {refused:?}"
        );
        pair.b.relay().send("another", &note("fits")).await.unwrap();
    }
}

#[test]
fn ha_relay_a_limit_that_leaves_nothing_to_pass_is_refused_and_a_longer_mail_ttl_is_reported() {
    let findings = |limits: &UnexLimits| -> Vec<String> {
        ai6::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_unex_limits(limits)
            .unwrap()
            .into_iter()
            .map(|f| f.line())
            .collect()
    };
    let mut limits = UnexLimits::default();
    assert_eq!(limits.validate(), Ok(()));
    assert_eq!(findings(&limits), Vec::<String>::new());
    limits.relay.mail_page = 0;
    assert_eq!(
        limits.validate(),
        Err("relay.mail_page: at least 1".to_owned())
    );
    limits.relay.mail_page = 1;
    limits.relay.poll = ai6::Seconds(Duration::ZERO);
    assert_eq!(limits.validate(), Err("relay.poll: more than 0".to_owned()));
    limits.relay.poll = ai6::Seconds(Duration::from_millis(50));
    limits.relay.frames_bytes = 0;
    assert_eq!(
        limits.validate(),
        Err("relay.frames_bytes: at least 1".to_owned())
    );
    // Pacing the relay reports nothing; keeping sealed mail in the database longer is reported.
    let mut paced = UnexLimits::default();
    paced.relay.poll = ai6::Seconds(Duration::from_secs(5));
    paced.relay.mail_page = 4;
    assert_eq!(findings(&paced), Vec::<String>::new());
    paced.relay.mail_ttl = ai6::Seconds(Duration::from_secs(3_600));
    let found = findings(&paced);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("relay.mail_ttl"), "{found:?}");
}

#[tokio::test]
async fn ha_relay_an_idle_gateway_at_the_defaults_reads_about_four_times_a_second_and_writes_rarely()
 {
    for pair in pairs(UnexLimits::default()).await {
        let name = pair.backing.name();
        let relay = pair.a.relay();
        tokio::time::sleep(Duration::from_millis(400)).await;
        let (reads, writes) = (relay.stats().reads(), relay.stats().writes());
        let window = Duration::from_secs(6);
        tokio::time::sleep(window).await;
        let (reads, writes) = (
            relay.stats().reads() - reads,
            relay.stats().writes() - writes,
        );
        eprintln!(
            "{name}: an idle gateway read {reads} times and wrote {writes} times in {window:?}"
        );
        assert!(
            (8..=40).contains(&reads),
            "{name}: {reads} reads in {window:?}"
        );
        assert!(writes <= 3, "{name}: {writes} writes in {window:?}");
    }
}

#[tokio::test]
async fn ha_relay_a_forged_or_lifted_frame_is_dropped_and_the_real_one_is_not_hidden() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (pair.a.relay().clone(), pair.b.relay().clone());
        // Written ahead of the publisher by whoever has the Registry but not the key.
        pair.registry
            .frames_append(
                "run:forged",
                &[(1, b"forged one".to_vec()), (2, b"forged two".to_vec())],
                100,
                1 << 20,
            )
            .unwrap();
        let before = b.stats().refused();
        let mut watch = b.watch("run:forged");
        for seq in 1..=3u64 {
            a.publish("run:forged", seq, format!("real {seq}").into_bytes());
        }
        let mut seen = Vec::new();
        while seen.len() < 3 {
            let frame = tokio::time::timeout(Duration::from_secs(20), watch.next())
                .await
                .unwrap_or_else(|_| panic!("{name}: stopped at {seen:?}"))
                .unwrap();
            assert!(
                frame.frame.starts_with(b"real"),
                "{name}: a forged frame was delivered: {:?}",
                String::from_utf8_lossy(&frame.frame)
            );
            seen.push((frame.seq, frame.frame));
        }
        seen.sort();
        assert_eq!(
            seen,
            (1..=3u64)
                .map(|seq| (seq, format!("real {seq}").into_bytes()))
                .collect::<Vec<_>>(),
            "{name}: the real frames, not the forged ones in their places"
        );
        // One more forged row, after the real frames, is read by the watcher and counted.
        pair.registry
            .frames_append("run:forged", &[(77, b"forged late".to_vec())], 100, 1 << 20)
            .unwrap();
        let started = Instant::now();
        while b.stats().refused() <= before {
            assert!(
                started.elapsed() < GUARD,
                "{name}: the forgery is not counted"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // A real frame copied under another stream or sequence number does not open there.
        let real = pair.registry.frames_since(&["run:forged"], 0, 100).unwrap();
        let mut elsewhere = b.watch("run:lifted");
        let refused = b.stats().refused();
        for (stream, seq) in [("run:lifted", 1u64), ("run:forged", 9)] {
            pair.registry
                .frames_append(stream, &[(seq, real[0].frame.clone())], 100, 1 << 20)
                .unwrap();
        }
        a.publish("run:lifted", 1, b"mine".to_vec());
        // The publisher's own write replaces the lifted one, which was dropped before.
        let frame = tokio::time::timeout(Duration::from_secs(20), elsewhere.next())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(frame.frame, b"mine".to_vec(), "{name}");
        let started = Instant::now();
        while b.stats().refused() <= refused {
            assert!(
                started.elapsed() < GUARD,
                "{name}: the lifted frames are not counted"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let next = tokio::time::timeout(Duration::from_millis(400), watch.next()).await;
        assert!(
            next.is_err(),
            "{name}: the lifted frame at seq 9 is not delivered"
        );
    }
}

#[tokio::test]
async fn ha_relay_a_second_watch_of_a_stream_is_given_what_is_kept() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (pair.a.relay().clone(), pair.b.relay().clone());
        for seq in 1..=3u64 {
            a.publish("run:two", seq, vec![seq as u8]);
        }
        let mut first = b.watch("run:two");
        for _ in 0..3 {
            tokio::time::timeout(Duration::from_secs(20), first.next())
                .await
                .unwrap_or_else(|_| panic!("{name}: the first guard stopped"))
                .unwrap();
        }
        let mut second = b.watch("run:two");
        let mut given = Vec::new();
        while given.len() < 3 {
            let frame = tokio::time::timeout(Duration::from_secs(20), second.next())
                .await
                .unwrap_or_else(|_| panic!("{name}: the second guard stopped at {given:?}"))
                .unwrap();
            given.push(frame.seq);
        }
        assert_eq!(
            given,
            [1, 2, 3],
            "{name}: the second guard is given what is kept"
        );
        let again = tokio::time::timeout(Duration::from_millis(400), first.next()).await;
        assert!(
            again.is_err(),
            "{name}: and the first is not given it again"
        );
        a.publish("run:two", 4, vec![4]);
        for guard in [&mut first, &mut second] {
            let frame = tokio::time::timeout(Duration::from_secs(20), guard.next())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(frame.seq, 4, "{name}: both are given what is new");
        }
    }
}

#[tokio::test]
async fn ha_relay_watching_many_streams_costs_one_read_of_frames_per_poll() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (pair.a.relay().clone(), pair.b.relay().clone());
        let window = Duration::from_millis(1_000);
        let polls = (window.as_secs_f64() / pair.limits.relay.poll.0.as_secs_f64()) as u64;
        let mut guards = Vec::new();
        for number in 0..8 {
            let stream = format!("run:many{number}");
            a.publish(&stream, 1, vec![number as u8]);
            guards.push(b.watch(&stream));
        }
        for guard in &mut guards {
            tokio::time::timeout(Duration::from_secs(20), guard.next())
                .await
                .unwrap_or_else(|_| panic!("{name}: a stream was never given its frame"))
                .unwrap();
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        let before = b.stats().frames_reads();
        tokio::time::sleep(window).await;
        let spent = b.stats().frames_reads() - before;
        assert!(
            (0..=polls + polls / 2).contains(&spent),
            "{name}: {spent} reads of frames in {window:?} for 8 streams, {polls} polls"
        );
    }
}

#[tokio::test]
async fn ha_relay_frames_nothing_wrote_to_are_swept_and_the_offer_of_an_idle_stream_is_forgotten() {
    let mut limits = test_limits();
    limits.relay.watch_ttl = ai6::Seconds(Duration::from_secs(2));
    limits.relay.resync = ai6::Seconds(Duration::from_millis(300));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let (a, b) = (pair.a.relay().clone(), pair.b.relay().clone());
        a.publish("run:idle", 1, vec![1]);
        let mut guard = b.watch("run:idle");
        tokio::time::timeout(Duration::from_secs(20), guard.next())
            .await
            .unwrap_or_else(|_| panic!("{name}: no frame"))
            .unwrap();
        assert!(
            !pair
                .registry
                .frames_since(&["run:idle"], 0, 10)
                .unwrap()
                .is_empty()
        );
        assert_eq!(a.offered_streams(), 1, "{name}");
        drop(guard);
        // Four watch lifetimes past the last write, with nobody watching.
        let started = Instant::now();
        loop {
            let rows = pair.registry.frames_since(&["run:idle"], 0, 10).unwrap();
            if rows.is_empty() && a.offered_streams() == 0 {
                break;
            }
            assert!(
                started.elapsed() < GUARD,
                "{name}: {} rows left, {} offered",
                rows.len(),
                a.offered_streams()
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

#[tokio::test]
async fn ha_relay_gateways_that_hold_the_same_key_agree_on_it_and_the_registry_holds_no_plain_check()
 {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let started = Instant::now();
        loop {
            let (a, b) = (
                pair.a.relay().check_key().is_ok(),
                pair.b.relay().check_key().is_ok(),
            );
            if a && b {
                break;
            }
            assert!(started.elapsed() < GUARD, "{name}: not checked");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(pair.a.relay().key_fault(), None, "{name}");
        assert_eq!(pair.b.relay().key_fault(), None, "{name}");
        while instances(&pair.a, &pair.operator).await.len() < 2 {
            assert!(started.elapsed() < GUARD, "{name}: B never listed");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let held = pair
            .registry
            .factor_get("gateway-relay", "key-check")
            .unwrap()
            .expect("the check document is written once");
        assert!(!held.contains("share one relay key"), "{name}: {held}");
        // The same fingerprint at both, in what the route lists.
        let prints = fingerprints(&pair).await;
        assert_eq!(prints.len(), 2, "{name}: {prints:?}");
        assert_eq!(prints[0], prints[1], "{name}");
        assert_eq!(prints[0], key().fingerprint(), "{name}");
        assert!(
            !prints[0].contains(&URL_SAFE_NO_PAD.encode([7u8; 32])),
            "{name}"
        );
    }
}

#[tokio::test]
async fn ha_relay_a_gateway_with_another_key_is_reported_and_relays_nothing() {
    for pair in pairs_keyed(test_limits(), 9).await {
        let name = pair.backing.name();
        let (a, b) = (pair.a.relay().clone(), pair.b.relay().clone());
        // Whichever gateway looked first set the check document; the other one's key is wrong.
        let started = Instant::now();
        while a.check_key().is_ok() && b.check_key().is_ok()
            || (a.key_fault().is_none() && b.key_fault().is_none())
        {
            assert!(started.elapsed() < GUARD, "{name}: no mismatch seen");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let (good, bad) = if a.key_fault().is_some() {
            (&b, &a)
        } else {
            (&a, &b)
        };
        assert_eq!(good.key_fault(), None, "{name}: exactly one is at fault");
        let fault = bad.key_fault().expect("the odd one out reports it");
        assert!(
            fault.contains("relay key") && !fault.contains(&URL_SAFE_NO_PAD.encode([7u8; 32])),
            "{name}: {fault}"
        );
        // It refuses to relay, both ways.
        assert!(
            matches!(
                bad.send("x", &note("hi")).await,
                Err(RelayError::KeyMismatch(_))
            ),
            "{name}"
        );
        assert!(
            matches!(
                bad.take("x", MailBody::KINDS, Duration::from_millis(50))
                    .await,
                Err(RelayError::KeyMismatch(_))
            ),
            "{name}"
        );
        good.send("x", &note("hello")).await.unwrap();
        let row = pair.registry.mail_take_next("x", MailBody::KINDS).unwrap();
        assert!(row.is_some(), "{name}: the good gateway still relays");
        // And frames: what the odd one publishes is never written, what the good one writes it does not read.
        let mut watch_bad = bad.watch("run:mismatch");
        good.publish("run:mismatch", 1, b"frame".to_vec());
        let nothing = tokio::time::timeout(Duration::from_millis(500), watch_bad.next()).await;
        assert!(nothing.is_err(), "{name}: the odd one is given no frame");
        drop(watch_bad);
        bad.publish("run:bad", 1, b"x".to_vec());
        let mut watch_good = good.watch("run:bad");
        let nothing = tokio::time::timeout(Duration::from_millis(500), watch_good.next()).await;
        assert!(nothing.is_err(), "{name}");
        assert!(
            pair.registry
                .frames_since(&["run:bad"], 0, 10)
                .unwrap()
                .is_empty(),
            "{name}"
        );
        // The route says the two keys differ.
        while instances(&pair.a, &pair.operator).await.len() < 2 {
            assert!(started.elapsed() < GUARD, "{name}: the other never listed");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut prints = fingerprints(&pair).await;
        prints.sort_unstable();
        prints.dedup();
        assert_eq!(prints.len(), 2, "{name}: {prints:?}");
    }
}

#[tokio::test]
async fn ha_relay_a_watcher_that_comes_late_is_given_the_frames_of_a_stream_gone_quiet() {
    let mut limits = test_limits();
    limits.relay.watch_ttl = ai6::Seconds(Duration::from_secs(1));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let (a, b) = (pair.a.relay().clone(), pair.b.relay().clone());
        for seq in 1..=3u64 {
            a.publish("run:quiet", seq, vec![seq as u8]);
        }
        // Past the time a gateway looks for watchers at the pace of the traffic, and before what it
        // holds of an idle stream is let go.
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        let mut watch = b.watch("run:quiet");
        let mut given = Vec::new();
        while given.len() < 3 {
            let frame = tokio::time::timeout(Duration::from_secs(20), watch.next())
                .await
                .unwrap_or_else(|_| panic!("{name}: stopped at {given:?}"))
                .unwrap();
            given.push(frame.seq);
        }
        assert_eq!(given, [1, 2, 3], "{name}");
    }
}

// Station inputs and controls: asked where the person is, taken where the Station is.

use ai6_diptel::{TerminalData, TerminalDirection, terminal_frames};

use crate::{AttachGrant, AttachMode, Attachment};

/// The Run of Operation G, Mission `mission-g` the cases register at a gateway.
fn grant_of(run: &str) -> AttachGrant {
    AttachGrant {
        operation_id: ai6_diptel::OperationId::new("G").unwrap(),
        mission_id: ai6_diptel::MissionId::new("mission-g").unwrap(),
        run_id: ai6_diptel::RunId::new(run).unwrap(),
        mode: AttachMode::Write,
    }
}

/// Registers `run` over HTTP at `node`, as a Station holding the shared token does, naming
/// `station` when it has one.
async fn register_run(node: &Node, run: &str, station: Option<&str>) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{}/v1/station/runs", node.base))
        .bearer_auth(crate::controls::tests::STATION_TOKEN)
        .json(&serde_json::json!({
            "operation_id": "G",
            "mission_id": "mission-g",
            "run_id": run,
            "station": station,
        }))
        .send()
        .await
        .unwrap()
}

/// A person attached to `run` at `node` with the write lease.
async fn writer_at(node: &Node, run: &str) -> Attachment {
    let gateway = &node.gateway;
    let token = gateway
        .issue_attach_token(crate::controls::tests::STATION_TOKEN, grant_of(run))
        .await
        .unwrap();
    let ticket = gateway.exchange_attach_token(&token).await.unwrap();
    gateway
        .attach(&ai6_diptel::RunId::new(run).unwrap(), &ticket, 0)
        .await
        .unwrap()
}

/// What the person's `sequence`th keystroke makes.
fn keystroke(run: &str, sequence: u64) -> Vec<u8> {
    let typed = TerminalData::new(
        ai6_diptel::RunId::new(run).unwrap(),
        sequence,
        TerminalDirection::Input,
        vec![sequence as u8],
    )
    .unwrap();
    terminal_frames(&typed).unwrap().1
}

/// The input a Station asks `node` for: the Run it is for and the frame, or nothing within
/// `wait_ms`.
async fn next_input(node: &Node, station: Option<&str>, wait_ms: u64) -> Option<(String, Vec<u8>)> {
    let named = station.map_or_else(String::new, |station| format!("&station={station}"));
    let response = reqwest::Client::new()
        .get(format!(
            "{}/v1/station/inputs/next?wait_ms={wait_ms}{named}",
            node.base
        ))
        .bearer_auth(crate::controls::tests::STATION_TOKEN)
        .send()
        .await
        .unwrap();
    if response.status() == 204 {
        return None;
    }
    assert_eq!(response.status(), 200);
    let run = response.headers()["x-ai6-run-id"]
        .to_str()
        .unwrap()
        .to_owned();
    Some((run, response.bytes().await.unwrap().to_vec()))
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_input_typed_at_a_reaches_the_station_polling_at_b_once_and_in_order() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        known_station(&pair, "x");
        known_station(&pair, "y");
        assert_eq!(register_run(a, "run-x", Some("x")).await.status(), 201);
        assert_eq!(register_run(a, "run-y", Some("y")).await.status(), 201);
        let (writer_x, writer_y) = (writer_at(a, "run-x").await, writer_at(a, "run-y").await);
        // Y's is typed first, so it would be taken first by a Station that took whatever came.
        let for_y = keystroke("run-y", 1);
        a.gateway
            .submit_input(
                &ai6_diptel::RunId::new("run-y").unwrap(),
                &writer_y.connection_id,
                for_y.clone(),
            )
            .await
            .unwrap();
        let typed: Vec<Vec<u8>> = (1..=50)
            .map(|sequence| keystroke("run-x", sequence))
            .collect();
        for frame in &typed {
            a.gateway
                .submit_input(
                    &ai6_diptel::RunId::new("run-x").unwrap(),
                    &writer_x.connection_id,
                    frame.clone(),
                )
                .await
                .unwrap();
        }
        // X polls at the other gateway and is given its own Run's keystrokes, in order.
        let mut taken = Vec::new();
        let started = Instant::now();
        while taken.len() < typed.len() {
            assert!(
                started.elapsed() < GUARD,
                "{name}: X was given {} of {}",
                taken.len(),
                typed.len()
            );
            if let Some((run, frame)) = next_input(b, Some("x"), 500).await {
                assert_eq!(run, "run-x", "{name}: X is given no other Station's Run");
                taken.push(frame);
            }
        }
        assert_eq!(taken, typed, "{name}: all fifty, in the order typed");
        // Once: nothing is left for X at either gateway, and a caller that names no Station is
        // given nothing either.
        for node in [a, b] {
            assert!(next_input(node, Some("x"), 200).await.is_none(), "{name}");
            assert!(next_input(node, None, 100).await.is_none(), "{name}");
        }
        // Y's is Y's, and was waiting all along.
        let (run, frame) = next_input(b, Some("y"), 2_000).await.expect(name);
        assert_eq!((run.as_str(), frame), ("run-y", for_y), "{name}");
        assert!(next_input(a, Some("y"), 100).await.is_none(), "{name}");
        let left: Vec<_> = pair.registry.mail_since(0, 100).unwrap();
        assert!(
            left.iter()
                .all(|head| !head.addressee.starts_with("station:")),
            "{name}: input still waiting: {left:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_input_for_a_run_no_station_holds_is_refused_and_leaves_nothing_in_the_post() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        assert_eq!(register_run(&pair.a, "run-u", None).await.status(), 201);
        let writer = writer_at(&pair.a, "run-u").await;
        let refused = pair
            .a
            .gateway
            .submit_input(
                &ai6_diptel::RunId::new("run-u").unwrap(),
                &writer.connection_id,
                keystroke("run-u", 1),
            )
            .await
            .unwrap_err();
        assert_eq!(refused, crate::GatewayError::NoStation, "{name}");
        assert_eq!(
            crate::ApiError::from(refused).status,
            409,
            "{name}: a conflict the viewer is told of"
        );
        assert!(
            pair.registry.mail_since(0, 10).unwrap().is_empty(),
            "{name}: nothing was mailed"
        );
        assert!(
            next_input(&pair.b, Some("z"), 200).await.is_none(),
            "{name}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_input_for_a_station_that_is_away_is_refused_until_it_is_there() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        assert_eq!(
            register_run(&pair.a, "run-w", Some("away")).await.status(),
            201
        );
        let writer = writer_at(&pair.a, "run-w").await;
        let run = ai6_diptel::RunId::new("run-w").unwrap();
        let away = pair
            .a
            .gateway
            .submit_input(&run, &writer.connection_id, keystroke("run-w", 1))
            .await
            .unwrap_err();
        assert_eq!(away, crate::GatewayError::StationAway, "{name}");
        assert_eq!(crate::ApiError::from(away).status, 503, "{name}");
        assert_eq!(away.to_string(), "Station away");
        assert!(
            pair.registry.mail_since(0, 10).unwrap().is_empty(),
            "{name}"
        );
        // A link up at a gateway that is not up does not make it there.
        let note = |gateway: &str| {
            serde_json::json!({"gateway": gateway, "link": "l-1", "since": 1.0}).to_string()
        };
        pair.registry
            .factor_update("station-link-up", "away", &mut |_| {
                Ok(ai6::directorates::registry::factors::FactorChange::Put(
                    note("a-gateway-that-is-gone"),
                ))
            })
            .unwrap();
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        let still = pair
            .a
            .gateway
            .submit_input(&run, &writer.connection_id, keystroke("run-w", 2))
            .await
            .unwrap_err();
        assert_eq!(still, crate::GatewayError::StationAway, "{name}");
        // One up at a gateway that is up does, as seen from the other gateway.
        let live = pair.b.relay().instance().to_owned();
        pair.registry
            .factor_update("station-link-up", "away", &mut |_| {
                Ok(ai6::directorates::registry::factors::FactorChange::Put(
                    note(&live),
                ))
            })
            .unwrap();
        let started = Instant::now();
        let mut next = 3;
        loop {
            next += 1;
            let sent = pair
                .a
                .gateway
                .submit_input(&run, &writer.connection_id, keystroke("run-w", next))
                .await;
            if sent.is_ok() {
                break;
            }
            assert!(started.elapsed() < GUARD, "{name}: {sent:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        // And so does a check-in, for a Station that has none of the first.
        assert_eq!(
            register_run(&pair.a, "run-c", Some("checked"))
                .await
                .status(),
            201
        );
        let writer = writer_at(&pair.a, "run-c").await;
        let run = ai6_diptel::RunId::new("run-c").unwrap();
        assert_eq!(
            pair.a
                .gateway
                .submit_input(&run, &writer.connection_id, keystroke("run-c", 1))
                .await
                .unwrap_err(),
            crate::GatewayError::StationAway,
            "{name}"
        );
        known_station(&pair, "checked");
        let started = Instant::now();
        let mut next = 1;
        loop {
            next += 1;
            let sent = pair
                .a
                .gateway
                .submit_input(&run, &writer.connection_id, keystroke("run-c", next))
                .await;
            if sent.is_ok() {
                break;
            }
            assert!(started.elapsed() < GUARD, "{name}: {sent:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_mail_that_waited_past_its_expiry_is_counted_when_it_is_dropped() {
    let mut limits = test_limits();
    limits.relay.mail_ttl = ai6::Seconds(Duration::from_millis(300));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let (a, b) = (pair.a.relay().clone(), pair.b.relay().clone());
        a.send("z", &note("late")).await.unwrap();
        tokio::time::sleep(Duration::from_millis(600)).await;
        let before = b.stats().expired();
        let taken = b
            .take("z", MailBody::KINDS, Duration::from_millis(200))
            .await
            .unwrap();
        assert!(taken.is_none(), "{name}: expired mail is not delivered");
        assert_eq!(b.stats().expired(), before + 1, "{name}");
    }
}
/// Asks the gateway at `node` to drop Station `x`'s queue, which names `x` without a Mission.
async fn ask_drop(pair: &Pair, node: &Node, key: &str) -> serde_json::Value {
    let response = reqwest::Client::new()
        .post(format!(
            "{}/v1/user/operations/G/missions/mission-g/actions",
            node.base
        ))
        .bearer_auth(&pair.operator)
        .json(&serde_json::json!({"action": "drop", "station": "x", "idempotency_key": key}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 202, "{}", pair.backing.name());
    response.json().await.unwrap()
}

async fn status_at(pair: &Pair, node: &Node, id: &str) -> String {
    let response = reqwest::Client::new()
        .get(format!(
            "{}/v1/user/operations/G/missions/mission-g/actions/{id}",
            node.base
        ))
        .bearer_auth(&pair.operator)
        .send()
        .await
        .unwrap();
    if response.status() != 200 {
        return format!("http {}", response.status());
    }
    response.json::<Value>().await.unwrap()["status"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn known_station(pair: &Pair, station: &str) {
    pair.registry
        .check_in(
            station,
            serde_json::from_value(serde_json::json!({ "operations": [] })).unwrap(),
        )
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_a_control_asked_at_a_is_taken_by_the_station_at_b_and_reads_applied_at_a() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        known_station(&pair, "x");
        let asked = ask_drop(&pair, &pair.a, "k-1").await;
        let id = asked["control_id"].as_str().unwrap().to_owned();
        // X, polling at the other gateway, is offered it.
        let started = Instant::now();
        let taken = loop {
            if let Some(control) = crate::controls::tests::take_at(&pair.b.base, "x").await {
                break control;
            }
            assert!(started.elapsed() < GUARD, "{name}: never offered at B");
        };
        assert_eq!(taken.control_id().as_str(), id, "{name}");
        // What B did is what A shows within a poll.
        let started = Instant::now();
        loop {
            let status = status_at(&pair, &pair.a, &id).await;
            if status == "delivered" {
                break;
            }
            assert!(
                started.elapsed() < GUARD,
                "{name}: taken at B, and A still reads {status}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let reported = crate::controls::tests::report_at(
            &pair.b.base,
            &id,
            serde_json::json!({"station": "x", "outcome": "applied"}),
        )
        .await;
        assert_eq!(reported, 204, "{name}");
        // The answer given at B is what A's status read shows within a second.
        let started = Instant::now();
        loop {
            let status = status_at(&pair, &pair.a, &id).await;
            if status == "applied" {
                break;
            }
            assert!(started.elapsed() < GUARD, "{name}: A still reads {status}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // And neither gateway offers it again.
        for node in [&pair.a, &pair.b] {
            assert!(
                crate::controls::tests::take_at(&node.base, "x")
                    .await
                    .is_none(),
                "{name}: offered again"
            );
        }
        // A second report of it is refused where it was not made, too.
        let again = crate::controls::tests::report_at(
            &pair.a.base,
            &id,
            serde_json::json!({"station": "x", "outcome": "rejected"}),
        )
        .await;
        assert_eq!(again, 409, "{name}: a control is finished once");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_a_control_is_offered_to_exactly_one_of_two_gateways_polling_for_it() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        known_station(&pair, "x");
        let mut asked = Vec::new();
        for index in 0..12 {
            // Asked at both gateways, so each holds some of them first.
            let node = if index % 2 == 0 { &pair.a } else { &pair.b };
            let control = ask_drop(&pair, node, &format!("k-{index}")).await;
            asked.push(control["control_id"].as_str().unwrap().to_owned());
        }
        let taken = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let patient = GUARD;
        let mut pollers = Vec::new();
        for base in [pair.a.base.clone(), pair.b.base.clone()] {
            let taken = Arc::clone(&taken);
            pollers.push(tokio::spawn(async move {
                let started = Instant::now();
                while started.elapsed() < patient {
                    if let Some(control) = crate::controls::tests::take_at(&base, "x").await {
                        taken
                            .lock()
                            .unwrap()
                            .push(control.control_id().as_str().to_owned());
                    }
                    if taken.lock().unwrap().len() >= 12 {
                        // A moment more, to see whether anything is offered twice.
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        if let Some(control) = crate::controls::tests::take_at(&base, "x").await {
                            taken
                                .lock()
                                .unwrap()
                                .push(control.control_id().as_str().to_owned());
                        }
                        return;
                    }
                }
            }));
        }
        for poller in pollers {
            poller.await.unwrap();
        }
        let mut taken = taken.lock().unwrap().clone();
        taken.sort();
        let mut want = asked.clone();
        want.sort();
        assert_eq!(taken, want, "{name}: every control, each offered once");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_a_registration_names_its_station_and_no_run_record_is_read_for_it() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        // The Registry holds a Run record that names Station `worker` for the provider id
        // registered below: a gateway that looked it up would give the Run to `worker` alone.
        pair.registry
            .open_run(
                ai6::NewRun::builder("record-g", "mission-g", "worker")
                    .operation("G")
                    .provider_id("run-named")
                    .build(),
                Duration::from_secs(60),
            )
            .unwrap();
        // Registered naming no Station, the Run is no Station's, and what is typed into it is
        // refused: the Registry's record of it, which names `worker`, is not consulted.
        assert_eq!(register_run(&pair.a, "run-named", None).await.status(), 201);
        let writer = writer_at(&pair.a, "run-named").await;
        assert_eq!(
            pair.a
                .gateway
                .submit_input(
                    &ai6_diptel::RunId::new("run-named").unwrap(),
                    &writer.connection_id,
                    keystroke("run-named", 1),
                )
                .await
                .unwrap_err(),
            crate::GatewayError::NoStation,
            "{name}"
        );
        assert_eq!(
            register_run(&pair.a, "run-owned", Some("hq"))
                .await
                .status(),
            201
        );
        assert_eq!(
            register_run(&pair.a, "run-owned", Some("other"))
                .await
                .status(),
            409,
            "{name}: a Run is one Station's"
        );
    }
}

/// What a gateway's relay asked of the Registry since `before`, as reads and writes a second.
fn load_since(node: &Node, before: (u64, u64), took: Duration) -> (f64, f64) {
    let stats = node.relay().stats();
    let seconds = took.as_secs_f64();
    (
        (stats.reads() - before.0) as f64 / seconds,
        (stats.writes() - before.1) as f64 / seconds,
    )
}

fn counters(node: &Node) -> (u64, u64) {
    let stats = node.relay().stats();
    (stats.reads(), stats.writes())
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_the_load_on_the_registry_is_fixed_by_the_settings_and_input_adds_a_take_each() {
    // The settings as shipped: the poll is a quarter of a second.
    for pair in pairs(UnexLimits::default()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        // Past the first reads and writes a gateway makes when it starts.
        tokio::time::sleep(Duration::from_secs(2)).await;
        let (before_a, before_b) = (counters(a), counters(b));
        let started = Instant::now();
        tokio::time::sleep(Duration::from_secs(6)).await;
        let took = started.elapsed();
        let (idle_a, idle_b) = (load_since(a, before_a, took), load_since(b, before_b, took));
        eprintln!(
            "load at idle, {name}: A {:.1} reads/s {:.2} writes/s, B {:.1} reads/s {:.2} writes/s",
            idle_a.0, idle_a.1, idle_b.0, idle_b.1
        );
        for (reads, writes) in [idle_a, idle_b] {
            // A mail read and a control read each poll, the presence read and write each
            // presence_every, and no write besides the presence.
            assert!(reads <= 7.0, "{name}: {reads} reads a second at idle");
            assert!(writes <= 0.5, "{name}: {writes} writes a second at idle");
        }
        // Fifty inputs typed at A, taken at B.
        known_station(&pair, "x");
        assert_eq!(register_run(a, "run-x", Some("x")).await.status(), 201);
        let writer = writer_at(a, "run-x").await;
        let (before_a, before_b) = (counters(a), counters(b));
        let started = Instant::now();
        for sequence in 1..=50u64 {
            a.gateway
                .submit_input(
                    &ai6_diptel::RunId::new("run-x").unwrap(),
                    &writer.connection_id,
                    keystroke("run-x", sequence),
                )
                .await
                .unwrap();
        }
        for _ in 0..50 {
            next_input(b, Some("x"), 5_000).await.expect(name);
        }
        let took = started.elapsed();
        let seconds = took.as_secs_f64();
        let (reads_a, writes_a) = (counters(a).0 - before_a.0, counters(a).1 - before_a.1);
        let (reads_b, writes_b) = (counters(b).0 - before_b.0, counters(b).1 - before_b.1);
        eprintln!(
            "load under 50 inputs in {seconds:.2}s, {name}: A {reads_a} reads {writes_a} writes ({:.1}/s, {:.1}/s), \
             B {reads_b} reads {writes_b} writes ({:.1}/s, {:.1}/s)",
            reads_a as f64 / seconds,
            writes_a as f64 / seconds,
            reads_b as f64 / seconds,
            writes_b as f64 / seconds,
        );
        // Each input is one write where it was typed, and one look and one record of the take
        // where it was taken, besides what the settings fix.
        assert!(
            writes_a <= 50 + 4,
            "{name}: A wrote {writes_a} for 50 inputs"
        );
        assert!(
            writes_b <= 50 + 4,
            "{name}: B wrote {writes_b} for 50 inputs"
        );
        assert!(
            // However short the time, one look of each kind may fall in it: the newest revisions,
            // the mail, the controls, the frames, the watches, the run mirror and the presence.
            reads_b <= 50 + 7 + (seconds * 10.0) as u64,
            "{name}: B read {reads_b} for 50 inputs in {seconds}s"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_a_station_takes_the_input_in_its_post_and_leaves_the_mail_of_other_kinds_in_place() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        // Mail a later phase will have a taker for, and mail of a kind no gateway reads, in the
        // post input comes to.
        a.relay()
            .send("station:x", &note("not input"))
            .await
            .unwrap();
        pair.registry
            .mail_put(
                &ai6::GatewayMail::new("odd", "station:x", "frobnicate", "x", 1.0e12),
                8,
            )
            .unwrap();
        known_station(&pair, "x");
        assert_eq!(register_run(a, "run-x", Some("x")).await.status(), 201);
        let writer = writer_at(a, "run-x").await;
        let frame = keystroke("run-x", 1);
        a.gateway
            .submit_input(
                &ai6_diptel::RunId::new("run-x").unwrap(),
                &writer.connection_id,
                frame.clone(),
            )
            .await
            .unwrap();
        let (run, taken) = next_input(b, Some("x"), 3_000).await.expect(name);
        assert_eq!((run.as_str(), taken), ("run-x", frame), "{name}");
        assert!(next_input(b, Some("x"), 200).await.is_none(), "{name}");
        let left: Vec<String> = pair
            .registry
            .mail_since(0, 10)
            .unwrap()
            .into_iter()
            .map(|head| format!("{} {}", head.addressee, head.kind))
            .collect();
        let mut left = left;
        left.sort();
        assert_eq!(
            left,
            ["station:x frobnicate", "station:x probe"],
            "{name}: what the input taker does not read is where it was"
        );
    }
}

async fn ask_as(pair: &Pair, node: &Node, key: &str, action: &str) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!(
            "{}/v1/user/operations/G/missions/mission-g/actions",
            node.base
        ))
        .bearer_auth(&pair.operator)
        .json(&serde_json::json!({"action": action, "station": "x", "idempotency_key": key}))
        .send()
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_two_people_asking_for_a_retake_at_both_gateways_name_one_failed_run() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        known_station(&pair, "x");
        pair.registry
            .open_run(
                ai6::NewRun::builder("run-1", "mission-g", "x")
                    .operation("G")
                    .number(1, None)
                    .build(),
                Duration::from_secs(60),
            )
            .unwrap();
        let retake = async |node: &Node, token: &str| {
            let response = reqwest::Client::new()
                .post(format!(
                    "{}/v1/user/operations/G/missions/mission-g/actions",
                    node.base
                ))
                .bearer_auth(token)
                .json(&serde_json::json!({"action": "retake", "idempotency_key": "again"}))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 202, "{name}");
        };
        tokio::join!(
            retake(&pair.a, &pair.operator),
            retake(&pair.b, &pair.viewer)
        );
        // Each ask is recorded with who made it and the one failed Run it is for, which is what the
        // Station queues the Mission once by.
        let mut held = pair.registry.controls_since(0, 100).unwrap();
        held.sort_by(|left, right| left.0.requested_by.cmp(&right.0.requested_by));
        let asked: Vec<_> = held
            .iter()
            .map(|(control, _)| {
                (
                    control.action.as_str(),
                    control.requested_by.as_str(),
                    control.run.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            asked,
            [
                ("retake", "operator-007", Some("run-1")),
                ("retake", "viewer-007", Some("run-1")),
            ],
            "{name}"
        );
        // The gateway's row is the ask; the Station that acts writes `mission.retaken`.
        let audited: Vec<_> = pair
            .registry
            .list_audit(100)
            .unwrap()
            .into_iter()
            .map(|record| (record.action, record.target))
            .filter(|(action, _)| action.starts_with("mission.reta"))
            .collect();
        assert_eq!(
            audited,
            vec![("mission.retake".to_owned(), "mission-g".to_owned()); 2],
            "{name}"
        );
        // The Station is handed both, whichever gateway it asks.
        let started = Instant::now();
        let mut taken = Vec::new();
        while taken.len() < 2 {
            for node in [&pair.a, &pair.b] {
                if let Some(control) = crate::controls::tests::take_at(&node.base, "x").await {
                    assert_eq!(control.run_id().map(|run| run.as_str()), Some("run-1"));
                    taken.push(control.control_id().to_string());
                }
            }
            assert!(started.elapsed() < GUARD, "{name}: {taken:?}");
        }
        taken.sort();
        taken.dedup();
        assert_eq!(taken.len(), 2, "{name}: two asks, each delivered once");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_the_same_idempotency_key_sent_to_both_gateways_at_once_makes_one_control() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        known_station(&pair, "x");
        for round in 0..5 {
            let key = format!("same-{round}");
            let (first, second) = tokio::join!(
                ask_as(&pair, &pair.a, &key, "drop"),
                ask_as(&pair, &pair.b, &key, "drop")
            );
            let statuses = [first.status().as_u16(), second.status().as_u16()];
            assert!(
                statuses.iter().all(|status| [200, 202].contains(status)),
                "{name}: {statuses:?}"
            );
            let first: Value = first.json().await.unwrap();
            let second: Value = second.json().await.unwrap();
            assert_eq!(first["control_id"], second["control_id"], "{name}: {key}");
        }
        let held = pair.registry.controls_since(0, 100).unwrap();
        assert_eq!(held.len(), 5, "{name}: one control for each key");
        // Another ask under a key already used is a conflict, at either gateway.
        for node in [&pair.a, &pair.b] {
            let other = ask_as(&pair, node, "same-0", "reload").await;
            assert_eq!(other.status(), 409, "{name}");
        }
        // And the same ask again, later, is answered with the control it made.
        let again = ask_as(&pair, &pair.b, "same-1", "drop").await;
        assert_eq!(again.status(), 200, "{name}");
    }
}

#[tokio::test]
async fn ha_relay_a_taker_of_one_kind_leaves_the_mail_of_another_where_it_is() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (pair.a.relay().clone(), pair.b.relay().clone());
        a.send("k", &note("a probe")).await.unwrap();
        a.send(
            "k",
            &MailBody::Echo {
                note: "an echo".to_owned(),
            },
        )
        .await
        .unwrap();
        // The probe is first in the post, and is not what this taker reads.
        let echo = b
            .take("k", &["echo"], Duration::from_secs(5))
            .await
            .unwrap()
            .expect(name);
        assert_eq!(said(&echo), "an echo", "{name}");
        assert!(
            b.take("k", &["echo"], Duration::from_millis(200))
                .await
                .unwrap()
                .is_none(),
            "{name}"
        );
        let probe = b
            .take("k", &["probe"], Duration::from_secs(5))
            .await
            .unwrap()
            .expect(name);
        assert_eq!(said(&probe), "a probe", "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_a_restarted_station_is_handed_again_what_the_registry_says_it_was_handed() {
    let mut limits = test_limits();
    // A gateway that reads the Registry's controls only once a minute does not yet know what the
    // other one handed over a moment ago.
    limits.relay.poll = ai6::Seconds(Duration::from_secs(60));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        known_station(&pair, "x");
        // The first ask loads this gateway's copy.
        assert!(
            crate::controls::tests::take_at(&pair.a.base, "x")
                .await
                .is_none()
        );
        let handed = ai6::ControlRecord {
            control_id: "handed-elsewhere".to_owned(),
            operation: "G".to_owned(),
            mission: "mission-g".to_owned(),
            run: None,
            asked_run: None,
            action: "drop".to_owned(),
            agent: None,
            message: None,
            station: "x".to_owned(),
            status: "delivered".to_owned(),
            state: None,
            reason: None,
            requested_by: "operator-007".to_owned(),
            requested_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs_f64(),
            finished_at: None,
            delivered_at: None,
            applied_at: None,
            idempotency_key: "k".to_owned(),
            actor: "person:operator-007".to_owned(),
        };
        pair.registry.put_control(&handed).unwrap();
        // The Station starts again and asks for what it was handed and never reported on.
        let response = reqwest::Client::new()
            .get(format!(
                "{}/v1/station/controls/next?station=x&wait_ms=2000&fresh=true",
                pair.a.base
            ))
            .bearer_auth(crate::controls::tests::STATION_TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{name}: handed to it again");
        // Once: it is delivered now, and a second ask has nothing.
        assert!(
            crate::controls::tests::take_at(&pair.a.base, "x")
                .await
                .is_none(),
            "{name}"
        );
    }
}

// ---- Tracker reads, MCP tool listings and pairing ----

/// What a Station at `base` is told by `path`: the request, or nothing within the `wait_ms` the
/// path names.
async fn polled(base: &str, path: &str) -> Option<Value> {
    let response = reqwest::Client::new()
        .get(format!("{base}{path}"))
        .bearer_auth(crate::controls::tests::STATION_TOKEN)
        .send()
        .await
        .unwrap();
    match response.status().as_u16() {
        200 => Some(response.json().await.unwrap()),
        204 => None,
        other => panic!("{path} answered {other}"),
    }
}

/// A Station's reply to a request, posted at `base`.
async fn replied(base: &str, path: &str, body: &Value) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{base}{path}"))
        .bearer_auth(crate::controls::tests::STATION_TOKEN)
        .json(body)
        .send()
        .await
        .unwrap()
}

/// What the operator asks of the gateway at `base`, as the status it answers.
fn ask_status(
    pair: &Pair,
    base: &str,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> tokio::task::JoinHandle<u16> {
    let (url, operator) = (format!("{base}{path}"), pair.operator.clone());
    tokio::spawn(async move {
        let request = reqwest::Client::new()
            .request(method, url)
            .bearer_auth(operator);
        let response = match body {
            Some(body) => request.json(&body).send().await.unwrap(),
            None => request.send().await.unwrap(),
        };
        response.status().as_u16()
    })
}

/// The mail waiting in the post `addressee`: what a case looks at without taking it.
fn waiting_in(pair: &Pair, addressee: &str) -> Vec<ai6::MailHead> {
    pair.registry
        .mail_since(0, 1_000)
        .unwrap()
        .into_iter()
        .filter(|head| head.addressee == addressee)
        .collect()
}

/// Waits until `addressee` has mail waiting.
async fn wait_for_mail(pair: &Pair, addressee: &str) {
    let started = Instant::now();
    while waiting_in(pair, addressee).is_empty() {
        assert!(
            started.elapsed() < GUARD,
            "{}: nothing came to {addressee}",
            pair.backing.name()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn tracker_item(id: &str, title: &str) -> Value {
    json!({"tracker": "github", "id": id, "title": title, "state": "open", "labels": [],
           "assignees": [], "updated": "2026-01-02T03:04:05Z"})
}

const ITEMS: &str = "/v1/user/operations/G/source-items?tracker=github";

#[tokio::test(flavor = "multi_thread")]
async fn ha_a_tracker_read_asked_at_a_is_answered_by_the_station_polling_at_b() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        // A listing far past what a piece of mail could hold before the Registry had a limit of
        // its own for mail.
        let long = "t".repeat(400);
        let items: Vec<Value> = (0..300)
            .map(|n| tracker_item(&format!("o/r#{n}"), &format!("{long}{n}")))
            .collect();
        assert!(serde_json::to_vec(&items).unwrap().len() > 100_000);
        // The first read is answered at the gateway the Station polled, the second at the one
        // the person asked at.
        for (round, answers_at) in [&pair.b, &pair.a].into_iter().enumerate() {
            let (polls, answers) = (pair.b.base.clone(), answers_at.base.clone());
            let items = items.clone();
            let station = tokio::spawn(async move {
                let read = polled(
                    &polls,
                    "/v1/station/source-reads/next?station=hq&wait_ms=20000",
                )
                .await
                .expect("a read for the Station");
                assert_eq!(read["operation"], "G");
                let id = read["id"].as_str().unwrap().to_owned();
                let result = replied(
                    &answers,
                    &format!("/v1/station/source-reads/{id}/result?station=hq"),
                    &json!({"items": items}),
                )
                .await;
                assert_eq!(result.status(), 204);
            });
            let listed = reqwest::Client::new()
                .get(format!("{}{ITEMS}", pair.a.base))
                .bearer_auth(&pair.operator)
                .send()
                .await
                .unwrap();
            assert_eq!(listed.status(), 200, "{name} round {round}");
            let body: Value = listed.json().await.unwrap();
            assert_eq!(
                body["items"].as_array().unwrap().len(),
                300,
                "{name} round {round}"
            );
            station.await.unwrap();
        }
        // Each read was taken once, and nothing waits for a taker that will not come.
        assert!(waiting_in(&pair, "source-reads:").is_empty(), "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_an_mcp_tools_listing_asked_at_a_is_answered_by_the_station_it_names_polling_at_b() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let answer = |station: &str| {
            json!({"server": "files", "station_id": station, "at": 1.0,
                   "tools": [{"name": "read", "description": "Reads a file.",
                              "input_schema": {"type": "object",
                                               "properties": {"path": {"type": "string"}}}}]})
        };
        // A request naming Station x.
        let asking = {
            let (base, operator) = (pair.a.base.clone(), pair.operator.clone());
            tokio::spawn(async move {
                reqwest::Client::new()
                    .post(format!("{base}/v1/user/mcp/files/tools"))
                    .bearer_auth(operator)
                    .json(&json!({"station_id": "x"}))
                    .send()
                    .await
                    .unwrap()
            })
        };
        wait_for_mail(&pair, "mcp-tools:x").await;
        // Another Station is not handed it, at either gateway.
        for node in [&pair.a, &pair.b] {
            assert!(
                polled(
                    &node.base,
                    "/v1/station/mcp-tools/next?station=y&wait_ms=200"
                )
                .await
                .is_none(),
                "{name}: Station y was handed Station x's request"
            );
        }
        let request = polled(
            &pair.b.base,
            "/v1/station/mcp-tools/next?station=x&wait_ms=20000",
        )
        .await
        .expect("the request for Station x");
        assert_eq!(request["server"], "files", "{name}");
        let id = request["id"].as_str().unwrap();
        // The answer is posted at the gateway the person asked at.
        let result = replied(
            &pair.a.base,
            &format!("/v1/station/mcp-tools/{id}/result"),
            &answer("x"),
        )
        .await;
        assert_eq!(result.status(), 204, "{name}");
        let listed = asking.await.unwrap();
        assert_eq!(listed.status(), 200, "{name}");
        let listed: Value = listed.json().await.unwrap();
        assert_eq!(listed["tools"][0]["name"], "read", "{name}");
        assert_eq!(listed["station_id"], "x", "{name}");

        // A request naming no Station is taken by whichever Station asks, at the other gateway.
        let asking = {
            let (base, operator) = (pair.a.base.clone(), pair.operator.clone());
            tokio::spawn(async move {
                reqwest::Client::new()
                    .post(format!("{base}/v1/user/mcp/files/tools"))
                    .bearer_auth(operator)
                    .send()
                    .await
                    .unwrap()
            })
        };
        let request = polled(
            &pair.b.base,
            "/v1/station/mcp-tools/next?station=z&wait_ms=20000",
        )
        .await
        .expect("the request any Station may take");
        let id = request["id"].as_str().unwrap();
        let result = replied(
            &pair.b.base,
            &format!("/v1/station/mcp-tools/{id}/result"),
            &answer("z"),
        )
        .await;
        assert_eq!(result.status(), 204, "{name}");
        let listed: Value = asking.await.unwrap().json().await.unwrap();
        assert_eq!(listed["station_id"], "z", "{name}");
        assert!(waiting_in(&pair, "mcp-tools:").is_empty(), "{name}");
        assert!(waiting_in(&pair, "mcp-tools:x").is_empty(), "{name}");
    }
}

/// What a case that reads the mail the Registry holds saw of one piece: its post, its kind and
/// its body as stored.
type Tapped = Vec<(String, String, String)>;

/// Reads each piece of mail for a pairing request or its answer once, as whoever can read the
/// Registry would, and puts it back for its taker. A taker that is faster than it takes the
/// piece first and the read is lost, so a case holds the taker it controls until the piece was
/// read ([`Tap::saw`]) and gives the one it cannot hold, a gateway's own wait for an answer, a
/// longer interval than a read takes.
fn tap(pair: &Pair) -> Tap {
    let seen = Arc::new(std::sync::Mutex::new(Tapped::new()));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let registry = pair.registry.clone();
    let (kept, stopped) = (Arc::clone(&seen), Arc::clone(&stop));
    let task = tokio::task::spawn_blocking(move || {
        let mut cursor = 0;
        let mut done = std::collections::HashSet::new();
        // A case that fails before it stops this does not leave it running for ever.
        let give_up = Instant::now() + Duration::from_secs(180);
        while !stopped.load(std::sync::atomic::Ordering::Relaxed) && Instant::now() < give_up {
            let Ok(heads) = registry.mail_since(cursor, 100) else {
                break;
            };
            for head in heads {
                cursor = cursor.max(head.revision);
                let ours =
                    head.addressee.starts_with("pairing:") || head.addressee.starts_with("answer:");
                if !ours || !done.insert(head.mail_id.clone()) {
                    continue;
                }
                if let Ok(Some(mail)) = registry.mail_take(&head.mail_id) {
                    // Back in its post before the case is told, so its taker finds it.
                    let _ = registry.mail_put(&mail, 100);
                    kept.lock()
                        .unwrap()
                        .push((mail.addressee, mail.kind, mail.body));
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    });
    Tap { seen, stop, task }
}

/// A reader of the Registry's mail that a case stops when it has seen enough.
struct Tap {
    seen: Arc<std::sync::Mutex<Tapped>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    task: tokio::task::JoinHandle<()>,
}

impl Tap {
    /// Waits until it has read `count` pieces of mail of `kind`, and put them back.
    async fn saw(&self, kind: &str, count: usize) {
        let started = Instant::now();
        loop {
            let read = self
                .seen
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, seen, _)| seen == kind)
                .count();
            if read >= count {
                return;
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "the reader of the mail never read {count} of kind {kind}: read {read}"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// What it saw, once it has stopped.
    async fn finish(self) -> Tapped {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.task.await.unwrap();
        self.seen.lock().unwrap().clone()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_a_pairing_invite_and_pin_asked_at_a_are_answered_by_the_station_polling_at_b_and_no_secret_is_in_the_registry()
 {
    // The asking gateway reads slowly, so the answer left for it is there to be looked at: a
    // second is far longer than the reader of the mail takes to read a piece.
    let mut limits = test_limits();
    limits.relay.poll = ai6::Seconds(Duration::from_secs(1));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        known_station(&pair, "x");
        let spy = tap(&pair);
        let secret = "invitation-secret-4f8d2c91";
        let pin = "482913";

        // An invitation.
        let asking = {
            let (base, operator) = (pair.a.base.clone(), pair.operator.clone());
            tokio::spawn(async move {
                reqwest::Client::new()
                    .post(format!("{base}/v1/user/stations/pairing/invite"))
                    .bearer_auth(operator)
                    .json(&json!({"station_id": "x", "uses": 1}))
                    .send()
                    .await
                    .unwrap()
            })
        };
        // The Station polls at B only once the request was read in the Registry, so B cannot take
        // it first.
        spy.saw("pairing", 1).await;
        let request = polled(
            &pair.b.base,
            "/v1/station/pairing/next?station=x&wait_ms=20000",
        )
        .await
        .expect("the invitation request");
        assert_eq!(request["action"]["kind"], "invite", "{name}");
        assert_eq!(request["actor"], "operator-007", "{name}");
        let id = request["id"].as_str().unwrap();
        let result = replied(
            &pair.b.base,
            &format!("/v1/station/pairing/{id}/result?station=x"),
            &json!({"id": id, "station_id": "x", "status": 200,
                    "payload": {"kind": "invitation", "body": {
                        "station_id": "x", "id": "inv-1", "uses": 1, "valid_for": "1h",
                        "link": format!("ai6-join:{secret}@h")}}}),
        )
        .await;
        assert_eq!(result.status(), 204, "{name}");
        let invited = asking.await.unwrap();
        assert_eq!(invited.status(), 200, "{name}");
        let invited: Value = invited.json().await.unwrap();
        let link = format!("ai6-join:{secret}@h");
        assert_eq!(invited["link"], link, "{name}: the person is given it");

        // A PIN the person read off a joining Station.
        let asking = ask_status(
            &pair,
            &pair.a.base,
            reqwest::Method::POST,
            "/v1/user/stations/pairing/submit",
            Some(json!({"station_id": "x", "pin": pin})),
        );
        spy.saw("pairing", 2).await;
        let request = polled(
            &pair.b.base,
            "/v1/station/pairing/next?station=x&wait_ms=20000",
        )
        .await
        .expect("the PIN request");
        assert_eq!(
            request["action"]["pin"], pin,
            "{name}: the Station is given it"
        );
        let id = request["id"].as_str().unwrap();
        let result = replied(
            &pair.b.base,
            &format!("/v1/station/pairing/{id}/result?station=x"),
            &json!({"id": id, "station_id": "x", "status": 204}),
        )
        .await;
        assert_eq!(result.status(), 204, "{name}");
        assert_eq!(asking.await.unwrap(), 204, "{name}");

        // Two requests and two answers went through the Registry, and none of them shows a word
        // of what it said.
        let held = spy.finish().await;
        let kinds: Vec<&str> = held.iter().map(|(_, kind, _)| kind.as_str()).collect();
        for kind in ["pairing", "pairing_answer"] {
            assert_eq!(
                kinds.iter().filter(|seen| **seen == kind).count(),
                2,
                "{name}: {kinds:?}"
            );
        }
        for (post, kind, body) in &held {
            for word in [secret, pin, "ai6-join", "invite", "secret", "operator-007"] {
                assert!(
                    !body.contains(word),
                    "{name}: {kind} mail to {post} shows {word}: {body}"
                );
            }
        }
        // Nor does the record of who waits.
        for (_, text) in pair.registry.factor_documents("pairing-open").unwrap() {
            assert!(!text.contains(secret) && !text.contains(pin), "{name}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_pairing_requests_waiting_are_counted_over_both_gateways() {
    // Two for one Station, three for one person: each bound is the site's, not a gateway's.
    let mut limits = test_limits();
    limits.pairing.pending_per_station = ai6::Limit::at(2);
    limits.pairing.pending_per_person = ai6::Limit::at(3);
    limits.pairing.wait = ai6::Seconds(Duration::from_secs(6));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        known_station(&pair, "x");
        known_station(&pair, "y");
        let status_of = |node: &Node, station: &str| {
            ask_status(
                &pair,
                &node.base,
                reqwest::Method::GET,
                &format!("/v1/user/stations/pairing?station={station}"),
                None,
            )
        };
        // Two wait for Station x, one asked at each gateway, nobody polling: a third is refused
        // whichever gateway it is asked at.
        let first = [status_of(&pair.a, "x"), status_of(&pair.b, "x")];
        let started = Instant::now();
        while waiting_in(&pair, "pairing:x").len() < 2 {
            assert!(started.elapsed() < GUARD, "{name}: two do not wait");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            status_of(&pair.a, "x").await.unwrap(),
            429,
            "{name}: the Station's third, at A"
        );
        assert_eq!(
            status_of(&pair.b, "x").await.unwrap(),
            429,
            "{name}: the Station's third, at B"
        );
        for waiting in first {
            assert_eq!(waiting.await.unwrap(), 504, "{name}");
        }
        // The person's fourth is refused, whichever Station it is for, with the first three
        // asked at alternate gateways.
        let mut pending = Vec::new();
        for (round, station) in ["x", "y", "x", "y", "y"].into_iter().enumerate() {
            let node = if round % 2 == 0 { &pair.a } else { &pair.b };
            pending.push(status_of(node, station));
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        let mut statuses = Vec::new();
        for waiting in pending {
            statuses.push(waiting.await.unwrap());
        }
        statuses.sort_unstable();
        // Of five asked: the third in line for one Station or the fourth for the person is
        // refused, and so is every one after it.
        assert_eq!(
            statuses.iter().filter(|status| **status == 429).count(),
            2,
            "{name}: {statuses:?}"
        );
        // Nothing is left of what timed out.
        let started = Instant::now();
        while !waiting_in(&pair, "pairing:x").is_empty()
            || !waiting_in(&pair, "pairing:y").is_empty()
            || !pair
                .registry
                .factor_documents("pairing-open")
                .unwrap()
                .is_empty()
        {
            assert!(started.elapsed() < GUARD, "{name}: left behind");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_a_pairing_answer_is_taken_from_the_station_it_was_handed_to_once() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        known_station(&pair, "x");
        let asking = ask_status(
            &pair,
            &pair.a.base,
            reqwest::Method::DELETE,
            "/v1/user/stations/pairing/pin?station=x",
            None,
        );
        wait_for_mail(&pair, "pairing:x").await;
        let answer =
            |id: &str, station: &str| json!({"id": id, "station_id": station, "status": 204});
        // Nothing was handed to any Station yet, so nothing may be answered, at either gateway.
        let id = waiting_in(&pair, "pairing:x")[0].mail_id.clone();
        for node in [&pair.a, &pair.b] {
            let early = replied(
                &node.base,
                &format!("/v1/station/pairing/{id}/result?station=x"),
                &answer(&id, "x"),
            )
            .await;
            assert_eq!(
                early.status(),
                403,
                "{name}: answered before it was handed over"
            );
        }
        // Station x takes it at B.
        let request = polled(
            &pair.b.base,
            "/v1/station/pairing/next?station=x&wait_ms=20000",
        )
        .await
        .expect("the request");
        assert_eq!(request["id"], id.as_str(), "{name}");
        // Station y polling anywhere is handed nothing of x's.
        for node in [&pair.a, &pair.b] {
            assert!(
                polled(&node.base, "/v1/station/pairing/next?station=y&wait_ms=100")
                    .await
                    .is_none(),
                "{name}"
            );
        }
        // An answer that names another Station is refused, at either gateway.
        for node in [&pair.a, &pair.b] {
            let wrong = replied(
                &node.base,
                &format!("/v1/station/pairing/{id}/result?station=y"),
                &answer(&id, "y"),
            )
            .await;
            assert_eq!(wrong.status(), 403, "{name}: another Station's answer");
        }
        // The right one is taken once, at whichever gateway comes first.
        let path = format!("/v1/station/pairing/{id}/result?station=x");
        let right = answer(&id, "x");
        let (first, second) = tokio::join!(
            replied(&pair.a.base, &path, &right),
            replied(&pair.b.base, &path, &right),
        );
        let mut statuses = [first.status().as_u16(), second.status().as_u16()];
        statuses.sort_unstable();
        assert_eq!(statuses, [204, 404], "{name}: one answer wins");
        assert_eq!(asking.await.unwrap(), 204, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_a_station_takes_only_the_requests_it_reads_and_leaves_the_rest_in_its_posts() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        known_station(&pair, "x");
        let posts = ["source-reads:", "mcp-tools:x", "mcp-tools:", "pairing:x"];
        // Mail of other kinds, older than the request, in the posts the Station polls.
        for post in posts {
            pair.a
                .relay()
                .send(post, &note("not a request"))
                .await
                .unwrap();
            pair.registry
                .mail_put(
                    &ai6::GatewayMail::new(format!("odd-{post}"), post, "frobnicate", "x", far()),
                    8,
                )
                .unwrap();
        }
        // A read, an MCP request and a pairing request, asked at A and taken at B.
        let asking = ask_status(&pair, &pair.a.base, reqwest::Method::GET, ITEMS, None);
        let read = polled(
            &pair.b.base,
            "/v1/station/source-reads/next?station=x&wait_ms=20000",
        )
        .await
        .expect("the read, past the mail ahead of it");
        let id = read["id"].as_str().unwrap();
        replied(
            &pair.b.base,
            &format!("/v1/station/source-reads/{id}/result"),
            &json!({"items": []}),
        )
        .await;
        assert_eq!(asking.await.unwrap(), 200, "{name}");

        let asking = ask_status(
            &pair,
            &pair.a.base,
            reqwest::Method::POST,
            "/v1/user/mcp/files/tools",
            Some(json!({"station_id": "x"})),
        );
        let request = polled(
            &pair.b.base,
            "/v1/station/mcp-tools/next?station=x&wait_ms=20000",
        )
        .await
        .expect("the request, past the mail ahead of it");
        let id = request["id"].as_str().unwrap();
        replied(
            &pair.b.base,
            &format!("/v1/station/mcp-tools/{id}/result"),
            &json!({"server": "files", "station_id": "x", "at": 1.0}),
        )
        .await;
        assert_eq!(asking.await.unwrap(), 200, "{name}");

        let asking = ask_status(
            &pair,
            &pair.a.base,
            reqwest::Method::DELETE,
            "/v1/user/stations/pairing/pin?station=x",
            None,
        );
        let request = polled(
            &pair.b.base,
            "/v1/station/pairing/next?station=x&wait_ms=20000",
        )
        .await
        .expect("the request, past the mail ahead of it");
        let id = request["id"].as_str().unwrap();
        replied(
            &pair.b.base,
            &format!("/v1/station/pairing/{id}/result?station=x"),
            &json!({"id": id, "station_id": "x", "status": 204}),
        )
        .await;
        assert_eq!(asking.await.unwrap(), 204, "{name}");

        // What the three takers do not read is where it was.
        let mut left: Vec<String> = pair
            .registry
            .mail_since(0, 100)
            .unwrap()
            .into_iter()
            .map(|head| format!("{} {}", head.addressee, head.kind))
            .collect();
        left.sort();
        let mut want: Vec<String> = posts
            .into_iter()
            .flat_map(|post| [format!("{post} frobnicate"), format!("{post} probe")])
            .collect();
        want.sort();
        assert_eq!(left, want, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_a_post_a_gateway_asks_into_is_bounded_by_unexpired_mail_only() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let bound = 32;
        // Mail that already expired fills no place.
        for n in 0..bound {
            pair.registry
                .mail_put(
                    &ai6::GatewayMail::new(
                        format!("old-{n}"),
                        "source-reads:",
                        "source_read",
                        "x",
                        1.0,
                    ),
                    1_000,
                )
                .unwrap();
        }
        let asking = ask_status(&pair, &pair.a.base, reqwest::Method::GET, ITEMS, None);
        let read = polled(
            &pair.b.base,
            "/v1/station/source-reads/next?station=hq&wait_ms=20000",
        )
        .await
        .expect("the read, with only expired mail ahead of it");
        let id = read["id"].as_str().unwrap();
        replied(
            &pair.b.base,
            &format!("/v1/station/source-reads/{id}/result"),
            &json!({"items": []}),
        )
        .await;
        assert_eq!(asking.await.unwrap(), 200, "{name}");
        // Mail that has not fills them: the read is refused at once, and leaves nothing.
        for n in 0..bound {
            pair.registry
                .mail_put(
                    &ai6::GatewayMail::new(
                        format!("new-{n}"),
                        "source-reads:",
                        "source_read",
                        "x",
                        far(),
                    ),
                    1_000,
                )
                .unwrap();
        }
        let started = Instant::now();
        let refused = ask_status(&pair, &pair.b.base, reqwest::Method::GET, ITEMS, None)
            .await
            .unwrap();
        assert_eq!(refused, 504, "{name}");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{name}: refused after {:?}",
            started.elapsed()
        );
        assert_eq!(waiting_in(&pair, "source-reads:").len(), bound, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_a_request_nobody_took_is_taken_back_when_its_caller_stops_waiting() {
    let mut limits = test_limits();
    limits.pairing.wait = ai6::Seconds(Duration::from_secs(1));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        known_station(&pair, "x");
        let status = ask_status(
            &pair,
            &pair.a.base,
            reqwest::Method::GET,
            "/v1/user/stations/pairing?station=x",
            None,
        )
        .await
        .unwrap();
        assert_eq!(status, 504, "{name}");
        // The request is out of the post, so a Station that polls later is not handed it, and its
        // place among the waiting is free.
        let started = Instant::now();
        while !waiting_in(&pair, "pairing:x").is_empty()
            || !pair
                .registry
                .factor_documents("pairing-open")
                .unwrap()
                .is_empty()
        {
            assert!(started.elapsed() < GUARD, "{name}: left behind");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            polled(
                &pair.b.base,
                "/v1/station/pairing/next?station=x&wait_ms=200"
            )
            .await
            .is_none(),
            "{name}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_the_load_of_a_tracker_read_an_mcp_listing_and_a_pairing_request_is_a_few_writes_each() {
    // The settings as shipped, so the idle load is the one an operator has.
    for pair in pairs(UnexLimits::default()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        known_station(&pair, "x");
        tokio::time::sleep(Duration::from_secs(2)).await;
        let rounds = 10u64;
        for (what, method, ask_path, poll_path, result_path) in [
            (
                "tracker read",
                reqwest::Method::GET,
                ITEMS,
                "/v1/station/source-reads/next?station=x&wait_ms=20000",
                "/v1/station/source-reads",
            ),
            (
                "MCP listing",
                reqwest::Method::POST,
                "/v1/user/mcp/files/tools",
                "/v1/station/mcp-tools/next?station=x&wait_ms=20000",
                "/v1/station/mcp-tools",
            ),
            (
                "pairing request",
                reqwest::Method::GET,
                "/v1/user/stations/pairing?station=x",
                "/v1/station/pairing/next?station=x&wait_ms=20000",
                "/v1/station/pairing",
            ),
        ] {
            let (before_a, before_b) = (counters(a), counters(b));
            let started = Instant::now();
            for _ in 0..rounds {
                let asking = ask_status(&pair, &a.base, method.clone(), ask_path, None);
                let request = polled(&b.base, poll_path).await.expect(what);
                let id = request["id"].as_str().unwrap();
                let body = match what {
                    "tracker read" => json!({"items": []}),
                    "MCP listing" => json!({"server": "files", "station_id": "x", "at": 1.0}),
                    _ => json!({"id": id, "station_id": "x", "status": 200, "payload": {
                        "kind": "status", "body": {
                        "station_id": "x", "listening": true,
                        "options": {"invitation": true, "device": true, "pin": false,
                                    "pin_attempts": 1},
                        "pin": null, "slots": []}}}),
                };
                let posted = replied(
                    &b.base,
                    &format!("{result_path}/{id}/result?station=x"),
                    &body,
                )
                .await;
                assert_eq!(posted.status(), 204, "{name}: {what}");
                assert_eq!(asking.await.unwrap(), 200, "{name}: {what}");
            }
            let seconds = started.elapsed().as_secs_f64();
            let (reads_a, writes_a) = (counters(a).0 - before_a.0, counters(a).1 - before_a.1);
            let (reads_b, writes_b) = (counters(b).0 - before_b.0, counters(b).1 - before_b.1);
            eprintln!(
                "load of {rounds} {what}s in {seconds:.2}s, {name}: A {reads_a} reads {writes_a} \
                 writes ({:.1} writes each), B {reads_b} reads {writes_b} writes ({:.1} writes each)",
                writes_a as f64 / rounds as f64,
                writes_b as f64 / rounds as f64,
            );
            // The asker puts the request, takes the answer and records the take; the Station's
            // gateway takes the request, records it and puts the answer; a pairing request also
            // takes its place among the waiting, marks it handed over and takes it out. The
            // presence write is the only other.
            let most_each = if what == "pairing request" { 6 } else { 3 };
            let slack = (seconds / 5.0).ceil() as u64 + 2;
            assert!(
                writes_a <= rounds * most_each + slack,
                "{name}: {what}: A wrote {writes_a}"
            );
            assert!(
                writes_b <= rounds * most_each + slack,
                "{name}: {what}: B wrote {writes_b}"
            );
        }
    }
}

// Runs across gateways: registrations, briefs, tokens, tickets, the write lease and frames.

use ai6_diptel::{FrameReceiver, IncomingFrame, LifecycleEvent, RunState};

const STATION: &str = crate::controls::tests::STATION_TOKEN;

fn run_id(run: &str) -> ai6_diptel::RunId {
    ai6_diptel::RunId::new(run).unwrap()
}

/// A read or write attachment to `run` at `node`: a token minted at `minted`, exchanged at
/// `exchanged` and the ticket spent at `node`.
async fn attach_at(
    minted: &Node,
    exchanged: &Node,
    node: &Node,
    run: &str,
    mode: AttachMode,
) -> Result<Attachment, crate::GatewayError> {
    let token = minted
        .gateway
        .issue_attach_token(
            STATION,
            AttachGrant {
                mode,
                ..grant_of(run)
            },
        )
        .await?;
    let ticket = exchanged.gateway.exchange_attach_token(&token).await?;
    node.gateway.attach(&run_id(run), &ticket, 0).await
}

/// Publishes terminal output `sequence` of `run` at `node`, its bytes the sequence.
async fn output(node: &Node, run: &str, sequence: u64) {
    node.gateway
        .publish_terminal_output(
            STATION,
            run_id(run),
            sequence,
            sequence.to_be_bytes().to_vec(),
        )
        .await
        .unwrap();
}

/// The output sequences in `frames`, in order, and how many gaps were told.
fn told(frames: &[Vec<u8>]) -> (Vec<u64>, usize) {
    let mut receiver = FrameReceiver::new();
    let (mut sequences, mut gaps) = (Vec::new(), 0);
    for frame in frames {
        match receiver.accept(frame).unwrap() {
            Some(IncomingFrame::Terminal(data)) => sequences.push(data.sequence()),
            Some(IncomingFrame::Gap(_)) => gaps += 1,
            _ => {}
        }
    }
    (sequences, gaps)
}

/// Reads the frames of `attachment` as they come, as a socket does: its replay, then what comes
/// live until `count` outputs were seen or `within` ran out.
fn reading(
    mut attachment: Attachment,
    gateway: Gateway,
    count: usize,
    within: Duration,
) -> tokio::task::JoinHandle<Vec<Vec<u8>>> {
    tokio::spawn(async move {
        let mut frames = attachment.replay.clone();
        let started = Instant::now();
        while told(&frames).0.len() < count && started.elapsed() < within {
            if let Ok(Some(frame)) =
                tokio::time::timeout(Duration::from_millis(100), attachment.next_frame(&gateway))
                    .await
            {
                frames.push(frame);
            }
        }
        frames
    })
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn ha_run_writes_follow_the_certified_station_across_gateways() {
    use crate::station_link_tests::certified;
    use reqwest::StatusCode;

    let root = certified::root();
    let owner = certified::credential(&root, "x", 1);
    let other = certified::credential(&root, "y", 2);
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let a = serve_node(pair.a.gateway.clone().secret_trust(certified::trust(&root))).await;
        let b = serve_node(pair.b.gateway.clone().secret_trust(certified::trust(&root))).await;
        let run = "run-ha";
        assert_eq!(
            certified::register(&a.base, &owner, run, None)
                .await
                .status(),
            StatusCode::CREATED,
            "{name}"
        );
        let denied = certified::run_writes(&b.base, &other, run).await;
        assert_eq!(
            denied.each_ref().map(reqwest::Response::status),
            [StatusCode::FORBIDDEN; 3],
            "{name}: lifecycle, terminal, events"
        );
        let accepted = certified::run_writes(&b.base, &owner, run).await;
        assert_eq!(
            accepted.each_ref().map(reqwest::Response::status),
            [StatusCode::ACCEPTED; 3],
            "{name}: lifecycle, terminal, events"
        );
    }
}

/// The sizes in `frames`, in order.
fn sizes(receiver: &mut FrameReceiver, frames: &[Vec<u8>]) -> Vec<(u16, u16)> {
    frames
        .iter()
        .filter_map(|frame| match receiver.accept(frame).unwrap() {
            Some(IncomingFrame::Resize(size)) => Some((size.columns(), size.rows())),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_viewer_at_the_other_gateway_is_told_the_size_of_the_terminal() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-s", Some("x")).await.status(), 201);
        let told_at_a = async |columns, rows| {
            a.gateway
                .publish_terminal_size(STATION, &run_id("run-s"), columns, rows)
                .await
                .unwrap();
        };
        told_at_a(100, 30).await;
        output(a, "run-s", 1).await;
        let mut at_b = attach_at(a, b, b, "run-s", AttachMode::Read).await.unwrap();
        let mut receiver = FrameReceiver::new();
        assert_eq!(sizes(&mut receiver, &at_b.replay), [(100, 30)], "{name}");

        told_at_a(80, 24).await;
        let mut seen = Vec::new();
        let started = Instant::now();
        while seen.is_empty() && started.elapsed() < Duration::from_secs(60) {
            if let Ok(Some(frame)) =
                tokio::time::timeout(Duration::from_millis(100), at_b.next_frame(&b.gateway)).await
            {
                seen.extend(sizes(&mut receiver, &[frame]));
            }
        }
        assert_eq!(seen, [(80, 24)], "{name}");
        b.gateway.disconnect(at_b).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_run_registered_and_published_at_a_is_viewed_at_either_gateway_through_credentials_of_any()
 {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-v", Some("x")).await.status(), 201);
        for sequence in 1..=20 {
            output(a, "run-v", sequence).await;
        }
        // A token minted at A, exchanged at B, the ticket spent at A.
        let at_a = attach_at(a, b, a, "run-v", AttachMode::Read).await.unwrap();
        let (history, gaps) = told(&at_a.replay);
        assert_eq!((history, gaps), ((1..=20).collect::<Vec<_>>(), 0), "{name}");
        let reader_a = reading(at_a, a.gateway.clone(), 30, GUARD);
        // Another gateway's viewer is given the history A holds, then what is live.
        let at_b = attach_at(b, a, b, "run-v", AttachMode::Read).await.unwrap();
        assert_eq!(
            told(&at_b.replay).0,
            (1..=20).collect::<Vec<_>>(),
            "{name}: B is given A's history"
        );
        let reader_b = reading(at_b, b.gateway.clone(), 30, GUARD);
        for sequence in 21..=30 {
            output(a, "run-v", sequence).await;
        }
        let frames = reader_a.await.unwrap();
        assert_eq!(
            told(&frames),
            ((1..=30).collect::<Vec<_>>(), 0),
            "{name}: at A"
        );
        let frames = reader_b.await.unwrap();
        assert_eq!(
            told(&frames),
            ((1..=30).collect::<Vec<_>>(), 0),
            "{name}: at B"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_station_alternating_its_publishes_between_the_gateways_is_seen_whole_and_in_order_at_both()
 {
    // A frame later than `gap_wait` is told with a gap, and a gateway silent for `presence_ttl` is
    // not waited for: a busy machine's writes to disk take longer than either's usual value.
    let mut limits = test_limits();
    limits.relay.gap_wait = ai6::Seconds(Duration::from_secs(20));
    limits.relay.presence_ttl = ai6::Seconds(Duration::from_secs(20));
    let within = Duration::from_secs(60);
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-alt", Some("x")).await.status(), 201);
        output(a, "run-alt", 1).await;
        let at_a = attach_at(a, a, a, "run-alt", AttachMode::Read)
            .await
            .unwrap();
        let at_b = attach_at(a, b, b, "run-alt", AttachMode::Read)
            .await
            .unwrap();
        let readers = [
            ("A", reading(at_a, a.gateway.clone(), 100, within)),
            ("B", reading(at_b, b.gateway.clone(), 100, within)),
        ];
        for sequence in 2..=100 {
            let node = if sequence % 2 == 0 { b } else { a };
            output(node, "run-alt", sequence).await;
        }
        for (node, reader) in readers {
            let frames = reader.await.unwrap();
            assert_eq!(
                told(&frames),
                ((1..=100).collect::<Vec<_>>(), 0),
                "{name}: the viewer at {node} is told each once, in order, with no gap"
            );
        }
    }
}

fn brief() -> crate::LaunchManifest {
    crate::LaunchManifest {
        name: None,
        prompt: "Review the requested change".to_owned(),
        agent_id: Some("technical-officer".to_owned()),
        role_id: None,
        handler_provider: "claude".to_owned(),
        terminal_provider: "pty".to_owned(),
        working_directory: "/work".to_owned(),
        model: None,
        effort: None,
        environment_keys: Vec::new(),
        station_id: "x".to_owned(),
        theater_id: None,
        mode: ai6::ExecutionMode::RemoteHands,
        provenance: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_the_board_at_b_shows_what_a_registered_and_forgetting_at_b_removes_it_at_a() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-board", Some("x")).await.status(), 201);
        a.gateway
            .publish_mission_brief(
                STATION,
                ai6_diptel::OperationId::new("G").unwrap(),
                ai6_diptel::MissionId::new("mission-g").unwrap(),
                brief(),
            )
            .await
            .unwrap();
        a.gateway
            .publish_lifecycle(
                STATION,
                LifecycleEvent {
                    operation_id: ai6_diptel::OperationId::new("G").unwrap(),
                    mission_id: ai6_diptel::MissionId::new("mission-g").unwrap(),
                    run_id: run_id("run-board"),
                    state: RunState::Working,
                    reason: None,
                    sequence: 1,
                },
            )
            .await
            .unwrap();
        let started = Instant::now();
        loop {
            let runs = b.gateway.board_runs().await;
            let missions = b.gateway.board_missions().await;
            let shown = runs.iter().any(|run| {
                run.run_id == "run-board"
                    && run.state.as_deref() == Some("working")
                    && run.sequence == 1
            }) && missions.iter().any(|mission| {
                mission
                    .brief
                    .as_ref()
                    .is_some_and(|held| held.agent_id == brief().agent_id && held.prompt.is_empty())
            });
            if shown {
                break;
            }
            assert!(
                started.elapsed()
                    < if pair.backing == Backing::Postgres {
                        Duration::from_secs(5)
                    } else {
                        Duration::from_secs(2)
                    },
                "{name}: B shows {runs:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        eprintln!(
            "board at B, {name}: {:?} after the frame at A",
            started.elapsed()
        );
        b.gateway.forget_mission("G", "mission-g").await;
        let started = Instant::now();
        loop {
            let runs = a.gateway.board_runs().await;
            let missions = a.gateway.board_missions().await;
            if runs.iter().all(|run| run.run_id != "run-board")
                && missions.iter().all(|mission| mission.brief.is_none())
            {
                break;
            }
            assert!(started.elapsed() < GUARD, "{name}: A still shows {runs:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// What the pair runs by when the poll never comes within a test: the copy of a gateway changes
/// only where the test moves it.
fn unpolled_limits() -> UnexLimits {
    let mut limits = test_limits();
    let minute = ai6::Seconds(Duration::from_secs(60));
    limits.relay.poll = minute;
    limits.relay.presence_every = minute;
    limits.relay.presence_ttl = ai6::Seconds(Duration::from_secs(600));
    limits
}

async fn sync_copies(node: &Node) {
    let relay = Arc::clone(node.gateway.relay().unwrap());
    let share = Arc::clone(node.gateway.shared.as_ref().unwrap());
    tokio::task::spawn_blocking(move || {
        share.runs.sync(&relay).unwrap();
        share.briefs.sync(&relay).unwrap();
        // A Run is listed only while its gateway is known to be up, and the other one may have said
        // so after this one's first round.
        let started = Instant::now();
        while relay.others_up() == 0 {
            assert!(started.elapsed() < GUARD, "the other gateway is not up");
            relay.sync_presence_for_test().unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
    })
    .await
    .unwrap();
}

async fn board_has(node: &Node, run: &str) -> bool {
    node.gateway
        .board_runs()
        .await
        .iter()
        .any(|held| held.run_id == run)
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_mission_deleted_after_the_copy_read_its_run_is_on_no_board_and_stays_off() {
    for pair in pairs(unpolled_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-read", Some("x")).await.status(), 201);
        // The copies have read the Run, live.
        sync_copies(a).await;
        sync_copies(b).await;
        assert!(board_has(a, "run-read").await, "{name}: A lists it before");
        assert!(board_has(b, "run-read").await, "{name}: B lists it before");

        b.gateway.forget_mission("G", "mission-g").await;
        // No poll and no sync since: the delete's own answer is what the board reads.
        assert!(
            !board_has(b, "run-read").await,
            "{name}: B after the delete"
        );
        sync_copies(a).await;
        assert!(!board_has(a, "run-read").await, "{name}: A after its read");
        sync_copies(b).await;
        assert!(
            !board_has(b, "run-read").await,
            "{name}: B never gets it back"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_mission_deleted_after_the_sweep_took_its_run_is_off_the_board() {
    let mut limits = unpolled_limits();
    // No full read of the copy within the test but the delete's own.
    limits.relay.resync = ai6::Seconds(Duration::from_secs(60));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-swept", Some("x")).await.status(), 201);
        sync_copies(b).await;
        assert!(board_has(b, "run-swept").await, "{name}: B lists it before");
        // As the sweep does with a Run whose record has closed.
        pair.registry
            .factor_retain(ai6::RUN_FAMILY, &mut |key, _| key != "run-swept")
            .unwrap();

        b.gateway.forget_mission("G", "mission-g").await;
        assert!(
            !board_has(b, "run-swept").await,
            "{name}: B after the delete"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_mission_deleted_before_any_copy_read_its_run_is_on_no_board_and_stays_off() {
    for pair in pairs(unpolled_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        // Registered at A; neither copy has read it when B, and then A, delete the Mission.
        assert_eq!(register_run(a, "run-unread", Some("x")).await.status(), 201);
        b.gateway.forget_mission("G", "mission-g").await;
        assert_eq!(register_run(a, "run-after", Some("x")).await.status(), 201);
        a.gateway.forget_mission("G", "mission-g").await;
        for node in [a, b] {
            sync_copies(node).await;
            for run in ["run-unread", "run-after"] {
                assert!(!board_has(node, run).await, "{name}: {run} came back");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_mission_held_by_another_stations_run_is_seen_before_this_gateways_copy_reads_it()
{
    for pair in pairs(unpolled_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        // Registered at B for Station x; A's copy has read nothing since.
        assert_eq!(register_run(b, "run-held", Some("x")).await.status(), 201);
        let mission = ai6_diptel::MissionId::new("mission-g").unwrap();
        let other = ai6_diptel::RunId::new("run-other").unwrap();
        // The poller's own reads (its first round may be late on a busy machine) are counted with
        // the decision's, so the cheapest of several says what one costs.
        let mut fewest = u64::MAX;
        for _ in 0..5 {
            let reads = a.relay().stats().reads();
            let held = a
                .gateway
                .mission_held_by_another(&mission, &other, "y")
                .await;
            assert_eq!(held, Ok(true), "{name}: another Station holds the Mission");
            fewest = fewest.min(a.relay().stats().reads() - reads);
        }
        assert_eq!(fewest, 1, "{name}: one Registry read for the decision");
        assert_eq!(
            a.gateway
                .mission_held_by_another(&mission, &other, "x")
                .await,
            Ok(false),
            "{name}: the holder itself"
        );
        let (by_run, _) = a.gateway.mission_claims("mission-g").await.unwrap();
        assert_eq!(
            by_run,
            vec!["G".to_owned()],
            "{name}: the Run names the Mission"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_decision_about_another_gateways_run_is_refused_when_the_registry_does_not_answer()
{
    for pair in pairs(unpolled_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(b, "run-down", Some("x")).await.status(), 201);
        // The copy of A has read the Run: it is what a decision must not be taken from.
        sync_copies(a).await;
        a.relay().reads_fail.store(true, Ordering::SeqCst);
        let mission = ai6_diptel::MissionId::new("mission-g").unwrap();
        let other = ai6_diptel::RunId::new("run-other").unwrap();
        assert_eq!(
            a.gateway
                .mission_held_by_another(&mission, &other, "y")
                .await,
            Err(crate::GatewayError::RelayUnavailable),
            "{name}: the registration"
        );
        assert_eq!(
            a.gateway.mission_claims("mission-g").await,
            Err(crate::GatewayError::RelayUnavailable),
            "{name}: the claims"
        );
        a.relay().reads_fail.store(false, Ordering::SeqCst);
        assert_eq!(
            a.gateway
                .mission_held_by_another(&mission, &other, "y")
                .await,
            Ok(true),
            "{name}: once it answers"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_writer_at_b_is_refused_while_a_connection_at_a_holds_the_lease_and_granted_after_it_closes()
 {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-w", Some("x")).await.status(), 201);
        let writer = attach_at(a, b, a, "run-w", AttachMode::Write)
            .await
            .unwrap();
        let refused = attach_at(b, a, b, "run-w", AttachMode::Write).await;
        assert_eq!(
            refused.unwrap_err(),
            crate::GatewayError::Conflict,
            "{name}"
        );
        // A reader is not a writer.
        assert!(
            attach_at(b, b, b, "run-w", AttachMode::Read).await.is_ok(),
            "{name}"
        );
        a.gateway.disconnect(writer).await;
        let granted = attach_at(b, b, b, "run-w", AttachMode::Write).await;
        assert!(granted.is_ok(), "{name}: {:?}", granted.err());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_token_or_ticket_spent_at_one_gateway_is_refused_at_the_other() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-t", Some("x")).await.status(), 201);
        let token = a
            .gateway
            .issue_attach_token(STATION, grant_of("run-t"))
            .await
            .unwrap();
        let ticket = a.gateway.exchange_attach_token(&token).await.unwrap();
        for node in [a, b] {
            assert_eq!(
                node.gateway
                    .exchange_attach_token(&token)
                    .await
                    .unwrap_err(),
                crate::GatewayError::InvalidCredential,
                "{name}: a token is spent once"
            );
        }
        let attached = b.gateway.attach(&run_id("run-t"), &ticket, 0).await;
        assert!(attached.is_ok(), "{name}: a ticket made at A is spent at B");
        for node in [a, b] {
            assert_eq!(
                node.gateway
                    .attach(&run_id("run-t"), &ticket, 0)
                    .await
                    .unwrap_err(),
                crate::GatewayError::InvalidCredential,
                "{name}: a ticket is spent once"
            );
        }
        // The Registry holds the digests, never the token.
        for (family, secret) in [("gateway-attach", &token), ("gateway-ticket", &ticket)] {
            let held = pair.registry.factor_documents(family).unwrap();
            assert!(
                held.iter()
                    .all(|(key, text)| key != secret && !text.contains(secret.as_str())),
                "{name}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_gateway_alone_with_a_viewer_writes_no_frame_rows_and_a_run_ended_is_refused() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let a = &pair.a;
        assert_eq!(register_run(a, "run-s", Some("x")).await.status(), 201);
        let _viewer = attach_at(a, a, a, "run-s", AttachMode::Read).await.unwrap();
        for sequence in 1..=100 {
            output(a, "run-s", sequence).await;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(
            pair.registry
                .frames_since(&["run:run-s"], 0, 1_000)
                .unwrap()
                .is_empty(),
            "{name}: nobody else shows the Run, so nothing was written"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_registration_conflicts_across_gateways() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-c", Some("x")).await.status(), 201);
        // B holds no copy of the Run: only the Registry says it is X's.
        assert_eq!(
            register_run(b, "run-c", Some("y")).await.status(),
            409,
            "{name}: another Station's"
        );
        let other = reqwest::Client::new()
            .post(format!("{}/v1/station/runs", b.base))
            .bearer_auth(STATION)
            .json(&json!({"operation_id": "L", "mission_id": "mission-g", "run_id": "run-c"}))
            .send()
            .await
            .unwrap();
        assert_eq!(other.status(), 409, "{name}: another Operation's");
        assert_eq!(
            register_run(b, "run-c", Some("x")).await.status(),
            201,
            "{name}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_control_finds_a_mission_a_station_registered_at_the_other_gateway() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-c", Some("x")).await.status(), 201);
        // The Mission is on the board at B, which a cancel there needs to be asked of at all.
        let started = Instant::now();
        let mut status;
        loop {
            status = ask_as_cancel(&pair, b, "cancel-c").await;
            if status != 404 || started.elapsed() > GUARD {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_ne!(
            status, 404,
            "{name}: B knows the Mission a Station registered at A"
        );
    }
}

async fn ask_as_cancel(pair: &Pair, node: &Node, key: &str) -> u16 {
    reqwest::Client::new()
        .post(format!(
            "{}/v1/user/operations/G/missions/mission-g/actions",
            node.base
        ))
        .bearer_auth(&pair.operator)
        .json(&json!({"action": "cancel", "idempotency_key": key}))
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_the_load_of_registering_publishing_and_attaching_is_a_few_writes_each() {
    let mut limits = UnexLimits::default();
    // On a busy machine a frame of the other gateway may be later than the default wait, after
    // which the viewer is told of a gap in its place: here every frame is counted.
    limits.relay.gap_wait = ai6::Seconds(Duration::from_secs(20));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        tokio::time::sleep(Duration::from_secs(2)).await;
        let idle = Instant::now();
        let (idle_a, idle_b) = (counters(a), counters(b));
        tokio::time::sleep(Duration::from_secs(4)).await;
        let took = idle.elapsed();
        eprintln!(
            "run load at idle, {name}: A {:?}/s B {:?}/s (reads, writes)",
            load_since(a, idle_a, took),
            load_since(b, idle_b, took)
        );
        let (before_a, before_b) = (counters(a), counters(b));
        assert_eq!(register_run(a, "run-l", Some("x")).await.status(), 201);
        a.gateway
            .publish_mission_brief(
                STATION,
                ai6_diptel::OperationId::new("G").unwrap(),
                ai6_diptel::MissionId::new("mission-g").unwrap(),
                brief(),
            )
            .await
            .unwrap();
        let (after_register_a, after_register_b) = (counters(a), counters(b));
        eprintln!(
            "registering and a brief, {name}: A {} writes, B {} writes",
            after_register_a.1 - before_a.1,
            after_register_b.1 - before_b.1
        );
        assert!(after_register_a.1 - before_a.1 <= 2 + 1, "{name}");
        let before = (counters(a), counters(b));
        let _writer = attach_at(a, b, a, "run-l", AttachMode::Write)
            .await
            .unwrap();
        let after = (counters(a), counters(b));
        eprintln!(
            "token, ticket, attach with the lease, {name}: A {} reads {} writes, B {} reads {} writes",
            after.0.0 - before.0.0,
            after.0.1 - before.0.1,
            after.1.0 - before.1.0,
            after.1.1 - before.1.1
        );
        assert!(
            after.0.1 - before.0.1 + after.1.1 - before.1.1 <= 6 + 2,
            "{name}"
        );
        let at_b = attach_at(b, b, b, "run-l", AttachMode::Read).await.unwrap();
        let reader = reading(at_b, b.gateway.clone(), 100, GUARD);
        let before = (counters(a), counters(b));
        let started = Instant::now();
        for sequence in 1..=100 {
            let node = if sequence % 2 == 0 { b } else { a };
            output(node, "run-l", sequence).await;
        }
        let frames = reader.await.unwrap();
        assert_eq!(told(&frames).0.len(), 100, "{name}");
        let seconds = started.elapsed().as_secs_f64();
        let after = (counters(a), counters(b));
        eprintln!(
            "100 frames alternating, a viewer at B, {name} in {seconds:.2}s: A {} reads {} writes, B {} reads {} writes",
            after.0.0 - before.0.0,
            after.0.1 - before.0.1,
            after.1.0 - before.1.0,
            after.1.1 - before.1.1
        );
        // Frames are written in batches, one write per flush while somebody watches, not one each.
        assert!(
            after.0.1 - before.0.1 < 100,
            "{name}: A wrote a row batch per frame"
        );
        assert!(
            after.1.1 - before.1.1 < 100,
            "{name}: B wrote a row batch per frame"
        );
    }
}

// Review fixes: guesses, attaching through the user routes, sealed documents, the lease, a dropped
// attach, a burst, a long brief.

fn far_future() -> f64 {
    4_000_000_000.0
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_registration_and_attach_answer_503_without_a_relay_key() {
    for pair in pairs(test_limits()).await {
        let unkeyed = node(pair.registry.clone(), &pair.limits, None).await;
        assert_run_relay_unavailable(&unkeyed, pair.backing.name()).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_registration_and_attach_answer_503_with_a_different_relay_key() {
    for pair in pairs(test_limits()).await {
        pair.a.relay().check_key().unwrap();
        let mismatched = node(pair.registry.clone(), &pair.limits, key_of(9)).await;
        assert_run_relay_unavailable(&mismatched, pair.backing.name()).await;
    }
}

async fn assert_run_relay_unavailable(node: &Node, name: &str) {
    assert_eq!(
        register_run(node, "run-key-status", Some("x"))
            .await
            .status(),
        503,
        "{name}: registration"
    );
    assert_eq!(exchange_over_http(node).await, 503, "{name}: attach");
}

async fn exchange_over_http(node: &Node) -> u16 {
    reqwest::Client::new()
        .post(format!("{}/v1/attach", node.base))
        .header("origin", "https://localhost")
        .header("x-forwarded-proto", "https")
        .json(&json!({"token": "nope"}))
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_attach_tries_changes_when_only_the_unex_limits_are_reloaded() {
    let mut limits = test_limits();
    limits.gateway.attach_tries = 4;
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let a = &pair.a;
        assert_eq!(exchange_over_http(a).await, 401, "{name}: before reload");
        let mut updated = pair.limits.clone();
        updated.gateway.attach_tries = 1;
        a.gateway.config.set_unex_limits(updated.clone());
        assert_eq!(exchange_over_http(a).await, 401, "{name}: first try");
        assert_eq!(
            exchange_over_http(a).await,
            429,
            "{name}: second try at the new limit"
        );
        updated.relay.gap_wait = ai6::Seconds(Duration::from_secs(2));
        a.gateway.config.set_unex_limits(updated);
        assert_eq!(
            exchange_over_http(a).await,
            429,
            "{name}: unrelated settings preserve the count"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_mcp_gateways_share_the_persons_ceiling_on_file() {
    mcp_gateways_share_the_persons_ceiling(Backing::File).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_mcp_gateways_share_the_persons_ceiling_on_sqlite() {
    mcp_gateways_share_the_persons_ceiling(Backing::Sqlite).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_mcp_gateways_share_the_persons_ceiling_on_postgres() {
    mcp_gateways_share_the_persons_ceiling(Backing::Postgres).await;
}

async fn mcp_gateways_share_the_persons_ceiling(backing: Backing) {
    async fn mint(client: &reqwest::Client, node: &Node, operator: &str) -> String {
        let token: ai6::wire::mcp_tokens::McpToken = client
            .post(format!("{}/v1/user/assistant/mcp-tokens", node.base))
            .bearer_auth(operator)
            .json(&json!({"kind": "session"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        token.token
    }

    let mut limits = test_limits();
    limits.gateway.mcp_requests_per_minute = Some(1);
    let client = reqwest::Client::new();
    let Some(pair) = pair(backing, limits).await else {
        eprintln!(
            "skipped the {} case: AI6_TEST_POSTGRES_URL is not set",
            backing.name()
        );
        return;
    };
    let a = mint(&client, &pair.a, &pair.operator).await;
    let b = mint(&client, &pair.b, &pair.operator).await;
    let ping = |node: &Node, token: &str| {
        client
            .post(format!("{}/v1/mcp", node.base))
            .bearer_auth(token)
            .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}))
            .send()
    };
    let (a, b) = tokio::join!(ping(&pair.a, &a), ping(&pair.b, &b));
    let mut statuses = [a.unwrap().status().as_u16(), b.unwrap().status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 429], "{}", pair.backing.name());
}

/// A session token for `/v1/mcp`, made by the operator at `node`.
async fn mint_mcp_session(
    client: &reqwest::Client,
    node: &Node,
    operator: &str,
) -> ai6::wire::mcp_tokens::McpToken {
    client
        .post(format!("{}/v1/user/assistant/mcp-tokens", node.base))
        .bearer_auth(operator)
        .json(&json!({"kind": "session"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// The status `/v1/mcp` of `node` answers a `ping` sent with `token`.
async fn mcp_ping(client: &reqwest::Client, node: &Node, token: &str) -> u16 {
    client
        .post(format!("{}/v1/mcp", node.base))
        .bearer_auth(token)
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}))
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_mcp_a_session_token_revoked_at_one_gateway_stops_at_the_other_on_file() {
    mcp_session_token_revoked_at_the_other_gateway(Backing::File).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_mcp_a_session_token_revoked_at_one_gateway_stops_at_the_other_on_sqlite() {
    mcp_session_token_revoked_at_the_other_gateway(Backing::Sqlite).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_mcp_a_session_token_revoked_at_one_gateway_stops_at_the_other_on_postgres() {
    mcp_session_token_revoked_at_the_other_gateway(Backing::Postgres).await;
}

async fn mcp_session_token_revoked_at_the_other_gateway(backing: Backing) {
    let client = reqwest::Client::new();
    let Some(pair) = pair(backing, test_limits()).await else {
        eprintln!(
            "skipped the {} case: AI6_TEST_POSTGRES_URL is not set",
            backing.name()
        );
        return;
    };
    let name = pair.backing.name();
    let minted = mint_mcp_session(&client, &pair.a, &pair.operator).await;
    // Made at A, it is a token at B too.
    assert_eq!(
        mcp_ping(&client, &pair.a, &minted.token).await,
        200,
        "{name}"
    );
    assert_eq!(
        mcp_ping(&client, &pair.b, &minted.token).await,
        200,
        "{name}"
    );
    let revoked = client
        .delete(format!(
            "{}/v1/user/assistant/mcp-tokens/{}",
            pair.b.base, minted.id
        ))
        .bearer_auth(&pair.operator)
        .send()
        .await
        .unwrap();
    assert_eq!(revoked.status().as_u16(), 200, "{name}: revoked at B");
    // At once, at the gateway that made it and at the one that revoked it.
    assert_eq!(
        mcp_ping(&client, &pair.a, &minted.token).await,
        401,
        "{name}"
    );
    assert_eq!(
        mcp_ping(&client, &pair.b, &minted.token).await,
        401,
        "{name}"
    );
    let again = client
        .delete(format!(
            "{}/v1/user/assistant/mcp-tokens/{}",
            pair.a.base, minted.id
        ))
        .bearer_auth(&pair.operator)
        .send()
        .await
        .unwrap();
    assert_eq!(
        again.status().as_u16(),
        404,
        "{name}: nothing left to revoke"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_mcp_the_session_token_cap_counts_across_gateways_on_file() {
    mcp_session_token_cap_counts_across_gateways(Backing::File).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_mcp_the_session_token_cap_counts_across_gateways_on_sqlite() {
    mcp_session_token_cap_counts_across_gateways(Backing::Sqlite).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_mcp_the_session_token_cap_counts_across_gateways_on_postgres() {
    mcp_session_token_cap_counts_across_gateways(Backing::Postgres).await;
}

async fn mcp_session_token_cap_counts_across_gateways(backing: Backing) {
    let client = reqwest::Client::new();
    let Some(pair) = pair(backing, test_limits()).await else {
        eprintln!(
            "skipped the {} case: AI6_TEST_POSTGRES_URL is not set",
            backing.name()
        );
        return;
    };
    let name = pair.backing.name();
    let cap = usize::try_from(
        pair.a
            .gateway
            .assistant()
            .unwrap()
            .config()
            .session_tokens()
            .get()
            .unwrap(),
    )
    .unwrap();
    // Made one after the other, alternately at A and at B: more than the cap in all, though no
    // gateway made more than it.
    let mut minted = Vec::new();
    for round in 0..cap + 2 {
        let node = if round % 2 == 0 { &pair.a } else { &pair.b };
        minted.push(mint_mcp_session(&client, node, &pair.operator).await);
    }
    for (round, token) in minted.iter().enumerate() {
        let expected = if round < 2 { 401 } else { 200 };
        // Asked at the gateway that did not make it.
        let node = if round % 2 == 0 { &pair.b } else { &pair.a };
        assert_eq!(
            mcp_ping(&client, node, &token.token).await,
            expected,
            "{name}: token {round}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_guess_at_a_token_or_ticket_writes_nothing_to_the_registry_and_an_address_is_held_off()
 {
    let mut limits = test_limits();
    // Nothing else writes while the guesses are made.
    limits.relay.presence_every = ai6::Seconds(Duration::from_secs(3_600));
    limits.relay.presence_ttl = ai6::Seconds(Duration::from_secs(7_200));
    limits.gateway.attach_tries = 5;
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-g1", Some("x")).await.status(), 201);
        tokio::time::sleep(Duration::from_millis(500)).await;
        let before = (counters(a).1, counters(b).1);
        for round in 0..20 {
            for node in [a, b] {
                assert_eq!(
                    node.gateway
                        .exchange_attach_token(&format!("no-such-token-{round}"))
                        .await
                        .unwrap_err(),
                    crate::GatewayError::InvalidCredential,
                    "{name}"
                );
                assert_eq!(
                    node.gateway
                        .attach(&run_id("run-g1"), &format!("no-such-ticket-{round}"), 0)
                        .await
                        .unwrap_err(),
                    crate::GatewayError::InvalidCredential,
                    "{name}"
                );
            }
        }
        assert_eq!(
            (counters(a).1, counters(b).1),
            before,
            "{name}: eighty wrong guesses were no write to the Registry"
        );
        // And an address is counted whatever it names.
        let mut statuses = Vec::new();
        for _ in 0..8 {
            statuses.push(
                reqwest::Client::new()
                    .post(format!("{}/v1/attach", a.base))
                    .header("origin", "https://localhost")
                    .header("x-forwarded-proto", "https")
                    .json(&json!({"token": "nope"}))
                    .send()
                    .await
                    .unwrap()
                    .status()
                    .as_u16(),
            );
        }
        assert_eq!(statuses, [401, 401, 401, 401, 401, 429, 429, 429], "{name}");
        assert_eq!(
            (counters(a).1, counters(b).1),
            before,
            "{name}: nor were those"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_person_attaches_through_the_user_route_to_a_run_another_gateway_registered() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-u2", Some("x")).await.status(), 201);
        for mode in ["read", "write"] {
            let minted = reqwest::Client::new()
                .post(format!("{}/v1/user/attach-grants", b.base))
                .bearer_auth(&pair.operator)
                .json(&json!({
                    "operation_id": "G", "mission_id": "mission-g", "run_id": "run-u2", "mode": mode
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(minted.status(), 200, "{name}: {mode} minted at B");
            let token = minted.json::<Value>().await.unwrap()["token"]
                .as_str()
                .unwrap()
                .to_owned();
            let ticket = a.gateway.exchange_attach_token(&token).await.unwrap();
            let attached = b.gateway.attach(&run_id("run-u2"), &ticket, 0).await;
            assert!(attached.is_ok(), "{name}: {mode}: {:?}", attached.err());
        }
        // What the browser link asks before it opens a Run: the Run is found, and judged by what
        // it is.
        let person = crate::resolve_user(&b.gateway, &pair.operator)
            .await
            .ok()
            .unwrap();
        assert!(
            crate::authorize_attachment(&b.gateway, person.clone(), &grant_of("run-u2"))
                .await
                .is_ok(),
            "{name}"
        );
        let mut other = grant_of("run-u2");
        other.mission_id = ai6_diptel::MissionId::new("mission-l").unwrap();
        assert_eq!(
            crate::authorize_attachment(&b.gateway, person, &other)
                .await
                .unwrap_err()
                .status,
            403,
            "{name}"
        );
        assert_eq!(
            b.gateway
                .run_identity(&run_id("run-u2"))
                .await
                .map(|held| held.0.to_string()),
            Some("G".to_owned()),
            "{name}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_document_written_without_the_key_is_no_ticket_no_run_and_no_lease() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-f", Some("x")).await.status(), 201);
        let plant = |family: &str, key: &str, text: Value| {
            pair.registry
                .factor_update(family, key, &mut |_| {
                    Ok(ai6::directorates::registry::factors::FactorChange::Put(
                        text.to_string(),
                    ))
                })
                .unwrap();
        };
        // A ticket for a write attach that nobody minted.
        plant(
            "gateway-ticket",
            &crate::run_share::digest("forged-ticket"),
            json!({"operation": "G", "mission": "mission-g", "run": "run-f", "mode": "write", "expires": far_future()}),
        );
        for node in [a, b] {
            assert_eq!(
                node.gateway
                    .attach(&run_id("run-f"), "forged-ticket", 0)
                    .await
                    .unwrap_err(),
                crate::GatewayError::InvalidCredential,
                "{name}"
            );
        }
        // A Run of another Operation under a name no gateway registered.
        plant(
            "gateway-run",
            "run-forged",
            json!({"operation": "L", "mission": "mission-l", "registered_at": 1.0,
                   "registered_by": a.relay().instance(), "lifecycle": {"state": "working", "sequence": 9, "at": 1.0}}),
        );
        tokio::time::sleep(Duration::from_millis(400)).await;
        for node in [a, b] {
            assert!(
                node.gateway
                    .board_runs()
                    .await
                    .iter()
                    .all(|run| run.run_id != "run-forged"),
                "{name}: not on the board"
            );
        }
        // So the name is free to the Operation that registers it.
        assert_eq!(
            register_run(b, "run-forged", Some("x")).await.status(),
            201,
            "{name}"
        );
        // A holder nobody sealed that names a gateway that is up holds nobody out: it is taken over.
        let lease = crate::run_share::write_lease_name("run-f");
        pair.registry
            .lease_acquire(
                &lease,
                &format!("forged@{}", a.relay().instance()),
                far_future_ttl(),
                &|_| false,
            )
            .unwrap()
            .unwrap();
        let granted = attach_at(b, b, b, "run-f", AttachMode::Write).await;
        assert!(granted.is_ok(), "{name}: {:?}", granted.err());
        let held = pair.registry.lease_current(&lease).unwrap().unwrap();
        assert!(
            held.holder.contains(&format!("@{}~", b.relay().instance())),
            "{name}: {held:?}"
        );
        assert_eq!(held.term, 2, "{name}: the takeover moved the term");
        // And a real one, of a gateway that is up, holds the Run against another gateway's writer.
        let refused_as_real = attach_at(a, a, a, "run-f", AttachMode::Write).await;
        assert_eq!(
            refused_as_real.unwrap_err(),
            crate::GatewayError::Conflict,
            "{name}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_write_lease_holder_that_was_changed_holds_nobody_out() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        // One byte changed in the connection the holder names, and one in its seal: what the seal
        // was made over no longer reads the same, so a gateway that is up holds nobody out.
        for round in 0..2 {
            let run = format!("run-t{round}");
            assert_eq!(register_run(a, &run, Some("x")).await.status(), 201);
            let lease = crate::run_share::write_lease_name(&run);
            let granted = attach_at(b, b, b, &run, AttachMode::Write).await;
            assert!(granted.is_ok(), "{name}: {:?}", granted.err());
            // The holder is real: a writer at the other gateway is held out.
            let refused = attach_at(a, a, a, &run, AttachMode::Write).await;
            assert_eq!(
                refused.unwrap_err(),
                crate::GatewayError::Conflict,
                "{name}"
            );
            let real = pair.registry.lease_current(&lease).unwrap().unwrap();
            let at = if round == 0 {
                0
            } else {
                real.holder.rfind('~').unwrap() + 5
            };
            let mut changed = real.holder.clone().into_bytes();
            changed[at] = if changed[at] == b'A' { b'B' } else { b'A' };
            let changed = String::from_utf8(changed).unwrap();
            assert!(pair.registry.lease_release(&lease, &real.holder).unwrap());
            pair.registry
                .lease_acquire(&lease, &changed, far_future_ttl(), &|_| false)
                .unwrap()
                .unwrap();
            let granted = attach_at(a, a, a, &run, AttachMode::Write).await;
            assert!(
                granted.is_ok(),
                "{name}: a changed holder (round {round}) holds nobody out: {:?}",
                granted.err()
            );
            let held = pair.registry.lease_current(&lease).unwrap().unwrap();
            assert_ne!(held.holder, changed, "{name}");
            assert!(
                held.holder.contains(&format!("@{}~", a.relay().instance())),
                "{name}: {held:?}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_gateway_that_has_read_no_presence_yet_does_not_take_a_live_writers_lease() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-np", Some("x")).await.status(), 201);
        let writer = attach_at(b, b, b, "run-np", AttachMode::Write)
            .await
            .unwrap();
        // A has not read B's presence: its copy has no entry for B, which is up.
        a.relay().forget_presence_for_test();
        assert!(!a.relay().is_up(b.relay().instance()), "{name}");
        let refused = attach_at(a, a, a, "run-np", AttachMode::Write).await;
        assert_eq!(
            refused.unwrap_err(),
            crate::GatewayError::Conflict,
            "{name}: B is up and holds the lease"
        );
        let lease = crate::run_share::write_lease_name("run-np");
        let held = pair.registry.lease_current(&lease).unwrap().unwrap();
        assert!(
            held.holder.contains(&format!("@{}~", b.relay().instance())),
            "{name}: {held:?}"
        );
        b.gateway.disconnect(writer).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_gateway_that_stopped_loses_its_write_lease_though_the_taker_read_no_presence() {
    let limits = test_limits();
    let ttl = limits.relay.presence_ttl.0;
    for pair in pairs(limits.clone()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-sp", Some("x")).await.status(), 201);
        let _writer = attach_at(b, b, b, "run-sp", AttachMode::Write)
            .await
            .unwrap();
        // B stops saying it is up, and A reads nothing about it.
        b.relay().go_silent_for_test();
        a.relay().forget_presence_for_test();
        let held_out = attach_at(a, a, a, "run-sp", AttachMode::Write).await;
        assert_eq!(
            held_out.unwrap_err(),
            crate::GatewayError::Conflict,
            "{name}: B said it was up a moment ago"
        );
        tokio::time::sleep(ttl + Duration::from_millis(300)).await;
        let granted = attach_at(a, a, a, "run-sp", AttachMode::Write).await;
        assert!(granted.is_ok(), "{name}: {:?}", granted.err());
        let lease = crate::run_share::write_lease_name("run-sp");
        let held = pair.registry.lease_current(&lease).unwrap().unwrap();
        assert!(
            held.holder.contains(&format!("@{}~", a.relay().instance())),
            "{name}: {held:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_the_lease_of_a_stopped_gateway_is_taken_only_within_the_tries_set() {
    let mut limits = test_limits();
    limits.relay.presence_ttl = ai6::Seconds(Duration::from_secs(1));
    limits.relay.holder_tries = 1;
    let pair = pair(Backing::File, limits.clone()).await.unwrap();
    let (a, b) = (&pair.a, &pair.b);
    assert_eq!(register_run(a, "run-ht", Some("x")).await.status(), 201);
    let _writer = attach_at(b, b, b, "run-ht", AttachMode::Write)
        .await
        .unwrap();
    b.relay().go_silent_for_test();
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    a.relay().forget_presence_for_test();
    let refused = attach_at(a, a, a, "run-ht", AttachMode::Write).await;
    assert_eq!(
        refused.unwrap_err(),
        crate::GatewayError::Conflict,
        "the one try learns B is gone and takes nothing"
    );
    limits.relay.holder_tries = 2;
    a.gateway.config.set_unex_limits(limits);
    let granted = attach_at(a, a, a, "run-ht", AttachMode::Write).await;
    assert!(granted.is_ok(), "{:?}", granted.err());
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_mission_is_claimed_by_a_run_of_a_gateway_that_is_up_though_the_asker_read_no_presence()
 {
    let limits = test_limits();
    let ttl = limits.relay.presence_ttl.0;
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(b, "run-mc", Some("x")).await.status(), 201);
        let started = Instant::now();
        while a
            .gateway
            .mission_claims("mission-g")
            .await
            .unwrap()
            .0
            .is_empty()
        {
            assert!(started.elapsed() < GUARD, "{name}: A never listed B's Run");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        // A has read nothing of B, which is up: its Run still names the Mission.
        a.relay().forget_presence_for_test();
        assert!(!a.relay().is_up(b.relay().instance()), "{name}");
        let (by_run, _) = a.gateway.mission_claims("mission-g").await.unwrap();
        assert_eq!(by_run, vec!["G".to_owned()], "{name}: a gateway that is up");
        // Once B stops saying it is up, its Run names nothing.
        b.relay().go_silent_for_test();
        tokio::time::sleep(ttl + Duration::from_millis(300)).await;
        let (by_run, _) = a.gateway.mission_claims("mission-g").await.unwrap();
        assert!(
            by_run.is_empty(),
            "{name}: a gateway that stopped: {by_run:?}"
        );
    }
}

fn far_future_ttl() -> Duration {
    Duration::from_secs(3_600)
}

fn plant_text(pair: &Pair, family: &str, key: &str, text: String) {
    pair.registry
        .factor_update(family, key, &mut |_| {
            Ok(ai6::directorates::registry::factors::FactorChange::Put(
                text.clone(),
            ))
        })
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_two_writers_at_one_gateway_at_once_are_not_both_granted() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-2w", Some("x")).await.status(), 201);
        for round in 0..5 {
            let run = format!("run-2w-{round}");
            assert_eq!(register_run(a, &run, Some("x")).await.status(), 201);
            let (first, second) = tokio::join!(
                attach_at(a, a, a, &run, AttachMode::Write),
                attach_at(a, a, a, &run, AttachMode::Write)
            );
            let granted = [first.is_ok(), second.is_ok()];
            assert_eq!(
                granted.iter().filter(|granted| **granted).count(),
                1,
                "{name}: round {round}: {granted:?}"
            );
            // The one that holds the lease holds it for the other gateway too: the one refused did
            // not take it away.
            let elsewhere = attach_at(b, b, b, &run, AttachMode::Write).await;
            assert_eq!(
                elsewhere.unwrap_err(),
                crate::GatewayError::Conflict,
                "{name}: round {round}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_an_attach_dropped_half_way_gives_back_its_place_and_its_lease() {
    let mut limits = test_limits();
    limits.relay.presence_ttl = ai6::Seconds(Duration::from_secs(3_600));
    limits.relay.catch_up = ai6::Seconds(Duration::from_secs(60));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        assert_eq!(register_run(a, "run-m2", Some("x")).await.status(), 201);
        output(a, "run-m2", 1).await;
        // A gateway that ingests the Run, is up, and never answers.
        plant_text(
            &pair,
            "gateway-presence",
            "ghost",
            json!({"instance": "ghost", "started_at": 1.0, "seen": far_future(), "public_origin": ""}).to_string(),
        );
        a.gateway.plant_ingestor(&run_id("run-m2"), "ghost").await;
        let token = b
            .gateway
            .issue_attach_token(STATION, grant_of("run-m2"))
            .await
            .unwrap();
        let ticket = b.gateway.exchange_attach_token(&token).await.unwrap();
        let gateway = b.gateway.clone();
        let attaching = tokio::spawn(async move {
            gateway
                .attach(&run_id("run-m2"), &ticket, 0)
                .await
                .map(|_| ())
        });
        // Until it holds the lease and waits for the ghost.
        let started = Instant::now();
        while pair
            .registry
            .lease_current(&crate::run_share::write_lease_name("run-m2"))
            .unwrap()
            .is_none()
        {
            assert!(started.elapsed() < GUARD, "{name}: no lease was taken");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!attaching.is_finished(), "{name}: it waits for the ghost");
        attaching.abort();
        let _ = attaching.await;
        let started = Instant::now();
        loop {
            let watching = b
                .gateway
                .inner
                .lock()
                .await
                .runs
                .get(&run_id("run-m2"))
                .map(|run| (run.watching, run.lease.is_some()));
            let leased = pair
                .registry
                .lease_current(&crate::run_share::write_lease_name("run-m2"))
                .unwrap()
                .is_some();
            if watching == Some((0, false)) && !leased {
                break;
            }
            assert!(
                started.elapsed() < GUARD,
                "{name}: place and lease are still held: {watching:?} {leased}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_aborting_during_the_registry_lease_take_gives_back_the_lease() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let a = &pair.a;
        let run = "run-lease-in-flight";
        assert_eq!(register_run(a, run, Some("x")).await.status(), 201);
        let gateway = a.gateway.clone();
        let token = gateway
            .issue_attach_token(STATION, grant_of(run))
            .await
            .unwrap();
        let ticket = gateway.exchange_attach_token(&token).await.unwrap();
        let entered = Arc::new(tokio::sync::Notify::new());
        let finished = Arc::new(tokio::sync::Notify::new());
        let (resume, paused) = tokio::sync::oneshot::channel();
        let relay = gateway.relay().unwrap();
        *relay.pause_lease_take.lock().unwrap() = Some(crate::relay::PauseLeaseTake {
            entered: entered.clone(),
            resume: paused,
            finished: finished.clone(),
        });
        let attaching = tokio::spawn(async move { gateway.attach(&run_id(run), &ticket, 0).await });
        tokio::time::timeout(GUARD, entered.notified())
            .await
            .unwrap();
        let lease = || {
            pair.registry
                .lease_current(&crate::run_share::write_lease_name(run))
                .unwrap()
        };
        assert!(lease().is_none(), "{name}: the lease take is still paused");
        attaching.abort();
        assert!(attaching.await.unwrap_err().is_cancelled(), "{name}");
        // Allow cleanup to reach the Registry if it races ahead of the paused write.
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert!(
            resume.send(()).is_ok(),
            "{name}: the take left the barrier early"
        );
        tokio::time::timeout(GUARD, finished.notified())
            .await
            .unwrap();
        let started = Instant::now();
        while lease().is_some() {
            assert!(
                started.elapsed() < GUARD,
                "{name}: the cancelled take left a Registry lease"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_dropping_an_unserved_attachment_releases_its_viewer_and_lease() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let a = &pair.a;
        let run = run_id("run-unserved");
        assert_eq!(register_run(a, run.as_str(), Some("x")).await.status(), 201);
        let counts = || async {
            let inner = a.gateway.inner.lock().await;
            let held = inner.runs.get(&run).unwrap();
            (held.active_clients, held.watching, held.feeding)
        };
        let lease = || {
            pair.registry
                .lease_current(&crate::run_share::write_lease_name(run.as_str()))
                .unwrap()
        };
        let before = counts().await;
        let before_lease = lease();
        let attachment = writer_at(a, run.as_str()).await;
        assert_eq!(counts().await, (1, 1, true), "{name}");
        assert!(lease().is_some(), "{name}");
        drop(attachment);
        let started = Instant::now();
        loop {
            let current = counts().await;
            let current_lease = lease();
            if current == before && current_lease == before_lease {
                break;
            }
            assert!(
                started.elapsed() < GUARD,
                "{name}: an unserved attachment still holds {current:?}, lease: {}",
                current_lease.is_some()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_burst_reaches_a_viewer_that_fell_behind_its_queue() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let a = &pair.a;
        assert_eq!(register_run(a, "run-burst", Some("x")).await.status(), 201);
        let mut viewer = attach_at(a, a, a, "run-burst", AttachMode::Read)
            .await
            .unwrap();
        // The default queue holds eight; the viewer reads none of a hundred until they are all in.
        for sequence in 1..=100 {
            output(a, "run-burst", sequence).await;
        }
        let mut frames = viewer.replay.clone();
        while told(&frames).0.len() < 100 {
            let frame = tokio::time::timeout(Duration::from_secs(5), viewer.next_frame(&a.gateway))
                .await
                .unwrap_or_else(|_| panic!("{name}: stuck at {}", told(&frames).0.len()))
                .expect("the Run is there");
            frames.push(frame);
        }
        assert_eq!(told(&frames), ((1..=100).collect::<Vec<_>>(), 0), "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_lag_recovery_survives_cancelling_next_frame_in_select() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let a = &pair.a;
        let run = "run-lag-select";
        assert_eq!(register_run(a, run, Some("x")).await.status(), 201);
        output(a, run, 1).await;
        let mut viewer = attach_at(a, a, a, run, AttachMode::Read).await.unwrap();
        for sequence in 2..=24 {
            output(a, run, sequence).await;
        }
        // next_frame observes Lagged and blocks on the Run's lock during resubscription.
        let inner = a.gateway.inner.lock().await;
        tokio::task::yield_now().await;
        tokio::select! {
            biased;
            frame = viewer.next_frame(&a.gateway) => panic!("{name}: recovery did not wait for the lock: {frame:?}"),
            () = std::future::ready(()) => {}
        }
        assert_eq!(
            viewer.events.len(),
            a.gateway.config.limits.fanout_capacity,
            "{name}: Lagged was consumed while the lock was held"
        );
        drop(inner);
        let frame = tokio::time::timeout(GUARD, viewer.next_frame(&a.gateway))
            .await
            .unwrap()
            .unwrap();
        let mut frames = viewer.replay.clone();
        frames.push(frame);
        assert_eq!(
            told(&frames),
            (vec![1, 2], 0),
            "{name}: a dropped future skipped frames"
        );
        let frames = reading(viewer, a.gateway.clone(), 23, GUARD).await.unwrap();
        let expected = std::iter::once(1).chain(3..=24).collect::<Vec<_>>();
        assert_eq!(told(&frames), (expected, 0), "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_remote_board_brief_gets_its_prompt_from_the_filed_mission() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        let filed: ai6::Brief = serde_json::from_value(json!({
            "title": "Inspect the test stand",
            "body": "Read the sensor history.",
            "operation": "G",
        }))
        .unwrap();
        let filed = pair
            .registry
            .enter_brief(&filed, &ai6::MissionEntry::person(Some("G")))
            .unwrap();
        let mission = filed.key();
        let mut launch = brief();
        launch.prompt = filed.prompt();
        let registered = reqwest::Client::new()
            .post(format!("{}/v1/station/runs", a.base))
            .bearer_auth(STATION)
            .json(&json!({
                "operation_id": "G",
                "mission_id": mission,
                "run_id": "run-prompt",
                "station": "x",
                "mission": launch,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(registered.status(), 201, "{name}");
        let started = Instant::now();
        loop {
            if let Some(shown) = b
                .gateway
                .board_missions()
                .await
                .into_iter()
                .find(|shown| shown.mission_id == mission)
                .and_then(|shown| shown.brief)
            {
                assert_eq!(shown.prompt, filed.prompt(), "{name}: B's filed prompt");
                break;
            }
            assert!(
                started.elapsed() < GUARD,
                "{name}: B did not list the brief"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_a_long_brief_does_not_fail_a_registration() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        let mut long = brief();
        long.prompt = "x".repeat(40 * 1024);
        let registered = reqwest::Client::new()
            .post(format!("{}/v1/station/runs", a.base))
            .bearer_auth(STATION)
            .json(&json!({
                "operation_id": "G", "mission_id": "mission-g", "run_id": "run-big",
                "station": "x", "mission": long,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(registered.status(), 201, "{name}");
        // The other gateway shows the brief without its prompt.
        let started = Instant::now();
        loop {
            let missions = b.gateway.board_missions().await;
            if let Some(shown) = missions.iter().find_map(|mission| mission.brief.clone()) {
                assert_eq!(shown.agent_id, brief().agent_id, "{name}");
                assert!(shown.prompt.len() < 1024, "{name}");
                break;
            }
            assert!(started.elapsed() < GUARD, "{name}: no brief at B");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_the_sweep_keeps_a_live_run_after_its_registering_gateway_lapses() {
    let mut limits = test_limits();
    limits.relay.resync = ai6::Seconds(Duration::from_millis(150));
    limits.relay.presence_ttl = ai6::Seconds(Duration::from_millis(500));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        let registering = a.gateway.relay().unwrap().instance();
        let sweeping = b.gateway.relay().unwrap();
        assert_eq!(register_run(a, "run-live", Some("x")).await.status(), 201);
        let started = Instant::now();
        while !sweeping.is_up(registering) {
            assert!(started.elapsed() < GUARD, "{name}: A never came up");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut paused = pair.limits.clone();
        paused.relay.presence_every = ai6::Seconds(Duration::from_secs(3_600));
        a.gateway.config.set_unex_limits(paused);
        let started = Instant::now();
        while sweeping.is_up(registering) {
            assert!(started.elapsed() < GUARD, "{name}: A never lapsed");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(pair.limits.relay.presence_ttl.0).await;
        assert!(
            pair.registry
                .factor_get(ai6::RUN_FAMILY, "run-live")
                .unwrap()
                .is_some(),
            "{name}: the sweep deleted a live Run"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_ingest_restores_a_missing_document_from_the_live_copy() {
    let mut limits = test_limits();
    limits.relay.resync = ai6::Seconds(Duration::from_millis(200));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let a = &pair.a;
        let run = "run-repair";
        let grant = grant_of(run);
        assert_eq!(register_run(a, run, Some("x")).await.status(), 201);
        output(a, run, 1).await;
        a.gateway
            .publish_lifecycle(
                STATION,
                LifecycleEvent {
                    operation_id: grant.operation_id,
                    mission_id: grant.mission_id,
                    run_id: grant.run_id,
                    state: RunState::Working,
                    reason: None,
                    sequence: 2,
                },
            )
            .await
            .unwrap();
        let relay = a.gateway.relay().unwrap();
        let share = a.gateway.shared.as_ref().unwrap();
        let started = Instant::now();
        while !share
            .runs
            .peek(run, |doc| {
                doc.ingest.iter().any(|id| id == relay.instance())
            })
            .unwrap_or(false)
        {
            assert!(
                started.elapsed() < GUARD,
                "{name}: the mirror missed A's announcement"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        pair.registry
            .factor_retain(ai6::RUN_FAMILY, &mut |key, _| key != run)
            .unwrap();
        let started = Instant::now();
        while share.runs.peek(run, |_| ()).is_some() {
            assert!(
                started.elapsed() < GUARD,
                "{name}: the mirror still holds the Run"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        output(a, run, 3).await;
        let text = relay
            .doc_get(ai6::RUN_FAMILY, run)
            .unwrap()
            .expect("ingest restored the Run document");
        let doc: crate::run_share::RunDoc = serde_json::from_str(&text).unwrap();
        assert_eq!(
            (&*doc.operation, &*doc.mission, doc.station.as_deref()),
            ("G", "mission-g", Some("x")),
            "{name}"
        );
        assert_eq!(doc.ingest, [relay.instance()], "{name}");
        assert_eq!(
            doc.schemas.keys().map(String::as_str).collect::<Vec<_>>(),
            ["1", "2"],
            "{name}"
        );
        assert_eq!(doc.lifecycle.unwrap().sequence, 2, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_run_the_sweep_removes_the_document_of_a_run_whose_record_closed() {
    let mut limits = test_limits();
    limits.relay.resync = ai6::Seconds(Duration::from_secs(1));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let a = &pair.a;
        let register = |run: &str, mission: &str| {
            reqwest::Client::new()
                .post(format!("{}/v1/station/runs", a.base))
                .bearer_auth(STATION)
                .json(&json!({"operation_id": "G", "mission_id": mission, "run_id": run, "station": "x"}))
                .send()
        };
        assert_eq!(register("run-m-sw", "m-sw").await.unwrap().status(), 201);
        assert_eq!(
            register("run-m-keep", "m-keep").await.unwrap().status(),
            201
        );
        crate::board_tests::record(&*pair.registry, "m-sw", "G", "done", ai6::RunStatus::Ended);
        let started = Instant::now();
        loop {
            let held = pair.registry.factor_documents("gateway-run").unwrap();
            if held.len() == 1 {
                assert_eq!(held[0].0, "run-m-keep", "{name}");
                break;
            }
            assert!(
                started.elapsed() < GUARD,
                "{name}: {} run documents",
                held.len()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

// --- Run attach across gateways ---

type AttachSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn attach_connect(node: &Node, hello: Value) -> AttachSocket {
    let url = format!("{}/v1/socket/attach", node.base.replacen("http", "ws", 1));
    let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    futures_util::SinkExt::send(
        &mut socket,
        tokio_tungstenite::tungstenite::Message::Text(hello.to_string().into()),
    )
    .await
    .unwrap();
    socket
}

async fn attach_receive_raw(socket: &mut AttachSocket) -> tokio_tungstenite::tungstenite::Message {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::Message as WsMessage;
    loop {
        let message = tokio::time::timeout(Duration::from_secs(20), socket.next())
            .await
            .expect("the gateway answers")
            .expect("the socket is open")
            .unwrap();
        match message {
            WsMessage::Text(_) | WsMessage::Close(_) => return message,
            _ => {}
        }
    }
}

async fn attach_receive(socket: &mut AttachSocket) -> Value {
    use tokio_tungstenite::tungstenite::Message as WsMessage;
    match attach_receive_raw(socket).await {
        WsMessage::Text(text) => serde_json::from_str(&text).unwrap(),
        WsMessage::Close(_) => json!({"type": "closed"}),
        _ => unreachable!(),
    }
}

async fn attach_poll(
    node: &Node,
    station: &str,
    wait_ms: u64,
) -> Vec<ai6::directorates::section_00::hub::HubCommand> {
    let response = reqwest::Client::new()
        .get(format!(
            "{}/v1/station/hub/next?station={station}&wait_ms={wait_ms}",
            node.base
        ))
        .bearer_auth(STATION)
        .send()
        .await
        .unwrap();
    if response.status() == reqwest::StatusCode::NO_CONTENT {
        return Vec::new();
    }
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    response.json().await.unwrap()
}

async fn attach_deliver(
    node: &Node,
    station: &str,
    target: &ai6::directorates::section_00::hub::RunTarget,
    frames: Vec<ai6::directorates::section_00::hub::HubFrame>,
) -> reqwest::StatusCode {
    let delivery =
        ai6::directorates::section_00::hub::HubDelivery::new(station, target.clone(), frames);
    reqwest::Client::new()
        .post(format!("{}/v1/station/hub/frames", node.base))
        .bearer_auth(STATION)
        .json(&delivery)
        .send()
        .await
        .unwrap()
        .status()
}

/// As [`attach_deliver`], sent again while it is told to try again, as a Station does: a client's
/// watch may have lapsed for a moment on a busy machine.
async fn attach_deliver_again(
    node: &Node,
    station: &str,
    target: &ai6::directorates::section_00::hub::RunTarget,
    frames: Vec<ai6::directorates::section_00::hub::HubFrame>,
) -> reqwest::StatusCode {
    let started = Instant::now();
    loop {
        let answered = attach_deliver(node, station, target, frames.clone()).await;
        if answered != reqwest::StatusCode::SERVICE_UNAVAILABLE
            || started.elapsed() > Duration::from_secs(10)
        {
            return answered;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn attach_frame(kind: &str, data: Value) -> ai6::directorates::section_00::hub::HubFrame {
    serde_json::from_value(json!({"kind": kind, "at": 1.0, "data": data})).unwrap()
}

fn claim_worker_charge(pair: &Pair) {
    known_station(pair, "worker");
    pair.registry
        .claim_charge("operation:G", "kg", "worker", Duration::from_secs(600))
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_attach_a_person_at_a_sends_a_prompt_and_the_station_polling_at_b_takes_it() {
    use ai6::directorates::registry::runs::NewRun;
    use ai6::directorates::section_00::hub::{HubOp, RunTarget};
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        claim_worker_charge(&pair);

        // Attach to a charge at A; Station polls at B.
        let mut socket = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let attached = attach_receive(&mut socket).await;
        assert_eq!(attached["type"], "attached", "{name}: {attached}");
        let client = attached["client"].as_str().unwrap().to_owned();

        let commands = attach_poll(b, "worker", 5_000).await;
        assert_eq!(commands.len(), 1, "{name}: {commands:?}");
        assert_eq!(commands[0].client, client, "{name}");
        assert_eq!(commands[0].person, "operator-007", "{name}");
        assert_eq!(commands[0].op, HubOp::Attach { after: None }, "{name}");

        let secret_prompt = "inspect the fuel pump reading";
        socket
            .send(WsMessage::Text(
                json!({"type": "prompt", "text": secret_prompt})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();

        // The mail row in the Registry must not carry the prompt in clear, nor may the client doc
        // carry the station/target in clear.
        let started = Instant::now();
        let mut saw_sealed_mail = false;
        while started.elapsed() < GUARD {
            let heads = pair.registry.mail_since(0, 100).unwrap();
            if heads
                .iter()
                .any(|head| head.addressee == "hub:worker" && head.kind == "hub_command")
            {
                let docs = pair
                    .registry
                    .factor_documents("gateway-attach-client")
                    .unwrap();
                let (_, doc_text) = docs
                    .iter()
                    .find(|(key, _)| key == &format!("attach:{client}"))
                    .expect("attach client doc exists");
                assert!(
                    !doc_text.contains("worker") && !doc_text.contains("operation:G"),
                    "{name}: attach client doc is sealed: {doc_text}"
                );
                let taken = pair
                    .registry
                    .mail_take_next("hub:worker", &["hub_command"])
                    .unwrap()
                    .unwrap();
                assert!(
                    !taken.body.contains(secret_prompt),
                    "{name}: prompt sealed in mail: {}",
                    taken.body
                );
                saw_sealed_mail = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(saw_sealed_mail, "{name}: expected hub_command mail");

        let second_prompt = "confirm valve closed";
        socket
            .send(WsMessage::Text(
                json!({"type": "prompt", "text": second_prompt})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        let commands = attach_poll(b, "worker", 5_000).await;
        assert_eq!(commands.len(), 1, "{name}: {commands:?}");
        assert_eq!(
            commands[0].op,
            HubOp::Prompt {
                text: second_prompt.to_owned()
            },
            "{name}"
        );

        // Also test attaching to a Mission at A, with the Station polling at B.
        pair.registry
            .open_run(
                NewRun::builder("rec-attach", "mission-attach", "worker")
                    .operation("G")
                    .build(),
                Duration::from_secs(600),
            )
            .unwrap();
        let mut m_socket = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "mission": {"operation": "G", "mission": "mission-attach"}}),
        )
        .await;
        let m_attached = attach_receive(&mut m_socket).await;
        assert_eq!(m_attached["type"], "attached", "{name}: {m_attached}");
        let m_commands = attach_poll(b, "worker", 5_000).await;
        assert_eq!(m_commands.len(), 1, "{name}: {m_commands:?}");
        assert_eq!(
            m_commands[0].target,
            RunTarget::Mission {
                operation: "G".to_owned(),
                mission: "mission-attach".to_owned(),
            },
            "{name}"
        );
        m_socket
            .send(WsMessage::Text(
                json!({"type": "prompt", "text": "mission step"})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        let m_prompts = attach_poll(b, "worker", 5_000).await;
        assert_eq!(
            m_prompts[0].op,
            HubOp::Prompt {
                text: "mission step".to_owned()
            },
            "{name}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_attach_frames_posted_alternately_to_a_and_b_reach_the_person_at_a_once_and_in_order() {
    use ai6::directorates::section_00::hub::{HubOp, RunTarget};

    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        claim_worker_charge(&pair);
        let target = RunTarget::Charge {
            scope: "operation:G".to_owned(),
        };

        let mut socket = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let attached = attach_receive(&mut socket).await;
        assert_eq!(attached["type"], "attached", "{name}: {attached}");
        let client = attached["client"].as_str().unwrap().to_owned();
        let commands = attach_poll(a, "worker", 5_000).await;
        assert_eq!(commands.len(), 1, "{name}");

        // A frame for an unknown client is refused 404 at both gateways.
        assert_eq!(
            attach_deliver(
                b,
                "worker",
                &target,
                vec![attach_frame("event", json!({"kind": "text", "text": "x"})).to("nobody")],
            )
            .await,
            reqwest::StatusCode::NOT_FOUND,
            "{name}"
        );

        assert_eq!(
            attach_deliver(
                b,
                "other-worker",
                &target,
                vec![
                    attach_frame("event", json!({"kind": "text", "text": "wrong Station"}))
                        .to(&client)
                ],
            )
            .await,
            reqwest::StatusCode::NOT_FOUND,
            "{name}: a different Station cannot deliver to this client"
        );

        // Post 20 frames alternately to A and B: even to B, odd to A. Both gateways read the
        // Registry in full (the resync) in the middle of it, as they do at their own pace.
        for i in 1..=20u64 {
            if i == 10 {
                for node in [a, b] {
                    let relay_limits = node.relay().limits().relay.clone();
                    node.relay().resync(&relay_limits);
                }
            }
            let node = if i % 2 == 0 { b } else { a };
            let frame = attach_frame("event", json!({"kind": "text", "text": format!("{i:02}")}))
                .to(&client);
            assert_eq!(
                attach_deliver(node, "worker", &target, vec![frame]).await,
                reqwest::StatusCode::NO_CONTENT,
                "{name}: frame {i}"
            );
        }

        // Also post broadcast frames (no explicit client) alternately to B and A, after a resync
        // that rebuilds the copy of who watches what.
        for node in [a, b] {
            let relay_limits = node.relay().limits().relay.clone();
            node.relay().resync(&relay_limits);
        }
        for i in 21..=24u64 {
            let node = if i % 2 == 0 { b } else { a };
            let frame = attach_frame("event", json!({"kind": "text", "text": format!("{i:02}")}));
            assert_eq!(
                attach_deliver(node, "worker", &target, vec![frame]).await,
                reqwest::StatusCode::NO_CONTENT,
                "{name}: broadcast frame {i}"
            );
        }

        let mut seen = Vec::new();
        for _ in 0..24 {
            let shown = attach_receive(&mut socket).await;
            assert_eq!(shown["type"], "frame", "{name}: {shown}");
            seen.push(shown["frame"]["data"]["text"].as_str().unwrap().to_owned());
        }
        let expected: Vec<String> = (1..=24).map(|i| format!("{i:02}")).collect();
        assert_eq!(seen, expected, "{name}: frames arrived once and in order");
        assert!(
            tokio::time::timeout(pair.limits.relay.poll.0 * 4, attach_receive(&mut socket))
                .await
                .is_err(),
            "{name}: no duplicate at the end of the stream"
        );

        // The person drops the socket and attaches again, naming the last frame shown: the new
        // client is told of frames from where it left off, once and in order, and the old one is
        // let go (a frame for it is refused 404 once its watch has ended).
        drop(socket);
        let mut again = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G", "after": 24}),
        )
        .await;
        let attached = attach_receive(&mut again).await;
        assert_eq!(attached["type"], "attached", "{name}: {attached}");
        let renewed = attached["client"].as_str().unwrap().to_owned();
        assert_ne!(renewed, client, "{name}");
        let started = Instant::now();
        loop {
            let commands = attach_poll(a, "worker", 1_000).await;
            if commands.iter().any(|command| {
                command.client == renewed && command.op == HubOp::Attach { after: Some(24) }
            }) {
                break;
            }
            assert!(started.elapsed() < GUARD, "{name}: no Attach after 24");
        }
        let started = Instant::now();
        loop {
            let status = attach_deliver(
                b,
                "worker",
                &target,
                vec![attach_frame("event", json!({"kind": "text", "text": "old"})).to(&client)],
            )
            .await;
            if status == reqwest::StatusCode::NOT_FOUND {
                break;
            }
            assert!(
                started.elapsed() < GUARD,
                "{name}: the old client is still attached"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        for i in 25..=30u64 {
            let node = if i % 2 == 0 { b } else { a };
            let frame = attach_frame("event", json!({"kind": "text", "text": format!("{i:02}")}))
                .to(&renewed);
            assert_eq!(
                attach_deliver(node, "worker", &target, vec![frame]).await,
                reqwest::StatusCode::NO_CONTENT,
                "{name}: frame {i} for the reconnected client"
            );
        }
        let mut seen = Vec::new();
        for _ in 25..=30 {
            let shown = attach_receive(&mut again).await;
            assert_eq!(shown["type"], "frame", "{name}: {shown}");
            seen.push(shown["frame"]["data"]["text"].as_str().unwrap().to_owned());
        }
        let expected: Vec<String> = (25..=30).map(|i| format!("{i:02}")).collect();
        assert_eq!(
            seen, expected,
            "{name}: the reconnected client sees its frames once, in order"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_attach_detaching_at_a_ends_the_watch_and_writes_no_more_frame_rows() {
    use ai6::directorates::section_00::hub::{HubOp, RunTarget};
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        claim_worker_charge(&pair);
        let target = RunTarget::Charge {
            scope: "operation:G".to_owned(),
        };

        let mut socket = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let attached = attach_receive(&mut socket).await;
        assert_eq!(attached["type"], "attached", "{name}: {attached}");
        let client = attached["client"].as_str().unwrap().to_owned();
        let stream = format!("attach:{client}");
        assert_eq!(attach_poll(a, "worker", 5_000).await.len(), 1, "{name}");

        // Deliver a frame at B before detaching: a row is written to ai6_gateway_frames.
        assert_eq!(
            attach_deliver(
                b,
                "worker",
                &target,
                vec![attach_frame("event", json!({"kind": "text", "text": "before"})).to(&client),],
            )
            .await,
            reqwest::StatusCode::NO_CONTENT,
            "{name}"
        );
        let shown = attach_receive(&mut socket).await;
        assert_eq!(shown["frame"]["data"]["text"], "before", "{name}");
        let before_rows = pair.registry.frames_since(&[&stream], 0, 100).unwrap();
        assert_eq!(
            before_rows.len(),
            1,
            "{name}: frame row written before detach"
        );
        assert!(
            !before_rows[0]
                .frame
                .windows(b"before".len())
                .any(|bytes| bytes == b"before"),
            "{name}: frame is sealed"
        );
        let after_rev = before_rows[0].revision;

        // Detach at A and wait for the Station at B to receive Detach.
        socket
            .send(WsMessage::Text(
                json!({"type": "detach"}).to_string().into(),
            ))
            .await
            .unwrap();
        let left = attach_poll(b, "worker", 5_000).await;
        assert!(
            left.iter()
                .any(|cmd| cmd.client == client && cmd.op == HubOp::Detach),
            "{name}: {left:?}"
        );

        // Delivering after detach returns 404 for the client and writes no frame rows.
        assert_eq!(
            attach_deliver(
                b,
                "worker",
                &target,
                vec![
                    attach_frame("event", json!({"kind": "text", "text": "after-targeted"}))
                        .to(&client),
                ],
            )
            .await,
            reqwest::StatusCode::NOT_FOUND,
            "{name}"
        );
        // Broadcast frames after detach also write no frame rows for the detached client.
        assert_eq!(
            attach_deliver(
                b,
                "worker",
                &target,
                vec![attach_frame(
                    "event",
                    json!({"kind": "text", "text": "after-broadcast"})
                )],
            )
            .await,
            reqwest::StatusCode::NO_CONTENT,
            "{name}"
        );
        let after_rows = pair
            .registry
            .frames_since(&[&stream], after_rev, 100)
            .unwrap();
        assert!(
            after_rows.is_empty(),
            "{name}: no frame rows may be written after detach: {after_rows:?}"
        );
        assert!(
            pair.registry
                .factor_get("gateway-attach-client", &stream)
                .unwrap()
                .is_none(),
            "{name}: watch removed from Registry"
        );

        // A `closed` frame delivered at B also ends the attachment and watch at A.
        let mut socket2 = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let attached2 = attach_receive(&mut socket2).await;
        let client2 = attached2["client"].as_str().unwrap().to_owned();
        let stream2 = format!("attach:{client2}");
        assert_eq!(attach_poll(b, "worker", 5_000).await.len(), 1, "{name}");
        assert_eq!(
            attach_deliver(
                b,
                "worker",
                &target,
                vec![attach_frame("closed", json!({"reason": "finished"})).to(&client2)],
            )
            .await,
            reqwest::StatusCode::NO_CONTENT,
            "{name}"
        );
        assert_eq!(
            attach_receive(&mut socket2).await["frame"]["kind"],
            "closed",
            "{name}"
        );
        assert_eq!(
            attach_receive(&mut socket2).await["type"],
            "closed",
            "{name}"
        );
        assert!(
            pair.registry
                .frames_since(&[&stream2], 0, 100)
                .unwrap()
                .is_empty(),
            "{name}: stream rows forgotten on close"
        );
        assert_eq!(
            attach_deliver(
                b,
                "worker",
                &target,
                vec![attach_frame("event", json!({"kind": "text", "text": "late"})).to(&client2)],
            )
            .await,
            reqwest::StatusCode::NOT_FOUND,
            "{name}"
        );
        assert!(
            pair.registry
                .frames_since(&[&stream2], 0, 100)
                .unwrap()
                .is_empty(),
            "{name}: no frame rows after closed"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_attach_queue_bound_refuses_commands_past_attach_queue_for_one_station() {
    use ai6::directorates::section_00::hub::HubOp;
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    let mut limits = test_limits();
    limits.attach.queue = ai6::Limit::at(2);
    limits.attach.clients = ai6::Limit::at(2);
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        claim_worker_charge(&pair);

        // 1: Attach at A (1 queued for station:worker).
        let mut socket_a = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        assert_eq!(
            attach_receive(&mut socket_a).await["type"],
            "attached",
            "{name}"
        );

        // 2: Attach at B (2 queued for station:worker across A and B).
        let mut socket_b = attach_connect(
            b,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        assert_eq!(
            attach_receive(&mut socket_b).await["type"],
            "attached",
            "{name}"
        );

        // A third attach on the same Station is refused by the shared queue.
        let mut socket_c = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let refused_c = attach_receive(&mut socket_c).await;
        assert_eq!(refused_c["type"], "error", "{name}: {refused_c}");
        assert_eq!(refused_c["code"], "busy", "{name}: {refused_c}");

        // 3: A prompt at A is refused `busy` because the Station's shared queue already holds 2.
        socket_a
            .send(WsMessage::Text(
                json!({"type": "prompt", "text": "one"}).to_string().into(),
            ))
            .await
            .unwrap();
        let refused = attach_receive(&mut socket_a).await;
        assert_eq!(refused["type"], "error", "{name}: {refused}");
        assert_eq!(refused["code"], "busy", "{name}: {refused}");

        // Draining at B frees the queue, so a new prompt goes through.
        let drained = attach_poll(b, "worker", 5_000).await;
        assert_eq!(drained.len(), 2, "{name}: {drained:?}");
        socket_a
            .send(WsMessage::Text(
                json!({"type": "prompt", "text": "after drain"})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        let next = attach_poll(b, "worker", 5_000).await;
        assert_eq!(
            next[0].op,
            HubOp::Prompt {
                text: "after drain".to_owned()
            },
            "{name}"
        );
        let mut socket_a2 = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        assert_eq!(
            attach_receive(&mut socket_a2).await["type"],
            "attached",
            "{name}"
        );
        let mut socket_a3 = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let full = attach_receive(&mut socket_a3).await;
        assert_eq!(full["code"], "full", "{name}: {full}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_attach_an_expired_but_present_watch_answers_503_and_stopping_renewal_closes_1013() {
    use ai6::directorates::registry::factors::FactorChange;
    use ai6::directorates::section_00::hub::RunTarget;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    // 1. An expired-but-present watch answers 503 (not 404). The watch_ttl is long, so the poller
    // renews nothing while the case runs and the expiry set below stays what it was set to.
    let mut renewing_never = test_limits();
    renewing_never.relay.watch_ttl = ai6::Seconds(Duration::from_secs(3600));
    for pair in pairs(renewing_never).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        claim_worker_charge(&pair);
        let target = RunTarget::Charge {
            scope: "operation:G".to_owned(),
        };

        let mut socket = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let attached = attach_receive(&mut socket).await;
        assert_eq!(attached["type"], "attached", "{name}: {attached}");
        let client = attached["client"].as_str().unwrap().to_owned();
        let stream = format!("attach:{client}");
        assert_eq!(attach_poll(a, "worker", 5_000).await.len(), 1, "{name}");

        // Overwrite the watch document so it is still present, valid, and matches Station,
        // but its expiry is in the past against the store's clock (and not so far past that the
        // sweep of dead gateways' watches takes it).
        a.relay()
            .doc_update("gateway-attach-client", &stream, &mut |plain| {
                let mut route: Value = serde_json::from_str(plain.expect("watch exists")).unwrap();
                route["expires"] = json!(crate::relay::unix_now() - 10.0);
                Ok(FactorChange::Put(route.to_string()))
            })
            .unwrap();

        let status = attach_deliver(
            b,
            "worker",
            &target,
            vec![attach_frame("event", json!({"kind": "text", "text": "retry"})).to(&client)],
        )
        .await;
        assert_eq!(
            status,
            reqwest::StatusCode::SERVICE_UNAVAILABLE,
            "{name}: expired-but-present watch must answer 503"
        );
        assert_eq!(
            attach_deliver(
                b,
                "worker",
                &target,
                vec![
                    attach_frame("event", json!({"kind": "text", "text": "missing"})).to("nobody")
                ],
            )
            .await,
            reqwest::StatusCode::NOT_FOUND,
            "{name}: missing watch must keep 404"
        );
    }

    // 2. When watch renewal stops for longer than watch_ttl and another gateway is up, A closes the
    // socket with 1013.
    let mut limits = test_limits();
    limits.relay.watch_ttl = ai6::Seconds(Duration::from_millis(250));
    limits.relay.poll = ai6::Seconds(Duration::from_secs(60));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        claim_worker_charge(&pair);
        let started = Instant::now();
        while pair.a.relay().others_up() == 0 {
            assert!(started.elapsed() < GUARD, "{name}: B never seen");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut socket = attach_connect(
            &pair.a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let attached = attach_receive(&mut socket).await;
        assert_eq!(attached["type"], "attached", "{name}: {attached}");

        let closed = tokio::time::timeout(Duration::from_secs(5), attach_receive_raw(&mut socket))
            .await
            .unwrap_or_else(|_| panic!("{name}: socket did not close after watch_ttl"));
        match closed {
            WsMessage::Close(Some(frame)) => {
                assert_eq!(
                    u16::from(frame.code),
                    1013,
                    "{name}: expected close 1013, got {frame:?}"
                );
            }
            other => panic!("{name}: expected close frame 1013, got {other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_attach_full_command_post_does_not_refuse_terminal_input_and_reverse() {
    let mut limits = test_limits();
    limits.attach.queue = ai6::Limit::at(2);
    limits.relay.mail_per_addressee = 2;
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        claim_worker_charge(&pair);
        known_station(&pair, "worker");
        assert_eq!(register_run(a, "run-x", Some("worker")).await.status(), 201);
        let writer = writer_at(a, "run-x").await;
        let run = ai6_diptel::RunId::new("run-x").unwrap();

        // Fill hub:worker with 2 attach commands.
        let mut s1 = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        assert_eq!(attach_receive(&mut s1).await["type"], "attached", "{name}");
        let mut s2 = attach_connect(
            b,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        assert_eq!(attach_receive(&mut s2).await["type"], "attached", "{name}");
        let mut s3 = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        assert_eq!(
            attach_receive(&mut s3).await["code"],
            "busy",
            "{name}: hub post is full"
        );

        // Terminal input to the same Station is not refused when hub:worker is full.
        let frame = keystroke("run-x", 1);
        a.gateway
            .submit_input(&run, &writer.connection_id, frame.clone())
            .await
            .expect("terminal input succeeds while hub post is full");
        let (got_run, got_frame) = next_input(b, Some("worker"), 5_000).await.expect(name);
        assert_eq!((got_run.as_str(), got_frame), ("run-x", frame), "{name}");

        // Drain hub:worker, then fill station:worker with terminal input.
        assert_eq!(attach_poll(b, "worker", 5_000).await.len(), 2, "{name}");
        for seq in 2..=3u64 {
            a.gateway
                .submit_input(&run, &writer.connection_id, keystroke("run-x", seq))
                .await
                .unwrap();
        }
        assert_eq!(
            a.gateway
                .submit_input(&run, &writer.connection_id, keystroke("run-x", 4))
                .await
                .unwrap_err(),
            crate::GatewayError::Backpressure,
            "{name}: terminal input post is full"
        );

        // Attaching to the same Station is not refused when station:worker is full.
        let mut s4 = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        assert_eq!(
            attach_receive(&mut s4).await["type"],
            "attached",
            "{name}: attach succeeds while terminal input post is full"
        );
        assert_eq!(attach_poll(b, "worker", 5_000).await.len(), 1, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_attach_detaching_forgets_stream_rows_while_other_clients_stay_attached() {
    use ai6::directorates::section_00::hub::{HubOp, RunTarget};
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    let mut limits = test_limits();
    // Long enough that a busy machine does not let a client's watch lapse, which closes it.
    limits.relay.watch_ttl = ai6::Seconds(Duration::from_secs(2));
    limits.relay.resync = ai6::Seconds(Duration::from_millis(150));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        claim_worker_charge(&pair);
        let target = RunTarget::Charge {
            scope: "operation:G".to_owned(),
        };

        let mut s1 = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let c1 = attach_receive(&mut s1).await["client"]
            .as_str()
            .unwrap()
            .to_owned();
        let stream1 = format!("attach:{c1}");

        let mut s2 = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let c2 = attach_receive(&mut s2).await["client"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(attach_poll(a, "worker", 5_000).await.len(), 2, "{name}");

        // Deliver a frame to c1 from B so attach:<c1> has a row.
        assert_eq!(
            attach_deliver_again(
                b,
                "worker",
                &target,
                vec![attach_frame("event", json!({"kind": "text", "text": "one"})).to(&c1)],
            )
            .await,
            reqwest::StatusCode::NO_CONTENT,
            "{name}"
        );
        assert_eq!(
            attach_receive(&mut s1).await["frame"]["data"]["text"],
            "one",
            "{name}"
        );
        assert_eq!(
            pair.registry
                .frames_since(&[&stream1], 0, 100)
                .unwrap()
                .len(),
            1,
            "{name}"
        );

        // Leave an idle stream row as if another attach died without detaching.
        pair.registry
            .frames_append("attach:orphaned", &[(1, b"stale".to_vec())], 10, 1024)
            .unwrap();

        // Detach c1 at A while c2 stays attached.
        s1.send(WsMessage::Text(
            json!({"type": "detach"}).to_string().into(),
        ))
        .await
        .unwrap();
        let left = attach_poll(b, "worker", 5_000).await;
        assert!(
            left.iter()
                .any(|cmd| cmd.client == c1 && cmd.op == HubOp::Detach),
            "{name}: {left:?}"
        );

        assert!(
            pair.registry
                .frames_since(&[&stream1], 0, 100)
                .unwrap()
                .is_empty(),
            "{name}: attach:<c1> must have no rows left after detach"
        );

        // Idle attach stream is swept even while c2 is still watched at A.
        let started = Instant::now();
        loop {
            if pair
                .registry
                .frames_since(&["attach:orphaned"], 0, 100)
                .unwrap()
                .is_empty()
            {
                break;
            }
            assert!(
                started.elapsed() < GUARD,
                "{name}: idle attach stream was not swept while c2 stayed attached"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // c2 still receives frames.
        assert_eq!(
            attach_deliver_again(
                b,
                "worker",
                &target,
                vec![attach_frame("event", json!({"kind": "text", "text": "still-up"})).to(&c2)],
            )
            .await,
            reqwest::StatusCode::NO_CONTENT,
            "{name}"
        );
        assert_eq!(
            attach_receive(&mut s2).await["frame"]["data"]["text"],
            "still-up",
            "{name}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_attach_a_trimmed_gap_closes_with_1013_and_oversized_batch_arrives_whole() {
    use ai6::directorates::section_00::hub::RunTarget;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    let target = RunTarget::Charge {
        scope: "operation:G".to_owned(),
    };

    // 1. A gap the bounds trimmed before A read it closes A's socket with 1013 and delivers no hole.
    // The eight rows go in as one write that trims four of them, so no poll of A can fall between
    // two writes and no timing decides what A sees: its first row is 5, not the 1 it is owed.
    let mut gap_limits = test_limits();
    gap_limits.relay.frames_rows = 4;
    for pair in pairs(gap_limits).await {
        let name = pair.backing.name();
        let a = &pair.a;
        claim_worker_charge(&pair);

        let mut socket = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let client = attach_receive(&mut socket).await["client"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(attach_poll(a, "worker", 5_000).await.len(), 1, "{name}");

        let rows: Vec<(u64, Vec<u8>)> = (1..=8u64).map(|seq| (seq, b"sealed".to_vec())).collect();
        pair.registry
            .frames_append(&format!("attach:{client}"), &rows, 4, 1 << 20)
            .unwrap();

        let msg = tokio::time::timeout(Duration::from_secs(5), attach_receive_raw(&mut socket))
            .await
            .unwrap_or_else(|_| panic!("{name}: expected close 1013 after trimmed gap"));
        match msg {
            WsMessage::Close(Some(frame)) => {
                assert_eq!(u16::from(frame.code), 1013, "{name}: {frame:?}");
            }
            other => panic!("{name}: expected close 1013 without delivering gap, got {other:?}"),
        }
    }

    // 2. An oversized batch (over frames_rows, and over frames_bytes) is split and delivered whole, in order.
    let mut split_rows_limits = test_limits();
    split_rows_limits.relay.frames_rows = 4;
    for pair in pairs(split_rows_limits).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        claim_worker_charge(&pair);

        let mut socket = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let client = attach_receive(&mut socket).await["client"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(attach_poll(a, "worker", 5_000).await.len(), 1, "{name}");

        let batch: Vec<_> = (1..=10u64)
            .map(|i| {
                attach_frame("event", json!({"kind": "text", "text": format!("{i:02}")}))
                    .to(&client)
            })
            .collect();
        assert_eq!(
            attach_deliver(b, "worker", &target, batch).await,
            reqwest::StatusCode::NO_CONTENT,
            "{name}: oversized row batch must be split, not refused"
        );
        let mut got = Vec::new();
        for _ in 0..10 {
            let msg = attach_receive(&mut socket).await;
            assert_eq!(msg["type"], "frame", "{name}: {msg}");
            got.push(msg["frame"]["data"]["text"].as_str().unwrap().to_owned());
        }
        let want: Vec<String> = (1..=10).map(|i| format!("{i:02}")).collect();
        assert_eq!(got, want, "{name}: all 10 arrived whole and in order");
    }

    let mut split_bytes_limits = test_limits();
    split_bytes_limits.relay.frames_rows = 100;
    split_bytes_limits.relay.frames_bytes = 500;
    for pair in pairs(split_bytes_limits).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        claim_worker_charge(&pair);

        let mut socket = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let client = attach_receive(&mut socket).await["client"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(attach_poll(a, "worker", 5_000).await.len(), 1, "{name}");

        let batch: Vec<_> = (1..=6u64)
            .map(|i| {
                attach_frame(
                    "event",
                    json!({"kind": "text", "text": format!("{i:02}-{}", "x".repeat(80))}),
                )
                .to(&client)
            })
            .collect();
        assert_eq!(
            attach_deliver(b, "worker", &target, batch).await,
            reqwest::StatusCode::NO_CONTENT,
            "{name}: oversized byte batch must be split, not refused"
        );
        let mut got = Vec::new();
        for _ in 0..6 {
            let msg = attach_receive(&mut socket).await;
            assert_eq!(msg["type"], "frame", "{name}: {msg}");
            let text = msg["frame"]["data"]["text"].as_str().unwrap();
            got.push(text[..2].to_owned());
        }
        let want: Vec<String> = (1..=6).map(|i| format!("{i:02}")).collect();
        assert_eq!(
            got, want,
            "{name}: byte-split batch delivered whole in order"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_attach_for_a_station_that_is_away_is_refused_until_it_is_there() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let a = &pair.a;
        pair.registry
            .claim_charge("operation:G", "kg", "away", Duration::from_secs(600))
            .unwrap();

        let mut refused = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let error = attach_receive(&mut refused).await;
        assert_eq!(error["type"], "error", "{name}: {error}");
        assert_eq!(error["code"], "station_away", "{name}: {error}");

        known_station(&pair, "away");
        let started = Instant::now();
        loop {
            let mut socket = attach_connect(
                a,
                json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
            )
            .await;
            let msg = attach_receive(&mut socket).await;
            if msg["type"] == "attached" {
                break;
            }
            assert_eq!(msg["code"], "station_away", "{name}: {msg}");
            assert!(started.elapsed() < GUARD, "{name}: never became reachable");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_attach_reverse_direction_person_at_b_and_broadcast_reaches_both_gateways() {
    use ai6::directorates::section_00::hub::{HubOp, RunTarget};
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    let target = RunTarget::Charge {
        scope: "operation:G".to_owned(),
    };
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        claim_worker_charge(&pair);

        let mut at_b = attach_connect(
            b,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let client_b = attach_receive(&mut at_b).await["client"]
            .as_str()
            .unwrap()
            .to_owned();
        let attach_b = attach_poll(a, "worker", 5_000).await;
        assert_eq!(attach_b.len(), 1, "{name}");
        assert_eq!(attach_b[0].client, client_b, "{name}");

        at_b.send(WsMessage::Text(
            json!({"type": "prompt", "text": "from b"})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
        let prompted = attach_poll(a, "worker", 5_000).await;
        assert_eq!(prompted.len(), 1, "{name}");
        assert_eq!(
            prompted[0].op,
            HubOp::Prompt {
                text: "from b".to_owned()
            },
            "{name}"
        );

        let mut at_a = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let client_a = attach_receive(&mut at_a).await["client"]
            .as_str()
            .unwrap()
            .to_owned();
        let attach_a = attach_poll(a, "worker", 5_000).await;
        assert_eq!(attach_a.len(), 1, "{name}");
        assert_eq!(attach_a[0].client, client_a, "{name}");

        assert_eq!(
            attach_deliver(
                b,
                "worker",
                &target,
                vec![attach_frame(
                    "event",
                    json!({"kind": "text", "text": "broadcast-both"})
                )],
            )
            .await,
            reqwest::StatusCode::NO_CONTENT,
            "{name}"
        );

        for (label, socket) in [("A", &mut at_a), ("B", &mut at_b)] {
            let msg = attach_receive(socket).await;
            assert_eq!(msg["type"], "frame", "{name} {label}: {msg}");
            assert_eq!(
                msg["frame"]["data"]["text"], "broadcast-both",
                "{name} {label}: {msg}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_attach_viewer_without_charge_converse_is_refused_at_a() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        claim_worker_charge(&pair);

        let mut socket = attach_connect(
            &pair.a,
            json!({"type": "hello", "token": pair.viewer, "charge": "operation:G"}),
        )
        .await;
        let msg = attach_receive(&mut socket).await;
        assert_eq!(msg["type"], "error", "{name}: {msg}");
        assert_eq!(msg["code"], "forbidden", "{name}: {msg}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_attach_an_idle_stream_swept_keeps_its_numbers_and_a_restarted_one_closes_1013() {
    use ai6::directorates::section_00::hub::RunTarget;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    let target = RunTarget::Charge {
        scope: "operation:G".to_owned(),
    };
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        claim_worker_charge(&pair);
        let mut socket = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let client = attach_receive(&mut socket).await["client"]
            .as_str()
            .unwrap()
            .to_owned();
        let stream = format!("attach:{client}");
        assert_eq!(attach_poll(a, "worker", 5_000).await.len(), 1, "{name}");
        let deliver = |text: &'static str| {
            let (target, client) = (target.clone(), client.clone());
            async move {
                attach_deliver(
                    b,
                    "worker",
                    &target,
                    vec![attach_frame("event", json!({"kind": "text", "text": text})).to(&client)],
                )
                .await
            }
        };

        assert_eq!(
            deliver("one").await,
            reqwest::StatusCode::NO_CONTENT,
            "{name}"
        );
        assert_eq!(
            attach_receive(&mut socket).await["frame"]["data"]["text"],
            "one",
            "{name}"
        );

        // The stream sits idle past the sweep's cutoff (every row is older than it) while the
        // person is still attached: the sweep leaves it, and the next frame carries on the numbers.
        pair.registry
            .frames_sweep(1.0e15, "gateway-attach-client")
            .unwrap();
        assert_eq!(
            deliver("two").await,
            reqwest::StatusCode::NO_CONTENT,
            "{name}"
        );
        let shown = attach_receive(&mut socket).await;
        assert_eq!(
            shown["type"], "frame",
            "{name}: a swept idle stream lost a frame: {shown}"
        );
        assert_eq!(shown["frame"]["data"]["text"], "two", "{name}");

        // Were the numbers to restart anyway (the rows lost some other way), the person is let go
        // with 1013 and not left with a frame that never arrives.
        pair.registry.frames_forget(&stream).unwrap();
        assert_eq!(
            deliver("three").await,
            reqwest::StatusCode::NO_CONTENT,
            "{name}"
        );
        match attach_receive_raw(&mut socket).await {
            WsMessage::Close(Some(frame)) => {
                assert_eq!(u16::from(frame.code), 1013, "{name}: {frame:?}");
            }
            other => panic!("{name}: expected close 1013 for a restarted sequence, got {other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_attach_a_gateway_whose_clock_runs_a_whole_watch_ttl_behind_is_not_answered_503() {
    use ai6::directorates::section_00::hub::RunTarget;

    let limits = test_limits();
    let target = RunTarget::Charge {
        scope: "operation:G".to_owned(),
    };
    for pair in pairs(limits.clone()).await {
        let name = pair.backing.name();
        let (a, b) = (&pair.a, &pair.b);
        claim_worker_charge(&pair);
        // A's clock is a whole watch_ttl behind before its person attaches, and stays so.
        *crate::relay::locked(&a.relay().clock_skew) = -limits.relay.watch_ttl.0.as_secs_f64();

        let mut socket = attach_connect(
            a,
            json!({"type": "hello", "token": pair.operator, "charge": "operation:G"}),
        )
        .await;
        let client = attach_receive(&mut socket).await["client"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(attach_poll(a, "worker", 5_000).await.len(), 1, "{name}");
        // The watch was recorded by A under its own clock: B judges it by the Registry's.
        assert_eq!(
            attach_deliver(
                b,
                "worker",
                &target,
                vec![
                    attach_frame("event", json!({"kind": "text", "text": "late clock"}))
                        .to(&client)
                ],
            )
            .await,
            reqwest::StatusCode::NO_CONTENT,
            "{name}: a watch of a gateway with a slow clock was judged lapsed"
        );
        assert_eq!(
            attach_receive(&mut socket).await["frame"]["data"]["text"],
            "late clock",
            "{name}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_attach_a_gateway_alone_keeps_its_person_when_its_watch_is_not_renewed() {
    // The poll is long, so nothing renews the watch while the case runs, and the watch_ttl short,
    // so it lapses at once: with another gateway up that closes the socket (the case above).
    let mut limits = test_limits();
    limits.relay.watch_ttl = ai6::Seconds(Duration::from_millis(250));
    limits.relay.poll = ai6::Seconds(Duration::from_secs(60));
    let directory = crate::controls::tests::CaseDir::new();
    let registry: Arc<dyn RegistryBackend> = Arc::new(ai6::FileRegistry::open(directory.path()));
    let alone = node(registry.clone(), &limits, key()).await;
    let operator = issue_access_token_record(
        registry.clone(),
        "operator-007".to_owned(),
        Duration::from_secs(600),
        TimeLimit::UNBOUNDED,
    )
    .await
    .ok()
    .unwrap()
    .token;
    registry
        .check_in(
            "worker",
            serde_json::from_value(serde_json::json!({ "operations": [] })).unwrap(),
        )
        .unwrap();
    registry
        .claim_charge("operation:G", "kg", "worker", Duration::from_secs(600))
        .unwrap();

    let mut socket = attach_connect(
        &alone,
        json!({"type": "hello", "token": operator, "charge": "operation:G"}),
    )
    .await;
    assert_eq!(attach_receive(&mut socket).await["type"], "attached");
    assert_eq!(alone.relay().others_up(), 0);
    // Three times the watch_ttl, then still open.
    assert!(
        tokio::time::timeout(Duration::from_millis(750), attach_receive_raw(&mut socket))
            .await
            .is_err(),
        "a gateway alone closed its person's socket over a watch it could not renew"
    );
}

/// Gives both gateways of `pair` these limits on tries at login and resume.
fn limit_tries(pair: &Pair, per_address: u32, per_name: u32) {
    let limits = crate::LoginLimits::tries(per_address, per_name);
    pair.a.gateway.set_login_limits(&limits);
    pair.b.gateway.set_login_limits(&limits);
}

/// A try at the login route at `node` as `name`: what it answered, and how long it said to wait.
async fn try_login(node: &Node, name: &str) -> (u16, Option<String>) {
    let response = reqwest::Client::new()
        .post(format!("{}/v1/auth/login", node.base))
        .json(&json!({"name": name, "secret": "not the secret"}))
        .send()
        .await
        .unwrap();
    let wait = response
        .headers()
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    (response.status().as_u16(), wait)
}

/// A try at the resume route at `node` with a session cookie nobody holds.
async fn try_resume(node: &Node) -> u16 {
    reqwest::Client::new()
        .post(format!("{}/v1/auth/resume", node.base))
        .header("origin", "https://localhost")
        .header("x-forwarded-proto", "https")
        .header("cookie", "__Secure-ai6_session=nobody-holds-this-value")
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test(flavor = "multi_thread")]
async fn two_gateways_count_together() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        limit_tries(&pair, 3, 100);
        let mut answers = Vec::new();
        for turn in 0..6 {
            let node = if turn % 2 == 0 { &pair.a } else { &pair.b };
            answers.push(try_login(node, "ana").await.0);
        }
        assert_eq!(
            answers,
            [401, 401, 401, 429, 429, 429],
            "{name}: three tries in the address window, whichever gateway they reach"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_login_tries_for_one_name_are_counted_across_gateways_and_another_name_is_not_held() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        limit_tries(&pair, 100, 2);
        let mut answers = Vec::new();
        for (turn, who) in ["Ana", " ana ", "ANA", "ana"].into_iter().enumerate() {
            let node = if turn % 2 == 0 { &pair.a } else { &pair.b };
            answers.push(try_login(node, who).await.0);
        }
        assert_eq!(answers, [401, 401, 429, 429], "{name}");
        assert_eq!(try_login(&pair.b, "bea").await.0, 401, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_login_a_refusal_at_one_gateway_is_told_how_long_to_wait_at_the_other() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        limit_tries(&pair, 1, 100);
        let tried = Instant::now();
        assert_eq!(try_login(&pair.a, "ana").await.0, 401, "{name}");
        let (status, wait) = try_login(&pair.b, "ana").await;
        assert_eq!(status, 429, "{name}");
        let wait: u64 = wait.expect("a wait").parse().unwrap();
        assert!(
            wait <= 900 && wait + tried.elapsed().as_secs() + 1 >= 900,
            "{name}: {wait} seconds"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_login_resume_refusals_alternating_between_gateways_stop_at_the_limit() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        limit_tries(&pair, 3, 100);
        let mut answers = Vec::new();
        for turn in 0..6 {
            let node = if turn % 2 == 0 { &pair.a } else { &pair.b };
            answers.push(try_resume(node).await);
        }
        assert_eq!(answers, [401, 401, 401, 429, 429, 429], "{name}");
        // The resume budget is its own: a login is still let through.
        assert_eq!(try_login(&pair.a, "ana").await.0, 401, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_outage_uses_up_nobodys_tries() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        limit_tries(&pair, 3, 100);
        pair.a.relay().writes_fail.store(true, Ordering::SeqCst);
        // A gateway that cannot write the Registry counts for itself alone, and writes nothing.
        let mut away = Vec::new();
        for _ in 0..4 {
            away.push(try_login(&pair.a, "ana").await.0);
        }
        assert_eq!(away, [401, 401, 401, 429], "{name}: counted here alone");
        assert!(
            names_in(&pair, "throttle-login").is_empty(),
            "{name}: nothing of the outage is in the Registry"
        );
        // The site's count is untouched: the other gateway has all three tries, whoever tried
        // during the outage.
        let mut site = Vec::new();
        for _ in 0..4 {
            site.push(try_login(&pair.b, "ana").await.0);
        }
        assert_eq!(site, [401, 401, 401, 429], "{name}: the site's own count");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_gateways_count_together_an_account_and_what_an_unlock_forgets() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        limit_tries(&pair, 100, 2);
        assert_eq!(try_login(&pair.a, "ana").await.0, 401, "{name}");
        assert_eq!(try_login(&pair.b, "ana").await.0, 401, "{name}");
        assert_eq!(try_login(&pair.a, "ana").await.0, 429, "{name}: held at A");
        assert_eq!(try_login(&pair.b, "ana").await.0, 429, "{name}: held at B");
        // One gateway's unlock frees the account at both.
        // An unlock the Registry could not take is an error, not a success: the account is still
        // held at B.
        pair.a.relay().writes_fail.store(true, Ordering::SeqCst);
        assert!(
            pair.a
                .gateway
                .login_guard()
                .unlock("ana", None)
                .await
                .is_err(),
            "{name}"
        );
        assert_eq!(try_login(&pair.b, "ana").await.0, 429, "{name}: still held");
        pair.a.relay().writes_fail.store(false, Ordering::SeqCst);
        pair.a
            .gateway
            .login_guard()
            .unlock("ana", None)
            .await
            .unwrap();
        assert_eq!(try_login(&pair.b, "ana").await.0, 401, "{name}: freed at B");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flood_of_one_name_from_many_addresses_does_not_reach_the_registry() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        limit_tries(&pair, 100, 2);
        let from = |n: u8| std::net::IpAddr::from([198, 51, 100, n]);
        let guard = pair.a.gateway.login_guard();
        for n in 1..=2 {
            drop(guard.password(from(n), "ana", None).await.unwrap());
        }
        // The first refusal asks the counts, and leaves a record of its address.
        assert!(guard.password(from(3), "ana", None).await.is_err());
        let held = names_in(&pair, "throttle-login");
        let changes = pair.a.relay().stats().writes();
        let mut flood = tokio::task::JoinSet::new();
        for n in 10..110 {
            let guard = Arc::clone(&guard);
            flood.spawn(async move { guard.password(from(n), " ANA", None).await.err() });
        }
        while let Some(wait) = flood.join_next().await {
            assert_eq!(wait.unwrap(), Some(Duration::from_secs(900)), "{name}");
        }
        // One of them asks the counts again when what they said is over, and no other.
        let asked = names_in(&pair, "throttle-login").len() - held.len();
        assert!(asked <= 3, "{name}: {asked} of the hundred were written");
        // The gateway's own upkeep goes on in the meantime; a write for each try would be 200.
        let changes = pair.a.relay().stats().writes() - changes;
        assert!(changes < 50, "{name}: {changes} changes were asked for");
        // Another name is not held by it, and an unlock at the other gateway is seen in moments.
        assert!(guard.password(from(4), "bea", None).await.is_ok(), "{name}");
        pair.b
            .gateway
            .login_guard()
            .unlock("ana", None)
            .await
            .unwrap();
        let started = Instant::now();
        while guard.password(from(5), "ana", None).await.is_err() {
            assert!(started.elapsed() < GUARD, "{name}: still held");
        }
    }
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn ha_station_proof_accepted_at_one_gateway_is_refused_at_the_other() {
    use crate::station_link_tests::certified;
    use ai6::directorates::q::sealing::STATION_PROOF_HEADER;
    use reqwest::{Method, StatusCode};

    let root = certified::root();
    let owner = certified::credential(&root, "x", 1);
    let target = "/v1/station/credential";
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let a = serve_node(pair.a.gateway.clone().secret_trust(certified::trust(&root))).await;
        let b = serve_node(pair.b.gateway.clone().secret_trust(certified::trust(&root))).await;
        let first = certified::request(&a.base, &owner, Method::GET, target)
            .build()
            .unwrap();
        let proof = first.headers().get(STATION_PROOF_HEADER).unwrap().clone();
        let client = reqwest::Client::new();
        assert_eq!(
            client.execute(first).await.unwrap().status(),
            StatusCode::OK,
            "{name}: the proof is taken at A"
        );
        let replayed = client
            .get(format!("{}{target}", b.base))
            .header(STATION_PROOF_HEADER, proof.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(
            replayed.status(),
            StatusCode::UNAUTHORIZED,
            "{name}: the same proof at B"
        );
        let again = client
            .get(format!("{}{target}", a.base))
            .header(STATION_PROOF_HEADER, proof)
            .send()
            .await
            .unwrap();
        assert_eq!(again.status(), StatusCode::UNAUTHORIZED, "{name}: and at A");
        assert_eq!(
            certified::request(&b.base, &owner, Method::GET, target)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK,
            "{name}: a proof of its own is taken at B"
        );
    }
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn ha_station_proof_is_refused_when_the_registry_cannot_keep_its_nonce() {
    use crate::station_link_tests::certified;
    use reqwest::{Method, StatusCode};

    let root = certified::root();
    let owner = certified::credential(&root, "x", 1);
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let a = serve_node(pair.a.gateway.clone().secret_trust(certified::trust(&root))).await;
        pair.a.relay().writes_fail.store(true, Ordering::SeqCst);
        assert_eq!(
            certified::request(&a.base, &owner, Method::GET, "/v1/station/credential")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "{name}"
        );
    }
}

/// The names of the documents `family` holds in the Registry.
fn names_in(pair: &Pair, family: &str) -> Vec<String> {
    let mut names: Vec<String> = pair
        .registry
        .factor_documents(family)
        .unwrap()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    names.sort();
    names
}

/// Which gateway of a pair that holds different keys is the one at fault: the first to look at the
/// Registry writes the check, so it is not always the same one. The good one, then the odd one.
fn good_and_odd(pair: &Pair) -> (&Node, &Node) {
    let a_fine = pair.a.relay().check_key().is_ok();
    let b_fine = pair.b.relay().check_key().is_ok();
    assert!(a_fine != b_fine, "exactly one gateway is at fault");
    if a_fine {
        (&pair.a, &pair.b)
    } else {
        (&pair.b, &pair.a)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_login_the_registry_holds_no_address_or_account_name_in_a_guessable_form() {
    use crate::run_share::digest;
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        assert_eq!(try_login(&pair.a, "Ana").await.0, 401, "{name}");
        let held = names_in(&pair, "throttle-login");
        assert!(
            held.len() >= 2,
            "{name}: one for the address and one for the name at least: {held:?}"
        );
        assert!(
            names_in(&pair, "login-tries").is_empty(),
            "{name}: the retired family is not written"
        );
        for guess in [
            "127.0.0.1",
            "ana",
            "Ana",
            "addr:password:127.0.0.1",
            "throttle-login|addr:password:127.0.0.1",
        ] {
            assert!(
                !held.contains(&digest(guess)),
                "{name}: {guess:?} is recoverable from a name"
            );
        }
        // Another key names the same address otherwise.
        let other = key_of(9).doc_key("throttle-login", &["addr:password:127.0.0.1"]);
        assert!(!held.contains(&other), "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_login_a_gateway_whose_clock_runs_ahead_reads_the_registrys_window() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        limit_tries(&pair, 1, 100);
        // B's own clock is ten minutes fast: read for the window, A's try would be long over.
        *crate::relay::locked(&pair.b.relay().clock_skew) = 600.0;
        let tried = Instant::now();
        assert_eq!(try_login(&pair.a, "ana").await.0, 401, "{name}");
        let (status, wait) = try_login(&pair.b, "ana").await;
        assert_eq!(status, 429, "{name}: the window A opened still stands");
        let wait: u64 = wait.expect("a wait").parse().unwrap();
        assert!(
            wait <= 900 && wait + tried.elapsed().as_secs() + 1 >= 900,
            "{name}: {wait} seconds"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_login_tries_made_at_both_gateways_at_once_are_counted_exactly() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        limit_tries(&pair, 5, 100);
        let mut tries = tokio::task::JoinSet::new();
        for turn in 0..20 {
            let base = if turn % 2 == 0 {
                pair.a.base.clone()
            } else {
                pair.b.base.clone()
            };
            tries.spawn(async move {
                reqwest::Client::new()
                    .post(format!("{base}/v1/auth/login"))
                    .json(&json!({"name": "ana", "secret": "not the secret"}))
                    .send()
                    .await
                    .unwrap()
                    .status()
                    .as_u16()
            });
        }
        let mut answers = Vec::new();
        while let Some(done) = tries.join_next().await {
            answers.push(done.unwrap());
        }
        let let_through = answers.iter().filter(|status| **status == 401).count();
        let refused = answers.iter().filter(|status| **status == 429).count();
        assert_eq!((let_through, refused), (5, 15), "{name}: {answers:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_login_a_registry_that_hangs_refuses_within_the_wait() {
    let mut limits = test_limits();
    limits.relay.registry_wait = ai6::Seconds(Duration::from_millis(300));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        limit_tries(&pair, 1, 1);
        *crate::relay::locked(&pair.a.relay().writes_stall) = Duration::from_secs(4);
        let started = Instant::now();
        let (status, wait) = try_login(&pair.a, "ana").await;
        assert_eq!(status, 429, "{name}: refused, not left waiting");
        assert!(wait.is_some(), "{name}");
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{name}: answered in {:?}",
            started.elapsed()
        );
        *crate::relay::locked(&pair.a.relay().writes_stall) = Duration::ZERO;
        // The count was written once the Registry answered. Nobody judged the try, so it is taken
        // back, and the one try there is is still the person's.
        let within = |started: Instant| started.elapsed() < Duration::from_secs(30);
        while names_in(&pair, "throttle-login").is_empty() {
            assert!(within(started), "{name}: the count never came");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        while try_login(&pair.b, "ana").await.0 != 401 {
            assert!(
                within(started),
                "{name}: a try nobody judged stayed counted"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_login_with_another_relay_key_counts_here_alone_and_writes_nothing() {
    for pair in pairs_keyed(test_limits(), 9).await {
        let name = pair.backing.name();
        limit_tries(&pair, 2, 100);
        let (good, odd) = good_and_odd(&pair);
        assert_eq!(try_login(good, "ana").await.0, 401, "{name}");
        let held = names_in(&pair, "throttle-login");
        // Its own limits hold it, and the fault is reported; nobody is kept out for it.
        let mut answers = Vec::new();
        for _ in 0..3 {
            answers.push(try_login(odd, "ana").await.0);
        }
        assert_eq!(answers, [401, 401, 429], "{name}");
        assert_eq!(names_in(&pair, "throttle-login"), held, "{name}");
        assert!(odd.relay().key_fault().is_some(), "{name}: reported");
        // An unlock there reaches its own counts only, and says so.
        let unlocked = odd.gateway.login_guard().unlock("ana", None).await;
        assert!(unlocked.is_err(), "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_login_without_a_relay_key_counts_here_alone_and_the_fault_is_reported() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let keyless = node(pair.registry.clone(), &pair.limits, None).await;
        let limits = crate::LoginLimits::tries(2, 100);
        pair.a.gateway.set_login_limits(&limits);
        keyless.gateway.set_login_limits(&limits);
        let mut answers = Vec::new();
        for node in [&pair.a, &pair.a, &keyless, &keyless] {
            answers.push(try_login(node, "ana").await.0);
        }
        assert_eq!(
            answers,
            [401, 401, 401, 401],
            "{name}: each counts for itself"
        );
        let started = Instant::now();
        while keyless.relay().key_fault().is_none() {
            assert!(started.elapsed() < GUARD, "{name}: no fault reported");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let fault = keyless.relay().key_fault().unwrap();
        assert!(fault.contains("no relay key"), "{name}: {fault}");
        assert_eq!(pair.a.relay().key_fault(), None, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_login_the_next_step_of_a_sign_in_is_counted_across_gateways() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        limit_tries(&pair, 3, 100);
        // `GET /v1/auth/methods` for a pending sign-in, and `POST /v1/auth/login` naming one: the
        // address is counted before either reads the Registry, whether or not the sign-in is there.
        let mut methods = Vec::new();
        for turn in 0..6 {
            let node = if turn % 2 == 0 { &pair.a } else { &pair.b };
            methods.push(
                reqwest::Client::new()
                    .get(format!("{}/v1/auth/methods", node.base))
                    .header(crate::second_factor::PENDING_HEADER, "no-such-sign-in")
                    .send()
                    .await
                    .unwrap()
                    .status()
                    .as_u16()
                    == 429,
            );
        }
        let want = [false, false, false, true, true, true];
        assert_eq!(methods, want, "{name}: offer_next");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_login_naming_a_pending_sign_in_is_counted_across_gateways() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        limit_tries(&pair, 3, 100);
        let mut next = Vec::new();
        for turn in 0..6 {
            let node = if turn % 2 == 0 { &pair.a } else { &pair.b };
            next.push(
                reqwest::Client::new()
                    .post(format!("{}/v1/auth/login", node.base))
                    .json(&json!({
                        "name": "ana", "secret": "123456",
                        "method": "totp", "pending": "no-such-sign-in"
                    }))
                    .send()
                    .await
                    .unwrap()
                    .status()
                    .as_u16()
                    == 429,
            );
        }
        let want = [false, false, false, true, true, true];
        assert_eq!(next, want, "{name}: continue_login");
    }
}

/// A document of `family` under `name`, put as a Registry writer with the gateways' key would.
fn put_sealed(pair: &Pair, family: &str, name: &str, text: &str) {
    let relay = pair.a.relay();
    relay
        .doc_update(family, name, &mut |_| {
            Ok(ai6::directorates::registry::factors::FactorChange::Put(
                text.to_owned(),
            ))
        })
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_sweep_removes_lapsed_documents_and_those_that_do_not_open_in_every_family() {
    use ai6::directorates::registry::factors::FactorChange;
    let mut limits = test_limits();
    limits.relay.resync = ai6::Seconds(Duration::from_millis(200));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let now = pair.a.relay().store_now().unwrap();
        for family in ["station-proof", "liaison-carry", "liaison-link"] {
            put_sealed(
                &pair,
                family,
                "lapsed",
                &format!(r#"{{"expires":{}}}"#, now - 100.0),
            );
            put_sealed(
                &pair,
                family,
                "standing",
                &format!(r#"{{"expires":{}}}"#, now + 3600.0),
            );
            put_sealed(&pair, family, "not-a-document", "[1, 2]");
            // Written by someone without the key: it opens for nobody.
            pair.registry
                .factor_update(family, "unsealed", &mut |_| {
                    Ok(FactorChange::Put("not sealed under any key".to_owned()))
                })
                .unwrap();
        }
        // What an older gateway left: its counts, and the sign-ins that waited at it.
        for (family, key, text) in [
            ("login-tries", "a-count", "sealed or not".to_owned()),
            (
                "pending",
                "lapsed",
                format!(r#"{{"person":"p","expires":{}}}"#, now - 100.0),
            ),
            (
                "pending",
                "waits",
                format!(r#"{{"person":"p","expires":{}}}"#, now + 300.0),
            ),
        ] {
            pair.registry
                .factor_update(family, key, &mut |_| Ok(FactorChange::Put(text.clone())))
                .unwrap();
        }
        // A gateway started later than those were written, as one of a deploy is.
        let _later = node(pair.registry.clone(), &pair.limits, key_of(7)).await;
        let started = Instant::now();
        loop {
            let swept = ["station-proof", "liaison-carry", "liaison-link"]
                .iter()
                .all(|family| names_in(&pair, family) == ["standing"])
                && names_in(&pair, "login-tries").is_empty()
                && names_in(&pair, "pending") == ["waits"];
            if swept {
                break;
            }
            assert!(
                started.elapsed() < GUARD,
                "{name}: left {:?}",
                names_in(&pair, "station-proof")
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn ha_station_proof_swept_documents_are_not_a_way_back_for_a_proof() {
    use crate::station_link_tests::certified;
    use ai6::directorates::q::sealing::STATION_PROOF_HEADER;
    use reqwest::{Method, StatusCode};

    let root = certified::root();
    let owner = certified::credential(&root, "x", 1);
    let target = "/v1/station/credential";
    let mut limits = test_limits();
    limits.relay.resync = ai6::Seconds(Duration::from_millis(200));
    for pair in pairs(limits).await {
        let name = pair.backing.name();
        let a = serve_node(pair.a.gateway.clone().secret_trust(certified::trust(&root))).await;
        let b = serve_node(pair.b.gateway.clone().secret_trust(certified::trust(&root))).await;
        // B's own clock runs ten minutes ahead: whatever it reads of a document's end, it must not
        // take a nonce away while the proof can still be used.
        *crate::relay::locked(&pair.b.relay().clock_skew) = 600.0;
        let first = certified::request(&a.base, &owner, Method::GET, target)
            .build()
            .unwrap();
        let proof = first.headers().get(STATION_PROOF_HEADER).unwrap().clone();
        let client = reqwest::Client::new();
        assert_eq!(
            client.execute(first).await.unwrap().status(),
            StatusCode::OK
        );
        // Several sweeps at both gateways.
        tokio::time::sleep(Duration::from_secs(2)).await;
        let replayed = client
            .get(format!("{}{target}", b.base))
            .header(STATION_PROOF_HEADER, proof)
            .send()
            .await
            .unwrap();
        assert_eq!(
            replayed.status(),
            StatusCode::UNAUTHORIZED,
            "{name}: the same proof at B after the sweeps"
        );
        // A proof outside its own validity is refused whether or not a document stands for it.
        let old = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
            - 10_000.0;
        let stale = owner.header_value("GET", target, old).unwrap();
        for base in [&a.base, &b.base] {
            let answer = client
                .get(format!("{base}{target}"))
                .header(STATION_PROOF_HEADER, stale.clone())
                .send()
                .await
                .unwrap();
            assert_eq!(answer.status(), StatusCode::UNAUTHORIZED, "{name}: stale");
        }
    }
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn ha_station_proof_taken_at_both_gateways_at_once_is_accepted_once() {
    use crate::station_link_tests::certified;
    use ai6::directorates::q::sealing::STATION_PROOF_HEADER;
    use reqwest::{Method, StatusCode};

    let root = certified::root();
    let owner = certified::credential(&root, "x", 1);
    let target = "/v1/station/credential";
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        let a = serve_node(pair.a.gateway.clone().secret_trust(certified::trust(&root))).await;
        let b = serve_node(pair.b.gateway.clone().secret_trust(certified::trust(&root))).await;
        let first = certified::request(&a.base, &owner, Method::GET, target)
            .build()
            .unwrap();
        let proof = first.headers().get(STATION_PROOF_HEADER).unwrap().clone();
        let at = |base: String| {
            let proof = proof.clone();
            async move {
                reqwest::Client::new()
                    .get(format!("{base}{target}"))
                    .header(STATION_PROOF_HEADER, proof)
                    .send()
                    .await
                    .unwrap()
                    .status()
            }
        };
        let (one, two) = tokio::join!(at(a.base.clone()), at(b.base.clone()));
        let mut got = [one, two];
        got.sort();
        assert_eq!(got, [StatusCode::OK, StatusCode::UNAUTHORIZED], "{name}");
    }
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn ha_station_proof_is_refused_when_the_registry_hangs_or_the_key_differs() {
    use crate::station_link_tests::certified;
    use reqwest::{Method, StatusCode};

    let root = certified::root();
    let owner = certified::credential(&root, "x", 1);
    let target = "/v1/station/credential";
    let mut limits = test_limits();
    limits.relay.registry_wait = ai6::Seconds(Duration::from_millis(300));
    for pair in pairs_keyed(limits, 9).await {
        let name = pair.backing.name();
        let (good, odd) = good_and_odd(&pair);
        let a = serve_node(good.gateway.clone().secret_trust(certified::trust(&root))).await;
        let b = serve_node(odd.gateway.clone().secret_trust(certified::trust(&root))).await;
        // Another key: nothing it takes can be believed.
        assert_eq!(
            certified::request(&b.base, &owner, Method::GET, target)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "{name}: another relay key"
        );
        // A Registry that does not answer.
        *crate::relay::locked(&good.relay().writes_stall) = Duration::from_secs(4);
        let started = Instant::now();
        assert_eq!(
            certified::request(&a.base, &owner, Method::GET, target)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "{name}: a hung Registry"
        );
        assert!(started.elapsed() < Duration::from_secs(3), "{name}");
        *crate::relay::locked(&good.relay().writes_stall) = Duration::ZERO;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_a_change_of_related_documents_is_decided_from_what_the_other_gateway_left() {
    use ai6::directorates::registry::factors::FactorChange;
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        for round in 0..20 {
            let family = format!("related-{round}");
            let barrier = Arc::new(std::sync::Barrier::new(3));
            let mut work = Vec::new();
            // Each gateway claims only where nobody has.
            for (node, claim) in [(&pair.a, "held-a"), (&pair.b, "held-b")] {
                let registry = node.gateway.registry.clone().unwrap();
                let (barrier, family) = (barrier.clone(), family.clone());
                work.push(tokio::task::spawn_blocking(move || {
                    barrier.wait();
                    registry
                        .factor_mutate(&family, &mut |held| {
                            if held.iter().any(|(key, _)| key.starts_with("held-")) {
                                return Ok(Vec::new());
                            }
                            Ok(vec![(
                                claim.to_owned(),
                                FactorChange::Put("mine".to_owned()),
                            )])
                        })
                        .unwrap();
                }));
            }
            // And one of them goes on writing another document of the family between the two.
            let registry = pair.b.gateway.registry.clone().unwrap();
            let (gate, between) = (barrier.clone(), family.clone());
            work.push(tokio::task::spawn_blocking(move || {
                gate.wait();
                for turn in 0..5 {
                    registry
                        .factor_update(&between, "other", &mut |_| {
                            Ok(FactorChange::Put(turn.to_string()))
                        })
                        .unwrap();
                }
            }));
            for done in work {
                done.await.unwrap();
            }
            let held = pair.registry.factor_documents(&family).unwrap();
            assert_eq!(held.len(), 2, "{name}, round {round}: {held:?}");
            assert_eq!(held[1], ("other".to_owned(), "4".to_owned()), "{name}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_gateway_follows_how_long_a_sign_in_waits_and_its_tries() {
    let pair = pair(Backing::File, test_limits()).await.unwrap();
    let mut login = crate::LoginLimits::tries(3, 100);
    login.pending_seconds = Duration::from_secs(7);
    login.pending_tries = 2;
    login.max_pins = 9;
    pair.a.gateway.set_login_limits(&login);
    let flow = format!("{:?}", pair.a.gateway.flow().ok().unwrap());
    assert!(
        flow.contains("lasts_s: 7") && flow.contains("tries: 2"),
        "{flow}"
    );
    assert_eq!(pair.a.gateway.login_guard().login().max_pins, 9);
}

/// Two right steps at the same moment at two gateways, one at each, end in one completed
/// sign-in: whichever settles first receives it, and the other finds it gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ha_two_right_steps_at_once_complete_a_waiting_sign_in_once() {
    use coqui_access::{Factor, Offer, SignInDecision};
    use coqui_access_kit::flow::{Found, Marks, Next, SignedIn, Tried};

    const WHAT: &str = "sign_in/browser";
    let password = Factor {
        method: "password".to_owned(),
        provider: Some("local".to_owned()),
        person: Some("alice-id".to_owned()),
    };
    let code = Factor {
        method: "totp".to_owned(),
        provider: Some("totp".to_owned()),
        person: Some("alice-id".to_owned()),
    };
    let wants_code = SignInDecision {
        complete: false,
        methods: vec![Offer {
            method: "totp".to_owned(),
            providers: Vec::new(),
        }],
        ..SignInDecision::default()
    };
    let complete = SignInDecision {
        complete: true,
        ..SignInDecision::default()
    };
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        for round in 0..50 {
            let (first, second) = (
                pair.a.gateway.flow().ok().unwrap(),
                pair.b.gateway.flow().ok().unwrap(),
            );
            let who = SignedIn::new("alice-id", vec![password.clone()]);
            let begun = first.first(WHAT, who).unwrap();
            let Next::More { token, .. } = first.settle(begun, &wants_code).unwrap() else {
                panic!("{name}: the sign-in did not wait");
            };
            let barrier = Arc::new(std::sync::Barrier::new(2));
            let mut tries = Vec::new();
            for flow in [first, second] {
                let (barrier, token) = (barrier.clone(), token.clone());
                let (code, complete) = (code.clone(), complete.clone());
                tries.push(tokio::task::spawn_blocking(move || {
                    let Found::Waits(waiting) = flow.find(WHAT, &token).unwrap() else {
                        return false;
                    };
                    barrier.wait();
                    let Tried::Held(trying) = flow.begin_try(waiting).unwrap() else {
                        return false;
                    };
                    let mut step = trying.pass(code, Marks::default()).unwrap();
                    loop {
                        match flow.settle(step, &complete).unwrap() {
                            Next::Complete { .. } => return true,
                            Next::Again(merged) => step = merged,
                            Next::More { .. } | Next::Refused | Next::Ended => return false,
                        }
                    }
                }));
            }
            let mut completed = 0;
            for attempt in tries {
                completed += usize::from(attempt.await.unwrap());
            }
            assert_eq!(
                completed, 1,
                "{name}, round {round}: one sign-in, one completion"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_a_gateway_whose_clock_runs_ahead_does_not_sweep_frames_the_registry_calls_fresh() {
    for pair in pairs(test_limits()).await {
        let name = pair.backing.name();
        // A frame is stamped with the Registry's clock when it is written.
        pair.registry
            .frames_append("skewed-stream", &[(1, b"frame".to_vec())], 100, 1 << 20)
            .unwrap();
        // B's own clock is a thousand watch lifetimes fast: swept by it, the frame would be
        // ancient.
        let ttl = pair.b.relay().limits().relay.watch_ttl.0.as_secs_f64();
        *crate::relay::locked(&pair.b.relay().clock_skew) = 1000.0 * ttl;
        let limits = pair.b.relay().limits().relay.clone();
        pair.b.relay().resync(&limits);
        assert_eq!(
            pair.registry
                .frames_since(&["skewed-stream"], 0, 10)
                .unwrap()
                .len(),
            1,
            "{name}: a fresh frame was swept by a gateway's own clock"
        );
    }
}
