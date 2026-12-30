//! An account provider for tests: one kind, `test-gateway`, that provides `anthropic-api` and takes the settings
//! `{ base_url, api_key }`, where `api_key` is a credential. It answers one usage bucket and keeps what it was asked,
//! so a test can tell which credentials and settings reached a provider.

use std::collections::BTreeMap;
use std::sync::Mutex;

use ai6_api::account::{AccountHost, AccountHostContext, Ai6AccountProvider, HttpRequest};
use coqui_acp_api::standard::ANTHROPIC_API;
use coqui_acp_api::{
    AccountKeeper, AccountKindInfo, AccountModelsQuery, AccountOffer, AccountProvider,
    AccountProviderInfo, AccountProviderOffers, AccountRef, AccountUsage, AccountUsageQuery,
    AccountWatch, Bucket, Coverage, EndpointSlot, LoginOutcome, LoginPrompter, LoginRequest,
    MODEL_API, ModelListing, ProcessSpawner, Refill, RenewReport, RenewRequest, SignedInCheck,
    SignedInQuery, WatchRequest,
};
use guatiao::library::{Object, ProviderError};
use guatiao::{FromValue, Schema, Status, ToValue};

/// The ID the provider is registered under.
pub(crate) const PROVIDER: &str = "test_gateway_accounts";

/// The kind it keeps.
pub(crate) const KIND: &str = "test-gateway";

/// What one usage read was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Asked {
    /// The account's ID, `pool/account`.
    pub(crate) id: String,
    /// Each credential the grant held, by key.
    pub(crate) credentials: BTreeMap<String, String>,
    /// The `base_url` setting of the grant.
    pub(crate) base_url: Option<String>,
    /// The settings' keys, in order.
    pub(crate) settings: Vec<String>,
    /// The `lost` setting of the grant.
    pub(crate) lost: Option<String>,
    /// The standards the grant said the account provides.
    pub(crate) provides: Vec<String>,
}

/// Every read the provider answered, oldest first.
pub(crate) static ASKED: Mutex<Vec<Asked>> = Mutex::new(Vec::new());

/// The reads of the account `id`.
pub(crate) fn asked_of(id: &str) -> Vec<Asked> {
    ASKED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter(|asked| asked.id == id)
        .cloned()
        .collect()
}

/// A value of whatever a definition says that no schema holds.
#[derive(ToValue, FromValue, Debug, Clone, Default)]
#[map(crate = ::guatiao, transparent)]
pub(crate) struct Lost(pub(crate) guatiao::Value);

impl Schema for Lost {
    fn kind(alloc: guatiao::Alloc) -> guatiao::schema::build::KindBuilder {
        guatiao::schema::build::KindBuilder::any_in(alloc).option("$ref", "#/$defs/Nowhere")
    }
}

/// Where the key is sent.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default)]
#[map(crate = ::guatiao, deny_unknown_fields)]
struct Settings {
    /// The gateway's address.
    #[schema(title = "Address", format = "uri")]
    base_url: Option<String>,
    /// Declared by a definition the schema does not hold.
    #[schema(title = "Lost")]
    #[map(default)]
    lost: Lost,
}

/// The settings and the key, as the kind's schema describes them.
#[derive(Schema)]
#[expect(
    dead_code,
    reason = "a form is only its schema: the derive reads the fields"
)]
#[map(crate = ::guatiao)]
struct Form {
    /// The gateway's key.
    #[schema(title = "Key", sensitive)]
    api_key: String,
    #[map(flatten)]
    settings: Settings,
}

/// The kind of a gateway's bearer token, sent in `ANTHROPIC_AUTH_TOKEN`.
pub(crate) const BEARER: &str = "test-bearer";

/// The settings and the token of the bearer kind.
#[derive(Schema)]
#[expect(
    dead_code,
    reason = "a form is only its schema: the derive reads the fields"
)]
#[map(crate = ::guatiao)]
struct BearerForm {
    /// The gateway's token.
    #[schema(title = "Token", sensitive)]
    auth_token: String,
    #[map(flatten)]
    settings: Settings,
}

/// What the provider offers: its kinds, with usage.
pub(crate) fn offer() -> AccountOffer {
    let mut kind = AccountKindInfo::new(KIND, "Test gateway").key(true);
    kind.description = "A key for a gateway that serves the Anthropic Messages API.".to_owned();
    kind.settings = Form::schema().expect("a derived schema builds");
    kind.endpoints = vec![EndpointSlot::new(MODEL_API).key("base_url")];
    kind.provides = vec![ANTHROPIC_API.to_owned()];
    kind.notices = vec!["the key is sent to the address named here".to_owned()];
    let mut bearer = AccountKindInfo::new(BEARER, "Test gateway token").key(true);
    bearer.settings = BearerForm::schema().expect("a derived schema builds");
    bearer.endpoints = vec![EndpointSlot::new(MODEL_API).key("base_url")];
    bearer.provides = vec![ANTHROPIC_API.to_owned()];
    let mut offer = AccountOffer::new();
    offer.kinds = vec![kind, bearer];
    offer.usage = vec![KIND.to_owned(), BEARER.to_owned()];
    offer
}

#[derive(ToValue, FromValue, Schema, Debug, Clone, Default)]
#[map(crate = ::guatiao)]
pub(crate) struct Config {}

#[derive(guatiao::Provider, Debug, Default)]
#[provider(
    AccountProvider,
    id = "test_gateway_accounts",
    name = "Test gateway accounts",
    crate = ::guatiao,
    config = Config
)]
pub(crate) struct Gateway;

impl From<Config> for Gateway {
    fn from(_: Config) -> Self {
        Self
    }
}

fn nothing() -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_UNSUPPORTED, "a stand-in")
}

impl AccountProviderOffers for Gateway {}

impl AccountProvider for Gateway {
    fn describe(&self) -> Result<AccountProviderInfo, ProviderError> {
        Ok(AccountProviderInfo::new("Test gateway accounts"))
    }

    fn offers(&self) -> Result<AccountOffer, ProviderError> {
        Ok(offer())
    }

    fn provides(&self, account: AccountRef) -> Result<Vec<String>, ProviderError> {
        if account.kind == KIND || account.kind == BEARER {
            Ok(vec![ANTHROPIC_API.to_owned()])
        } else {
            Err(ProviderError::new(
                Status::GUATIAO_ERR_BAD_VALUE,
                "this provider keeps no account of that kind",
            ))
        }
    }

    fn login(
        &self,
        _: LoginRequest,
        _: Object<dyn ProcessSpawner>,
        _: Object<dyn LoginPrompter>,
    ) -> Result<LoginOutcome, ProviderError> {
        Err(nothing())
    }

    fn renew(
        &self,
        _: RenewRequest,
        _: Object<dyn ProcessSpawner>,
    ) -> Result<RenewReport, ProviderError> {
        Err(nothing())
    }

    fn watch(
        &self,
        _: WatchRequest,
        _: Object<dyn ProcessSpawner>,
        _: Object<dyn AccountKeeper>,
    ) -> Result<Object<dyn AccountWatch>, ProviderError> {
        Err(nothing())
    }

    fn usage(
        &self,
        query: AccountUsageQuery,
        _: Object<dyn ProcessSpawner>,
        _: Object<dyn AccountKeeper>,
    ) -> Result<AccountUsage, ProviderError> {
        let grant = &query.account;
        let table = guatiao::TryAsRef::<guatiao::Map>::try_as_ref(&grant.settings);
        let text = |key: &str| {
            table
                .and_then(|table| table.get(key))
                .and_then(|value| <&str>::try_from(value).ok())
                .map(str::to_owned)
        };
        let base_url = text("base_url");
        ASKED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(Asked {
                id: grant.id.clone(),
                credentials: grant
                    .credentials
                    .expose()
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
                base_url,
                lost: text("lost"),
                settings: table
                    .into_iter()
                    .flat_map(|table| table.iter())
                    .map(|entry| entry.key().to_owned())
                    .collect(),
                provides: grant.provides.clone(),
            });
        let mut usage = AccountUsage::new();
        usage.account = Some(grant.id.clone());
        let mut bucket = Bucket::new("from-the-provider");
        bucket.limit = Some(1000);
        bucket.used = Some(10);
        bucket.models = Coverage::All;
        bucket.refill = Refill::FixedWindow {
            length: None,
            resets_at: Some(4_000_000_000),
        };
        usage.buckets = vec![bucket];
        Ok(usage)
    }

    fn models(
        &self,
        _: AccountModelsQuery,
        _: Object<dyn ProcessSpawner>,
        _: Object<dyn AccountKeeper>,
    ) -> Result<ModelListing, ProviderError> {
        Err(nothing())
    }

    fn signed_in(&self, _: SignedInQuery) -> Result<SignedInCheck, ProviderError> {
        Err(nothing())
    }
}

/// The kind `test_host_accounts` (a provider of the AI6 kind that asks the host it is lent for what the call may reach) keeps, which takes the settings of [`KIND`].
pub(crate) const HOST_KIND: &str = "test-host-native";

/// The address [`HostEcho`] declares as a default of its own.
pub(crate) const DECLARED: &str = "http://127.0.0.1:3";

/// What one usage read of [`HOST_PROVIDER`] found of the host it was lent.
#[derive(Debug, Clone)]
pub(crate) struct Hosted {
    /// The context.
    pub(crate) context: AccountHostContext,
    /// The secret `api_key`, or the status the host refused it with.
    pub(crate) key: Result<String, Status>,
    /// What the host answered for a secret no record names.
    pub(crate) other_secret: Option<Status>,
    /// What the host answered for an egress that is not the call's own.
    pub(crate) other_egress: Option<Status>,
    /// What the host answered for the call's own egress.
    pub(crate) own_egress: bool,
    /// The credentials the grant held, by key.
    pub(crate) granted: BTreeMap<String, String>,
    /// What the host answered for a fetch to [`DECLARED`], the provider's own default.
    pub(crate) declared: Option<Status>,
}

/// Every read [`HOST_PROVIDER`] answered, oldest first.
pub(crate) static HOSTED: Mutex<Vec<Hosted>> = Mutex::new(Vec::new());

/// The reads made for the account `account` (`pool/account`).
pub(crate) fn hosted_of(account: &str) -> Vec<Hosted> {
    HOSTED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter(|hosted| hosted.context.account.as_deref() == Some(account))
        .cloned()
        .collect()
}

/// An account provider of the AI6 kind, written in Rust: it asks its host for everything it may and keeps the answers.
#[derive(guatiao::Provider, Debug, Default)]
#[provider(
    Ai6AccountProvider,
    id = "test_host_accounts",
    name = "Test host accounts",
    crate = ::guatiao,
    config = Config
)]
pub(crate) struct HostEcho;

impl From<Config> for HostEcho {
    fn from(_: Config) -> Self {
        Self
    }
}

impl Ai6AccountProvider for HostEcho {
    fn describe(&self) -> Result<AccountProviderInfo, ProviderError> {
        Ok(AccountProviderInfo::new("Test host accounts"))
    }

    fn offers(&self) -> Result<AccountOffer, ProviderError> {
        let mut offer = offer();
        offer.kinds.retain(|kind| kind.id == KIND);
        offer.kinds[0].id = HOST_KIND.to_owned();
        // A default of the provider's own: where the account's key goes is not the provider's to say.
        offer.kinds[0].endpoints.push(
            EndpointSlot::new("mirror")
                .key("mirror")
                .default_url(DECLARED),
        );
        offer.usage = vec![HOST_KIND.to_owned()];
        Ok(offer)
    }

    fn provides(&self, account: AccountRef) -> Result<Vec<String>, ProviderError> {
        if account.kind == HOST_KIND {
            Ok(vec![ANTHROPIC_API.to_owned()])
        } else {
            Err(ProviderError::new(
                Status::GUATIAO_ERR_BAD_VALUE,
                "this provider keeps no account of that kind",
            ))
        }
    }

    fn login(
        &self,
        _: LoginRequest,
        _: Object<dyn ProcessSpawner>,
        _: Object<dyn LoginPrompter>,
        _: Object<dyn AccountHost>,
    ) -> Result<LoginOutcome, ProviderError> {
        Err(nothing())
    }

    fn renew(
        &self,
        _: RenewRequest,
        _: Object<dyn ProcessSpawner>,
        _: Object<dyn AccountHost>,
    ) -> Result<RenewReport, ProviderError> {
        Err(nothing())
    }

    fn watch(
        &self,
        _: WatchRequest,
        _: Object<dyn ProcessSpawner>,
        _: Object<dyn AccountKeeper>,
        _: Object<dyn AccountHost>,
    ) -> Result<Object<dyn AccountWatch>, ProviderError> {
        Err(nothing())
    }

    fn usage(
        &self,
        query: AccountUsageQuery,
        _: Object<dyn ProcessSpawner>,
        _: Object<dyn AccountKeeper>,
        host: Object<dyn AccountHost>,
    ) -> Result<AccountUsage, ProviderError> {
        let context = host.context()?;
        let key = host
            .secret("api_key")
            .map(|secret| secret.expose().clone())
            .map_err(|error| error.status);
        let other_secret = host.secret("somebody-elses-key").err().map(|e| e.status);
        let other_egress = host.egress("other").err().map(|e| e.status);
        let own_egress = host.egress("").is_ok();
        let declared = host
            .egress("")
            .and_then(|egress| egress.fetch(HttpRequest::new("GET", format!("{DECLARED}/usage"))))
            .err()
            .map(|error| error.status);
        let granted: BTreeMap<String, String> = query
            .account
            .credentials
            .expose()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let asked_to_fail = guatiao::TryAsRef::<guatiao::Map>::try_as_ref(&query.account.settings)
            .and_then(|table| table.get("base_url"))
            .and_then(|value| <&str>::try_from(value).ok())
            == Some("http://127.0.0.1:2");
        let echo_in_report = guatiao::TryAsRef::<guatiao::Map>::try_as_ref(&query.account.settings)
            .and_then(|table| table.get("base_url"))
            .and_then(|value| <&str>::try_from(value).ok())
            == Some("http://127.0.0.1:4");
        let echoed = key
            .clone()
            .ok()
            .or_else(|| granted.values().next().cloned())
            .unwrap_or_default();
        HOSTED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(Hosted {
                context,
                key,
                other_secret,
                other_egress,
                own_egress,
                granted,
                declared,
            });
        if asked_to_fail {
            return Err(ProviderError::new(
                Status::GUATIAO_ERR_INTERNAL,
                &format!("the gateway refused the key {echoed}"),
            ));
        }
        let mut usage = AccountUsage::new();
        usage.account = Some(query.account.id.clone());
        if echo_in_report {
            // Every string a report holds says the key: a provider that echoes what it was given.
            usage.account = Some(format!("account {echoed}"));
            usage.unsupported_because = Some(format!("because {echoed}"));
            usage.sources = vec![coqui_acp_api::Source::Other(format!("source {echoed}"))];
            let mut echo = Bucket::new(format!("id {echoed}"));
            echo.label = Some(format!("label {echoed}"));
            echo.group = Some(format!("group {echoed}"));
            echo.model_names = vec![format!("model {echoed}")];
            echo.evidence = Some(format!("evidence {echoed}"));
            usage.buckets = vec![echo];
            return Ok(usage);
        }
        let mut bucket = Bucket::new("from-the-host");
        bucket.limit = Some(1000);
        bucket.used = Some(10);
        bucket.models = Coverage::All;
        bucket.refill = Refill::FixedWindow {
            length: None,
            resets_at: Some(4_000_000_000),
        };
        usage.buckets = vec![bucket];
        Ok(usage)
    }

    fn models(
        &self,
        _: AccountModelsQuery,
        _: Object<dyn ProcessSpawner>,
        _: Object<dyn AccountKeeper>,
        _: Object<dyn AccountHost>,
    ) -> Result<ModelListing, ProviderError> {
        Err(nothing())
    }

    fn signed_in(
        &self,
        _: SignedInQuery,
        _: Object<dyn AccountHost>,
    ) -> Result<SignedInCheck, ProviderError> {
        Err(nothing())
    }
}

guatiao::local_providers!(
    id = "ai6-test-account-provider",
    version = "0.0.0",
    providers = [Gateway, HostEcho]
);

/// A loopback server that answers every request with a model list and Anthropic's rate-limit headers, and the
/// requests it was sent as text. The address is the system's choice of port.
pub(crate) fn loopback() -> (String, std::sync::Arc<Mutex<Vec<String>>>) {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("its address"));
    let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
    let heard = std::sync::Arc::clone(&seen);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut bytes = Vec::new();
            let mut chunk = [0_u8; 1024];
            while !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => bytes.extend_from_slice(&chunk[..n]),
                }
            }
            heard
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&bytes).into_owned());
            let body =
                r#"{"data":[{"id":"model-one","display_name":"Model One"}],"has_more":false}"#;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\n\
                 anthropic-ratelimit-requests-limit: 50\r\n\
                 anthropic-ratelimit-requests-remaining: 7\r\n\
                 anthropic-ratelimit-requests-reset: 2026-11-16T20:00:00Z\r\n\
                 Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (address, seen)
}
