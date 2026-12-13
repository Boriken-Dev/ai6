//! The AI6 account provider kind: coqui-acp's `account_provider`, with the host's lent hand.
//!
//! [`Ai6AccountProvider`] has coqui-acp's nine slots with the same request and answer types. The
//! six that do work (`login`, `renew`, `watch`, `usage`, `models`, `signed_in`) take one more last
//! argument, `host`, an [`AccountHost`] the Station lends for that call alone: it says where the
//! call runs ([`AccountHostContext`]) and answers the lookups the Station decides, an egress
//! ([`Egress`]) and a secret. A Rust provider written against coqui-acp's `AccountProvider`
//! keeps working: [`NativeAccountProvider`] wraps it and drops `host`. A provider in a script
//! serves this kind directly, and the Station never hands the native `account_provider` kind to
//! a script.
//!
//! Slot order is the ABI: append, never reorder.

use coqui_acp_api::{
    AccountKeeper, AccountModelsQuery, AccountOffer, AccountProvider, AccountProviderInfo,
    AccountRef, AccountUsage, AccountUsageQuery, AccountWatch, LoginOutcome, LoginPrompter,
    LoginRequest, ModelListing, ProcessSpawner, RenewReport, RenewRequest, SignedInCheck,
    SignedInQuery, WatchRequest,
};
use guatiao::library::{Object, ProviderError};
use guatiao::{FromValue, Schema, Secret, Status, ToValue};

/// Where one call of an account provider runs and for whom, as the Station fills it for each call.
///
/// Every field but `station` is absent when the call has no such thing: a read made for the
/// Station itself names no Run, and a login made before any pool holds the account names no pool.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct AccountHostContext {
    /// The ID of the Station making the call.
    pub station: String,
    /// The Operation the call is made for.
    pub operation: Option<String>,
    /// The pool of the account the call is for.
    pub pool: Option<String>,
    /// The account the call is for, as `pool/account`.
    pub account: Option<String>,
    /// The Run the call is made for.
    pub run: Option<String>,
    /// The codename of the Agent the Run belongs to.
    pub agent: Option<String>,
    /// The egress the call runs under, which [`AccountHost::egress`] answers for `""` as well;
    /// absent for a call the Station makes for itself.
    pub egress: Option<String>,
}

impl AccountHostContext {
    /// A context of the Station `station` with nothing else said.
    #[must_use]
    pub fn new(station: impl Into<String>) -> Self {
        Self {
            station: station.into(),
            ..Self::default()
        }
    }

    /// The Operation the call is made for.
    #[must_use]
    pub fn operation(mut self, operation: impl Into<String>) -> Self {
        self.operation = Some(operation.into());
        self
    }

    /// The pool of the account the call is for.
    #[must_use]
    pub fn pool(mut self, pool: impl Into<String>) -> Self {
        self.pool = Some(pool.into());
        self
    }

    /// The account the call is for, as `pool/account`.
    #[must_use]
    pub fn account(mut self, account: impl Into<String>) -> Self {
        self.account = Some(account.into());
        self
    }

    /// The Run the call is made for.
    #[must_use]
    pub fn run(mut self, run: impl Into<String>) -> Self {
        self.run = Some(run.into());
        self
    }

    /// The codename of the Agent the Run belongs to.
    #[must_use]
    pub fn agent(mut self, agent: impl Into<String>) -> Self {
        self.agent = Some(agent.into());
        self
    }

    /// The egress the call runs under.
    #[must_use]
    pub fn egress(mut self, egress: impl Into<String>) -> Self {
        self.egress = Some(egress.into());
        self
    }
}

/// One header of an [`HttpRequest`] or an [`HttpResponse`].
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::guatiao)]
pub struct HttpHeader {
    /// The header's name.
    pub name: String,
    /// Its value.
    pub value: String,
}

impl HttpHeader {
    /// A header `name` with `value`.
    #[must_use]
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }
}

/// One request an [`Egress`] makes for a provider: `http` or `https` only, never followed to
/// another address.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::guatiao)]
pub struct HttpRequest {
    /// The method, such as `GET`.
    pub method: String,
    /// The address, with its scheme.
    pub url: String,
    /// The headers sent.
    #[map(default)]
    pub headers: Vec<HttpHeader>,
    /// The body sent; empty for none.
    #[map(default)]
    pub body: Vec<u8>,
}

impl HttpRequest {
    /// A request of `method` to `url` with no header and no body.
    #[must_use]
    pub fn new(method: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            method: method.into(),
            url: url.into(),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// The request with one more header.
    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push(HttpHeader::new(name, value));
        self
    }

    /// The request with `body`.
    #[must_use]
    pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }
}

/// What an [`Egress`] read back: the answer as it came, a redirect included.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::guatiao)]
pub struct HttpResponse {
    /// The status code.
    pub status: u16,
    /// The headers.
    #[map(default)]
    pub headers: Vec<HttpHeader>,
    /// The body, at most what the Station's limit allows.
    #[map(default)]
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// An answer with `status` and no header and no body.
    #[must_use]
    pub fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }
}

/// A place a call's requests go out from, lent by the host: the Theater's or the Station's own.
#[guatiao::kind(object, name = "ai6_egress")]
pub trait Egress: Send + Sync {
    /// Makes `request` and answers what came back. A refusal (an address that is not `http` or
    /// `https`, an isolated place, a body past the limit, a timeout) is an error that names no
    /// header value.
    fn fetch(&self, request: HttpRequest) -> Result<HttpResponse, ProviderError>;
}

/// What the Station lends an account provider for one call: where it runs and what it may ask for.
///
/// Every lookup the host does not allow answers `GUATIAO_ERR_NOT_FOUND`, refusal and absence
/// alike, so a provider cannot tell a secret or an egress that exists from one that does not.
#[guatiao::kind(object, name = "ai6_account_host")]
pub trait AccountHost: Send + Sync {
    /// Where this call runs and for whom.
    fn context(&self) -> Result<AccountHostContext, ProviderError>;

    /// The egress `id` names. `""` and the context's own `egress` are the call's own place; any
    /// other id is `GUATIAO_ERR_NOT_FOUND`.
    fn egress(&self, id: &str) -> Result<Object<dyn Egress>, ProviderError>;

    /// The secret `name`: the loadout secret the account the call is for references, or the
    /// credential key of the kind (`api_key`) that reads one. Any other name, and a call with no
    /// account, is `GUATIAO_ERR_NOT_FOUND`. The answer is wiped when it is dropped.
    #[sensitive]
    fn secret(&self, name: &str) -> Result<Secret<String>, ProviderError>;
}

/// A host that answers `GUATIAO_ERR_NOT_FOUND` to every lookup and carries its context: what a
/// call made where no lookup is offered (the Station's own reads) hands a provider.
#[derive(Debug, Clone)]
pub struct NoAccountHost {
    context: AccountHostContext,
}

impl NoAccountHost {
    /// A host with no lookups, whose [`AccountHost::context`] is `context`.
    #[must_use]
    pub fn new(context: AccountHostContext) -> Self {
        Self { context }
    }

    /// The host as the object a provider slot takes.
    #[must_use]
    pub fn object(context: AccountHostContext) -> Object<dyn AccountHost> {
        Self::new(context).into_object()
    }
}

fn not_found(what: &str) -> ProviderError {
    ProviderError::new(
        Status::GUATIAO_ERR_NOT_FOUND,
        &format!("this call is offered no {what}"),
    )
}

impl AccountHost for NoAccountHost {
    fn context(&self) -> Result<AccountHostContext, ProviderError> {
        Ok(self.context.clone())
    }

    fn egress(&self, _: &str) -> Result<Object<dyn Egress>, ProviderError> {
        Err(not_found("egress"))
    }

    fn secret(&self, _: &str) -> Result<Secret<String>, ProviderError> {
        Err(not_found("secret"))
    }
}

/// An account provider, as the Station calls one: coqui-acp's `account_provider` with `host`
/// added last to each slot that does work.
///
/// The slots mean what [`coqui_acp_api::AccountProvider`]'s mean, each with the same requests,
/// answers and refusals. `host` is handed over with the call, like the other objects: the
/// provider destroys it, even when it refuses.
#[guatiao::kind(name = "ai6_account_provider")]
pub trait Ai6AccountProvider: Send + Sync {
    /// Who the provider is. See `AccountProvider::describe`.
    fn describe(&self) -> Result<AccountProviderInfo, ProviderError>;

    /// The kinds of account it makes and the ways to sign in. See `AccountProvider::offers`.
    fn offers(&self) -> Result<AccountOffer, ProviderError>;

    /// The standards the account provides. See `AccountProvider::provides`.
    fn provides(&self, account: AccountRef) -> Result<Vec<String>, ProviderError>;

    /// Signs in to make an account. See `AccountProvider::login`.
    fn login(
        &self,
        request: LoginRequest,
        spawner: Object<dyn ProcessSpawner>,
        prompter: Object<dyn LoginPrompter>,
        host: Object<dyn AccountHost>,
    ) -> Result<LoginOutcome, ProviderError>;

    /// Renews an account's credentials. See `AccountProvider::renew`.
    fn renew(
        &self,
        request: RenewRequest,
        spawner: Object<dyn ProcessSpawner>,
        host: Object<dyn AccountHost>,
    ) -> Result<RenewReport, ProviderError>;

    /// Starts watching an account's credentials. See `AccountProvider::watch`.
    fn watch(
        &self,
        request: WatchRequest,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
        host: Object<dyn AccountHost>,
    ) -> Result<Object<dyn AccountWatch>, ProviderError>;

    /// What an account's plan has used. See `AccountProvider::usage`.
    fn usage(
        &self,
        query: AccountUsageQuery,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
        host: Object<dyn AccountHost>,
    ) -> Result<AccountUsage, ProviderError>;

    /// The models an account may use. See `AccountProvider::models`.
    fn models(
        &self,
        query: AccountModelsQuery,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
        host: Object<dyn AccountHost>,
    ) -> Result<ModelListing, ProviderError>;

    /// Whether the program's own login exists. See `AccountProvider::signed_in`.
    fn signed_in(
        &self,
        query: SignedInQuery,
        host: Object<dyn AccountHost>,
    ) -> Result<SignedInCheck, ProviderError>;
}

/// A coqui-acp account provider as an [`Ai6AccountProvider`]: every slot forwards, and `host` is
/// dropped. The Rust providers are wrapped, not copied.
pub struct NativeAccountProvider(pub Box<dyn AccountProvider>);

impl Ai6AccountProvider for NativeAccountProvider {
    fn describe(&self) -> Result<AccountProviderInfo, ProviderError> {
        self.0.describe()
    }

    fn offers(&self) -> Result<AccountOffer, ProviderError> {
        self.0.offers()
    }

    fn provides(&self, account: AccountRef) -> Result<Vec<String>, ProviderError> {
        self.0.provides(account)
    }

    fn login(
        &self,
        request: LoginRequest,
        spawner: Object<dyn ProcessSpawner>,
        prompter: Object<dyn LoginPrompter>,
        _: Object<dyn AccountHost>,
    ) -> Result<LoginOutcome, ProviderError> {
        self.0.login(request, spawner, prompter)
    }

    fn renew(
        &self,
        request: RenewRequest,
        spawner: Object<dyn ProcessSpawner>,
        _: Object<dyn AccountHost>,
    ) -> Result<RenewReport, ProviderError> {
        self.0.renew(request, spawner)
    }

    fn watch(
        &self,
        request: WatchRequest,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
        _: Object<dyn AccountHost>,
    ) -> Result<Object<dyn AccountWatch>, ProviderError> {
        self.0.watch(request, spawner, keeper)
    }

    fn usage(
        &self,
        query: AccountUsageQuery,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
        _: Object<dyn AccountHost>,
    ) -> Result<AccountUsage, ProviderError> {
        self.0.usage(query, spawner, keeper)
    }

    fn models(
        &self,
        query: AccountModelsQuery,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
        _: Object<dyn AccountHost>,
    ) -> Result<ModelListing, ProviderError> {
        self.0.models(query, spawner, keeper)
    }

    fn signed_in(
        &self,
        query: SignedInQuery,
        _: Object<dyn AccountHost>,
    ) -> Result<SignedInCheck, ProviderError> {
        self.0.signed_in(query)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_with_no_lookups_carries_its_context_and_finds_nothing() {
        let context = AccountHostContext::new("station-a")
            .pool("p")
            .account("p/a")
            .egress("e");
        let host = NoAccountHost::object(context.clone());
        assert_eq!(host.context().unwrap(), context);
        for refused in [
            host.egress("").err().unwrap(),
            host.secret("any").err().unwrap(),
        ] {
            assert_eq!(refused.status, Status::GUATIAO_ERR_NOT_FOUND);
        }
    }

    #[test]
    fn the_context_crosses_as_a_value_and_comes_back() {
        let context = AccountHostContext::new("s").operation("op").run("r");
        let value = context.to_value().unwrap();
        assert_eq!(AccountHostContext::from_value(&value).unwrap(), context);
    }
}
