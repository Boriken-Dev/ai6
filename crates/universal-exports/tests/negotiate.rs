//! `POST /v1/auth/negotiate` through the gateway's real routes, with a stand-in for the provider
//! that judges tickets: what is asked for, what signs in and for how long, what is refused and
//! what it costs, and the channel binding the provider is told.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ai6::directorates::m::access::{
    Continuation, Negotiated, Negotiation, NegotiationStep, Negotiator, takes,
};
use ai6::{
    Attempt, Authenticator, ConfigProvider, Description, Directory, FileRegistry, Limit, Lookup,
    Person, SqlProvider, TimeLimit, UnexLimits, Verdict, guatiao::library::ProviderError,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use coqui_access_signin::{RuleDef, SignInRules};
use reqwest::StatusCode;
use reqwest::header::{HeaderMap, SET_COOKIE, WWW_AUTHENTICATE};
use serde_json::{Value, json};
use sha2::Digest as _;
use universal_exports::{
    AccessProviders, ChannelBinding, FactorSealer, Gateway, GatewayConfig, GatewayLimits,
    LiveAccess, LoginLimits, NEGOTIATE_PROVIDER, PASSKEY_PROVIDER, passkey_provider,
    relay::RelayKey, tls_server_end_point,
};

const STATION_TOKEN: &str = "exports-test-credential-with-more-than-32-bytes";
const ORIGIN: &str = "https://exports.example";
const BINDING: &[u8] = b"tls-server-end-point:what-clients-see";

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// Judges a ticket by its text: `NAME` is that person's, `NAME@SECONDS` one that ends so many
/// seconds from now, `first` asks for another round and `second` ends it as alice's.
#[derive(Default)]
struct Tickets(Mutex<Vec<Negotiation>>);

impl Negotiator for Tickets {
    fn negotiate(&self, negotiation: Negotiation) -> Result<NegotiationStep, ProviderError> {
        self.0.lock().unwrap().push(negotiation.clone());
        let ticket = String::from_utf8(negotiation.token.0).unwrap();
        let valid = |name: &str| {
            Verdict::Valid(Lookup {
                by: "name".to_owned(),
                value: name.to_owned(),
                ..Default::default()
            })
        };
        let (name, ends) = match ticket.split_once('@') {
            Some((name, seconds)) => (name, Some(now() + seconds.parse::<i64>().unwrap())),
            None => (ticket.as_str(), None),
        };
        Ok(NegotiationStep::Done(match name {
            "first" => {
                return Ok(NegotiationStep::Continue(Continuation {
                    token: b"more".to_vec().into(),
                    context: "exchange 1".to_owned(),
                }));
            }
            "second" if negotiation.context.as_deref() == Some("exchange 1") => {
                Negotiated::of(valid("alice"))
            }
            "second" | "forged" => Negotiated::of(Verdict::Invalid),
            "other-mechanism" => Negotiated::unknown(),
            "down" => return Err(ProviderError::internal("the keytab cannot be read")),
            "busy" => return Err(coqui_access::error::busy()),
            name => Negotiated {
                verdict: valid(name),
                token: Some(b"mutual".to_vec().into()),
                expires_unix: ends,
            },
        }))
    }
}

/// Accepts `pw` for anybody as a password, and `123456` as a code.
struct Typed {
    takes: &'static str,
    asked: AtomicUsize,
}

impl Typed {
    fn new(takes: &'static str) -> Arc<Self> {
        Arc::new(Self {
            takes,
            asked: AtomicUsize::new(0),
        })
    }
}

impl Authenticator for Typed {
    fn authenticate(&self, attempt: Attempt) -> Result<Verdict, ProviderError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let (by, right) = if self.takes == takes::OTP {
            ("id", "123456")
        } else {
            ("name", "pw")
        };
        Ok(if attempt.secret.as_deref() == Some(right) {
            Verdict::Valid(Lookup {
                by: by.to_owned(),
                value: attempt.name.unwrap_or_default(),
                ..Default::default()
            })
        } else {
            Verdict::Invalid
        })
    }

    fn describe(&self) -> Result<Description, ProviderError> {
        Ok(Description {
            takes: Some(self.takes.to_owned()),
            ..Description::default()
        })
    }
}

/// Alice and Bob.
struct People;

impl Directory for People {
    fn lookup(&self, lookup: Lookup) -> Result<Option<Person>, ProviderError> {
        let name = lookup.value.trim_start_matches("id-").to_owned();
        Ok(["alice", "bob"].contains(&name.as_str()).then(|| Person {
            id: format!("id-{name}"),
            name,
            ..Person::default()
        }))
    }
}

struct Served {
    base: String,
    tickets: Arc<Tickets>,
    passwords: Arc<Typed>,
    server: tokio::task::JoinHandle<()>,
    _dir: tempfile::TempDir,
}

impl Drop for Served {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// How a gateway differs from the plain one of these tests.
struct Rig {
    /// The chains of the one rule of the sign-in policy, each its methods; none is no policy.
    allow: Option<Vec<Vec<&'static str>>>,
    /// The providers that rule names.
    providers: Vec<&'static str>,
    limits: UnexLimits,
    per_address: u32,
    negotiates: bool,
    /// What tickets are bound to; none is [`BINDING`].
    binding: Option<ChannelBinding>,
    /// Whether a passkey is a way in as well.
    passkeys: bool,
    /// Whether the counts are kept in the Registry, for every gateway that shares it.
    shared: bool,
}

impl Default for Rig {
    fn default() -> Self {
        Self {
            allow: None,
            providers: Vec::new(),
            limits: UnexLimits::default(),
            per_address: 50,
            negotiates: true,
            binding: None,
            passkeys: false,
            shared: false,
        }
    }
}

impl Rig {
    fn allowing(chains: &[&[&'static str]]) -> Self {
        Self {
            allow: Some(chains.iter().map(|chain| chain.to_vec()).collect()),
            ..Self::default()
        }
    }

    async fn serve(self) -> Served {
        let dir = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(dir.path().join("registry"));
        let settings = format!("sqlite:{}", dir.path().join("c.db").display());
        let provider: Arc<dyn ConfigProvider> = Arc::new(SqlProvider::open(&settings).unwrap());
        let live =
            Arc::new(LiveAccess::new(provider, vec!["account:alice".to_owned()], None).unwrap());
        let tickets = Arc::new(Tickets::default());
        let passwords = Typed::new(takes::PASSWORD);
        let mut access = AccessProviders::new(passwords.clone(), Arc::new(People), live.clone())
            .named("local")
            .second_factor("totp", Typed::new(takes::OTP), None);
        if self.negotiates {
            let binding = self.binding.unwrap_or_else(|| BINDING.to_vec().into());
            access = access.negotiator(NEGOTIATE_PROVIDER, tickets.clone(), Some(binding));
        }
        let registry: Arc<dyn ai6::RegistryBackend> = Arc::new(registry);
        if self.passkeys {
            let sealer = FactorSealer::new(Some("a sealing key of enough bytes....."), 32).unwrap();
            let settings = ai6::UnexPasskey::default();
            let passkeys = passkey_provider(&registry, &settings, ORIGIN, &Arc::new(sealer));
            access = access.passkeys(PASSKEY_PROVIDER, passkeys.unwrap());
        }
        if let Some(chains) = self.allow {
            let chains: Vec<Vec<String>> = chains
                .into_iter()
                .map(|chain| chain.into_iter().map(str::to_owned).collect())
                .collect();
            let mut rule = RuleDef::new(chains);
            if !self.providers.is_empty() {
                let named: Vec<String> = self.providers.iter().map(|id| (*id).to_owned()).collect();
                rule = rule.providers(named);
            }
            let policy = SignInRules::builder().rule(rule).build().unwrap();
            access = access.sign_in_policy(Arc::new(policy));
        }
        let mut login = LoginLimits::default();
        login.tries.per_address = self.per_address;
        // The counts these tests are not about are out of the way.
        login.tries.per_network = 1000;
        login.tries.per_unknown = 1000;
        let config = GatewayConfig::new(
            ORIGIN,
            STATION_TOKEN,
            GatewayLimits::default(),
            Duration::from_secs(60),
            Duration::from_secs(30),
        )
        .unwrap()
        .unex_limits(self.limits)
        .login_limits(login);
        let mut gateway = Gateway::with_registry(config, registry).access_providers(access);
        if self.shared {
            gateway = gateway
                .relay_key(RelayKey::parse("BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc").unwrap());
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let router = gateway.router();
            let service = router.into_make_service_with_connect_info::<SocketAddr>();
            let _ = axum::serve(listener, service).await;
        });
        Served {
            base,
            tickets,
            passwords,
            server,
            _dir: dir,
        }
    }
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

impl Answer {
    /// What `WWW-Authenticate` says, when it came.
    fn asks(&self) -> Option<&str> {
        self.headers
            .get(WWW_AUTHENTICATE)
            .map(|value| value.to_str().unwrap())
    }

    /// The `Set-Cookie` line of the cookie `name`.
    fn cookie(&self, name: &str) -> Option<&str> {
        self.headers
            .get_all(SET_COOKIE)
            .iter()
            .map(|line| line.to_str().unwrap())
            .find(|line| line.starts_with(&format!("{name}=")))
    }

    fn token(&self) -> &str {
        assert_eq!(self.status, StatusCode::CREATED, "{}", self.body);
        self.body["token"].as_str().unwrap()
    }

    fn lasts(&self) -> f64 {
        assert_eq!(self.status, StatusCode::CREATED, "{}", self.body);
        self.body["expires_in"].as_f64().unwrap()
    }
}

async fn answer(request: reqwest::RequestBuilder) -> Answer {
    let response = request.send().await.unwrap();
    let (status, headers) = (response.status(), response.headers().clone());
    let text = response.text().await.unwrap();
    Answer {
        status,
        headers,
        body: serde_json::from_str(&text).unwrap_or(Value::String(text)),
    }
}

fn line(ticket: &str) -> String {
    format!("Negotiate {}", STANDARD.encode(ticket))
}

impl Served {
    /// A request as the reverse proxy sends a browser's.
    fn page(&self, path: &str) -> reqwest::RequestBuilder {
        self.program(path).header("origin", ORIGIN)
    }

    /// A request as the reverse proxy sends a program's, which names no origin.
    fn program(&self, path: &str) -> reqwest::RequestBuilder {
        reqwest::Client::new()
            .post(format!("{}{path}", self.base))
            .header("x-forwarded-proto", "https")
    }

    /// A browser's sign-in with `ticket`.
    async fn sign_in(&self, ticket: &str) -> Answer {
        self.sign_in_with(ticket, json!({})).await
    }

    async fn sign_in_with(&self, ticket: &str, body: Value) -> Answer {
        answer(
            self.page("/v1/auth/negotiate")
                .header("authorization", line(ticket))
                .json(&body),
        )
        .await
    }

    async fn login(&self, body: Value) -> Answer {
        answer(self.page("/v1/auth/login").json(&body)).await
    }

    fn judged(&self) -> usize {
        self.tickets.0.lock().unwrap().len()
    }

    async fn methods(&self) -> Value {
        let request = reqwest::Client::new().get(format!("{}/v1/auth/methods", self.base));
        answer(request).await.body["methods"].clone()
    }
}

#[tokio::test]
async fn a_request_without_a_ticket_is_asked_for_one_and_costs_its_address_nothing() {
    let rig = Rig {
        per_address: 1,
        ..Rig::default()
    };
    let h = rig.serve().await;
    for _ in 0..4 {
        let asked = answer(h.page("/v1/auth/negotiate").json(&json!({}))).await;
        assert_eq!(asked.status, StatusCode::UNAUTHORIZED);
        assert_eq!(asked.asks(), Some("Negotiate"));
        assert!(asked.headers.get(SET_COOKIE).is_none());
    }
    // Another scheme's credential is no ticket.
    let bearer = h
        .page("/v1/auth/negotiate")
        .bearer_auth("x")
        .json(&json!({}));
    assert_eq!(answer(bearer).await.asks(), Some("Negotiate"));
    assert_eq!(h.judged(), 0);
    assert_eq!(h.sign_in("alice").await.status, StatusCode::CREATED);
}

#[tokio::test]
async fn a_right_ticket_signs_in_and_the_answer_proves_the_gateway() {
    let h = Rig::default().serve().await;
    let signed = h.sign_in("alice").await;
    assert_eq!(signed.status, StatusCode::CREATED, "{}", signed.body);
    assert_eq!(signed.asks(), Some(line("mutual").as_str()));
    assert!(signed.cookie("__Secure-ai6_session").is_some());
    assert!(signed.cookie("__Secure-ai6_negotiate").is_none());
    {
        let judged = h.tickets.0.lock().unwrap();
        let told = &judged[0];
        assert_eq!(told.secure, Some(true));
        assert_eq!(told.peer.as_deref(), Some("127.0.0.1"));
        assert_eq!(told.context, None);
        assert_eq!(told.channel_binding.as_ref().unwrap().0, BINDING);
    }
    let session = reqwest::Client::new()
        .get(format!("{}/v1/auth/session", h.base))
        .bearer_auth(signed.token());
    assert_eq!(answer(session).await.body["person_id"], "id-alice");

    // A program, whose scheme may be written in any case, and a page that asks not to, get no
    // session cookie.
    let ticket = STANDARD.encode("alice");
    let program = h
        .program("/v1/auth/negotiate")
        .header("authorization", format!("negotiate {ticket}"))
        .json(&json!({}));
    let program = answer(program).await;
    assert_eq!(program.status, StatusCode::CREATED);
    assert!(program.headers.get(SET_COOKIE).is_none());
    let declined = h
        .sign_in_with("alice", json!({"session_cookie": false}))
        .await;
    assert_eq!(declined.status, StatusCode::CREATED);
    assert!(declined.cookie("__Secure-ai6_session").is_none());
}

#[tokio::test]
async fn an_exchange_of_two_rounds_goes_on_by_its_cookie() {
    let rig = Rig {
        per_address: 3,
        ..Rig::default()
    };
    let h = rig.serve().await;
    let first = h.sign_in("first").await;
    assert_eq!(first.status, StatusCode::UNAUTHORIZED);
    assert_eq!(first.asks(), Some(line("more").as_str()));
    let cookie = first.cookie("__Secure-ai6_negotiate").unwrap();
    let (pair, rest) = cookie.split_once("; ").unwrap();
    assert_eq!(
        rest,
        "Path=/v1/auth/negotiate; HttpOnly; Secure; SameSite=Strict; Max-Age=30"
    );
    let second = answer(
        h.page("/v1/auth/negotiate")
            .header("cookie", pair)
            .header("authorization", line("second"))
            .json(&json!({})),
    )
    .await;
    assert_eq!(second.status, StatusCode::CREATED, "{}", second.body);
    let ended = second.cookie("__Secure-ai6_negotiate").unwrap();
    assert!(ended.starts_with("__Secure-ai6_negotiate=; "), "{ended}");
    assert!(ended.ends_with("Max-Age=0"), "{ended}");
    // Without its cookie the second round is no exchange's.
    let lost = h.sign_in("second").await;
    assert_eq!(lost.status, StatusCode::UNAUTHORIZED);
    assert_eq!(lost.asks(), None);
    // Exchanges only begun are bounded as well: the provider keeps something for each.
    let mut held_off = false;
    for _ in 0..4 {
        held_off |= h.sign_in("first").await.status == StatusCode::TOO_MANY_REQUESTS;
    }
    assert!(held_off);
}

#[tokio::test]
async fn a_refused_ticket_asks_for_no_other_and_is_counted_against_its_address() {
    for ticket in ["forged", "other-mechanism", "nobody", "alice@-5"] {
        let rig = Rig {
            per_address: 2,
            ..Rig::default()
        };
        let h = rig.serve().await;
        for _ in 0..2 {
            let refused = h.sign_in(ticket).await;
            assert_eq!(refused.status, StatusCode::UNAUTHORIZED, "{ticket}");
            assert_eq!(refused.asks(), None, "{ticket}");
            assert_eq!(refused.body["reason"], "failed", "{ticket}");
        }
        assert_eq!(h.judged(), 2);
        // The next is held off unjudged, a right one too, and says when to come back.
        let held = h.sign_in("alice").await;
        assert_eq!(held.status, StatusCode::TOO_MANY_REQUESTS, "{ticket}");
        assert!(held.headers.get("retry-after").is_some());
        assert_eq!(h.judged(), 2);
    }
}

#[tokio::test]
async fn refused_tickets_cost_nobody_behind_their_address_another_way_in() {
    for shared in [false, true] {
        let rig = || Rig {
            per_address: 2,
            passkeys: true,
            shared,
            ..Rig::allowing(&[&["password", "totp"], &["passkey"], &["negotiate"]])
        };
        // Exchanges begun and tickets refused, until the address may send no more.
        let h = rig().serve().await;
        for expected in [401, 401, 429] {
            assert_eq!(h.sign_in("first").await.status, expected);
        }
        assert_eq!(h.sign_in("forged").await.status, StatusCode::UNAUTHORIZED);
        let held = h.sign_in("alice").await;
        assert_eq!(held.status, StatusCode::TOO_MANY_REQUESTS);

        // A passkey is asked for and answered, and a password goes on to its code.
        let challenge = answer(h.page("/v1/auth/passkey/challenge").json(&json!({}))).await;
        assert_eq!(challenge.status, StatusCode::OK, "{}", challenge.body);
        let wrong = json!({
            "method": "passkey", "challenge": challenge.body["challenge"], "secret": "{}"
        });
        assert_eq!(h.login(wrong).await.status, StatusCode::UNAUTHORIZED);
        let waits = h.login(json!({"name": "alice", "secret": "pw"})).await;
        assert_eq!(waits.status, StatusCode::ACCEPTED, "{}", waits.body);
        let code = json!({
            "pending": waits.body["pending"], "method": "totp", "secret": "123456"
        });
        let signed = h.login(code).await;
        assert_eq!(signed.status, StatusCode::CREATED, "{}", signed.body);

        // And the other way about.
        let h = rig().serve().await;
        let unknown = json!({"pending": "nobody's", "method": "totp", "secret": "123456"});
        for expected in [401, 401, 429] {
            assert_eq!(h.login(unknown.clone()).await.status, expected);
        }
        assert_eq!(h.sign_in("alice").await.status, StatusCode::CREATED);
    }
}

#[tokio::test]
async fn another_persons_ticket_at_a_later_step_is_counted_with_the_tickets() {
    let rig = Rig {
        per_address: 1,
        ..Rig::allowing(&[&["password", "negotiate"], &["password", "totp"]])
    };
    let h = rig.serve().await;
    let waits = h.login(json!({"name": "alice", "secret": "pw"})).await;
    assert_eq!(waits.status, StatusCode::ACCEPTED);
    let pending = &waits.body["pending"];
    let others = h.sign_in_with("bob", json!({"pending": pending})).await;
    assert_eq!(others.status, StatusCode::UNAUTHORIZED);
    let held = h.sign_in_with("alice", json!({"pending": pending})).await;
    assert_eq!(held.status, StatusCode::TOO_MANY_REQUESTS);
    let code = json!({"pending": pending, "method": "totp", "secret": "123456"});
    let signed = h.login(code).await;
    assert_eq!(signed.status, StatusCode::CREATED, "{}", signed.body);
}

#[tokio::test]
async fn a_ticket_for_no_sign_in_under_way_reaches_no_provider() {
    let rig = Rig {
        per_address: 4,
        ..Rig::allowing(&[&["password", "negotiate"]])
    };
    let h = rig.serve().await;
    let password = json!({"name": "alice", "secret": "pw"});
    let waits = h.login(password.clone()).await;
    assert_eq!(waits.status, StatusCode::ACCEPTED);
    let ended = json!({"pending": waits.body["pending"]});
    let signed = h.sign_in_with("alice", ended.clone()).await;
    assert_eq!(signed.status, StatusCode::CREATED, "{}", signed.body);
    let judged = h.judged();

    // One that ended, one that never was, and a program's, which no page continues.
    let programs = answer(h.program("/v1/auth/login").json(&password)).await;
    assert_eq!(programs.status, StatusCode::ACCEPTED);
    let programs = json!({"pending": programs.body["pending"]});
    let never = json!({"pending": "one that never was"});
    let refused = h.sign_in_with("alice", ended.clone()).await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
    assert_eq!(refused.body["reason"], "ended");
    assert_eq!(refused.asks(), None);
    let said = |answer: &Answer| {
        let mut names: Vec<_> = answer.headers.keys().map(|name| name.to_string()).collect();
        names.sort();
        (answer.status, names, answer.body.clone())
    };
    for pending in [&never, &programs] {
        let other = h.sign_in_with("alice", pending.clone()).await;
        assert_eq!(said(&other), said(&refused), "{pending}");
    }
    // Without a ticket each is asked for one, which says nothing of it either.
    for pending in [&ended, &never] {
        let bare = answer(h.page("/v1/auth/negotiate").json(pending)).await;
        assert_eq!(
            (bare.status, bare.asks()),
            (StatusCode::UNAUTHORIZED, Some("Negotiate"))
        );
    }
    // A name tried is a try, as a ticket refused is.
    assert_eq!(h.sign_in_with("alice", never.clone()).await.status, 401);
    assert_eq!(h.sign_in_with("alice", never).await.status, 429);
    assert_eq!(h.judged(), judged, "no provider was asked");
}

#[tokio::test]
async fn right_tickets_use_up_no_tries() {
    let rig = Rig {
        per_address: 1,
        ..Rig::default()
    };
    let h = rig.serve().await;
    for _ in 0..4 {
        assert_eq!(h.sign_in("alice").await.status, StatusCode::CREATED);
    }
}

#[tokio::test]
async fn a_header_that_is_too_long_or_no_ticket_reaches_no_provider() {
    let mut limits = UnexLimits::default();
    limits.negotiate.header_bytes = Limit::at(64);
    let rig = Rig {
        limits,
        ..Rig::default()
    };
    let h = rig.serve().await;
    let long = h.sign_in(&"x".repeat(200)).await;
    assert_eq!(long.status, StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE);
    let garbled = h
        .page("/v1/auth/negotiate")
        .header("authorization", "Negotiate !!")
        .json(&json!({}));
    assert_eq!(answer(garbled).await.status, StatusCode::BAD_REQUEST);
    let unknown = h.sign_in_with("alice", json!({"name": "alice"})).await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(h.judged(), 0);

    // A ticket that lists many groups is long, and fits by default.
    let h = Rig::default().serve().await;
    let long = h.sign_in(&"x".repeat(60_000)).await;
    assert_eq!(long.status, StatusCode::UNAUTHORIZED);
    assert_eq!(h.judged(), 1);
}

#[tokio::test]
async fn another_origin_and_a_request_without_https_are_refused_unjudged() {
    let h = Rig::default().serve().await;
    let send = |h: &Served, origin: Option<&str>, proto: Option<&str>| {
        let mut request = reqwest::Client::new()
            .post(format!("{}/v1/auth/negotiate", h.base))
            .header("authorization", line("alice"))
            .json(&json!({}));
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        if let Some(proto) = proto {
            request = request.header("x-forwarded-proto", proto);
        }
        answer(request)
    };
    for (origin, proto) in [
        (Some("https://elsewhere.example"), Some("https")),
        (Some(ORIGIN), Some("http")),
        (None, Some("http")),
        (None, None),
    ] {
        let refused = send(&h, origin, proto).await;
        assert_eq!(
            refused.status,
            StatusCode::FORBIDDEN,
            "{origin:?} {proto:?}"
        );
        assert_eq!(refused.asks(), None);
    }
    assert_eq!(h.judged(), 0);

    let mut limits = UnexLimits::default();
    limits.negotiate.plain = true;
    let rig = Rig {
        limits,
        ..Rig::default()
    };
    let h = rig.serve().await;
    assert_eq!(send(&h, None, None).await.status, StatusCode::CREATED);
    let told = h.tickets.0.lock().unwrap()[0].clone();
    assert_eq!(told.secure, Some(false));
    assert_eq!(told.channel_binding, None, "no TLS, so nothing to bind to");
}

#[tokio::test]
async fn the_first_token_ends_with_the_ticket_the_setting_or_what_was_asked() {
    let h = Rig::default().serve().await;
    assert!(h.sign_in("alice").await.lasts() > 1_000.0);
    let by_ticket = h.sign_in("alice@60").await.lasts();
    assert!(by_ticket <= 60.0 && by_ticket > 40.0, "{by_ticket}");
    let asked = h
        .sign_in_with("alice@600", json!({"ttl_seconds": 30}))
        .await
        .lasts();
    assert!(asked <= 30.0 && asked > 15.0, "{asked}");
    let past = h
        .sign_in_with("alice", json!({"ttl_seconds": 999_999_999}))
        .await;
    assert_eq!(past.status, StatusCode::BAD_REQUEST);

    let mut limits = UnexLimits::default();
    limits.negotiate.max_ttl = TimeLimit::secs(120);
    let rig = Rig {
        limits,
        ..Rig::default()
    };
    let h = rig.serve().await;
    for ticket in ["alice", "alice@100000"] {
        let by_setting = h.sign_in(ticket).await.lasts();
        assert!(by_setting <= 120.0 && by_setting > 100.0, "{by_setting}");
    }
    assert!(h.sign_in("alice@60").await.lasts() <= 60.0);
}

#[tokio::test]
async fn the_method_is_offered_where_a_provider_takes_tickets_and_login_never_asks_it() {
    let h = Rig::default().serve().await;
    assert_eq!(h.methods().await, json!(["password", "negotiate"]));
    let password = h.login(json!({"name": "alice", "secret": "pw"})).await;
    assert_eq!(password.status, StatusCode::CREATED);
    let wrong_route = h
        .login(json!({"method": "negotiate", "name": "alice", "secret": "pw"}))
        .await;
    assert_eq!(wrong_route.status, StatusCode::BAD_REQUEST);
    assert_eq!(h.passwords.asked.load(Ordering::SeqCst), 1);
    assert_eq!(h.judged(), 0);
    // And a ticket is no password provider's.
    assert_eq!(h.sign_in("alice").await.status, StatusCode::CREATED);
    assert_eq!(h.passwords.asked.load(Ordering::SeqCst), 1);

    let rig = Rig {
        negotiates: false,
        ..Rig::default()
    };
    let h = rig.serve().await;
    assert_eq!(h.methods().await, json!(["password"]));
    assert_eq!(h.sign_in("alice").await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_policy_decides_a_ticket_as_it_does_a_password() {
    let h = Rig::allowing(&[&["password"]]).serve().await;
    assert_eq!(h.methods().await, json!(["password"]));
    let refused = h.sign_in("alice").await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.asks(), None);
    // Nor is a ticket asked for where none would be taken.
    let bare = answer(h.page("/v1/auth/negotiate").json(&json!({}))).await;
    assert_eq!((bare.status, bare.asks()), (StatusCode::FORBIDDEN, None));
    assert_eq!(h.judged(), 0);

    for (provider, status) in [
        ("local", StatusCode::FORBIDDEN),
        (NEGOTIATE_PROVIDER, StatusCode::CREATED),
    ] {
        let rig = Rig {
            providers: vec![provider],
            ..Rig::allowing(&[&["negotiate"]])
        };
        let h = rig.serve().await;
        assert_eq!(h.sign_in("alice").await.status, status, "{provider}");
    }
}

#[tokio::test]
async fn a_policy_that_asks_for_a_code_after_a_ticket_gets_it_and_the_ticket_still_ends_the_token()
{
    let h = Rig::allowing(&[&["negotiate", "totp"]]).serve().await;
    let waits = h.sign_in("alice@60").await;
    assert_eq!(waits.status, StatusCode::ACCEPTED, "{}", waits.body);
    assert_eq!(waits.body["methods"], json!(["totp"]));
    assert_eq!(waits.asks(), Some(line("mutual").as_str()));
    assert!(waits.cookie("__Secure-ai6_session").is_none());
    let pending = &waits.body["pending"];
    let code = |secret: &str| json!({"pending": pending, "method": "totp", "secret": secret});
    let wrong = h.login(code("000000")).await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    let signed = h.login(code("123456")).await;
    assert!(signed.lasts() <= 60.0, "{}", signed.body);
    assert!(signed.cookie("__Secure-ai6_session").is_some());
}

#[tokio::test]
async fn a_ticket_is_the_next_step_of_the_sign_in_of_its_own_person() {
    let h = Rig::allowing(&[&["password", "negotiate"]]).serve().await;
    // The steps of a chain come in any order: the ticket first, then the password.
    let first = h.sign_in("alice@60").await;
    assert_eq!(first.status, StatusCode::ACCEPTED);
    assert_eq!(first.body["methods"], json!(["password"]));
    let mut password = json!({"method": "password", "name": "alice", "secret": "pw"});
    password["pending"] = first.body["pending"].clone();
    let signed = h.login(password).await;
    assert!(signed.lasts() <= 60.0, "{}", signed.body);

    let waits = h.login(json!({"name": "alice", "secret": "pw"})).await;
    assert_eq!(waits.status, StatusCode::ACCEPTED);
    assert_eq!(waits.body["methods"], json!(["negotiate"]));
    let next = json!({"pending": waits.body["pending"]});
    // The login route takes no ticket's place.
    let mut unproven = next.clone();
    unproven["method"] = json!("negotiate");
    assert_eq!(h.login(unproven).await.status, StatusCode::BAD_REQUEST);
    let others = h.sign_in_with("bob", next.clone()).await;
    assert_eq!(others.status, StatusCode::UNAUTHORIZED);
    assert_eq!(others.asks(), None);
    let signed = h.sign_in_with("alice@60", next.clone()).await;
    assert!(signed.lasts() <= 60.0, "{}", signed.body);
    assert_eq!(signed.asks(), Some(line("mutual").as_str()));
    // It is taken once.
    let again = h.sign_in_with("alice", next).await;
    assert_eq!(again.status, StatusCode::UNAUTHORIZED);
    assert_eq!(again.body["reason"], "ended");
}

#[tokio::test]
async fn a_sign_in_by_ticket_is_renewed_and_resumed_as_any_other() {
    for rig in [Rig::default(), Rig::allowing(&[&["negotiate"]])] {
        let h = rig.serve().await;
        let signed = h.sign_in("alice@60").await;
        let renewed = answer(h.page("/v1/auth/renew").bearer_auth(signed.token())).await;
        assert_eq!(renewed.status, StatusCode::OK, "{}", renewed.body);
        assert!(renewed.body["expires_in"].as_f64().unwrap() > 60.0);
        let cookie = signed.cookie("__Secure-ai6_session").unwrap();
        let (pair, _) = cookie.split_once("; ").unwrap();
        let resumed = answer(h.page("/v1/auth/resume").header("cookie", pair)).await;
        assert_eq!(resumed.status, StatusCode::CREATED, "{}", resumed.body);
        assert_eq!(h.judged(), 1, "no ticket is asked again");
    }
}

#[tokio::test]
async fn a_renewal_gives_the_lifetime_that_was_asked_for_again() {
    let minute = |renewed: &Answer| {
        assert_eq!(renewed.status, StatusCode::OK, "{}", renewed.body);
        let lasts = renewed.body["expires_in"].as_f64().unwrap();
        assert!(lasts <= 60.0 && lasts > 40.0, "{lasts}");
    };
    // A program that asks for a minute, as `ai6ctl --negotiate` does.
    let h = Rig::default().serve().await;
    let signed = answer(
        h.program("/v1/auth/negotiate")
            .header("authorization", line("alice"))
            .json(&json!({"ttl_seconds": 60})),
    )
    .await;
    for _ in 0..2 {
        minute(&answer(h.program("/v1/auth/renew").bearer_auth(signed.token())).await);
    }

    // What the first step asked for holds through the next, whichever comes first.
    let h = Rig::allowing(&[&["negotiate", "totp"], &["password", "totp"]])
        .serve()
        .await;
    let by_ticket = h.sign_in_with("alice", json!({"ttl_seconds": 60})).await;
    let by_password = h
        .login(json!({"name": "alice", "secret": "pw", "ttl_seconds": 60}))
        .await;
    for waits in [by_ticket, by_password] {
        assert_eq!(waits.status, StatusCode::ACCEPTED, "{}", waits.body);
        let code = json!({
            "pending": waits.body["pending"], "method": "totp", "secret": "123456"
        });
        let signed = h.login(code).await;
        minute(&answer(h.page("/v1/auth/renew").bearer_auth(signed.token())).await);
    }
}

#[tokio::test]
async fn a_ticket_is_bound_to_the_certificate_the_file_holds_now() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("front.pem");
    let before = pem(&made(&rcgen::PKCS_ECDSA_P256_SHA256));
    let after = pem(&made(&rcgen::PKCS_ECDSA_P256_SHA256));
    std::fs::write(&path, &before).unwrap();
    let rig = Rig {
        binding: Some(ChannelBinding::of_certificate(&path).unwrap()),
        ..Rig::default()
    };
    let h = rig.serve().await;
    let told = async || {
        assert_eq!(h.sign_in("alice").await.status, StatusCode::CREATED);
        let judged = h.tickets.0.lock().unwrap();
        judged.last().unwrap().channel_binding.clone().unwrap().0
    };
    let of = |pem: &str| tls_server_end_point(pem.as_bytes()).unwrap();
    assert_eq!(told().await, of(&before));
    // Half written at a renewal: the last good one stays, until the file is whole.
    std::fs::write(&path, &after[..after.len() / 2]).unwrap();
    assert_eq!(told().await, of(&before));
    std::fs::write(&path, &after).unwrap();
    assert_eq!(told().await, of(&after), "with no restart");
    std::fs::remove_file(&path).unwrap();
    assert_eq!(told().await, of(&after));
}

#[tokio::test]
async fn a_provider_that_cannot_answer_refuses_nobody_and_costs_no_try() {
    let rig = Rig {
        per_address: 1,
        ..Rig::default()
    };
    let h = rig.serve().await;
    for (ticket, again) in [("down", false), ("busy", true), ("down", false)] {
        let failed = h.sign_in(ticket).await;
        assert_eq!(failed.status, StatusCode::SERVICE_UNAVAILABLE, "{ticket}");
        assert_eq!(failed.asks(), None);
        assert_eq!(failed.body["reason"], "unavailable");
        assert_eq!(failed.headers.contains_key("retry-after"), again);
        // Why is the log's to say.
        assert!(!failed.body.to_string().contains("keytab"));
    }
    assert_eq!(h.sign_in("alice").await.status, StatusCode::CREATED);
}

/// `der` as a PEM certificate.
fn pem(der: &[u8]) -> String {
    let text = STANDARD.encode(der);
    let lines: Vec<&str> = text
        .as_bytes()
        .chunks(64)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect();
    format!(
        "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
        lines.join("\n")
    )
}

fn made(algorithm: &'static rcgen::SignatureAlgorithm) -> Vec<u8> {
    let key = rcgen::KeyPair::generate_for(algorithm).unwrap();
    let names = vec!["exports.example".to_owned()];
    let params = rcgen::CertificateParams::new(names).unwrap();
    params.self_signed(&key).unwrap().der().to_vec()
}

fn replaced(der: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut out = der.to_vec();
    let mut found = 0;
    for at in 0..=der.len() - from.len() {
        if der[at..].starts_with(from) {
            out[at..at + to.len()].copy_from_slice(to);
            found += 1;
        }
    }
    assert_eq!(found, 2, "the algorithm is named twice in a certificate");
    out
}

#[test]
fn the_channel_binding_hashes_the_certificate_as_its_signature_does() {
    let bound = |hash: &[u8]| [b"tls-server-end-point:", hash].concat();
    let p256 = made(&rcgen::PKCS_ECDSA_P256_SHA256);
    let p384 = made(&rcgen::PKCS_ECDSA_P384_SHA384);
    let sha256 = bound(&sha2::Sha256::digest(&p256));
    assert_eq!(
        tls_server_end_point(pem(&p256).as_bytes()),
        Ok(sha256.clone())
    );
    assert_eq!(
        tls_server_end_point(pem(&p384).as_bytes()),
        Ok(bound(&sha2::Sha384::digest(&p384)))
    );
    // Of a chain, the first certificate: the server's own.
    let chain = pem(&p256) + &pem(&p384);
    assert_eq!(tls_server_end_point(chain.as_bytes()), Ok(sha256));

    // The same certificate naming other algorithms; nothing here checks a signature.
    // `ecdsa-with-SHA256` as DER: tag, length, 1.2.840.10045.4.3.2.
    let named = [0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
    let mut by_512 = named;
    by_512[9] = 0x04;
    let by_512 = replaced(&p256, &named, &by_512);
    assert_eq!(
        tls_server_end_point(pem(&by_512).as_bytes()),
        Ok(bound(&sha2::Sha512::digest(&by_512)))
    );
    // SHA-1 (1.3.14.3.2.26, with a parameter that keeps the length) is replaced by SHA-256.
    let sha1 = [0x06, 0x05, 0x2b, 0x0e, 0x03, 0x02, 0x1a, 0x02, 0x01, 0x00];
    let by_sha1 = replaced(&p256, &named, &sha1);
    assert_eq!(
        tls_server_end_point(pem(&by_sha1).as_bytes()),
        Ok(bound(&sha2::Sha256::digest(&by_sha1)))
    );

    let undefined = tls_server_end_point(pem(&made(&rcgen::PKCS_ED25519)).as_bytes()).unwrap_err();
    assert!(undefined.contains("names no hash"), "{undefined}");
    let empty = tls_server_end_point(b"").unwrap_err();
    assert!(empty.contains("no certificate"), "{empty}");
}
