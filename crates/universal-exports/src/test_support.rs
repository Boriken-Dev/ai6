//! Test doubles and helpers used by the tests of several modules.

use super::*;
use ai6::{FileRegistry, RoleAuthorizer};
use ai6_diptel::{TerminalData, TerminalDirection, terminal_frames};
use guatiao::library::ProviderError;

pub(super) const PROXY_TEST_SECRET: &str = "proxy-secret-that-is-long-enough-for-tests";

pub(crate) fn test_limits() -> GatewayLimits {
    GatewayLimits {
        max_runs: 4,
        max_clients_per_run: 3,
        scrollback_events: 2,
        max_frame_bytes: 1024,
        max_input_frames_per_second: 20,
        input_queue_capacity: 2,
        fanout_capacity: 2,
        ..GatewayLimits::default()
    }
}

pub(super) fn gateway() -> Gateway {
    Gateway::new(
        GatewayConfig::new(
            "https://localhost",
            "m-token-that-is-long-enough-for-testing",
            test_limits(),
            Duration::from_secs(30),
            Duration::from_secs(30),
        )
        .unwrap(),
    )
}

pub(super) async fn register(gateway: &Gateway) -> (OperationId, MissionId, RunId) {
    let station = OperationId::new("station-a").unwrap();
    let mission = MissionId::new("mission-a").unwrap();
    let run = RunId::new("provider-id-a").unwrap();
    gateway
        .register_run(
            "m-token-that-is-long-enough-for-testing",
            station.clone(),
            mission.clone(),
            run.clone(),
        )
        .await
        .unwrap();
    (station, mission, run)
}

pub(super) async fn grant(gateway: &Gateway, mode: AttachMode) -> String {
    let (station, mission, run) = register(gateway).await;
    gateway
        .issue_attach_token(
            "m-token-that-is-long-enough-for-testing",
            AttachGrant {
                operation_id: station,
                mission_id: mission,
                run_id: run,
                mode,
            },
        )
        .await
        .unwrap()
}

pub(super) fn output(run: &RunId, sequence: u64) -> (Vec<u8>, Vec<u8>) {
    let event = TerminalData::new(
        run.clone(),
        sequence,
        TerminalDirection::Output,
        vec![0xff, sequence as u8],
    )
    .unwrap();
    terminal_frames(&event).unwrap()
}

/// The gaps in `frames`, as (after, before), and the sequences of its other values, in order.
pub(super) fn gaps_and_values(frames: &[Vec<u8>]) -> (Vec<(u64, u64)>, Vec<u64>) {
    let mut receiver = FrameReceiver::new();
    let (mut gaps, mut values) = (Vec::new(), Vec::new());
    for frame in frames {
        match receiver.accept(frame).unwrap() {
            Some(IncomingFrame::Gap(gap)) => {
                gaps.push((gap.after(), gap.before()));
                // Where it falls: nothing older follows.
                values.push(gap.before() * 1000);
            }
            Some(IncomingFrame::Terminal(data)) => values.push(data.sequence()),
            _ => {}
        }
    }
    (gaps, values)
}

/// Publishes output at each of `sequences`, then attaches after `after`.
pub(super) async fn attach_after(
    gateway: &Gateway,
    run: &RunId,
    sequences: &[u64],
    after: u64,
) -> Attachment {
    let token = "m-token-that-is-long-enough-for-testing";
    for sequence in sequences {
        gateway
            .publish_terminal_output(token, run.clone(), *sequence, vec![1])
            .await
            .unwrap();
    }
    let grant = grant(gateway, AttachMode::Read).await;
    let ticket = gateway.exchange_attach_token(&grant).await.unwrap();
    gateway.attach(run, &ticket, after).await.unwrap()
}

/// The step a password sign-in of Alice's passed.
pub(super) fn password_steps() -> Vec<SignInFactor> {
    vec![SignInFactor::try_new("password", None, Some("alice-id".to_owned())).unwrap()]
}

pub(super) struct OneAccount;

impl Authenticator for OneAccount {
    fn authenticate(&self, attempt: Attempt) -> Result<Verdict, ProviderError> {
        Ok(
            if attempt.name.as_deref() == Some("alice")
                && attempt.secret.as_deref() == Some("right")
            {
                Verdict::Valid(Lookup {
                    by: "name".to_owned(),
                    value: "alice".to_owned(),
                    ..Default::default()
                })
            } else {
                Verdict::Invalid
            },
        )
    }
}

impl Directory for OneAccount {
    fn lookup(&self, lookup: Lookup) -> Result<Option<Person>, ProviderError> {
        Ok((lookup.value == "alice").then(|| Person {
            id: "alice-id".to_owned(),
            name: "alice".to_owned(),
            ..Person::default()
        }))
    }
}

/// Alice, until `gone` is set: the directory answers for her no longer.
pub(crate) struct Leaving {
    pub(crate) gone: Arc<std::sync::atomic::AtomicBool>,
}

impl Authenticator for Leaving {
    fn authenticate(&self, attempt: Attempt) -> Result<Verdict, ProviderError> {
        OneAccount.authenticate(attempt)
    }
}

impl Directory for Leaving {
    fn lookup(&self, lookup: Lookup) -> Result<Option<Person>, ProviderError> {
        if lookup.value == "bob" {
            return Ok(Some(Person {
                id: "bob-id".to_owned(),
                name: "bob".to_owned(),
                ..Person::default()
            }));
        }
        let known = ["alice", "alice-id"].contains(&lookup.value.as_str());
        Ok(
            (known && !self.gone.load(std::sync::atomic::Ordering::SeqCst)).then(|| Person {
                id: "alice-id".to_owned(),
                name: "alice".to_owned(),
                ..Person::default()
            }),
        )
    }
}

/// A gateway under `change`d `[gateway]` limits, for what signing in and renewing do.
pub(super) struct Signing {
    pub(super) base: String,
    pub(super) registry: FileRegistry,
    pub(super) gone: Arc<std::sync::atomic::AtomicBool>,
    server: tokio::task::JoinHandle<()>,
    pub(super) _directory: crate::controls::tests::CaseDir,
}

impl Drop for Signing {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Signing {
    pub(super) async fn new(change: impl FnOnce(&mut ai6::UnexGatewayLimits)) -> Self {
        Self::built(change, LoginLimits::default(), |providers| providers).await
    }

    pub(super) async fn built(
        change: impl FnOnce(&mut ai6::UnexGatewayLimits),
        login: LoginLimits,
        providers: impl FnOnce(AccessProviders) -> AccessProviders,
    ) -> Self {
        Self::started(change, login, providers, false).await
    }

    pub(super) async fn started(
        change: impl FnOnce(&mut ai6::UnexGatewayLimits),
        login: LoginLimits,
        providers: impl FnOnce(AccessProviders) -> AccessProviders,
        first_start: bool,
    ) -> Self {
        Self::started_on(change, login, providers, first_start, |gateway| gateway).await
    }

    /// [`Self::started`] on the gateway as `set` leaves it.
    pub(super) async fn started_on(
        change: impl FnOnce(&mut ai6::UnexGatewayLimits),
        login: LoginLimits,
        providers: impl FnOnce(AccessProviders) -> AccessProviders,
        first_start: bool,
        set: impl FnOnce(Gateway) -> Gateway,
    ) -> Self {
        let mut limits = ai6::UnexLimits::default();
        // The idle limit is its own tests': the others judge renewal by the cap alone.
        limits.gateway.session_idle = TimeLimit::UNBOUNDED;
        change(&mut limits.gateway);
        let config = GatewayConfig::new(
            "https://localhost",
            "m-token-that-is-long-enough-for-testing",
            test_limits(),
            Duration::from_secs(30),
            Duration::from_secs(30),
        )
        .unwrap()
        .unex_limits(limits)
        .login_limits(login);
        let directory = crate::controls::tests::CaseDir::new();
        let registry = FileRegistry::open(directory.path());
        let gone = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let people = Arc::new(Leaving { gone: gone.clone() });
        let gateway = Gateway::with_registry(config, Arc::new(registry.clone()))
            .access_providers(providers(AccessProviders::new(
                people.clone(),
                people,
                Arc::new(RoleAuthorizer::default()),
            )))
            .first_start_sign_in(first_start);
        let gateway = set(gateway);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                gateway
                    .router()
                    .into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        Self {
            base,
            registry,
            gone,
            server,
            _directory: directory,
        }
    }

    /// Signs in as Alice, naming the lifetime when `ttl_seconds` does.
    pub(super) async fn login(&self, ttl_seconds: Option<u64>) -> reqwest::Response {
        let mut body = serde_json::json!({"name": "alice", "secret": "right"});
        if let Some(ttl_seconds) = ttl_seconds {
            body["ttl_seconds"] = ttl_seconds.into();
        }
        reqwest::Client::new()
            .post(format!("{}/v1/auth/login", self.base))
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    pub(super) async fn renew(&self, token: &str) -> reqwest::Response {
        reqwest::Client::new()
            .post(format!("{}/v1/auth/renew", self.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
    }

    /// A token of Alice's with these times, returning its value.
    pub(super) fn token(&self, issued_at: f64, expires_at: f64) -> String {
        let token = new_secret();
        let record = AccessTokenRecord::try_builder(
            Uuid::new_v4().to_string(),
            access_token_digest(&token),
            "alice-id",
            issued_at,
            expires_at,
            None,
        )
        .unwrap()
        .factors(password_steps())
        .build();
        self.registry.store_access_token(&record).unwrap();
        token
    }

    pub(super) async fn session(&self, token: &str) -> reqwest::Response {
        reqwest::Client::new()
            .get(format!("{}/v1/auth/session", self.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
    }

    /// A POST as the app's own page sends one.
    pub(super) fn page_post(&self, path: &str) -> reqwest::RequestBuilder {
        reqwest::Client::new()
            .post(format!("{}{path}", self.base))
            .header(ORIGIN, "https://localhost")
            .header("x-forwarded-proto", "https")
    }

    /// Signs in as Alice from the app's page, returning the answer's body and the cookie as
    /// a browser would send it back.
    pub(super) async fn web_login(&self) -> (serde_json::Value, String) {
        let response = self
            .page_post("/v1/auth/login")
            .json(&serde_json::json!({"name": "alice", "secret": "right"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let cookie = set_cookie_of(&response)
            .expect("a web sign-in gets a cookie")
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        (response.json().await.unwrap(), cookie)
    }

    pub(super) async fn resume(&self, cookie: &str) -> reqwest::Response {
        self.page_post("/v1/auth/resume")
            .header(COOKIE, cookie)
            .send()
            .await
            .unwrap()
    }

    /// A session cookie of Alice's with these times, returning it as a browser sends it.
    pub(super) fn cookie(&self, issued_at: f64, expires_at: f64) -> String {
        let value = new_secret();
        let record = AccessTokenRecord::try_builder(
            Uuid::new_v4().to_string(),
            session_cookie_digest(&value),
            "alice-id",
            issued_at,
            expires_at,
            None,
        )
        .unwrap()
        .factors(password_steps())
        .build()
        .into_session_cookie();
        self.registry.store_access_token(&record).unwrap();
        format!("{SESSION_COOKIE}={value}")
    }

    /// The record of a token value, while it stands.
    pub(super) fn record_of(&self, token: &str) -> Option<AccessTokenRecord> {
        self.registry
            .find_access_token(&access_token_digest(token))
            .unwrap()
    }
}

/// The session cookie a response sets (its device cookie is `device_cookie_of`).
pub(super) fn set_cookie_of(response: &reqwest::Response) -> Option<String> {
    response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap().to_owned())
        .find(|cookie| cookie.starts_with("__Secure-ai6_session="))
}

/// Says the response tells the browser to drop the session cookie.
pub(super) fn assert_clears_cookie(response: &reqwest::Response) {
    let set = set_cookie_of(response).expect("the cookie is cleared");
    assert!(set.starts_with("__Secure-ai6_session=;"), "{set}");
    assert!(set.contains("Path=/v1/auth"), "{set}");
    assert!(set.contains("Max-Age=0"), "{set}");
}

/// What `POST /v1/station/first-start-access-tokens` answers `person` with the Station token.
pub(super) async fn first_start_token(signing: &Signing, person: &str) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!(
            "{}/v1/station/first-start-access-tokens",
            signing.base
        ))
        .bearer_auth("m-token-that-is-long-enough-for-testing")
        .json(&serde_json::json!({ "person_id": person }))
        .send()
        .await
        .unwrap()
}
