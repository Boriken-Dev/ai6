//! The Gateway's configuration: limits, access providers and the proxy identity.

use super::*;

/// Limits and trusted origin for one gateway instance.
///
/// The Station token is deliberately omitted from `Debug`; callers should load it
/// from their scoped credential source and never log it.
pub struct GatewayConfig {
    pub(super) public_origin: String,
    pub(super) station_token: String,
    pub(super) limits: GatewayLimits,
    lifetimes: std::sync::RwLock<(Duration, Duration)>,
    secret_limits: std::sync::RwLock<(usize, ai6::Limit)>,
    pub(super) login: LoginLimits,
    unex: std::sync::RwLock<std::sync::Arc<ai6::UnexLimits>>,
}

/// Finite state, payload, fanout and input limits for one gateway.
#[derive(Debug, Clone, Copy)]
pub struct GatewayLimits {
    /// Maximum number of live Runs.
    pub max_runs: usize,
    /// Maximum simultaneous browser connections to one Run.
    pub max_clients_per_run: usize,
    /// Number of value frames retained per Run.
    pub scrollback_events: usize,
    /// Maximum bytes in one guatiao WebSocket or ingress frame.
    pub max_frame_bytes: usize,
    /// Maximum browser input frames accepted per connection per second.
    pub max_input_frames_per_second: u32,
    /// Capacity of the bounded queue between the gateway and its Stations.
    pub input_queue_capacity: usize,
    /// Capacity of each per-Run viewer fanout queue.
    pub fanout_capacity: usize,
    /// Bytes the gateway may hold in buffers across every Run and connection; the
    /// configuration is refused when its limits could exceed it.
    pub buffer_budget_bytes: ai6::Limit,
    /// Connections the gateway keeps slots for; the configuration is refused when its
    /// Runs times connections per Run could exceed it.
    pub client_slots: ai6::Limit,
    /// The fewest bytes the Station token may hold.
    pub station_token_min_bytes: usize,
    /// The most bytes the public origin may hold.
    pub origin_bytes: ai6::Limit,
    /// Bytes the write buffer of a browser's socket holds at least.
    pub socket_buffer_bytes: usize,
}

/// User identity providers used to authenticate and authorize Universal Exports requests.
#[derive(Clone)]
pub struct AccessProviders {
    /// The people's sign-in providers, in the order they are asked a name and a password.
    pub(super) authenticators: Vec<Signer>,
    /// The key provider, which answers bearer keys and nothing else.
    pub(super) keys: Option<KeyProvider>,
    pub(super) directory: Arc<dyn Directory>,
    pub(super) authorizer: Arc<dyn Authorizer>,
    pub(super) proxy_identity: Option<ProxyIdentity>,
    /// Names the person asking for a page from the request itself; read only by the page
    /// routes.
    pub(super) page_authenticator: Option<Arc<dyn Authenticator>>,
    /// The ID a sign-in policy lists the page authenticator by.
    pub(super) page_authenticator_id: Option<String>,
    /// Which methods a sign-in may use; none means each configured method alone is enough.
    pub(super) sign_in: Option<Arc<LiveSignIn>>,
    /// Providers that check a code after an earlier step named the person; never asked for a
    /// first factor.
    pub(super) second: Vec<Signer>,
    /// Where a person's second factor is set up and reset, when a provider keeps one.
    pub(super) factors: Option<Arc<dyn ai6::Accounts>>,
    /// The key one-time code secrets are sealed with; without it no factor is set up.
    pub(super) factor_sealer: Option<Arc<FactorSealer>>,
    /// The passkey provider and the ID a sign-in policy lists it by: a first step that names its
    /// own person, or a step after another, and where people keep their own passkeys.
    pub(super) passkeys: Option<(String, Arc<Passkeys>)>,
    /// The provider that judges Kerberos tickets, which only `POST /v1/auth/negotiate` asks.
    pub(super) negotiating: Option<negotiate::Negotiating>,
}

/// A sign-in provider and the ID a sign-in policy lists it by, when it has one.
#[derive(Clone)]
pub(super) struct Signer {
    pub(super) id: Option<String>,
    pub(super) authenticator: Arc<dyn Authenticator>,
}

#[derive(Clone)]
pub(super) struct ProxyIdentity {
    pub(super) header: HeaderName,
    pub(super) lookup_by: String,
    /// The kit's check of what the proxy sends in [`PROXY_SECRET_HEADER`]; without it no
    /// asserted identity counts.
    pub(super) secret: Option<coqui_access_claims::forwarded::Proxies>,
}

impl AccessProviders {
    /// The authorizer as configured, without compartments.
    pub(super) fn authorizer(&self) -> Arc<dyn Authorizer> {
        Arc::new(ai6::KeyNarrowed::new(self.authorizer.clone()))
    }

    /// Combines the configured authentication, identity and authorization providers.
    pub fn new(
        authenticator: Arc<dyn Authenticator>,
        directory: Arc<dyn Directory>,
        authorizer: Arc<dyn Authorizer>,
    ) -> Self {
        Self {
            authenticators: vec![Signer {
                id: None,
                authenticator,
            }],
            keys: None,
            directory,
            authorizer,
            proxy_identity: None,
            page_authenticator: None,
            page_authenticator_id: None,
            sign_in: None,
            second: Vec::new(),
            factors: None,
            factor_sealer: None,
            passkeys: None,
            negotiating: None,
        }
    }

    /// Adds a sign-in provider for people, asked after those already added: a name and a
    /// password go to each in turn until one claims them. The directory stays the one given to
    /// [`new`](Self::new).
    #[must_use]
    pub fn authenticator(mut self, authenticator: Arc<dyn Authenticator>) -> Self {
        self.authenticators.push(Signer {
            id: None,
            authenticator,
        });
        self
    }

    /// Names the sign-in provider added last by `id`, the ID a sign-in policy lists it by.
    /// A provider with no name is asked only when a policy lists none.
    #[must_use]
    pub fn named(mut self, id: impl Into<String>) -> Self {
        if let Some(last) = self.authenticators.last_mut() {
            last.id = Some(id.into());
        }
        self
    }

    /// Adds a provider that checks a one-time code once an earlier step named the person, listed
    /// in a sign-in policy by `id`. It is never asked for a first factor. With `accounts`, people
    /// set up and reset their factor through it.
    #[must_use]
    pub fn second_factor(
        mut self,
        id: impl Into<String>,
        authenticator: Arc<dyn Authenticator>,
        accounts: Option<Arc<dyn ai6::Accounts>>,
    ) -> Self {
        self.second.push(Signer {
            id: Some(id.into()),
            authenticator,
        });
        if self.factors.is_none() {
            self.factors = accounts;
        }
        self
    }

    /// The key one-time code secrets are sealed with. Without a ready one setting up a factor is
    /// refused.
    #[must_use]
    pub fn factor_sealer(mut self, sealer: Arc<FactorSealer>) -> Self {
        self.factor_sealer = Some(sealer);
        self
    }

    /// Adds the passkey provider, listed in a sign-in policy by `id`. A passkey names its own
    /// person, so it is offered as a first step; after another step it is asked of the person
    /// that step named. Its challenges are issued at `POST /v1/auth/passkey/challenge`, and
    /// people keep their own passkeys at `/v1/user/passkeys`.
    #[must_use]
    pub fn passkeys(mut self, id: impl Into<String>, passkeys: Arc<Passkeys>) -> Self {
        self.passkeys = Some((id.into(), passkeys));
        self
    }

    /// Adds the provider that signs in with a Kerberos ticket, listed in a sign-in policy by `id`:
    /// it answers `POST /v1/auth/negotiate` and nothing else, and makes `negotiate` one of the
    /// methods. `binding` is the channel binding of the certificate clients see, handed to the
    /// provider with each ticket: that of a file, taken up again when the certificate is renewed
    /// ([`ChannelBinding::of_certificate`]), or bytes that stay ([`tls_server_end_point`]). Without
    /// it only a provider that asks for none signs anybody in.
    #[must_use]
    pub fn negotiator(
        mut self,
        id: impl Into<String>,
        negotiator: Arc<dyn ai6::directorates::m::access::Negotiator>,
        binding: Option<ChannelBinding>,
    ) -> Self {
        self.negotiating = Some(negotiate::Negotiating {
            id: id.into(),
            negotiator,
            binding: binding.map(Arc::new),
        });
        self
    }

    /// Lets `sign_in` decide which methods a sign-in may use. Without it each configured method
    /// alone is enough, from anywhere. Bearer keys are outside it.
    #[must_use]
    pub fn sign_in(mut self, sign_in: Arc<LiveSignIn>) -> Self {
        self.sign_in = Some(sign_in);
        self
    }

    /// Lets `policy` decide which methods a sign-in may use, as it stands; no route changes it.
    #[must_use]
    pub fn sign_in_policy(
        self,
        policy: Arc<dyn ai6::directorates::m::access::SignInPolicy>,
    ) -> Self {
        self.sign_in(Arc::new(LiveSignIn::fixed(policy)))
    }

    /// Takes bearer keys from `keys`. A key is presented as the bearer of a request, never as a
    /// password: the sign-in routes do not ask this provider.
    #[must_use]
    pub fn keys(mut self, keys: KeyProvider) -> Self {
        self.keys = Some(keys);
        self
    }

    /// Access for bearer keys alone: nobody signs in with a password. Add the key provider with
    /// [`keys`](Self::keys).
    pub fn keys_only(directory: Arc<dyn Directory>, authorizer: Arc<dyn Authorizer>) -> Self {
        Self {
            authenticators: Vec::new(),
            keys: None,
            directory,
            authorizer,
            proxy_identity: None,
            page_authenticator: None,
            page_authenticator_id: None,
            sign_in: None,
            second: Vec::new(),
            factors: None,
            factor_sealer: None,
            passkeys: None,
            negotiating: None,
        }
    }

    /// Uses a sanitized identity header supplied by the trusted reverse proxy.
    ///
    /// The proxy must remove any client-provided value for this header and set
    /// it only after authenticating the request. `lookup_by` selects the
    /// Directory attribute used to resolve that identity (commonly `name` or
    /// `email`).
    pub fn from_reverse_proxy(
        directory: Arc<dyn Directory>,
        authorizer: Arc<dyn Authorizer>,
        header: HeaderName,
        lookup_by: impl Into<String>,
    ) -> Self {
        Self {
            authenticators: Vec::new(),
            keys: None,
            directory,
            authorizer,
            proxy_identity: Some(ProxyIdentity {
                header,
                lookup_by: lookup_by.into(),
                secret: None,
            }),
            page_authenticator: None,
            page_authenticator_id: None,
            sign_in: None,
            second: Vec::new(),
            factors: None,
            factor_sealer: None,
            passkeys: None,
            negotiating: None,
        }
    }

    /// Names the person asking for one of Moneypenny's pages by `authenticator`, a provider that
    /// reads the request itself (`coqui_access_mtls`, `coqui_access_proxy`): it is given the
    /// request's headers but cookies, its client's address, and the certificates the client
    /// proved on [`Gateway::serve_tls`]. Only the page routes ask it; no `/v1` route does.
    #[must_use]
    pub fn page_authenticator(mut self, authenticator: Arc<dyn Authenticator>) -> Self {
        self.page_authenticator = Some(authenticator);
        self
    }

    /// Names the page authenticator by `id`, the ID a sign-in policy lists it by.
    #[must_use]
    pub fn page_authenticator_id(mut self, id: impl Into<String>) -> Self {
        self.page_authenticator_id = Some(id.into());
        self
    }

    /// Adds trusted reverse-proxy identity as a login method alongside password login.
    pub fn proxy_identity(mut self, header: HeaderName, lookup_by: impl Into<String>) -> Self {
        self.proxy_identity = Some(ProxyIdentity {
            header,
            lookup_by: lookup_by.into(),
            secret: None,
        });
        self
    }

    /// The secret the reverse proxy sends in [`PROXY_SECRET_HEADER`] with every request; an
    /// asserted identity is accepted only beside it, so a client that reaches the gateway's port
    /// without the proxy (a local process among them) cannot assert one. Without a secret no
    /// asserted identity is accepted.
    ///
    /// # Errors
    ///
    /// A message when `secret` is shorter than `min_bytes` or there is no proxy
    /// identity to guard.
    pub fn proxy_secret(
        mut self,
        secret: impl Into<String>,
        min_bytes: usize,
    ) -> Result<Self, String> {
        let secret = secret.into();
        if secret.len() < min_bytes {
            return Err(format!(
                "the proxy secret must be at least {min_bytes} characters"
            ));
        }
        let proxy = self
            .proxy_identity
            .as_mut()
            .ok_or("a proxy secret needs a proxy identity header")?;
        let mut trust = coqui_access_claims::forwarded::ProxyTrust::default();
        trust.secret_header = Some(PROXY_SECRET_HEADER.to_owned());
        proxy.secret = Some(
            coqui_access_claims::forwarded::Proxies::new(&trust, &[secret.as_bytes()])
                .map_err(|error| error.to_string())?,
        );
        Ok(self)
    }
}

impl fmt::Debug for AccessProviders {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("AccessProviders([REDACTED])")
    }
}

impl Default for GatewayLimits {
    fn default() -> Self {
        Self::from(&ai6::UnexGatewayLimits::default())
    }
}

impl From<&ai6::UnexGatewayLimits> for GatewayLimits {
    /// The record's `[gateway]` table, an absent bound being as large as the type holds.
    fn from(table: &ai6::UnexGatewayLimits) -> Self {
        Self {
            max_runs: table.runs.or_max(),
            max_clients_per_run: table.clients_per_run.or_max(),
            scrollback_events: table.scrollback_events.or_max(),
            max_frame_bytes: table.frame_bytes.or_max(),
            max_input_frames_per_second: table
                .input_frames_per_second
                .get()
                .map_or(u32::MAX, |rate| u32::try_from(rate).unwrap_or(u32::MAX)),
            input_queue_capacity: usize::try_from(table.input_queue).unwrap_or(usize::MAX),
            fanout_capacity: usize::try_from(table.fanout).unwrap_or(usize::MAX),
            buffer_budget_bytes: table.buffer_budget_bytes,
            client_slots: table.client_slots,
            socket_buffer_bytes: table.socket_buffer_bytes.or_max(),
            station_token_min_bytes: usize::try_from(table.station_token_min_bytes)
                .unwrap_or(usize::MAX),
            origin_bytes: table.origin_bytes,
        }
    }
}

impl GatewayConfig {
    /// Creates a gateway config and rejects limits that cannot work together: a zero where
    /// nothing could pass, and Runs, connections and frames that could hold more than
    /// `buffer_budget_bytes` or `client_slots` allow.
    pub fn new(
        public_origin: impl Into<String>,
        station_token: impl Into<String>,
        limits: GatewayLimits,
        attach_token_ttl: Duration,
        write_lease_ttl: Duration,
    ) -> Result<Self, GatewayError> {
        let public_origin = public_origin.into();
        let station_token = station_token.into();
        let authority = public_origin
            .strip_prefix("https://")
            .or_else(|| {
                // A gateway reached on its own loopback address, with no HTTPS in front of it.
                public_origin
                    .strip_prefix("http://")
                    .filter(|authority| is_loopback_authority(authority))
            })
            .unwrap_or_default();
        let retained_bytes = limits.scrollback_events.checked_mul(limits.max_frame_bytes);
        let fanout_bytes = limits.fanout_capacity.checked_mul(limits.max_frame_bytes);
        let input_bytes = limits
            .input_queue_capacity
            .checked_mul(limits.max_frame_bytes);
        let history_budget = limits
            .max_runs
            .checked_mul(retained_bytes.unwrap_or(usize::MAX));
        let fanout_budget = limits
            .max_runs
            .checked_mul(fanout_bytes.unwrap_or(usize::MAX));
        let socket_buffer = limits
            .max_frame_bytes
            .checked_mul(2)
            .map(|bytes| bytes.max(limits.socket_buffer_bytes));
        let socket_budget =
            client_slots_or_max(limits).checked_mul(socket_buffer.unwrap_or(usize::MAX));
        let over_budget = |bytes: Option<usize>| match limits.buffer_budget_bytes.get() {
            Some(budget) => bytes.is_none_or(|bytes| bytes as u64 > budget),
            None => false,
        };
        let over_slots = |slots: Option<usize>| match limits.client_slots.get() {
            Some(budget) => slots.is_none_or(|slots| slots as u64 > budget),
            None => false,
        };
        let total_buffers = history_budget
            .and_then(|history| fanout_budget.and_then(|fanout| history.checked_add(fanout)))
            .and_then(|buffers| buffers.checked_add(input_bytes.unwrap_or(usize::MAX)))
            .and_then(|buffers| socket_budget.and_then(|sockets| buffers.checked_add(sockets)));
        let client_slots = limits.max_runs.checked_mul(limits.max_clients_per_run);
        if authority.is_empty()
            || authority.contains(['/', '?', '#', '@'])
            || !limits.origin_bytes.allows(public_origin.len())
            || station_token.len() < limits.station_token_min_bytes
            || limits.max_runs == 0
            || limits.max_clients_per_run == 0
            || limits.scrollback_events == 0
            || limits.max_frame_bytes == 0
            || limits.max_input_frames_per_second == 0
            || limits.input_queue_capacity == 0
            || limits.fanout_capacity == 0
            || over_slots(client_slots)
            || over_budget(total_buffers)
            || attach_token_ttl.is_zero()
            || write_lease_ttl.is_zero()
        {
            return Err(GatewayError::InvalidConfiguration);
        }
        Ok(Self {
            public_origin: public_origin.trim_end_matches('/').to_owned(),
            station_token,
            limits,
            lifetimes: std::sync::RwLock::new((attach_token_ttl, write_lease_ttl)),
            secret_limits: std::sync::RwLock::new((
                limits.station_token_min_bytes,
                limits.origin_bytes,
            )),
            login: LoginLimits::default(),
            unex: std::sync::RwLock::new(std::sync::Arc::default()),
        })
    }

    /// Replaces the default `[controls]`, `[timeline]` and `[text]` limits (and `[login]`'s
    /// pace) with the `unex` record's; the `[gateway]` table is `limits` of [`GatewayConfig::new`].
    #[must_use]
    pub fn unex_limits(self, limits: ai6::UnexLimits) -> Self {
        self.set_unex_limits(limits);
        self
    }

    /// Makes the gateway run by `limits` from the next request on: the `[controls]`, `[timeline]`,
    /// `[search]`, `[attach]` and `[text]` tables, and the `[gateway]` keys read per request. What
    /// the gateway sized when it started (queues, slots, token lifetimes, `[login]`) keeps its size.
    pub fn set_unex_limits(&self, limits: ai6::UnexLimits) {
        *self
            .unex
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = std::sync::Arc::new(limits);
    }

    /// The `unex` record's limit tables this gateway runs by now.
    pub fn unex(&self) -> std::sync::Arc<ai6::UnexLimits> {
        self.unex
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Replaces the default limits on password and key tries at the login route.
    #[must_use]
    pub fn login_limits(mut self, login: LoginLimits) -> Self {
        self.login = login;
        self
    }

    /// How long an attach token lasts.
    pub fn attach_token_ttl(&self) -> Duration {
        self.lifetimes
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .0
    }

    /// How long a write lease lasts.
    pub fn write_lease_ttl(&self) -> Duration {
        self.lifetimes
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .1
    }

    /// Makes the attach tokens and write leases issued from now on last the given times; those
    /// already issued keep theirs. A zero lifetime is refused and changes nothing.
    pub fn set_lifetimes(
        &self,
        attach_token_ttl: Duration,
        write_lease_ttl: Duration,
    ) -> Result<(), GatewayError> {
        if attach_token_ttl.is_zero() || write_lease_ttl.is_zero() {
            return Err(GatewayError::InvalidConfiguration);
        }
        *self
            .lifetimes
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            (attach_token_ttl, write_lease_ttl);
        Ok(())
    }

    /// Holds the public origin and the Station token to `station_token_min_bytes` and
    /// `origin_bytes` from now on. Both are fixed while the gateway runs, so a value they no
    /// longer satisfy is refused and the earlier ones stay.
    pub fn set_secret_limits(
        &self,
        station_token_min_bytes: usize,
        origin_bytes: ai6::Limit,
    ) -> Result<(), GatewayError> {
        if self.station_token.len() < station_token_min_bytes
            || !origin_bytes.allows(self.public_origin.len())
        {
            return Err(GatewayError::InvalidConfiguration);
        }
        *self
            .secret_limits
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            (station_token_min_bytes, origin_bytes);
        Ok(())
    }

    /// The `station_token_min_bytes` and `origin_bytes` the gateway holds its token and origin to.
    pub fn secret_limits(&self) -> (usize, ai6::Limit) {
        *self
            .secret_limits
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The origin browser requests must match exactly.
    pub fn public_origin(&self) -> &str {
        &self.public_origin
    }
}

impl fmt::Debug for GatewayConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GatewayConfig")
            .field("public_origin", &self.public_origin)
            .field("station_token", &"[REDACTED]")
            .field("limits", &self.limits)
            .field("attach_token_ttl", &self.attach_token_ttl())
            .field("write_lease_ttl", &self.write_lease_ttl())
            .field("login", &self.login)
            .field("unex", &self.unex())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use ai6::RoleAuthorizer;

    use guatiao::library::ProviderError;

    use super::super::test_support::*;

    #[test]
    fn reverse_proxy_access_can_be_configured_without_a_password_authenticator() {
        struct DirectoryStub;

        impl Directory for DirectoryStub {
            fn lookup(&self, _lookup: Lookup) -> Result<Option<Person>, ProviderError> {
                Ok(None)
            }
        }

        let access = AccessProviders::from_reverse_proxy(
            Arc::new(DirectoryStub),
            Arc::new(RoleAuthorizer::default()),
            HeaderName::from_static("x-forwarded-user"),
            "name",
        );

        assert!(access.authenticators.is_empty());
        assert_eq!(
            access
                .proxy_identity
                .as_ref()
                .map(|proxy| (proxy.header.as_str(), proxy.lookup_by.as_str())),
            Some(("x-forwarded-user", "name"))
        );
    }

    #[tokio::test]
    async fn a_hole_in_the_sequence_is_a_gap_on_replay_and_live() {
        // Room for a gap's two frames and the one after them in a viewer's queue.
        let gateway = Gateway::new(
            GatewayConfig::new(
                "https://localhost",
                "m-token-that-is-long-enough-for-testing",
                GatewayLimits {
                    fanout_capacity: 8,
                    ..test_limits()
                },
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap(),
        );
        let (_, _, run) = register(&gateway).await;
        let mut attachment = attach_after(&gateway, &run, &[1, 4], 0).await;
        let (gaps, values) = gaps_and_values(&attachment.replay);
        assert_eq!(gaps, [(1, 4)], "the Station dropped 2 and 3");
        assert_eq!(values, [1, 4000, 4]);

        let token = "m-token-that-is-long-enough-for-testing";
        gateway
            .publish_terminal_output(token, run.clone(), 7, vec![1])
            .await
            .unwrap();
        let mut live = attachment.replay.clone();
        while let Ok(frame) = attachment.events.try_recv() {
            live.push(frame);
        }
        assert_eq!(
            gaps_and_values(&live).0,
            [(1, 4), (4, 7)],
            "a viewer already attached hears of it before the frame that follows it"
        );
        gateway.disconnect(attachment).await;
    }

    #[test]
    fn a_loopback_origin_may_be_plain_http_and_no_other_may() {
        let make = |origin: &str| {
            GatewayConfig::new(
                origin,
                "m-token-that-is-long-enough-for-testing",
                test_limits(),
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
        };
        for kept in [
            "http://127.0.0.1:7082",
            "http://localhost:7082",
            "http://[::1]:7082",
            "https://ai6.example",
        ] {
            assert!(make(kept).is_ok(), "{kept}");
        }
        for refused in [
            "http://ai6.example",
            "http://10.1.2.3:7082",
            "http://127.0.0.1.example",
            "http://127.0.0.1@ai6.example",
            "ftp://localhost",
        ] {
            assert!(make(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn configuration_requires_https_and_finite_bounds() {
        assert!(
            GatewayConfig::new(
                "https://localhost",
                "m-token-that-is-long-enough-for-testing",
                GatewayLimits::default(),
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .is_ok()
        );
        assert!(
            GatewayConfig::new(
                "http://ai6.example",
                "m-token-that-is-long-enough-for-testing",
                test_limits(),
                Duration::from_secs(1),
                Duration::from_secs(1),
            )
            .is_err()
        );
        assert!(
            format!(
                "{:?}",
                GatewayConfig::new(
                    "https://localhost",
                    "very-secret-token-value-0123456789",
                    test_limits(),
                    Duration::from_secs(1),
                    Duration::from_secs(1),
                )
                .unwrap()
            )
            .contains("[REDACTED]")
        );
    }

    #[test]
    fn the_former_ceilings_are_settings() {
        let token = "m-token-that-is-long-enough-for-testing";
        let mut limits = GatewayLimits {
            max_frame_bytes: 4 * 1024 * 1024,
            buffer_budget_bytes: ai6::Limit::UNBOUNDED,
            ..GatewayLimits::default()
        };
        // A frame past 1 MiB and a lease past five minutes are refused by no ceiling now.
        assert!(
            GatewayConfig::new(
                "https://localhost",
                token,
                limits,
                Duration::from_secs(3_600),
                Duration::from_secs(900),
            )
            .is_ok()
        );
        // The budget is still a bound while it is one: the same frames overrun 512 MiB.
        limits.buffer_budget_bytes = GatewayLimits::default().buffer_budget_bytes;
        assert!(
            GatewayConfig::new(
                "https://localhost",
                token,
                limits,
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .is_err()
        );
        // The Station token's least size is a setting too.
        let short = GatewayLimits {
            station_token_min_bytes: 4,
            ..GatewayLimits::default()
        };
        assert!(
            GatewayConfig::new(
                "https://localhost",
                "abcd",
                short,
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .is_ok()
        );
    }
}
