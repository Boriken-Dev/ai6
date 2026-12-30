//! The Gateway's own state: guards, the registry link, providers, pages and the services it starts.

use super::*;

impl Gateway {
    /// The bound on password checks, one for this process.
    pub(crate) fn hashing(&self) -> Arc<hash_bound::HashBound> {
        Arc::clone(&self.hashing)
    }

    pub(crate) fn login_guard(&self) -> std::sync::Arc<SignInThrottle> {
        self.login_guard
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn attach_guard(&self) -> std::sync::Arc<SignInThrottle> {
        let mut guard = self
            .attach_guard
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tries = self.config.unex().gateway.attach_tries;
        if guard.tries != tries {
            *guard = AttachGuard::new(&guard.login, tries);
        }
        Arc::clone(&guard.counter)
    }

    /// Counts a try at an attach route against its address: refused, with a wait, past
    /// `[unex.gateway] attach_tries` in a minute.
    pub(super) fn attach_try(
        &self,
        headers: &HeaderMap,
        connection: Option<SocketAddr>,
    ) -> Result<(), ApiError> {
        let guard = self.attach_guard();
        let source = guard.source(headers, connection);
        match guard.tried_address(source) {
            Some(wait) => Err(ApiError::too_many_attempts(wait)),
            None => Ok(()),
        }
    }

    pub(crate) fn resume_guard(&self) -> std::sync::Arc<SignInThrottle> {
        self.resume_guard
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// What the tickets of single sign-on are counted by.
    pub(crate) fn ticket_guard(&self) -> std::sync::Arc<SignInThrottle> {
        self.ticket_guard
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Makes the login, resume and ticket routes count tries by `limits` from now on. The counts
    /// this process holds start over; the counts the Registry keeps for the site stand, so nobody
    /// held off is let through by the change.
    pub fn set_login_limits(&self, limits: &LoginLimits) {
        self.hashing.set(limits);
        for (guard, scope) in [
            (&self.login_guard, Scope::Login),
            (&self.resume_guard, Scope::Resume),
            (&self.ticket_guard, Scope::Ticket),
        ] {
            *guard
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                std::sync::Arc::new(SignInThrottle::new(limits, scope, self.relay.clone()));
        }
        *self
            .attach_guard
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            AttachGuard::new(limits, self.config.unex().gateway.attach_tries);
    }

    /// Creates the bounded gateway state.
    pub fn new(config: GatewayConfig) -> Self {
        let hashing = Arc::new(hash_bound::HashBound::new(&config.login));
        let login_guard = std::sync::Arc::new(std::sync::RwLock::new(std::sync::Arc::new(
            SignInThrottle::new(&config.login, Scope::Login, None),
        )));
        let resume_guard = std::sync::Arc::new(std::sync::RwLock::new(std::sync::Arc::new(
            SignInThrottle::new(&config.login, Scope::Resume, None),
        )));
        let ticket_guard = std::sync::Arc::new(std::sync::RwLock::new(std::sync::Arc::new(
            SignInThrottle::new(&config.login, Scope::Ticket, None),
        )));
        let controls = ControlBook::new(config.unex().controls.clone());
        let attach_guard = Arc::new(std::sync::Mutex::new(AttachGuard::new(
            &config.login,
            config.unex().gateway.attach_tries,
        )));
        Self {
            config: std::sync::Arc::new(config),
            inner: std::sync::Arc::new(Mutex::new(Inner::default())),
            registry: None,
            station_auth: std::sync::Arc::default(),
            policy: Arc::default(),
            secret_requester: None,
            secret_trust: ai6::directorates::q::sealing::Trust::default(),
            device_nonces: Arc::default(),
            access: None,
            roster: None,
            source_facts: None,
            access_admin: None,
            compartment_reads: Default::default(),
            accounts: None,
            login_guard,
            hashing,
            resume_guard,
            ticket_guard,
            attach_guard,
            controls: Arc::new(std::sync::Mutex::new(controls)),
            control_ready: Arc::default(),
            assistant: None,
            job_poll_max_wait: ai6::AssistantGatewayLimits::default().max_wait.0,
            pages: None,
            pages_config: None,
            stand_ins: Arc::default(),
            first_start_sign_in: false,
            source_reads: Arc::default(),
            mcp_tools: Arc::default(),
            host_acts: Arc::default(),
            pairing: Arc::default(),
            attach: Arc::default(),
            images: None,
            liaison: None,
            agent_links: None,
            browser_links: None,
            station_links: Arc::default(),
            node_links: Arc::default(),
            host_checks: Arc::default(),
            #[cfg(test)]
            router_builds: Arc::default(),
            own_providers: Arc::default(),
            degraded: Arc::default(),
            sightings: Arc::default(),
            waits: Arc::default(),
            relay: None,
            station_notes: None,
            account_sign_ins: Arc::default(),
            check_ins: Arc::default(),
            shared: None,
        }
    }

    /// A [`StandIn`] reading as `person_id` until it is dropped.
    pub(crate) fn stand_in(&self, person_id: &str) -> StandIn {
        let token = new_secret();
        let digest = access_token_digest(&token);
        self.stand_ins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(digest.clone(), person_id.to_owned());
        StandIn {
            token,
            digest,
            stand_ins: self.stand_ins.clone(),
        }
    }

    /// Signs the secret requests this gateway leaves with `signer`, each valid for `lifetime`
    /// seconds. Without one they are unsigned, and only a Station told to accept that acts on them.
    #[must_use]
    pub fn secret_requester(
        mut self,
        signer: ai6::directorates::q::sealing::Signer,
        lifetime: f64,
    ) -> Self {
        self.secret_requester = Some((signer, lifetime));
        self
    }

    /// Verifies the scope-key records it plans from, the Station certificates it seals to and the
    /// answers it reports against `trust`. The default pins no root, so every secret request is
    /// refused until one is set.
    #[must_use]
    pub fn secret_trust(mut self, trust: ai6::directorates::q::sealing::Trust) -> Self {
        self.secret_trust = trust;
        self
    }

    /// What this gateway says of its device certificates when the lifetime it signs is longer than
    /// its own trust takes (`device_lifetime_max` of `sealing.trust`, and the clock skew): its own
    /// checks and those of any host with the default would refuse them.
    #[must_use]
    pub fn secret_prompt_warnings(&self) -> Vec<ai6_diptel::station::SettingsNotice> {
        let lifetime = self
            .config
            .unex()
            .secret_prompts
            .device_certificate_lifetime
            .0
            .as_secs_f64();
        let taken = self.secret_trust.device_lifetime_max() + self.secret_trust.clock_skew();
        if lifetime <= taken {
            return Vec::new();
        }
        vec![
            ai6_diptel::station::SettingsNotice::risk(
                ai6_diptel::station::NoticeKind::Other("device_certificate_lifetime".to_owned()),
                "unex.secret_prompts.device_certificate_lifetime",
            )
            .value(format_args!("{lifetime} seconds"))
            .detail(format!(
                "longer than the {taken} seconds this gateway's trust takes of a device certificate \
                 (device_lifetime_max and the clock skew in sealing.trust): hosts refuse what it \
                 signs until they take more"
            )),
        ]
    }

    /// Marks this gateway a first start: on loopback, with no Station token and no key named in
    /// the configuration. Only such a gateway answers `POST /v1/station/first-start-access-tokens`,
    /// which `ai6ctl login --first-start` asks.
    #[must_use]
    pub fn first_start_sign_in(mut self, first_start: bool) -> Self {
        self.first_start_sign_in = first_start;
        self
    }

    /// Creates a gateway backed by the shared Registry for user access tokens.
    pub fn with_registry(config: GatewayConfig, registry: Arc<dyn RegistryBackend>) -> Self {
        let mut gateway = Self::new(config);
        let relay = relay::Relay::start(Arc::clone(&registry), Arc::clone(&gateway.config));
        // The controls asked at the other gateways are read by the same poller.
        relay.attach(Arc::new(controls::ControlsDriver::new(
            Arc::clone(&gateway.controls),
            Arc::clone(&gateway.control_ready),
        )));
        gateway.station_notes = Some(relay.mirror::<station_link::LinkUp>(
            station_link::LINK_UP_FAMILY,
            Some(gateway.config.unex().relay.presence_every.0),
        ));
        gateway.shared = Some(run_share::RunShare::start(&relay, &gateway.config));
        gateway.attach = run_attach::Relay::with_relay(Arc::clone(&relay));
        sweep::Sweep::start(&relay);
        gateway.relay = Some(relay);
        gateway.registry = Some(registry);
        // The tries at login and resume are the site's, counted in the Registry as well.
        gateway.set_login_limits(&gateway.config.login.clone());
        gateway
    }

    /// Seals what this gateway mails the others with `key`, which every gateway sharing the
    /// Registry holds (`[unex] relay_key`). Without it nothing is sealed and nothing sealed opens.
    #[must_use]
    pub fn relay_key(self, key: relay::RelayKey) -> Self {
        match &self.relay {
            Some(relay) => relay.set_key(key),
            None => tracing::warn!(
                "a relay key is set on a gateway with no Registry, which has no relay to use it"
            ),
        }
        // The counts of tries and the marks of devices are keyed from it.
        self.set_login_limits(&self.config.login.clone());
        self
    }

    /// This gateway's end of the relay between the gateways sharing the Registry; none without a
    /// Registry.
    #[must_use]
    pub fn relay(&self) -> Option<&Arc<relay::Relay>> {
        self.relay.as_ref()
    }

    /// Serves user access through `access`, the configured sign-in providers, directory and
    /// authorizer.
    #[must_use]
    pub fn access_providers(mut self, access: AccessProviders) -> Self {
        self.access = Some(access);
        self
    }

    /// Serves A2A to `config`'s peers: on the HTTP JSON-RPC binding at `/v1/a2a` to a person
    /// signed in as a peer's principal, and on links through [`Gateway::liaison`] and a
    /// [`liaison::LinkListener`]. Without it `/v1/a2a` answers 404.
    #[must_use]
    pub fn liaison_config(mut self, config: liaison::LiaisonConfig) -> Self {
        self.liaison = Some(Arc::new(config));
        self
    }

    /// Serves the links to people's own agents: the WebSocket a relay dials at
    /// `/v1/assistant/agent-link` and the routes that ask for its codes and list and revoke its
    /// links, proving the gateway by the key kept at `identity` (made the first time, by Noise).
    ///
    /// # Errors
    ///
    /// [`GatewayError::InvalidConfiguration`] when the key cannot be read or made.
    pub fn agent_links(
        mut self,
        identity: impl AsRef<std::path::Path>,
    ) -> Result<Self, GatewayError> {
        let links = moneypenny::links::Links::open(identity.as_ref())
            .map_err(|_| GatewayError::InvalidConfiguration)?;
        self.agent_links = Some(Arc::new(links));
        Ok(self)
    }

    /// Serves the links to people's own agents as [`Gateway::agent_links`] does, proving the
    /// gateway by the Noise `identity` the caller holds, wherever it keeps it.
    ///
    /// # Errors
    ///
    /// [`GatewayError::InvalidConfiguration`] when the key is of another method.
    pub fn agent_links_with(
        mut self,
        identity: cabuya::auth::Identity,
    ) -> Result<Self, GatewayError> {
        let links = moneypenny::links::Links::with_identity(identity)
            .map_err(|_| GatewayError::InvalidConfiguration)?;
        self.agent_links = Some(Arc::new(links));
        Ok(self)
    }

    /// Liaison's A2A agent over this gateway, when [`Gateway::liaison`] set one up.
    pub fn liaison(&self) -> Option<liaison::Liaison> {
        let config = self.liaison.clone()?;
        Some(liaison::Liaison::shared(self.clone(), config))
    }

    /// Serves roster administration (`/v1/user/roster/...`) from `source`, the roster every
    /// Station reads. Edits need a source that takes changes, such as a SQL roster; without a
    /// source those routes answer 503.
    #[must_use]
    pub fn roster(mut self, source: Arc<dyn ConfigProvider>) -> Self {
        source.keep_history(
            self.config.unex().text.roster_history.or_max(),
            Arc::new(roster::shown_in_history),
        );
        self.roster = Some(source);
        self
    }

    /// Gives the gateway the policy layers it judges with: its system file, and what it was
    /// started with. Without it the gateway judges against the shipped `default` policy and the
    /// stored `policies` record.
    #[must_use]
    pub fn policy(mut self, policy: Arc<GatewayPolicy>) -> Self {
        self.policy = policy;
        self
    }

    /// The gateway's policy layers.
    #[must_use]
    pub fn policies(&self) -> &Arc<GatewayPolicy> {
        &self.policy
    }

    /// The policy this gateway judges what it stores with now (its system file's limits over the
    /// stored `policies` record). Reads the provider, so call it off the async workers.
    pub(crate) fn effective_policy(
        &self,
    ) -> Result<Arc<ai6::directorates::m::policies::EffectivePolicy>, String> {
        self.policy.effective(self.roster.as_deref())
    }

    /// Reads what is known of a Source instance (its web page, intake labels) through `facts`;
    /// [`published_source_facts`] reads what the Stations publish at check-in, since this gateway
    /// loads no Source provider. An instance `facts` knows nothing of lists no page, and takes
    /// intake labels from its own `labels`.
    #[must_use]
    pub fn source_facts(mut self, facts: SourceFactsFn) -> Self {
        self.source_facts = Some(facts);
        self
    }

    /// What the Source providers say of each instance of `operation`, by the provider's ID.
    pub(crate) fn instance_facts(
        &self,
        operation: &ai6::Operation,
    ) -> Vec<(String, ai6::SourceFacts)> {
        operation
            .sources
            .iter()
            .map(|(name, instance)| {
                let provider = instance.provider.clone().unwrap_or_else(|| name.clone());
                let known = self.source_facts.as_ref().and_then(|facts| {
                    facts(operation.id.as_str(), name, &provider, &instance.settings)
                });
                let facts = match known {
                    Some(facts) => facts,
                    None => ai6::SourceFacts {
                        intake_labels: instance
                            .settings
                            .get("labels")
                            .and_then(|labels| <&[guatiao::Value]>::try_from(labels).ok())
                            .map(|labels| {
                                labels
                                    .iter()
                                    .filter_map(|label| <&str>::try_from(label).ok())
                                    .map(str::to_owned)
                                    .collect()
                            })
                            .unwrap_or_default(),
                        ..ai6::SourceFacts::default()
                    },
                };
                (provider, facts)
            })
            .collect()
    }

    /// What this request is allowed: the access policy with what compartments add, what they
    /// add read once, and each read they alone allow written to the audit log.
    pub(super) fn authorizer(&self) -> Result<Arc<compartments::CompartmentAccess>, ApiError> {
        let every = self.config.unex().gateway.compartment_audit.0.as_secs_f64();
        self.compartment_access(Some(every))
    }

    /// [`authorizer`](Self::authorizer) for what only tells a person what they could read,
    /// which reads nothing and writes nothing.
    pub(super) fn probing_authorizer(
        &self,
    ) -> Result<Arc<compartments::CompartmentAccess>, ApiError> {
        self.compartment_access(None)
    }

    fn compartment_access(
        &self,
        audit_every: Option<f64>,
    ) -> Result<Arc<compartments::CompartmentAccess>, ApiError> {
        let access = self.access.as_ref().ok_or_else(ApiError::unavailable)?;
        Ok(Arc::new(compartments::CompartmentAccess::new(
            access.authorizer(),
            self.roster.clone(),
            self.registry.clone(),
            self.compartment_reads.clone(),
            audit_every,
        )))
    }

    /// Serves the access administration routes (`/v1/user/access`, an Operation's `access`) over
    /// `access`, the policy in force.
    #[must_use]
    pub fn access_admin(mut self, access: Arc<access_admin::LiveAccess>) -> Self {
        self.access_admin = Some(access);
        self
    }

    /// Reports the providers this gateway has loaded (its sign-in, directory and authorizer
    /// providers) under the host name `gateway`.
    #[must_use]
    pub fn own_providers(mut self, providers: Vec<ai6::providers::ProviderEntry>) -> Self {
        self.own_providers = Arc::new(providers);
        self
    }

    /// Reports what keeps this gateway from being whole, on `/v1/stations` to a person who reads a
    /// Station.
    #[must_use]
    pub fn degraded(mut self, degraded: Vec<ai6::Degradation>) -> Self {
        self.degraded = Arc::new(degraded);
        self
    }

    /// Serves the account routes (`/v1/user/accounts`) over `accounts`, the provider that keeps
    /// the accounts people sign in with.
    #[must_use]
    pub fn accounts(mut self, accounts: Arc<dyn ai6::Accounts>) -> Self {
        self.accounts = Some(accounts);
        self
    }

    /// Moneypenny when she is on: the same handle the gateway runs her by, so a change reaches
    /// the next conversation or turn.
    pub(crate) fn assistant(&self) -> Option<Arc<moneypenny::Assistant>> {
        self.assistant
            .clone()
            .filter(|assistant| assistant.enabled())
    }

    /// The roster Agent that is Moneypenny while she is on, as a conversation or turn that starts
    /// now would find her.
    pub fn assistant_agent(&self) -> Option<String> {
        self.assistant()
            .map(|assistant| assistant.config().agent_id().to_owned())
    }

    /// Turns Moneypenny on or off and gives the conversations and turns that start from now on
    /// `config` (when there is one to give); a turn already running finishes as it began. A
    /// gateway built without [`Gateway::assistant_config`] has no one to change.
    pub fn set_assistant(&self, enabled: bool, config: Option<AssistantConfig>) {
        if let Some(assistant) = &self.assistant {
            if let Some(config) = config {
                assistant.set_config(config);
            }
            assistant.set_enabled(enabled);
        }
    }

    /// The limits and trusted origin this gateway runs by.
    pub fn config(&self) -> &std::sync::Arc<GatewayConfig> {
        &self.config
    }

    /// Serves Moneypenny, the operator's assistant: the app's conversation socket, her tools'
    /// MCP endpoint and the Stations' assistant routes. Her model runs on a Station as the
    /// roster Agent the config names. Without it the socket answers 503.
    #[must_use]
    pub fn assistant_config(mut self, config: AssistantConfig) -> Self {
        self.assistant = Some(Arc::new(moneypenny::Assistant::new(config)));
        self
    }

    /// How long a Station's assistant job poll is held while Moneypenny is not served
    /// (`[assistant.gateway] max_wait`); once she is, her config decides.
    #[must_use]
    pub fn job_poll_max_wait(mut self, max_wait: Duration) -> Self {
        self.job_poll_max_wait = max_wait;
        self
    }

    /// Keeps the pages Moneypenny publishes in `config.dir` and serves them: under `/pages/` on
    /// the API's own origin, or, with `config.origin`, only on the pages' own listener
    /// ([`Gateway::pages_router`]). Needs [`Gateway::assistant_config`] to publish anything.
    ///
    /// # Errors
    ///
    /// The directory cannot be made or read, or the origin is not an origin.
    pub fn pages(mut self, config: PagesConfig) -> Result<Self, GatewayError> {
        if let Some(origin) = &config.origin {
            let plain = origin.trim_end_matches('/');
            if !(plain.starts_with("https://") || plain.starts_with("http://"))
                || plain.contains(['?', '#'])
                || plain.matches('/').count() != 2
            {
                return Err(GatewayError::InvalidConfiguration);
            }
        }
        let store =
            moneypenny::pages::PageStore::open_keyed(config.dir.clone(), config.key.clone())
                .map_err(|_| GatewayError::InvalidConfiguration)?;
        let images = moneypenny::images::ImageStore::open(config.dir.join(".images"))
            .map_err(|_| GatewayError::InvalidConfiguration)?;
        self.images = Some(Arc::new(images));
        self.pages = Some(Arc::new(store));
        self.pages_config = Some(config);
        Ok(self)
    }

    /// The router of the pages' own listener: page routes only, no `/v1`. `None` unless
    /// [`Gateway::pages`] gave an origin.
    pub fn pages_router(&self) -> Option<Router> {
        self.pages_config.as_ref()?.origin.as_ref()?;
        self.start_sweeper();
        Some(
            moneypenny::pages::pages_router()
                .layer(axum::extract::DefaultBodyLimit::max(0))
                .with_state(self.clone()),
        )
    }

    /// Serves the pages' own listener on `address` until `shutdown`.
    ///
    /// # Errors
    ///
    /// The address cannot be bound, or there is no pages origin.
    pub async fn serve_pages<F>(
        self,
        address: SocketAddr,
        shutdown: F,
    ) -> Result<(), std::io::Error>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let router = self
            .pages_router()
            .ok_or_else(|| std::io::Error::other("pages have no origin of their own"))?;
        let listener = tokio::net::TcpListener::bind(address)
            .await
            .map_err(|error| {
                ai6::station::second_install::listen_error(error, address, "[unex.pages] listen")
            })?;
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown)
        .await
    }

    /// Starts the page sweeper once, when a runtime runs.
    fn start_sweeper(&self) {
        let Some(store) = &self.pages else {
            return;
        };
        if store.start_sweeper()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(moneypenny::page_tools::sweeper(self.clone()));
        }
    }

    /// Checks whether a presented secret is the configured Station channel credential.
    pub fn authenticate_station(&self, presented: &str) -> Result<(), GatewayError> {
        if secret::same(&self.config.station_token, presented) {
            Ok(())
        } else {
            Err(GatewayError::Unauthorized)
        }
    }

    /// Returns the configured public HTTPS origin for same-origin checks.
    pub fn public_origin(&self) -> &str {
        self.config.public_origin()
    }

    /// Starts the work this gateway does beside answering requests: the pages' sweeper, the
    /// loop that answers who may reach a Station's host, and Moneypenny's conversation log.
    /// Each starts once for a gateway, however often this is called, and only where there is a
    /// runtime to run it on; [`serve_loopback`](Self::serve_loopback) and
    /// [`serve_tls`](Self::serve_tls) call it. A caller that serves [`router`](Self::router)
    /// itself calls it once at start-up.
    pub fn start(&self) {
        self.start_sweeper();
        self.host_checks.start(self);
        if let (Some(assistant), Some(registry)) = (&self.assistant, &self.registry) {
            assistant.start_log(registry.clone());
        }
    }

    /// Serves the gateway on loopback so browsers reach it only through the
    /// configured HTTPS reverse proxy. Once `shutdown` resolves and the open requests end, it
    /// waits up to `[assistant.gateway] log_flush_timeout` for Moneypenny's conversation log.
    pub async fn serve_loopback<F>(self, port: u16, shutdown: F) -> Result<(), std::io::Error>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
            .await
            .map_err(|error| {
                ai6::station::second_install::listen_error(
                    error,
                    format_args!("127.0.0.1:{port}"),
                    "[unex] listen, or --listen",
                )
            })?;
        let assistant = self.assistant.clone();
        self.start();
        let served = axum::serve(
            listener,
            self.router()
                .into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown)
        .await;
        if let Some(assistant) = assistant {
            assistant.flush_log().await;
        }
        served
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use ai6::{FileRegistry, RoleAuthorizer};

    use super::super::test_support::*;
    use guatiao::library::ProviderError;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    #[test]
    fn a_running_gateway_follows_its_login_counts_lifetimes_and_secret_bounds() {
        let gateway = gateway();
        let source: std::net::IpAddr = "203.0.113.9".parse().unwrap();
        let strict = LoginLimits::tries(1, 100);
        gateway.set_login_limits(&strict);
        assert!(gateway.resume_guard().tried_address(source).is_none());
        assert!(gateway.resume_guard().tried_address(source).is_some());
        assert!(gateway.ticket_guard().tried_address(source).is_none());
        assert!(gateway.ticket_guard().tried_address(source).is_some());
        assert!(gateway.login_guard().tried_address(source).is_none());
        assert!(gateway.login_guard().tried_address(source).is_some());
        gateway.set_login_limits(&LoginLimits::default());
        assert!(gateway.ticket_guard().tried_address(source).is_none());
        assert!(
            gateway.resume_guard().tried_address(source).is_none(),
            "a changed record starts the counts over"
        );

        gateway
            .config
            .set_lifetimes(Duration::from_secs(7), Duration::from_secs(8))
            .unwrap();
        assert_eq!(gateway.config.attach_token_ttl(), Duration::from_secs(7));
        assert_eq!(gateway.config.write_lease_ttl(), Duration::from_secs(8));
        assert!(
            gateway
                .config
                .set_lifetimes(Duration::ZERO, Duration::from_secs(8))
                .is_err()
        );
        assert_eq!(gateway.config.attach_token_ttl(), Duration::from_secs(7));

        let (_, origin) = gateway.config.secret_limits();
        assert!(gateway.config.set_secret_limits(8, origin).is_ok());
        assert_eq!(gateway.config.secret_limits().0, 8);
        assert!(
            gateway.config.set_secret_limits(1000, origin).is_err(),
            "a token shorter than the bound is refused"
        );
        assert!(
            gateway
                .config
                .set_secret_limits(8, ai6::Limit::at(3))
                .is_err()
        );
        assert_eq!(gateway.config.secret_limits().0, 8);
    }

    #[tokio::test]
    async fn m_authentication_and_station_scoping_are_enforced() {
        let gateway = gateway();
        assert_eq!(
            gateway.authenticate_station("wrong").unwrap_err(),
            GatewayError::Unauthorized
        );
        let (_, _, run) = register(&gateway).await;
        let result = gateway
            .issue_attach_token(
                "m-token-that-is-long-enough-for-testing",
                AttachGrant {
                    operation_id: OperationId::new("other-station").unwrap(),
                    mission_id: MissionId::new("mission-a").unwrap(),
                    run_id: run,
                    mode: AttachMode::Read,
                },
            )
            .await;
        assert_eq!(result.unwrap_err(), GatewayError::Forbidden);
    }

    async fn login_gateway(
        limits: LoginLimits,
    ) -> (
        String,
        tokio::task::JoinHandle<()>,
        crate::controls::tests::CaseDir,
    ) {
        let (base, server, directory, _) = served_login_gateway(limits).await;
        (base, server, directory)
    }

    async fn served_login_gateway(
        limits: LoginLimits,
    ) -> (
        String,
        tokio::task::JoinHandle<()>,
        crate::controls::tests::CaseDir,
        Gateway,
    ) {
        served_login_gateway_with(limits, Arc::new(OneAccount)).await
    }

    async fn served_login_gateway_with(
        limits: LoginLimits,
        authenticator: Arc<dyn Authenticator>,
    ) -> (
        String,
        tokio::task::JoinHandle<()>,
        crate::controls::tests::CaseDir,
        Gateway,
    ) {
        let config = GatewayConfig::new(
            "https://localhost",
            "m-token-that-is-long-enough-for-testing",
            test_limits(),
            Duration::from_secs(30),
            Duration::from_secs(30),
        )
        .unwrap()
        .login_limits(limits);
        let directory = crate::controls::tests::CaseDir::new();
        let registry = FileRegistry::open(directory.path());
        let gateway = Gateway::with_registry(config, Arc::new(registry)).access_providers(
            AccessProviders::new(
                authenticator,
                Arc::new(OneAccount),
                Arc::new(RoleAuthorizer::default()),
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = gateway.clone();
        let server = tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                gateway
                    .router()
                    .into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        (base, server, directory, handle)
    }

    async fn try_login(
        client: &reqwest::Client,
        base: &str,
        name: &str,
        secret: &str,
        client_address: Option<&str>,
    ) -> reqwest::Response {
        let mut request = client
            .post(format!("{base}/v1/auth/login"))
            .json(&serde_json::json!({"name": name, "secret": secret}));
        if let Some(address) = client_address {
            request = request.header("x-forwarded-for", address);
        }
        request.send().await.unwrap()
    }

    /// An authenticator that reads the request and takes no name or secret.
    struct ByRequest;

    impl Authenticator for ByRequest {
        fn authenticate(&self, _: Attempt) -> Result<Verdict, ProviderError> {
            Ok(Verdict::Invalid)
        }

        fn describe(&self) -> Result<ai6::Description, ProviderError> {
            Ok(ai6::Description {
                takes: Some(ai6::directorates::m::access::takes::REQUEST.to_owned()),
                ..ai6::Description::default()
            })
        }
    }

    #[tokio::test]
    async fn auth_methods_say_what_login_accepts_and_need_no_token() {
        let header = || HeaderName::from_static("x-forwarded-user");
        let provided = |access: AccessProviders| async move {
            let config = GatewayConfig::new(
                "https://localhost",
                "m-token-that-is-long-enough-for-testing",
                test_limits(),
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap();
            let directory = crate::controls::tests::CaseDir::new();
            let registry = Arc::new(FileRegistry::open(directory.path()));
            let gateway = Gateway::with_registry(config, registry).access_providers(access);
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                let _ = axum::serve(listener, gateway.router()).await;
            });
            let answer: serde_json::Value = reqwest::get(format!("{base}/v1/auth/methods"))
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            server.abort();
            answer["methods"].clone()
        };
        let authorizer = || Arc::new(RoleAuthorizer::default());
        assert_eq!(
            provided(AccessProviders::new(
                Arc::new(OneAccount),
                Arc::new(OneAccount),
                authorizer(),
            ))
            .await,
            serde_json::json!(["password"])
        );
        assert_eq!(
            provided(
                AccessProviders::new(Arc::new(OneAccount), Arc::new(OneAccount), authorizer())
                    .proxy_identity(header(), "name")
            )
            .await,
            serde_json::json!(["password", "proxy"])
        );
        assert_eq!(
            provided(AccessProviders::from_reverse_proxy(
                Arc::new(OneAccount),
                authorizer(),
                header(),
                "name",
            ))
            .await,
            serde_json::json!(["proxy"])
        );
        assert_eq!(
            provided(AccessProviders::new(
                Arc::new(ByRequest),
                Arc::new(OneAccount),
                authorizer(),
            ))
            .await,
            serde_json::json!([])
        );
    }

    /// The device cookie a response sets, whole.
    fn device_cookie_of(response: &reqwest::Response) -> Option<String> {
        response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .map(|value| value.to_str().unwrap().to_owned())
            .find(|cookie| cookie.starts_with("__Secure-ai6_device="))
    }

    #[tokio::test]
    async fn a_gateway_that_is_not_a_first_start_refuses_the_first_start_token() {
        let signing = Signing::new(|_| {}).await;
        assert_eq!(
            first_start_token(&signing, "alice-id").await.status(),
            StatusCode::FORBIDDEN
        );
        assert!(
            signing
                .registry
                .list_audit_by_action("access_token.first_start", 10)
                .unwrap()
                .is_empty(),
            "a refusal leaves no token and no audit of one"
        );
        // And a first start's still wants the Station token.
        let first = Signing::started(|_| {}, LoginLimits::default(), |p| p, true).await;
        let no_token = reqwest::Client::new()
            .post(format!(
                "{}/v1/station/first-start-access-tokens",
                first.base
            ))
            .json(&serde_json::json!({ "person_id": "alice-id" }))
            .send()
            .await
            .unwrap();
        assert_eq!(no_token.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn login_is_refused_without_being_judged_past_the_tries_of_an_address() {
        let (base, server, _directory) = login_gateway(LoginLimits::tries(3, 100)).await;
        let client = reqwest::Client::new();
        for _ in 0..3 {
            let wrong = try_login(&client, &base, "alice", "wrong", None).await;
            assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
        }
        // The right secret is refused too: past the count nothing is judged.
        let limited = try_login(&client, &base, "alice", "right", None).await;
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
        let wait: u64 = limited
            .headers()
            .get(RETRY_AFTER)
            .expect("a refused try says how long to wait")
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        // An address's own tries clear when the first of them leaves the window.
        assert!((899..=900).contains(&wait), "{wait}");
        server.abort();
    }

    #[tokio::test]
    async fn login_counts_a_name_across_addresses_and_addresses_the_proxy_names() {
        let (base, server, _directory) = login_gateway(LoginLimits {
            address_header: Some(HeaderName::from_static("x-forwarded-for")),
            ..LoginLimits::tries(100, 2)
        })
        .await;
        let client = reqwest::Client::new();
        for address in ["198.51.100.1", "198.51.100.2"] {
            let wrong = try_login(&client, &base, "alice", "wrong", Some(address)).await;
            assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
        }
        let by_name = try_login(&client, &base, "ALICE", "right", Some("198.51.100.3")).await;
        assert_eq!(by_name.status(), StatusCode::TOO_MANY_REQUESTS);
        // Another account from a fresh address is unaffected, and a right secret still works.
        let other = try_login(&client, &base, "bob", "wrong", Some("198.51.100.4")).await;
        assert_eq!(other.status(), StatusCode::UNAUTHORIZED);
        server.abort();

        let (base, server, _directory) = login_gateway(LoginLimits {
            address_header: Some(HeaderName::from_static("x-forwarded-for")),
            ..LoginLimits::tries(1, 100)
        })
        .await;
        let first = try_login(&client, &base, "alice", "wrong", Some("198.51.100.1")).await;
        assert_eq!(first.status(), StatusCode::UNAUTHORIZED);
        let same = try_login(&client, &base, "alice", "right", Some("198.51.100.1")).await;
        assert_eq!(same.status(), StatusCode::TOO_MANY_REQUESTS);
        let elsewhere = try_login(&client, &base, "alice", "right", Some("198.51.100.9")).await;
        assert_eq!(elsewhere.status(), StatusCode::CREATED);
        server.abort();
    }

    /// A sign-in from the app's page, from `address`, with the device cookie `device` when the
    /// browser has one.
    async fn page_login(
        base: &str,
        name: &str,
        secret: &str,
        address: &str,
        device: Option<&str>,
    ) -> reqwest::Response {
        let mut request = reqwest::Client::new()
            .post(format!("{base}/v1/auth/login"))
            .header(ORIGIN, "https://localhost")
            .header("x-forwarded-proto", "https")
            .header("x-forwarded-for", address)
            .json(&serde_json::json!({"name": name, "secret": secret}));
        if let Some(device) = device {
            request = request.header(COOKIE, device);
        }
        request.send().await.unwrap()
    }

    fn device_limits(per_account_all: u32) -> LoginLimits {
        LoginLimits {
            address_header: Some(HeaderName::from_static("x-forwarded-for")),
            ..LoginLimits::tries(100, per_account_all)
        }
    }

    /// A password check that takes a while, and counts the checks that run together.
    struct Hashing {
        running: std::sync::atomic::AtomicUsize,
        most: std::sync::atomic::AtomicUsize,
        takes_ms: std::sync::atomic::AtomicU64,
    }

    impl Hashing {
        fn taking(ms: u64) -> Arc<Self> {
            Arc::new(Self {
                running: std::sync::atomic::AtomicUsize::new(0),
                most: std::sync::atomic::AtomicUsize::new(0),
                takes_ms: std::sync::atomic::AtomicU64::new(ms),
            })
        }

        fn most_at_once(&self) -> usize {
            self.most.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl Authenticator for Hashing {
        fn authenticate(&self, attempt: Attempt) -> Result<Verdict, ProviderError> {
            use std::sync::atomic::Ordering::SeqCst;
            let now = self.running.fetch_add(1, SeqCst) + 1;
            self.most.fetch_max(now, SeqCst);
            std::thread::sleep(Duration::from_millis(self.takes_ms.load(SeqCst)));
            self.running.fetch_sub(1, SeqCst);
            OneAccount.authenticate(attempt)
        }
    }

    /// Limits that count tries generously, with `most` password checks at once, `kept` of them
    /// kept for known people, and a wait of `wait_ms` for a place.
    fn bounded(most: usize, kept: usize, wait_ms: u64) -> LoginLimits {
        LoginLimits {
            checks: Checks {
                most,
                kept,
                wait: Duration::from_millis(wait_ms),
            },
            ..device_limits(1000)
        }
    }

    #[tokio::test]
    async fn two_hundred_tries_at_once_never_run_more_checks_than_the_bound() {
        let hashing = Hashing::taking(20);
        let (base, server, _directory, _) =
            served_login_gateway_with(bounded(4, 1, 60_000), hashing.clone()).await;
        let tries: Vec<_> = (0..200)
            .map(|i| {
                let base = base.clone();
                tokio::spawn(async move {
                    page_login(
                        &base,
                        &format!("who{i}"),
                        "wrong",
                        &format!("10.0.{i}.1"),
                        None,
                    )
                    .await
                    .status()
                })
            })
            .collect();
        for tried in tries {
            assert_eq!(tried.await.unwrap(), StatusCode::UNAUTHORIZED);
        }
        let most = hashing.most_at_once();
        assert!((2..=4).contains(&most), "{most} checks ran together");
        server.abort();
    }

    #[tokio::test]
    async fn the_owners_marked_browser_gets_in_while_strangers_checks_fill_the_bound() {
        let hashing = Hashing::taking(0);
        let (base, server, _directory, _) =
            served_login_gateway_with(bounded(3, 1, 300), hashing.clone()).await;
        let signed = page_login(&base, "alice", "right", "198.51.100.1", None).await;
        let device = device_cookie_of(&signed)
            .expect("a complete sign-in marks the device")
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        hashing
            .takes_ms
            .store(600, std::sync::atomic::Ordering::SeqCst);
        let strangers: Vec<_> = (0..20)
            .map(|i| {
                let base = base.clone();
                tokio::spawn(async move {
                    page_login(
                        &base,
                        &format!("who{i}"),
                        "wrong",
                        &format!("10.0.{i}.1"),
                        None,
                    )
                    .await
                    .status()
                })
            })
            .collect();
        tokio::time::sleep(Duration::from_millis(100)).await;
        // A mark that was changed, and one shown at another name, are a stranger's.
        let changed = match device.strip_suffix('A') {
            Some(start) => format!("{start}B"),
            None => format!("{}A", &device[..device.len() - 1]),
        };
        let (owner, changed, elsewhere) = tokio::join!(
            page_login(&base, "alice", "right", "198.51.100.200", Some(&device)),
            page_login(&base, "alice", "right", "198.51.100.201", Some(&changed)),
            page_login(&base, "bob", "right", "198.51.100.202", Some(&device)),
        );
        assert_eq!(owner.status(), StatusCode::CREATED);
        assert_eq!(changed.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(elsewhere.status(), StatusCode::SERVICE_UNAVAILABLE);
        let mut busy = 0;
        for stranger in strangers {
            match stranger.await.unwrap() {
                StatusCode::SERVICE_UNAVAILABLE => busy += 1,
                other => assert_eq!(other, StatusCode::UNAUTHORIZED),
            }
        }
        assert!(busy > 0, "the strangers did not fill the places");
        server.abort();
    }

    #[tokio::test]
    async fn a_refusal_for_want_of_room_takes_no_try_and_reads_alike_for_every_name() {
        let hashing = Hashing::taking(500);
        let mut limits = bounded(1, 0, 50);
        limits.tries.per_address = 1;
        let (base, server, _directory, _) = served_login_gateway_with(limits, hashing).await;
        let holder = {
            let base = base.clone();
            tokio::spawn(async move {
                page_login(&base, "alice", "wrong", "198.51.100.1", None)
                    .await
                    .status()
            })
        };
        tokio::time::sleep(Duration::from_millis(150)).await;
        let known = page_login(&base, "alice", "right", "198.51.100.2", None).await;
        let unknown = page_login(&base, "nobody", "right", "198.51.100.2", None).await;
        for refused in [&known, &unknown] {
            assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert!(refused.headers().contains_key(RETRY_AFTER));
        }
        let (known, unknown) = (body_text(known).await, body_text(unknown).await);
        assert_eq!(known, unknown);
        assert!(known.contains("\"reason\":\"unavailable\""), "{known}");
        assert_eq!(holder.await.unwrap(), StatusCode::UNAUTHORIZED);
        // Neither refusal was a try: the address that was told to try again has its one failure
        // still to make.
        let first = page_login(&base, "alice", "wrong", "198.51.100.2", None).await;
        assert_eq!(first.status(), StatusCode::UNAUTHORIZED);
        let second = page_login(&base, "alice", "wrong", "198.51.100.2", None).await;
        assert_eq!(second.status(), StatusCode::TOO_MANY_REQUESTS);
        server.abort();
    }

    async fn body_text(response: reqwest::Response) -> String {
        response.text().await.unwrap()
    }

    #[tokio::test]
    async fn the_bound_follows_the_setting_changed_live() {
        let hashing = Hashing::taking(400);
        let (base, server, _directory, gateway) =
            served_login_gateway_with(bounded(1, 0, 50), hashing.clone()).await;
        let holder = {
            let base = base.clone();
            tokio::spawn(async move {
                page_login(&base, "alice", "wrong", "198.51.100.1", None)
                    .await
                    .status()
            })
        };
        tokio::time::sleep(Duration::from_millis(100)).await;
        let full = page_login(&base, "alice", "right", "198.51.100.2", None).await;
        assert_eq!(full.status(), StatusCode::SERVICE_UNAVAILABLE);
        // The record changes while the holder still hashes: the next try has room.
        gateway.set_login_limits(&bounded(2, 0, 50));
        let room = page_login(&base, "alice", "right", "198.51.100.3", None).await;
        assert_eq!(room.status(), StatusCode::CREATED);
        assert_eq!(holder.await.unwrap(), StatusCode::UNAUTHORIZED);
        assert_eq!(hashing.most_at_once(), 2);
        server.abort();
    }

    #[tokio::test]
    async fn guessing_a_name_from_elsewhere_leaves_its_owners_device_a_way_in() {
        let (base, server, _directory, _) = served_login_gateway(device_limits(3)).await;
        let signed = page_login(&base, "alice", "right", "198.51.100.1", None).await;
        assert_eq!(signed.status(), StatusCode::CREATED);
        let mark = device_cookie_of(&signed).expect("a complete sign-in marks the device");
        for attribute in ["HttpOnly", "Secure", "SameSite=Strict", "Path=/v1/auth"] {
            assert!(mark.contains(attribute), "{mark}");
        }
        let device = mark.split(';').next().unwrap().to_owned();
        // Guessing from many networks uses up what the account is counted for from everywhere.
        for network in 10..13 {
            let wrong = page_login(
                &base,
                "alice",
                "wrong",
                &format!("198.51.100.{network}"),
                None,
            )
            .await;
            assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
        }
        let stranger = page_login(&base, "alice", "right", "198.51.100.13", None).await;
        assert_eq!(stranger.status(), StatusCode::TOO_MANY_REQUESTS);
        // The account's tries from everywhere are other people's too: the whole window, 15
        // minutes, shows when nobody tried.
        assert_eq!(
            stranger
                .headers()
                .get(RETRY_AFTER)
                .unwrap()
                .to_str()
                .unwrap(),
            "900"
        );
        // The owner's own device, from an address of its own, gets in.
        let owner = page_login(&base, "alice", "right", "198.51.100.50", Some(&device)).await;
        assert_eq!(owner.status(), StatusCode::CREATED);
        server.abort();
    }

    #[tokio::test]
    async fn a_device_mark_is_no_factor_and_is_bound_to_the_person_who_signed_in() {
        let (base, server, _directory, gateway) = served_login_gateway(device_limits(3)).await;
        let signed = page_login(&base, "alice", "right", "198.51.100.1", None).await;
        let device = device_cookie_of(&signed)
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        // The mark does not make a wrong password right.
        let wrong = page_login(&base, "alice", "wrong", "198.51.100.2", Some(&device)).await;
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
        assert!(set_cookie_of(&wrong).is_none());
        // Copied to a sign-in at another account, it buys that account nothing.
        for network in 10..13 {
            let guess = page_login(
                &base,
                "bob",
                "wrong",
                &format!("198.51.100.{network}"),
                None,
            )
            .await;
            assert_eq!(guess.status(), StatusCode::UNAUTHORIZED);
        }
        let copied = page_login(&base, "bob", "wrong", "198.51.100.20", Some(&device)).await;
        assert_eq!(copied.status(), StatusCode::TOO_MANY_REQUESTS);
        // A person's devices are dropped when their password changes or the account goes.
        for network in 30..33 {
            let guess = page_login(
                &base,
                "alice",
                "wrong",
                &format!("198.51.100.{network}"),
                None,
            )
            .await;
            assert_eq!(guess.status(), StatusCode::UNAUTHORIZED);
        }
        gateway.login_guard().forget_devices("alice-id").await;
        let dropped = page_login(&base, "alice", "right", "198.51.100.60", Some(&device)).await;
        assert_eq!(dropped.status(), StatusCode::TOO_MANY_REQUESTS);
        server.abort();
    }

    #[tokio::test]
    async fn an_administrators_unlock_lets_a_held_off_account_sign_in_at_once() {
        let (base, server, _directory, gateway) = served_login_gateway(device_limits(2)).await;
        for network in 10..12 {
            let wrong = page_login(
                &base,
                "alice",
                "wrong",
                &format!("198.51.100.{network}"),
                None,
            )
            .await;
            assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
        }
        let held = page_login(&base, "alice", "right", "198.51.100.13", None).await;
        assert_eq!(held.status(), StatusCode::TOO_MANY_REQUESTS);
        // What the throttle named the account's count is what an unlock removes.
        gateway
            .login_guard()
            .unlock("alice", Some("alice-id"))
            .await
            .unwrap();
        let freed = page_login(&base, "alice", "right", "198.51.100.14", None).await;
        assert_eq!(freed.status(), StatusCode::CREATED);
        server.abort();
    }

    #[tokio::test]
    async fn login_ignores_the_address_header_from_a_connection_that_is_no_trusted_proxy() {
        let (base, server, _directory) = login_gateway(LoginLimits {
            address_header: Some(HeaderName::from_static("x-forwarded-for")),
            trusted_proxies: crate::TrustedProxies::new(["10.0.0.0/8"]).unwrap(),
            ..LoginLimits::tries(1, 100)
        })
        .await;
        let client = reqwest::Client::new();
        let first = try_login(&client, &base, "alice", "wrong", Some("198.51.100.1")).await;
        assert_eq!(first.status(), StatusCode::UNAUTHORIZED);
        // This test's connection is on loopback, which this list does not trust: a new address in
        // the header does not escape the connection's own count.
        let other = try_login(&client, &base, "alice", "right", Some("198.51.100.9")).await;
        assert_eq!(other.status(), StatusCode::TOO_MANY_REQUESTS);
        server.abort();
    }

    #[tokio::test]
    async fn user_access_filters_stations_and_scopes_attach_grants() {
        struct TestAuthenticator;

        impl Authenticator for TestAuthenticator {
            fn authenticate(&self, attempt: Attempt) -> Result<Verdict, ProviderError> {
                match (attempt.name.as_deref(), attempt.secret.as_deref()) {
                    (Some("viewer"), Some("secret"))
                    | (Some("operator"), Some("secret"))
                    | (Some("creator"), Some("secret")) => Ok(Verdict::Valid(Lookup {
                        by: "name".to_owned(),
                        value: attempt.name.unwrap(),
                        ..Default::default()
                    })),
                    _ => Ok(Verdict::Invalid),
                }
            }
        }

        struct TestDirectory;

        impl Directory for TestDirectory {
            fn lookup(&self, lookup: Lookup) -> Result<Option<Person>, ProviderError> {
                let person = match lookup.value.as_str() {
                    "viewer" => Some(("viewer-007", "viewer", vec!["field"])),
                    "operator" => Some(("operator-007", "operator", Vec::new())),
                    "viewer-007" => Some(("viewer-007", "viewer", vec!["field"])),
                    "operator-007" => Some(("operator-007", "operator", Vec::new())),
                    "creator" | "creator-007" => Some(("creator-007", "creator", Vec::new())),
                    _ => None,
                };
                Ok(person.map(|(id, name, groups)| Person {
                    id: id.to_owned(),
                    name: name.to_owned(),
                    display_name: None,
                    email: None,
                    groups: groups.into_iter().map(str::to_owned).collect(),
                    attributes: BTreeMap::new(),
                    ..Person::default()
                }))
            }
        }

        let authorizer = ai6::access_from_text(ai6::bootstrap::format::Format::Toml,
            r#"
                [role.viewer]
                actions = ["mission.read", "run.read"]

                [role.operator]
                actions = ["mission.read", "mission.create", "run.read", "run.input", "audit.read", "agent.read", "agent.configure"]

                [role.creator]
                actions = ["mission.read", "mission.create"]

                [role.station-operator]
                actions = ["station.read", "station.configure", "audit.read"]

                [[rule]]
                subject = "person:creator-007"
                scope = "operation:G"
                role = "creator"

                [[rule]]
                subject = "person:viewer-007"
                scope = "operation:G"
                role = "viewer"

                [[rule]]
                subject = "person:operator-007"
                scope = "operation:G"
                role = "operator"

                [[rule]]
                subject = "person:operator-007"
                scope = "station:worker"
                role = "station-operator"

                [[rule]]
                subject = "person:operator-007"
                scope = "station:hq"
                role = "station-operator"
            "#, ai6::Limit::UNBOUNDED,
        )
        .unwrap();
        let directory = crate::controls::tests::CaseDir::new();
        let registry = FileRegistry::open(directory.path());
        let mut hq_info = BTreeMap::new();
        hq_info.insert("operations".to_owned(), serde_json::json!([]));
        hq_info.insert(
            "agent_roles".to_owned(),
            serde_json::json!([{
                "id": "case-officer",
                "purpose": "Coordinate routine work.",
                "policy": "Follow the global policy."
            }]),
        );
        hq_info.insert("roles".to_owned(), serde_json::json!(["control"]));
        hq_info.insert("capacity".to_owned(), serde_json::json!(0));
        hq_info.insert("running".to_owned(), serde_json::json!(0));
        hq_info.insert("host".to_owned(), serde_json::json!("private-host"));
        hq_info.insert("process_id".to_owned(), serde_json::json!(7132));
        registry
            .check_in(
                "hq",
                serde_json::from_value(serde_json::to_value(hq_info).unwrap()).unwrap(),
            )
            .unwrap();
        registry.elect("hq", Duration::from_secs(120)).unwrap();
        let mut worker_info = BTreeMap::new();
        worker_info.insert("operations".to_owned(), serde_json::json!(["G", "L"]));
        worker_info.insert("roles".to_owned(), serde_json::json!(["execution"]));
        worker_info.insert("capacity".to_owned(), serde_json::json!(4));
        worker_info.insert("running".to_owned(), serde_json::json!(2));
        worker_info.insert(
            "config".to_owned(),
            serde_json::json!({
                "revision": "18446744073709551615",
                "refused": ["roster revision 7: Agent \"009\": clearance"],
                "needs_restart": ["theater"]
            }),
        );
        worker_info.insert(
            "resources".to_owned(),
            serde_json::json!({
                "cpus": 8.0, "cpu_percent": 25.0, "load_1m": 1.5, "memory_total_mb": 16384,
                "memory_available_mb": 12288, "sampled_at": 1_700_000_000
            }),
        );
        worker_info.insert(
            "theaters".to_owned(),
            serde_json::json!([
                {
                    "id": "local", "access": "local", "labels": {},
                    "agents": "auto", "egress": "direct"
                },
                {
                    "id": "build-box", "access": "ssh", "host": "build.example.net",
                    "labels": {"os": "linux"}, "agents": "auto", "egress": "direct",
                    "capabilities": {
                        "terminal": true, "run": true, "files": true, "forward": true,
                        "os": "linux", "arch": "x86_64"
                    },
                    "harnesses": ["claude"],
                    "resources": {
                        "cpus": 1.5, "load_1m": 0.5, "memory_total_mb": 4096,
                        "memory_available_mb": 2048, "sampled_at": 1_700_000_010
                    },
                    "runs": 1
                }
            ]),
        );
        worker_info.insert("handlers".to_owned(), serde_json::json!(["claude"]));
        worker_info.insert(
            "head_of_station".to_owned(),
            serde_json::json!({
                "station": "worker", "at": 1_700_000_100,
                "summary": "Disk at 12% free; two safe houses hold 40 GB of caches.",
                "findings": [{
                    "kind": "disk", "severity": "warning",
                    "text": "12% free under the state directory"
                }],
                "mission": "round-1", "agent": "M"
            }),
        );
        worker_info.insert(
            "operation_policies".to_owned(),
            serde_json::json!({"G": {
                "operation": "G",
                "checkout": true,
                "agents": [
                    {"id": "007", "handler": "claude", "priority": 10, "roles": ["case-officer"], "tags": ["review"]},
                    {"id": "008", "handler": "codex", "priority": 5, "roles": ["case-officer"], "tags": ["review"]}
                ]
            }}),
        );
        registry
            .check_in(
                "worker",
                serde_json::from_value(serde_json::to_value(worker_info).unwrap()).unwrap(),
            )
            .unwrap();
        let make_proposal = |retry_key: &str, title: &str| {
            MissionProposal::try_new(
                "G",
                ai6::directorates::m::identity::MissionId::try_new("parent-mission").unwrap(),
                "coordinator",
                ai6::directorates::m::identity::RunId::try_new("provider-id").unwrap(),
                retry_key,
                Brief {
                    title: title.to_owned(),
                    body: "Review this delegated work.".to_owned(),
                    id: "proposal".to_owned(),
                    mission_id: None,
                    handle: None,
                    name: None,
                    source: "agent".to_owned(),
                    operation: None,
                    agent: None,
                    role: Some("case-officer".to_owned()),
                    tags: vec!["review".to_owned()],
                    stations: Vec::new(),
                    web: None,
                    priority: 1,
                    url: None,
                    data: ai6::BriefData::default(),
                    created: String::new(),
                    version: 1,
                    provenance: None,
                },
                &Default::default(),
            )
            .unwrap()
        };
        let proposal_approval = make_proposal("approval-test", "Approve this delegated work");
        let proposal_rejection = make_proposal("rejection-test", "Reject this delegated work");
        registry
            .submit_mission_proposal(&proposal_approval)
            .unwrap();
        registry
            .submit_mission_proposal(&proposal_rejection)
            .unwrap();
        let approval_proposal_id = proposal_approval.id.clone();
        let rejection_proposal_id = proposal_rejection.id.clone();
        let gateway = Gateway::with_registry(
            GatewayConfig::new(
                "https://localhost",
                "m-token-that-is-long-enough-for-testing",
                test_limits(),
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap(),
            Arc::new(registry),
        )
        .access_providers(
            AccessProviders::new(
                Arc::new(TestAuthenticator),
                Arc::new(TestDirectory),
                Arc::new(authorizer),
            )
            .proxy_identity(HeaderName::from_static("x-forwarded-user"), "name")
            .proxy_secret(PROXY_TEST_SECRET, 32)
            .unwrap(),
        )
        .relay_key(crate::controls::tests::test_relay_key())
        .degraded(vec![ai6::Degradation::new(
            "config-record",
            "operation H",
            "refused, it cannot be read: workspace.mystery is not a declared field",
            Vec::new(),
        )]);
        for (station, mission, run) in [("G", "mission-g", "run-g"), ("L", "mission-l", "run-l")] {
            gateway
                .register_run(
                    "m-token-that-is-long-enough-for-testing",
                    OperationId::new(station).unwrap(),
                    MissionId::new(mission).unwrap(),
                    RunId::new(run).unwrap(),
                )
                .await
                .unwrap();
        }
        gateway
            .publish_mission_brief(
                "m-token-that-is-long-enough-for-testing",
                OperationId::new("G").unwrap(),
                MissionId::new("mission-g").unwrap(),
                LaunchManifest {
                    name: None,
                    prompt: "Review the requested change".to_owned(),
                    agent_id: Some("technical-officer".to_owned()),
                    role_id: Some("case-officer".to_owned()),
                    handler_provider: "claude".to_owned(),
                    terminal_provider: "pty".to_owned(),
                    working_directory: "C:/stations/field".to_owned(),
                    model: Some("claude-sonnet".to_owned()),
                    effort: Some("high".to_owned()),
                    environment_keys: vec!["API_TOKEN".to_owned()],
                    station_id: "worker".to_owned(),
                    theater_id: Some("local".to_owned()),
                    mode: ai6::ExecutionMode::RemoteHands,
                    provenance: Some(Provenance::new(
                        Origin::RegistryDrop,
                        &serde_json::from_value::<Brief>(
                            serde_json::json!({"title": "Review the requested change"}),
                        )
                        .unwrap(),
                        "worker",
                        1_792_922_400,
                    )),
                },
            )
            .await
            .unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, gateway.router()).await });
        let base = format!("http://{address}");
        let client = reqwest::Client::new();
        let login = |name: &'static str| {
            client
                .post(format!("{base}/v1/auth/login"))
                .header("origin", "https://localhost")
                .header("x-forwarded-proto", "https")
                .json(&serde_json::json!({"name": name, "secret": "secret"}))
        };

        // A client that reaches the port without the proxy sets every header but the secret.
        for secret in [None, Some("wrong"), Some(&PROXY_TEST_SECRET[1..])] {
            let mut forged = client
                .post(format!("{base}/v1/auth/login"))
                .header("origin", "https://localhost")
                .header("x-forwarded-proto", "https")
                .header("x-forwarded-user", "viewer");
            if let Some(secret) = secret {
                forged = forged.header(PROXY_SECRET_HEADER, secret);
            }
            let forged = forged.json(&serde_json::json!({})).send().await.unwrap();
            assert_eq!(forged.status(), StatusCode::UNAUTHORIZED, "{secret:?}");
        }
        let proxy_login = client
            .post(format!("{base}/v1/auth/login"))
            .header("origin", "https://localhost")
            .header("x-forwarded-proto", "https")
            .header("x-forwarded-user", "viewer")
            .header(PROXY_SECRET_HEADER, PROXY_TEST_SECRET)
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(proxy_login.status(), StatusCode::CREATED);
        let proxy_token: String = proxy_login.json::<serde_json::Value>().await.unwrap()["token"]
            .as_str()
            .unwrap()
            .to_owned();
        let proxy_board = client
            .get(format!("{base}/v1/board"))
            .bearer_auth(&proxy_token)
            .send()
            .await
            .unwrap();
        assert_eq!(proxy_board.status(), StatusCode::OK);
        let proxy_board: serde_json::Value = proxy_board.json().await.unwrap();
        assert_eq!(proxy_board.as_array().unwrap().len(), 1);
        assert_eq!(proxy_board[0]["operation_id"], "G");
        let unknown_proxy_identity = client
            .post(format!("{base}/v1/auth/login"))
            .header("origin", "https://localhost")
            .header("x-forwarded-proto", "https")
            .header("x-forwarded-user", "unknown-account")
            .header(PROXY_SECRET_HEADER, PROXY_TEST_SECRET)
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(unknown_proxy_identity.status(), StatusCode::UNAUTHORIZED);
        let proxy_identity_without_origin = client
            .post(format!("{base}/v1/auth/login"))
            .header("x-forwarded-user", "viewer")
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            proxy_identity_without_origin.status(),
            StatusCode::FORBIDDEN
        );
        let wrong_proto = client
            .post(format!("{base}/v1/auth/login"))
            .header("origin", "https://localhost")
            .header("x-forwarded-proto", "http")
            .header("x-forwarded-user", "viewer")
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(wrong_proto.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            wrong_proto.text().await.unwrap(),
            "request is not authorized"
        );
        let journaled = JOURNALED.lock().unwrap().join("\n");
        for check in [
            "proxy secret does not match",
            "directory has no such person",
            "origin header missing",
            "forwarded protocol is not https",
        ] {
            assert!(journaled.contains(check), "{check}: {journaled}");
        }
        assert!(!journaled.contains(PROXY_TEST_SECRET), "{journaled}");
        assert!(!journaled.contains(&PROXY_TEST_SECRET[1..]), "{journaled}");
        assert!(!journaled.contains("wrong"), "{journaled}");

        let viewer_login = login("viewer").send().await.unwrap();
        assert_eq!(viewer_login.status(), StatusCode::CREATED);
        let viewer_token: String = viewer_login.json::<serde_json::Value>().await.unwrap()["token"]
            .as_str()
            .unwrap()
            .to_owned();
        let viewer_profile = client
            .get(format!("{base}/v1/user/profile"))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(viewer_profile.status(), StatusCode::OK);
        let viewer_profile: serde_json::Value = viewer_profile.json().await.unwrap();
        assert_eq!(viewer_profile["person_id"], "viewer-007");
        assert_eq!(viewer_profile["operations"][0]["operation_id"], "G");
        assert_eq!(
            viewer_profile["operations"][0]["actions"],
            serde_json::json!(["mission.read", "run.read"])
        );
        assert!(viewer_profile["stations"].as_array().unwrap().is_empty());
        assert_eq!(viewer_profile["moneypenny"], false);
        let viewer_settings = client
            .get(format!("{base}/v1/user/stations/worker/settings"))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(viewer_settings.status(), StatusCode::FORBIDDEN);
        let viewer_create = client
            .post(format!("{base}/v1/user/operations/G/missions"))
            .bearer_auth(&viewer_token)
            .json(&serde_json::json!({
                "title": "Unauthorized brief",
                "prompt": "This must not enter the queue"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(viewer_create.status(), StatusCode::FORBIDDEN);

        let operator_login = login("operator").send().await.unwrap();
        assert_eq!(operator_login.status(), StatusCode::CREATED);
        let operator_token: String =
            operator_login.json::<serde_json::Value>().await.unwrap()["token"]
                .as_str()
                .unwrap()
                .to_owned();
        // Pinning the Agent and route a trial spends takes `agent.configure`, not only
        // `mission.create`.
        let creator_login = login("creator").send().await.unwrap();
        let creator_token: String =
            creator_login.json::<serde_json::Value>().await.unwrap()["token"]
                .as_str()
                .unwrap()
                .to_owned();
        let trial_request = serde_json::json!({
            "agent": "007",
            "route": {"handler": "claude", "model": "stand-in"},
            "work": {"kind": "suite", "suite": "none", "case": "none"}
        });
        let creator_trial = client
            .post(format!("{base}/v1/user/operations/G/trials"))
            .bearer_auth(&creator_token)
            .json(&trial_request)
            .send()
            .await
            .unwrap();
        assert_eq!(creator_trial.status(), StatusCode::FORBIDDEN);
        let operator_trial = client
            .post(format!("{base}/v1/user/operations/G/trials"))
            .bearer_auth(&operator_token)
            .json(&trial_request)
            .send()
            .await
            .unwrap();
        assert_ne!(operator_trial.status(), StatusCode::FORBIDDEN);
        let operator_profile = client
            .get(format!("{base}/v1/user/profile"))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        assert_eq!(operator_profile.status(), StatusCode::OK);
        let operator_profile: serde_json::Value = operator_profile.json().await.unwrap();
        assert_eq!(operator_profile["person_id"], "operator-007");
        assert_eq!(operator_profile["operations"][0]["operation_id"], "G");
        assert_eq!(
            operator_profile["operations"][0]["actions"],
            serde_json::json!([
                "agent.configure",
                "agent.read",
                "audit.read",
                "mission.create",
                "mission.read",
                "run.input",
                "run.read",
            ])
        );
        let station_access = operator_profile["stations"].as_array().unwrap();
        let worker_access = station_access
            .iter()
            .find(|station| station["station_id"] == "worker")
            .unwrap();
        assert_eq!(
            worker_access["actions"],
            serde_json::json!(["audit.read", "station.configure", "station.read"])
        );
        let initial_settings = client
            .get(format!("{base}/v1/user/stations/worker/settings"))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        assert_eq!(initial_settings.status(), StatusCode::OK);
        let initial_settings: serde_json::Value = initial_settings.json().await.unwrap();
        assert_eq!(initial_settings["max_concurrent_missions"], 4);
        assert_eq!(initial_settings["configured"], false);
        assert_eq!(initial_settings["execution_enabled"], true);
        let control_station_settings = client
            .get(format!("{base}/v1/user/stations/hq/settings"))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        assert_eq!(control_station_settings.status(), StatusCode::OK);
        let control_station_settings: serde_json::Value =
            control_station_settings.json().await.unwrap();
        assert_eq!(control_station_settings["execution_enabled"], false);
        let control_station_update = client
            .put(format!("{base}/v1/user/stations/hq/settings"))
            .bearer_auth(&operator_token)
            .json(&serde_json::json!({"max_concurrent_missions": 8}))
            .send()
            .await
            .unwrap();
        assert_eq!(control_station_update.status(), StatusCode::CONFLICT);
        let invalid_settings = client
            .put(format!("{base}/v1/user/stations/worker/settings"))
            .bearer_auth(&operator_token)
            .json(&serde_json::json!({"max_concurrent_missions": 0}))
            .send()
            .await
            .unwrap();
        assert_eq!(invalid_settings.status(), StatusCode::BAD_REQUEST);
        let updated_settings = client
            .put(format!("{base}/v1/user/stations/worker/settings"))
            .bearer_auth(&operator_token)
            .json(&serde_json::json!({"max_concurrent_missions": 8}))
            .send()
            .await
            .unwrap();
        assert_eq!(updated_settings.status(), StatusCode::NO_CONTENT);
        let updated_settings = client
            .get(format!("{base}/v1/user/stations/worker/settings"))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        let updated_settings: serde_json::Value = updated_settings.json().await.unwrap();
        assert_eq!(updated_settings["max_concurrent_missions"], 8);
        assert_eq!(updated_settings["configured"], true);
        assert_eq!(
            (
                &updated_settings["min_free_memory_mb"],
                &updated_settings["max_cpu_percent"]
            ),
            (&serde_json::json!(512), &serde_json::json!(95)),
            "resource limits start at their defaults"
        );
        let put_settings = |body: serde_json::Value| {
            client
                .put(format!("{base}/v1/user/stations/worker/settings"))
                .bearer_auth(&operator_token)
                .json(&body)
                .send()
        };
        assert_eq!(
            put_settings(serde_json::json!({"max_concurrent_missions": 8, "max_cpu_percent": 101}))
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            put_settings(
                serde_json::json!({"max_concurrent_missions": 8, "min_free_memory_mb": 0})
            )
            .await
            .unwrap()
            .status(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            put_settings(serde_json::json!({"max_concurrent_missions": 6, "max_cpu_percent": 100}))
                .await
                .unwrap()
                .status(),
            StatusCode::NO_CONTENT
        );
        let loosened: serde_json::Value = client
            .get(format!("{base}/v1/user/stations/worker/settings"))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            (
                &loosened["max_concurrent_missions"],
                &loosened["min_free_memory_mb"],
                &loosened["max_cpu_percent"]
            ),
            (
                &serde_json::json!(6),
                &serde_json::json!(0),
                &serde_json::json!(100)
            ),
            "a limit left out keeps the value set before"
        );
        let station_audit = client
            .get(format!("{base}/v1/user/audit?station_id=worker"))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        assert_eq!(station_audit.status(), StatusCode::OK);
        let station_audit: serde_json::Value = station_audit.json().await.unwrap();
        assert_eq!(station_audit[0]["action"], "station.settings.update");
        assert_eq!(station_audit[0]["resource"], "station:worker");
        assert_eq!(station_audit[0]["operation"], "");
        let created_mission = client
            .post(format!("{base}/v1/user/operations/G/missions"))
            .bearer_auth(&operator_token)
            .json(&serde_json::json!({
                "title": "Inspect the board",
                "prompt": "Check operation context and report findings."
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(created_mission.status(), StatusCode::ACCEPTED);
        let created: serde_json::Value = created_mission.json().await.unwrap();
        assert_eq!(created["operation_id"], "G");
        assert_eq!(created["state"], "queued");
        let queued = FileRegistry::open(directory.path()).list_new().unwrap();
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].title, "Inspect the board");
        assert_eq!(
            queued[0].body,
            "Check operation context and report findings."
        );
        assert_eq!(queued[0].operation.as_deref(), Some("G"));
        assert_eq!(queued[0].source, "universal-exports");
        assert!(queued[0].created.ends_with('Z'));
        let provenance = queued[0]
            .provenance
            .as_ref()
            .expect("the gateway records the asker");
        assert_eq!(provenance.origin, Origin::Operator);
        assert_eq!(provenance.received_by, GATEWAY_RECEIVER);
        assert!(provenance.principal.is_some());
        assert!(provenance.matches(&queued[0]));
        assert_eq!(created["mission_id"], queued[0].key());
        assert!(!created.to_string().contains("Check operation context"));

        let operator_audit = client
            .get(format!("{base}/v1/user/audit?operation_id=G"))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        assert_eq!(operator_audit.status(), StatusCode::OK);
        let operator_audit: serde_json::Value = operator_audit.json().await.unwrap();
        assert_eq!(operator_audit.as_array().unwrap().len(), 1);
        assert_eq!(operator_audit[0]["actor"], "operator-007");
        assert_eq!(operator_audit[0]["action"], "mission.create.requested");
        assert_eq!(operator_audit[0]["operation"], "G");
        assert_eq!(operator_audit[0]["target"], created["mission_id"]);
        assert!(operator_audit[0]["at"].as_f64().unwrap() > 0.0);
        assert!(
            !operator_audit
                .to_string()
                .contains("Check operation context")
        );

        let viewer_audit = client
            .get(format!("{base}/v1/user/audit?operation_id=G"))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(viewer_audit.status(), StatusCode::FORBIDDEN);

        let viewer_proposals = client
            .get(format!("{base}/v1/user/operations/G/mission-proposals"))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(viewer_proposals.status(), StatusCode::FORBIDDEN);
        let viewer_approval = client
            .post(format!(
                "{base}/v1/user/operations/G/mission-proposals/{approval_proposal_id}/approve"
            ))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(viewer_approval.status(), StatusCode::FORBIDDEN);

        let proposals = client
            .get(format!("{base}/v1/user/operations/G/mission-proposals"))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        assert_eq!(proposals.status(), StatusCode::OK);
        let proposals: serde_json::Value = proposals.json().await.unwrap();
        assert_eq!(proposals.as_array().unwrap().len(), 2);
        assert!(
            proposals
                .to_string()
                .contains("Review this delegated work.")
        );
        assert!(!proposals.to_string().contains("operator secret"));

        let approved = client
            .post(format!(
                "{base}/v1/user/operations/G/mission-proposals/{approval_proposal_id}/approve"
            ))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        let approved_status = approved.status();
        let approved: serde_json::Value = approved.json().await.unwrap();
        assert_eq!(approved_status, StatusCode::ACCEPTED, "{approved}");
        assert_eq!(approved["proposal_id"], approval_proposal_id);
        assert_eq!(approved["state"], "queued");
        assert_eq!(
            FileRegistry::open(directory.path())
                .list_new()
                .unwrap()
                .len(),
            2
        );
        let cleared = FileRegistry::open(directory.path())
            .clearance(approved["mission_id"].as_str().unwrap())
            .unwrap()
            .expect("an operator's approval clears the promoted brief");
        assert!(cleared.kinds.contains(&ai6::FindingKind::Screening));
        assert!(!cleared.kinds.contains(&ai6::FindingKind::Malformed));
        assert_eq!(cleared.by, "operator-007");
        let rejected = client
            .post(format!(
                "{base}/v1/user/operations/G/mission-proposals/{rejection_proposal_id}/reject"
            ))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        assert_eq!(rejected.status(), StatusCode::OK);
        let rejected: serde_json::Value = rejected.json().await.unwrap();
        assert_eq!(rejected["state"], "rejected");
        assert!(
            FileRegistry::open(directory.path())
                .list_mission_proposals("G", 10)
                .unwrap()
                .is_empty()
        );
        let proposal_audit = client
            .get(format!("{base}/v1/user/audit?operation_id=G"))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        assert_eq!(proposal_audit.status(), StatusCode::OK);
        let proposal_audit: serde_json::Value = proposal_audit.json().await.unwrap();
        for (action, proposal_id) in [
            ("mission.proposal.approved", approval_proposal_id.as_str()),
            ("mission.proposal.rejected", rejection_proposal_id.as_str()),
        ] {
            assert!(proposal_audit.as_array().unwrap().iter().any(|entry| {
                entry["actor"] == "operator-007"
                    && entry["action"] == action
                    && entry["target"] == proposal_id
                    && entry["at"].as_f64().is_some_and(|at| at > 0.0)
            }));
        }

        // A brief no posted Agent can take is explained at approval and refused; the approver
        // may file it anyway, and the override is audited and reported. Nothing is placed.
        let mut unplaceable = make_proposal("unplaceable-test", "Needs a role nobody has");
        unplaceable.brief.role = Some("ghost-role".to_owned());
        let unplaceable_id = unplaceable.id.clone();
        FileRegistry::open(directory.path())
            .submit_mission_proposal(&unplaceable)
            .unwrap();
        let approve_url =
            format!("{base}/v1/user/operations/G/mission-proposals/{unplaceable_id}/approve");
        let before = FileRegistry::open(directory.path())
            .list_new()
            .unwrap()
            .len();
        let refused = client
            .post(&approve_url)
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::CONFLICT);
        let refused: serde_json::Value = refused.json().await.unwrap();
        let reason = refused["error"].as_str().unwrap();
        assert!(reason.contains("cannot be placed"), "{reason}");
        assert!(reason.contains("ghost-role"), "{reason}");
        assert!(reason.contains("allow_unplaceable"), "{reason}");
        assert_eq!(
            FileRegistry::open(directory.path())
                .list_new()
                .unwrap()
                .len(),
            before,
            "a refused approval files nothing"
        );
        let forced = client
            .post(&approve_url)
            .bearer_auth(&operator_token)
            .json(&serde_json::json!({"allow_unplaceable": true}))
            .send()
            .await
            .unwrap();
        assert_eq!(forced.status(), StatusCode::ACCEPTED);
        let forced: serde_json::Value = forced.json().await.unwrap();
        assert_eq!(forced["state"], "queued");
        assert!(
            forced["unplaceable"]
                .as_str()
                .unwrap()
                .contains("ghost-role"),
            "{forced}"
        );
        let overridden = client
            .get(format!("{base}/v1/user/audit?operation_id=G"))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap()
            .json::<serde_json::Value>()
            .await
            .unwrap();
        assert!(overridden.as_array().unwrap().iter().any(|entry| {
            entry["action"] == "mission.proposal.placement_overridden"
                && entry["target"] == unplaceable_id.as_str()
        }));

        let role = serde_json::json!({
            "id": "reviewer",
            "purpose": "Review Operation changes",
            "policy": "Follow the configured Operation rules."
        });
        let viewer_role_update = client
            .put(format!("{base}/v1/user/operations/G/agent-roles/reviewer"))
            .bearer_auth(&viewer_token)
            .json(&role)
            .send()
            .await
            .unwrap();
        assert_eq!(viewer_role_update.status(), StatusCode::FORBIDDEN);
        let viewer_role_list = client
            .get(format!("{base}/v1/user/operations/G/agent-roles"))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(viewer_role_list.status(), StatusCode::FORBIDDEN);

        let role_form = format!("{base}/v1/user/operations/G/agent-role-form");
        let refused = client
            .get(&role_form)
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        let form = client
            .get(&role_form)
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        assert_eq!(form.status(), StatusCode::OK);
        let form: serde_json::Value = form.json().await.unwrap();
        assert_eq!(form["schema"]["properties"]["id"]["title"], "Role ID");
        assert_eq!(form["form"]["fields"]["policy"]["widget"], "textarea");

        let operator_role_update = client
            .put(format!("{base}/v1/user/operations/G/agent-roles/reviewer"))
            .bearer_auth(&operator_token)
            .json(&role)
            .send()
            .await
            .unwrap();
        assert_eq!(operator_role_update.status(), StatusCode::NO_CONTENT);
        let roles = client
            .get(format!("{base}/v1/user/operations/G/agent-roles"))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        assert_eq!(roles.status(), StatusCode::OK);
        let roles: serde_json::Value = roles.json().await.unwrap();
        assert_eq!(roles.as_array().unwrap().len(), 2);
        assert_eq!(roles[0]["id"], "case-officer");
        assert_eq!(roles[0]["operation_override"], false);
        assert_eq!(roles[1]["id"], "reviewer");
        assert_eq!(roles[1]["operation_override"], true);
        assert!(
            roles
                .to_string()
                .contains("Follow the configured Operation rules.")
        );

        let role_audit = client
            .get(format!("{base}/v1/user/audit?operation_id=G"))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        assert_eq!(role_audit.status(), StatusCode::OK);
        let role_audit: serde_json::Value = role_audit.json().await.unwrap();
        assert!(role_audit.as_array().unwrap().iter().any(|entry| {
            entry["actor"] == "operator-007"
                && entry["action"] == "agent.role.update"
                && entry["target"] == "reviewer"
                && entry["at"].as_f64().is_some_and(|at| at > 0.0)
        }));
        assert!(
            !role_audit
                .to_string()
                .contains("Follow the configured Operation rules.")
        );

        let role_delete = client
            .delete(format!("{base}/v1/user/operations/G/agent-roles/reviewer"))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        assert_eq!(role_delete.status(), StatusCode::NO_CONTENT);
        let roles_after_delete = client
            .get(format!("{base}/v1/user/operations/G/agent-roles"))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap();
        let roles_after_delete: serde_json::Value = roles_after_delete.json().await.unwrap();
        assert_eq!(roles_after_delete.as_array().unwrap().len(), 1);
        assert_eq!(roles_after_delete[0]["id"], "case-officer");

        let quarantine = format!("{base}/v1/user/operations/G/quarantine");
        let forbidden = client
            .post(format!("{quarantine}/007"))
            .bearer_auth(&viewer_token)
            .json(&serde_json::json!({ "reason": "looping" }))
            .send()
            .await
            .unwrap();
        assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
        let quarantined = client
            .post(format!("{quarantine}/007"))
            .bearer_auth(&operator_token)
            .json(&serde_json::json!({ "reason": "looping" }))
            .send()
            .await
            .unwrap();
        assert_eq!(quarantined.status(), StatusCode::CREATED);
        let listed: serde_json::Value = client
            .get(&quarantine)
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(listed[0]["agent"], "007");
        assert_eq!(listed[0]["operation"], "G");
        assert_eq!(listed[0]["by"], "operator-007");
        let viewer_release = client
            .post(format!("{quarantine}/007/release"))
            .bearer_auth(&viewer_token)
            .json(&serde_json::json!({ "reason": "cleared" }))
            .send()
            .await
            .unwrap();
        assert_eq!(viewer_release.status(), StatusCode::FORBIDDEN);
        let released = client
            .post(format!("{quarantine}/007/release"))
            .bearer_auth(&operator_token)
            .json(&serde_json::json!({ "reason": "cleared" }))
            .send()
            .await
            .unwrap();
        assert_eq!(released.status(), StatusCode::OK);
        let again = client
            .post(format!("{quarantine}/007/release"))
            .bearer_auth(&operator_token)
            .json(&serde_json::json!({ "reason": "cleared" }))
            .send()
            .await
            .unwrap();
        assert_eq!(again.status(), StatusCode::NOT_FOUND);
        let empty: serde_json::Value = client
            .get(&quarantine)
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(empty.as_array().unwrap().is_empty());

        let anonymous_board = client.get(format!("{base}/v1/board")).send().await.unwrap();
        assert_eq!(anonymous_board.status(), StatusCode::UNAUTHORIZED);
        let anonymous_missions = client
            .get(format!("{base}/v1/missions"))
            .send()
            .await
            .unwrap();
        assert_eq!(anonymous_missions.status(), StatusCode::UNAUTHORIZED);
        let anonymous_stations = client
            .get(format!("{base}/v1/stations"))
            .send()
            .await
            .unwrap();
        assert_eq!(anonymous_stations.status(), StatusCode::UNAUTHORIZED);
        let anonymous_profile = client
            .get(format!("{base}/v1/user/profile"))
            .send()
            .await
            .unwrap();
        assert_eq!(anonymous_profile.status(), StatusCode::UNAUTHORIZED);
        let anonymous_audit = client
            .get(format!("{base}/v1/user/audit"))
            .send()
            .await
            .unwrap();
        assert_eq!(anonymous_audit.status(), StatusCode::UNAUTHORIZED);

        let station_board = client
            .get(format!("{base}/v1/stations"))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(station_board.status(), StatusCode::OK);
        let station_board: serde_json::Value = station_board.json().await.unwrap();
        assert!(station_board["headquarters_station"].is_null());
        assert_eq!(
            station_board["gateway_degraded"],
            serde_json::json!([]),
            "a person who reads no Station is not told what is wrong with the gateway"
        );
        assert_eq!(station_board["stations"].as_array().unwrap().len(), 1);
        assert_eq!(station_board["stations"][0]["station_id"], "worker");
        assert_eq!(station_board["stations"][0]["healthy"], true);
        assert_eq!(station_board["stations"][0]["headquarters"], false);
        assert_eq!(station_board["stations"][0]["operations"][0], "G");
        assert!(
            station_board["stations"][0]["head_of_station"].is_null(),
            "the report covers every Operation: a viewer of one does not see it"
        );
        let operator_board: serde_json::Value = client
            .get(format!("{base}/v1/stations"))
            .bearer_auth(&operator_token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let worker = operator_board["stations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|station| station["station_id"] == "worker")
            .unwrap();
        let control = operator_board["stations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|station| station["station_id"] == "hq")
            .expect("station.read shows a Station that holds no checkout");
        assert_eq!(control["operations"], serde_json::json!([]));
        assert_eq!(operator_board["headquarters_station"], "hq");
        assert_eq!(
            operator_board["gateway_degraded"][0]["kind"],
            "config-record"
        );
        assert_eq!(
            operator_board["gateway_degraded"][0]["subject"],
            "operation H"
        );
        assert_eq!(
            worker["head_of_station"],
            serde_json::json!({
                "station": "worker", "at": 1_700_000_100,
                "summary": "Disk at 12% free; two safe houses hold 40 GB of caches.",
                "findings": [{
                    "kind": "disk", "severity": "warning",
                    "text": "12% free under the state directory"
                }],
                "mission": "round-1", "agent": "M"
            }),
            "the Station's latest Head of Station report"
        );

        let anonymous_preview = client
            .get(format!("{base}/v1/user/operations/G/placement-preview"))
            .send()
            .await
            .unwrap();
        assert_eq!(anonymous_preview.status(), StatusCode::UNAUTHORIZED);
        let unauthorized_preview = client
            .get(format!("{base}/v1/user/operations/L/placement-preview"))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(unauthorized_preview.status(), StatusCode::FORBIDDEN);
        let preview = client
            .get(format!("{base}/v1/user/operations/G/placement-preview"))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(preview.status(), StatusCode::OK);
        let preview: serde_json::Value = preview.json().await.unwrap();
        assert_eq!(preview["operation_id"], "G");
        assert_eq!(preview["policy_station"], "worker");
        assert_eq!(
            preview["choices"],
            serde_json::json!([{
                "station": "worker", "theater": "local", "agent": "007", "handler": "claude",
                "mode": "field", "score": 1.0
            }]),
            "half its capacity running, a quarter of its CPU busy and its memory in use"
        );
        let rejections = preview["rejections"].as_array().unwrap();
        assert!(rejections.iter().any(|r| {
            r["theater"] == "build-box"
                && r["reason"]
                    .as_str()
                    .is_some_and(|reason| reason.contains("has no `workdir`"))
        }));
        assert!(
            rejections
                .iter()
                .any(|r| r["station"] == "hq" && r["reason"] == "it has no execution role")
        );
        assert!(rejections.iter().any(|r| r["station"] == "worker"
            && r["agent"] == "008"
            && r["reason"] == "handler \"codex\" is not available on this Station"));
        let narrowed = client
            .get(format!(
                "{base}/v1/user/operations/G/placement-preview?stations=hq&agent=007"
            ))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        let narrowed: serde_json::Value = narrowed.json().await.unwrap();
        assert!(narrowed["choices"].as_array().unwrap().is_empty());
        assert!(narrowed["rejections"].as_array().unwrap().iter().any(|r| {
            r["station"] == "worker"
                && r["reason"] == "the Mission narrows placement to Stations [hq]"
        }));
        let bad_query = client
            .get(format!(
                "{base}/v1/user/operations/G/placement-preview?unknown=1"
            ))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(bad_query.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            station_board["stations"][0]["theaters"],
            serde_json::json!([
                {"id": "local", "access": "local", "labels": {}, "agents": "auto", "egress": "direct"},
                {
                    "id": "build-box", "access": "ssh", "host": "build.example.net",
                    "labels": {"os": "linux"},
                    "capabilities": {
                        "terminal": true, "run": true, "files": true, "forward": true,
                        "os": "linux", "arch": "x86_64"
                    },
                    "agents": "auto", "egress": "direct", "harnesses": ["claude"],
                    "resources": {
                        "cpus": 1.5, "load_1m": 0.5, "memory_total_mb": 4096,
                        "memory_available_mb": 2048, "sampled_at": 1_700_000_010
                    },
                    "runs": 1
                }
            ]),
            "a Theater without resources or Runs carries neither key"
        );
        assert_eq!(
            station_board["stations"][0]["resources"],
            serde_json::json!({
                "cpus": 8.0, "cpu_percent": 25.0, "load_1m": 1.5, "memory_total_mb": 16384,
                "memory_available_mb": 12288, "sampled_at": 1_700_000_000
            })
        );
        assert_eq!(
            station_board["stations"][0]["config"],
            serde_json::json!({
                "revision": "18446744073709551615",
                "refused": ["roster revision 7: Agent \"009\": clearance"],
                "needs_restart": ["theater"]
            }),
            "the configuration a Station runs, as it reported it"
        );
        assert!(
            !serde_json::to_string(&station_board)
                .unwrap()
                .contains("private-host")
        );
        // A substring test would also match the digits of a live timestamp.
        fn holds_number(value: &serde_json::Value, wanted: u64) -> bool {
            match value {
                serde_json::Value::Number(number) => number.as_u64() == Some(wanted),
                serde_json::Value::Array(items) => {
                    items.iter().any(|item| holds_number(item, wanted))
                }
                serde_json::Value::Object(fields) => {
                    fields.values().any(|item| holds_number(item, wanted))
                }
                _ => false,
            }
        }
        assert!(
            !serde_json::to_string(&station_board)
                .unwrap()
                .contains("process_id")
        );
        assert!(!holds_number(&station_board, 7132));

        FileRegistry::open(directory.path())
            .record_usage(
                Some("G"),
                "mission-g",
                "run-g",
                &ai6::UsageTotals {
                    input: 120,
                    output: 30,
                    cost_micro_usd: 4_500,
                    ..ai6::UsageTotals::default()
                },
                1_790_000_000,
            )
            .unwrap();
        FileRegistry::open(directory.path())
            .record_usage(
                Some("G"),
                "mission-g",
                "attempt-2",
                &ai6::UsageTotals {
                    output: 10,
                    cache_write: 40,
                    cache_read: 9_000,
                    ..ai6::UsageTotals::default()
                },
                1_790_000_000,
            )
            .unwrap();
        // The first run was lost with its Station; the second runs elsewhere.
        let registry = FileRegistry::open(directory.path());
        registry
            .open_run(
                ai6::NewRun::builder("attempt-1", "mission-g", "hq")
                    .theater("local")
                    .build(),
                Duration::from_nanos(1),
            )
            .unwrap();
        std::thread::sleep(Duration::from_millis(5));
        registry
            .lose_run("attempt-1", "Station \"hq\" went dark")
            .unwrap();
        registry
            .open_run(
                ai6::NewRun::builder("attempt-2", "mission-g", "worker")
                    .theater("local")
                    .provider_id("run-g")
                    .number(2, Some("attempt-1".to_owned()))
                    .account(ai6::AccountRef::new("gateway", "key"))
                    .launch(
                        ai6::RunLaunch::new("claude", "pipe", "/work")
                            .model(Some("gemini-free".to_owned()), None)
                            .pool(Some("gateway".to_owned())),
                    )
                    .ran_on(ai6::RanOn::new(
                        Some("41".to_owned()),
                        ai6::RouteRef::new(
                            "claude",
                            Some("gemini-pro".to_owned()),
                            Some("gateway".to_owned()),
                        ),
                    ))
                    .restrictions(vec![ai6::Restriction::Proposals])
                    .build(),
                Duration::from_secs(60),
            )
            .unwrap();
        let mission_detail = client
            .get(format!("{base}/v1/operations/G/missions/mission-g"))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(mission_detail.status(), StatusCode::OK);
        let mission_detail: serde_json::Value = mission_detail.json().await.unwrap();
        assert_eq!(
            mission_detail["history"],
            serde_json::json!([
                {
                    "number": 1, "run_id": "attempt-1", "handle": null,
                    "provider_id": null,
                    "predecessor": null, "station": "hq", "theater": "local",
                    "status": "lost", "lost": "Station \"hq\" went dark",
                    "ended_by": {"by": "station-gone"},
                    "checkpoint_branch": null, "route": null, "account": null, "state": "queued"
                },
                {
                    "number": 2, "run_id": "attempt-2", "handle": null,
                    "provider_id": "run-g",
                    "predecessor": "attempt-1", "station": "worker", "theater": "local",
                    "status": "active", "lost": null, "checkpoint_branch": null,
                    "route": {"handler": "claude", "model": "gemini-pro", "pool": "gateway"},
                    "roster_revision": "41", "restrictions": ["proposals"],
                    "account": {"pool": "gateway", "account": "key"}
                }
            ])
        );
        assert_eq!(mission_detail["usage"]["total"]["input"], 120);
        assert_eq!(mission_detail["usage"]["total"]["cost_micro_usd"], 4_500);
        assert_eq!(mission_detail["usage"]["runs"]["run-g"]["output"], 30);
        assert_eq!(
            mission_detail["conversation_tokens"], 50,
            "the latest run's own tokens: the run before it had no provider session to share"
        );
        assert_eq!(
            mission_detail["brief"]["prompt"],
            "Review the requested change"
        );
        assert_eq!(mission_detail["brief"]["role_id"], "case-officer");
        assert_eq!(mission_detail["brief"]["environment_keys"][0], "API_TOKEN");
        assert_eq!(mission_detail["brief"]["station_id"], "worker");
        assert_eq!(mission_detail["brief"]["theater_id"], "local");
        assert_eq!(mission_detail["brief"]["mode"], "remote-hands");
        assert_eq!(
            mission_detail["brief"]["provenance"]["origin"],
            "registry_drop"
        );
        assert_eq!(
            mission_detail["brief"]["provenance"]["received_by"],
            "worker"
        );
        assert!(
            !serde_json::to_string(&mission_detail)
                .unwrap()
                .contains("secret-value")
        );
        let hidden_mission = client
            .get(format!("{base}/v1/operations/L/missions/mission-l"))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(hidden_mission.status(), StatusCode::NOT_FOUND);

        let registry = FileRegistry::open(directory.path());
        registry
            .open_run(
                ai6::NewRun::builder("record-g", "mission-g", "worker")
                    .provider_id("run-g")
                    .number(3, None)
                    .exposure(vec![ai6::Exposure {
                        source: "tool:WebFetch".to_owned(),
                        at: 1_790_000_000.0,
                    }])
                    .build(),
                std::time::Duration::from_secs(60),
            )
            .unwrap();
        let viewer_board = client
            .get(format!("{base}/v1/board"))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(viewer_board.status(), StatusCode::OK);
        let viewer_board: serde_json::Value = viewer_board.json().await.unwrap();
        assert_eq!(viewer_board.as_array().unwrap().len(), 1);
        assert_eq!(viewer_board[0]["operation_id"], "G");
        assert_eq!(
            viewer_board[0]["exposure"],
            serde_json::json!(["tool:WebFetch"])
        );
        assert_eq!(
            viewer_board[0]["station_id"], "worker",
            "from its Registry record"
        );
        assert_eq!(
            viewer_board[0]["agent"], "technical-officer",
            "from its Mission's brief"
        );

        let viewer_missions = client
            .get(format!("{base}/v1/missions"))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(viewer_missions.status(), StatusCode::OK);
        let viewer_missions: serde_json::Value = viewer_missions.json().await.unwrap();
        // The briefs the operator queued above are listed too, each with its `pending`.
        let (started, queued): (Vec<_>, Vec<_>) = viewer_missions
            .as_array()
            .unwrap()
            .iter()
            .partition(|mission| !mission["runs"].as_array().unwrap().is_empty());
        assert_eq!(started.len(), 1);
        assert_eq!(started[0]["operation_id"], "G");
        assert_eq!(started[0]["mission_id"], "mission-g");
        assert_eq!(started[0]["runs"][0]["run_id"], "run-g");
        assert!(
            queued.iter().all(|mission| mission["operation_id"] == "G"
                && mission["pending"]["kind"] == "unplaced")
        );

        let viewer_read = client
            .post(format!("{base}/v1/user/attach-grants"))
            .bearer_auth(&viewer_token)
            .json(&serde_json::json!({
                "operation_id": "G",
                "mission_id": "mission-g",
                "run_id": "run-g",
                "mode": "read"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(viewer_read.status(), StatusCode::OK);
        let read_token = viewer_read.json::<serde_json::Value>().await.unwrap()["token"]
            .as_str()
            .unwrap()
            .to_owned();
        let exchanged = client
            .post(format!("{base}/v1/attach"))
            .header("origin", "https://localhost")
            .header("x-forwarded-proto", "https")
            .json(&serde_json::json!({"token": read_token.clone()}))
            .send()
            .await
            .unwrap();
        assert_eq!(exchanged.status(), StatusCode::NO_CONTENT);
        let set_cookie = exchanged
            .headers()
            .get(SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("Secure"));
        assert!(set_cookie.contains("SameSite=Strict"));
        let cookie = set_cookie.split(';').next().unwrap().to_owned();
        let replayed = client
            .post(format!("{base}/v1/attach"))
            .header("origin", "https://localhost")
            .header("x-forwarded-proto", "https")
            .json(&serde_json::json!({"token": read_token}))
            .send()
            .await
            .unwrap();
        assert_eq!(replayed.status(), StatusCode::UNAUTHORIZED);
        let mut request = format!("ws://{address}/v1/socket/run-g?after=0")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert(ORIGIN, HeaderValue::from_static("https://localhost"));
        request
            .headers_mut()
            .insert("x-forwarded-proto", HeaderValue::from_static("https"));
        request
            .headers_mut()
            .insert(COOKIE, HeaderValue::from_str(&cookie).unwrap());
        let (mut socket, response) = tokio_tungstenite::connect_async(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
        socket.close(None).await.unwrap();

        let viewer_write = client
            .post(format!("{base}/v1/user/attach-grants"))
            .bearer_auth(&viewer_token)
            .json(&serde_json::json!({
                "operation_id": "G",
                "mission_id": "mission-g",
                "run_id": "run-g",
                "mode": "write"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(viewer_write.status(), StatusCode::FORBIDDEN);

        let operator_login = login("operator").send().await.unwrap();
        assert_eq!(operator_login.status(), StatusCode::CREATED);
        let operator_token: String =
            operator_login.json::<serde_json::Value>().await.unwrap()["token"]
                .as_str()
                .unwrap()
                .to_owned();
        let operator_g_write = client
            .post(format!("{base}/v1/user/attach-grants"))
            .bearer_auth(&operator_token)
            .json(&serde_json::json!({
                "operation_id": "G",
                "mission_id": "mission-g",
                "run_id": "run-g",
                "mode": "write"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(operator_g_write.status(), StatusCode::OK);
        let operator_l_write = client
            .post(format!("{base}/v1/user/attach-grants"))
            .bearer_auth(&operator_token)
            .json(&serde_json::json!({
                "operation_id": "L",
                "mission_id": "mission-l",
                "run_id": "run-l",
                "mode": "write"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(operator_l_write.status(), StatusCode::FORBIDDEN);

        let signed_out = client
            .post(format!("{base}/v1/auth/logout"))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(signed_out.status(), StatusCode::NO_CONTENT);
        let expired_board = client
            .get(format!("{base}/v1/board"))
            .bearer_auth(&viewer_token)
            .send()
            .await
            .unwrap();
        assert_eq!(expired_board.status(), StatusCode::UNAUTHORIZED);

        server.abort();
    }

    #[tokio::test]
    async fn issued_access_token_is_shared_across_gateways_and_revocation_propagates() {
        let directory = crate::controls::tests::CaseDir::new();
        let registry = FileRegistry::open(directory.path());
        let first = Gateway::with_registry(
            GatewayConfig::new(
                "https://localhost",
                "m-token-that-is-long-enough-for-testing",
                test_limits(),
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap(),
            Arc::new(registry.clone()),
        );
        let second = Gateway::with_registry(
            GatewayConfig::new(
                "https://localhost",
                "m-token-that-is-long-enough-for-testing",
                test_limits(),
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap(),
            Arc::new(registry),
        );
        let listener_a = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let listener_b = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_a = format!("http://{}", listener_a.local_addr().unwrap());
        let base_b = format!("http://{}", listener_b.local_addr().unwrap());
        let server_a = tokio::spawn(async move { axum::serve(listener_a, first.router()).await });
        let server_b = tokio::spawn(async move { axum::serve(listener_b, second.router()).await });
        let client = reqwest::Client::new();
        let station_token = "m-token-that-is-long-enough-for-testing";

        let issued = client
            .post(format!("{base_a}/v1/station/access-tokens"))
            .bearer_auth(station_token)
            .json(&serde_json::json!({"person_id":"person-007","ttl_seconds":600}))
            .send()
            .await
            .unwrap();
        assert_eq!(issued.status(), StatusCode::CREATED);
        let issued: serde_json::Value = issued.json().await.unwrap();
        let token_id = issued["token_id"].as_str().unwrap().to_owned();
        let secret = issued["token"].as_str().unwrap().to_owned();

        let run = client
            .get(format!("{base_b}/v1/auth/session"))
            .bearer_auth(&secret)
            .send()
            .await
            .unwrap();
        assert_eq!(run.status(), StatusCode::OK);
        let run: serde_json::Value = run.json().await.unwrap();
        assert_eq!(run["token_id"], token_id);
        assert_eq!(run["person_id"], "person-007");

        let revoked = client
            .delete(format!("{base_a}/v1/station/access-tokens/{token_id}"))
            .bearer_auth(station_token)
            .send()
            .await
            .unwrap();
        assert_eq!(revoked.status(), StatusCode::OK);
        assert_eq!(
            revoked.json::<serde_json::Value>().await.unwrap()["revoked"],
            true
        );

        let rejected = client
            .get(format!("{base_b}/v1/auth/session"))
            .bearer_auth(&secret)
            .send()
            .await
            .unwrap();
        assert_eq!(rejected.status(), StatusCode::UNAUTHORIZED);
        server_a.abort();
        server_b.abort();
    }
}
