//! Accounts whose credentials a provider's own sign-in made (`credentials = "sign-in"`), against loopback stand-ins for a
//! LiteLLM proxy and an Open WebUI server: the credentials sealed in the Registry, what a Run is given, what is read of
//! the account, and the renewal under the revision check. The sign-in itself, through the terminal's prompter, is
//! `relay.rs`'s.

use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::{
    LoginAnswer, LoginForm, LoginPrompter, LoginRequest, OpenUrl, ProcessSpawner as _,
};
use coqui_acp_litellm::standin::Proxy;
use coqui_acp_openwebui::standin::{KEY, OpenWebUi, Switches};

use super::*;
use crate::directorates::q::login_admin::{self as admin, Holders, SignInTo};
use crate::directorates::q::logins::{
    LoginRenewer, RenewEnd, assign_renewals, login_accounts, run_leases, sealed_name,
};
use crate::directorates::q::sealing::{Recipient, SealingKey, Trust, Vault};
use crate::directorates::q::sign_in::{self, SignedIn};
use crate::station::renewer::ProviderRenewer;

/// A pool `gw` of `handler` with one account `a` of `kind`, whose credentials are the provider's sign-in, at `base`.
pub(super) fn pool(handler: &str, kind: &str, base: &str) -> String {
    gateway_pool(
        handler,
        false,
        &format!(
            "[pool.gw.account.a]\nkind = \"{kind}\"\ncredentials = \"sign-in\"\n\
             [pool.gw.account.a.settings]\nbase_url = \"{base}\"\n"
        ),
    )
}

pub(super) fn station(root: &Path, loadouts: &str) -> (DaemonState, Arc<Vault>, Arc<Vault>) {
    let (mut state, _now, _logins) = pooled_state(root, "", "", loadouts);
    let vault = |name: &str| {
        let key = Arc::new(SealingKey::generate());
        state
            .intake
            .publish_sealing_key(
                &crate::directorates::registry::sealed::StationSealingKey::new(
                    name,
                    key.public_key().to_text(),
                ),
            )
            .unwrap();
        Arc::new(
            Vault::builder(state.intake.clone(), name, key)
                .trust(Trust::unsigned())
                .build(),
        )
    };
    let (own, other) = (vault(state.station_id.as_str()), vault("other"));
    state.station.credentials.accounts.logins = super::super::super::logins::LoginDesk::builder()
        .vault(own.clone())
        .build();
    (state, own, other)
}

pub(super) fn declared(state: &DaemonState) -> (&AccountPool, &Account) {
    let pool = state
        .station
        .credentials
        .catalog()
        .and_then(|catalog| catalog.pool("gw"))
        .expect("the pool is declared");
    (pool, pool.get("a").expect("the account is declared"))
}

pub(super) fn reference() -> AccountRef {
    AccountRef::new("gw", "a")
}

pub(super) fn seal(state: &DaemonState, vault: &Vault, signed: &SignedIn, replace: bool) -> u64 {
    let (_, account) = declared(state);
    admin::add_sign_in(
        vault,
        "tester",
        &reference(),
        account,
        &signed.to_login(),
        SignInTo {
            holders: Holders::Named(&[
                Recipient::named(state.station_id.as_str()),
                Recipient::named("other"),
            ]),
            replace,
        },
        START as f64,
    )
    .expect("the sign-in is sealed")
}

/// The person at a browser: opens the page a sign-in asks for, which signs them in at the stand-in proxy.
struct Browsing(Arc<Proxy>);

impl LoginPrompter for Browsing {
    fn say(&self, _text: &str) -> Result<(), ProviderError> {
        Ok(())
    }

    fn open_url(&self, open: OpenUrl) -> Result<(), ProviderError> {
        let proxy = self.0.clone();
        std::thread::spawn(move || {
            proxy.browse(&open.url);
        });
        Ok(())
    }

    fn ask(&self, _form: LoginForm) -> Result<LoginAnswer, ProviderError> {
        Err(ProviderError::new(
            coqui_acp_api::guatiao::Status::GUATIAO_ERR_UNSUPPORTED,
            "the proxy's sign-in asks nothing",
        ))
    }

    fn cancelled(&self) -> Result<bool, ProviderError> {
        Ok(false)
    }
}

/// What the proxy's own sign-in makes, signed in by its provider with a browser at the stand-in: a key, the refresh token
/// that renews it and the client it was registered for.
pub(super) fn sso(state: &DaemonState, proxy: &Arc<Proxy>) -> SignedIn {
    let provider = state
        .plugins
        .account_provider("litellm_accounts", None)
        .expect("the LiteLLM provider is linked in");
    let object: Object<dyn LoginPrompter> = Browsing(proxy.clone()).into_object();
    let request = LoginRequest::new("litellm-sso", "unused").inputs({
        let mut asked = crate::provider_settings::ChosenSettings::new();
        asked.insert("base_url", proxy.address.as_str());
        asked.value().clone()
    });
    let outcome = provider
        .login(
            request,
            coqui_acp_harness::LocalSpawner::new().into_object(),
            object,
            ai6_api::account::NoAccountHost::object(ai6_api::account::AccountHostContext::new(
                "test",
            )),
        )
        .expect("the proxy signed the person in");
    let kept = crate::provider_settings::ChosenSettings::from_value(&outcome.settings).unwrap();
    SignedIn::new(
        outcome
            .credentials
            .expose()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone())),
        outcome.expires_at,
    )
    .kept(kept.iter().filter_map(|(key, value)| {
        Some((key.to_owned(), <&str>::try_from(value).ok()?.to_owned()))
    }))
}

#[test]
fn a_litellm_account_s_sealed_sign_in_key_reaches_claude() {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, own, other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    let signed = sso(&state, &proxy);
    assert_eq!(signed.get("api_key"), Some("sk-issued-1"));
    assert!(signed.get("refresh_token").is_some() && signed.get("client_id").is_some());
    seal(&state, &own, &signed, false);

    let environment =
        handed_over(&state, "a").expect("claude takes a LiteLLM key as anthropic-api");
    assert_eq!(environment["ANTHROPIC_API_KEY"], "sk-issued-1");
    assert_eq!(environment["ANTHROPIC_BASE_URL"], proxy.address);
    for held in ["refresh_token", "client_id", "refresh-1"] {
        assert!(
            !environment.values().any(|value| value.contains(held)),
            "the harness is given the slot's key and nothing that renews it: {held}"
        );
    }
    // The other Station opens the same credentials, and the Registry holds nothing readable.
    assert_eq!(
        sign_in::open(&other, &reference())
            .unwrap()
            .0
            .get("api_key"),
        Some("sk-issued-1")
    );
    let record = format!(
        "{:?}",
        state.intake.sealed_value(&sealed_name(&reference()))
    );
    assert!(
        !record.contains("sk-issued-1") && !record.contains("refresh-1"),
        "{record}"
    );
}

#[test]
fn a_litellm_account_runs_codex_on_its_key_as_an_openai_one() {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, own, _other) = station(root.path(), &pool("codex", "litellm", &proxy.address));
    seal(&state, &own, &sso(&state, &proxy), false);
    let environment = handed_over(&state, "a").expect("codex takes a LiteLLM key as openai-api");
    let home = Path::new(&environment["CODEX_HOME"]);
    assert_eq!(
        fs::read_to_string(home.join("login")).unwrap(),
        "sk-issued-1"
    );
    assert!(
        fs::read_to_string(home.join("config.toml"))
            .unwrap()
            .contains(&proxy.address),
        "Codex is pointed at the proxy"
    );
}

#[test]
fn what_a_litellm_sign_in_made_is_read_for_usage_and_models_and_never_shown() {
    use coqui_acp_api::{AccountKeeper as _, AccountModelsQuery, ProcessSpawner as _};
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, own, _other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    seal(&state, &own, &sso(&state, &proxy), false);
    let (catalog, broker) = super::super::super::credentials::listing_broker(&state).unwrap();
    let (pool, account) = {
        let pool = catalog.pool("gw").unwrap();
        (pool, pool.get("a").unwrap())
    };
    let report =
        super::super::super::provided::usage(&state, &broker, pool, account, "usage-gw", None)
            .expect("the proxy answered");
    assert!(report.supported && !report.buckets.is_empty(), "{report:?}");
    assert!(
        proxy
            .to("/key/info")
            .iter()
            .all(|seen| seen.credential == "sk-issued-1"),
        "the read was made with the signed-in key"
    );
    // The models of the same account, from the same provider, with the credentials the sign-in made.
    let resolved = super::super::super::provided::resolve(&state, pool, account).unwrap();
    let mut credentials = coqui_acp_api::Credentials::new();
    let (signed, _) = sign_in::open(&own, &reference()).unwrap();
    for (key, value) in signed.credentials() {
        credentials.insert(key, value);
    }
    let grant = coqui_acp_api::AccountGrant::new("gw/a", "litellm")
        .provides(resolved.provides.clone())
        .settings(resolved.settings.value().clone())
        .credentials(credentials);
    let models = resolved
        .provider
        .models(
            AccountModelsQuery::new(grant),
            coqui_acp_harness::LocalSpawner::new().into_object(),
            crate::directorates::q::harness_accounts::NoKeeper.into_object(),
            ai6_api::account::NoAccountHost::object(ai6_api::account::AccountHostContext::new(
                "test",
            )),
        )
        .expect("the proxy lists models");
    assert!(!format!("{models:?}").is_empty());
    assert!(
        proxy
            .to("/v1/models")
            .iter()
            .any(|seen| seen.credential == "sk-issued-1"),
        "{:?}",
        proxy.seen()
    );
    // Nothing the Station shows of the account holds a credential.
    let shown = format!(
        "{report:?} {resolved_sources:?} {view:?} {account:?}",
        resolved_sources = resolved.sources,
        view = super::super::super::provided::view(&state, account),
    );
    for secret in ["sk-issued-1", "refresh-1"] {
        assert!(!shown.contains(secret), "{secret} in {shown}");
    }
    let mut facts = crate::directorates::m::policies::StationFacts::default();
    facts.pools = crate::directorates::m::policies::facts::PoolFacts::of_pools([pool]);
    facts.pools.inline_credentials = super::super::super::provided::inline_credential_facts(
        &state.plugins,
        state.station.credentials.catalog(),
    );
    let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
        .judge_facts(&facts)
        .unwrap();
    assert!(
        findings.is_empty(),
        "a sealed sign-in on a loopback address reports nothing: {findings:?}"
    );
}

#[test]
fn an_account_that_signs_in_and_has_not_is_refused_naming_the_command_and_no_value() {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, _own, _other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    let refused = handed_over(&state, "a").expect_err("nothing was sealed");
    assert!(
        refused.contains("no sign-in sealed") && refused.contains("ai6 pools sign-in gw a"),
        "{refused}"
    );
}

#[test]
fn a_credential_written_in_the_settings_of_a_sign_in_account_is_refused_even_where_inline_is_allowed()
 {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let loadouts = gateway_pool(
        "claude",
        true,
        &format!(
            "[pool.gw.account.a]\nkind = \"litellm\"\ncredentials = \"sign-in\"\n\
             [pool.gw.account.a.settings]\nbase_url = \"{}\"\napi_key = \"typed-in-the-record\"\n",
            proxy.address
        ),
    );
    let (state, _own, _other) = station(root.path(), &loadouts);
    let refused = handed_over(&state, "a").expect_err("two sources of one credential");
    assert!(
        refused.contains("api_key") && refused.contains("sign-in") && !refused.contains("typed-in"),
        "{refused}"
    );
}

/// A renewer that renews through the providers, and lets a second Station seal its own renewal first.
struct BeatenToIt<'a> {
    inner: ProviderRenewer,
    other: &'a Vault,
    newer: SignedIn,
}

impl LoginRenewer for BeatenToIt<'_> {
    fn can_renew(&self, account: &Account) -> bool {
        self.inner.can_renew(account)
    }

    fn renew(&self, account: &Account, home: &Path, timeout: std::time::Duration) -> RenewEnd {
        let end = self.inner.renew(account, home, timeout);
        // The other Station's renewal reaches the Registry while this one's provider call was out.
        let name = sealed_name(&reference());
        let held = self.other.open(&name).unwrap();
        self.other
            .replace(
                &name,
                &self.newer.to_login().to_value(),
                held.revision,
                START as f64,
            )
            .unwrap();
        end
    }
}

#[test]
fn a_litellm_key_is_renewed_by_its_provider_and_an_older_renewal_never_replaces_a_newer_one() {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, own, other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    let signed = sso(&state, &proxy);
    let first = seal(&state, &own, &signed, false);
    proxy.expire("sk-issued-1");

    let (pool, _) = declared(&state);
    let logins = login_accounts([pool]);
    assert_eq!(
        logins.len(),
        1,
        "an account that signs in is a login the round renews"
    );
    let renewer = ProviderRenewer::default().account_providers(state.plugins.clone());
    assert!(
        renewer.can_renew(logins[0].1),
        "LiteLLM renews a key its sign-in made"
    );
    // Due: the key ends within the window.
    let limits = &state.station.limits().accounts;
    let now = START as f64;
    state
        .intake
        .change_login(&reference(), &mut |login| {
            if let Some(login) = login {
                login.expires_at = Some(now + 60.0);
            }
        })
        .unwrap();
    let notices = assign_renewals(
        state.intake.as_ref(),
        &logins,
        &renewer,
        &state.station_id,
        std::slice::from_ref(&state.station_id),
        limits,
        now,
    )
    .unwrap();
    assert!(!notices.is_empty(), "the lease was granted");

    // Another Station renews first and seals a later key; this Station's renewal then loses.
    let newer = SignedIn::new(
        [
            ("api_key".to_owned(), "sk-newer".to_owned()),
            ("refresh_token".to_owned(), "refresh-newer".to_owned()),
        ],
        Some("2099-01-01T00:00:00Z".to_owned()),
    );
    let beaten = BeatenToIt {
        inner: renewer.clone(),
        other: &other,
        newer,
    };
    run_leases(
        &own,
        &logins,
        &beaten,
        &root.path().join("renewing"),
        limits,
        now,
    )
    .unwrap();
    let (kept, revision) = sign_in::open(&own, &reference()).unwrap();
    assert_eq!(
        kept.get("api_key"),
        Some("sk-newer"),
        "the older renewal did not replace it"
    );
    assert!(revision > first);
    assert_eq!(
        proxy.refresh_token().as_deref(),
        Some("refresh-2"),
        "this Station's renewal did reach the proxy"
    );
}

#[test]
fn a_litellm_key_that_nobody_raced_is_renewed_in_the_registry_with_a_new_revision() {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, own, _other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    let first = seal(&state, &own, &sso(&state, &proxy), false);
    proxy.expire("sk-issued-1");
    let (pool, _) = declared(&state);
    let logins = login_accounts([pool]);
    let renewer = ProviderRenewer::default().account_providers(state.plugins.clone());
    let limits = &state.station.limits().accounts;
    let now = START as f64;
    state
        .intake
        .change_login(&reference(), &mut |login| {
            if let Some(login) = login {
                login.expires_at = Some(now + 60.0);
            }
        })
        .unwrap();
    assign_renewals(
        state.intake.as_ref(),
        &logins,
        &renewer,
        &state.station_id,
        std::slice::from_ref(&state.station_id),
        limits,
        now,
    )
    .unwrap();
    run_leases(
        &own,
        &logins,
        &renewer,
        &root.path().join("renewing"),
        limits,
        now,
    )
    .unwrap();
    let (renewed, revision) = sign_in::open(&own, &reference()).unwrap();
    assert!(revision > first);
    assert_eq!(renewed.get("api_key"), Some("sk-issued-2"));
    assert_eq!(renewed.get("refresh_token"), Some("refresh-2"));
    let environment = handed_over(&state, "a").expect("the next Run is given the renewed key");
    assert_eq!(environment["ANTHROPIC_API_KEY"], "sk-issued-2");
}

#[test]
fn an_open_webui_session_is_not_renewable_and_the_round_says_it_may_lapse() {
    let root = tempfile::tempdir().unwrap();
    let server = OpenWebUi::start(Switches::default());
    let (state, _own, _other) = station(root.path(), &pool("claude", "openwebui", &server.address));
    let (pool, _) = declared(&state);
    let logins = login_accounts([pool]);
    let renewer = ProviderRenewer::default().account_providers(state.plugins.clone());
    assert!(!renewer.can_renew(logins[0].1), "Open WebUI renews nothing");
    assert!(
        !ProviderRenewer::DEFAULT.can_renew(logins[0].1),
        "no providers, no renewal"
    );
}

#[test]
fn an_open_webui_key_a_sign_in_made_reaches_claude_and_codex_and_is_read_for_usage() {
    let server = OpenWebUi::start(Switches::default());
    let api = format!("{}/api", server.address);
    for (handler, variable) in [("claude", "ANTHROPIC_API_KEY"), ("codex", "CODEX_HOME")] {
        let root = tempfile::tempdir().unwrap();
        let (state, own, _other) = station(root.path(), &pool(handler, "openwebui", &api));
        seal(
            &state,
            &own,
            &SignedIn::new([("api_key".to_owned(), KEY.to_owned())], None)
                .kept([("base_url".to_owned(), api.clone())]),
            false,
        );
        let environment = handed_over(&state, "a").unwrap_or_else(|why| panic!("{handler}: {why}"));
        assert!(
            environment.contains_key(variable),
            "{handler}: {:?}",
            environment.keys()
        );
        if handler == "claude" {
            assert_eq!(environment["ANTHROPIC_API_KEY"], KEY);
            assert_eq!(environment["ANTHROPIC_BASE_URL"], api, "{environment:?}");
        }
        let (catalog, broker) = super::super::super::credentials::listing_broker(&state).unwrap();
        let pool = catalog.pool("gw").unwrap();
        let report = super::super::super::provided::usage(
            &state,
            &broker,
            pool,
            pool.get("a").unwrap(),
            "usage-gw",
            None,
        )
        .expect("the server answered");
        assert!(
            report.supported && !report.buckets.is_empty(),
            "{handler}: {report:?}"
        );
        assert!(!server.calls("GET", "/api/v1/users/usage").is_empty());
        assert!(!format!("{report:?}").contains(KEY));
    }
}

#[test]
fn only_an_account_that_signs_in_takes_a_sign_in_and_one_it_holds_is_replaced_only_when_asked() {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, own, _other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    let (_, account) = declared(&state);
    let signed = SignedIn::new([("api_key".to_owned(), "sk-one".to_owned())], None);
    let stations = [Recipient::named(state.station_id.as_str())];
    let to = |replace| SignInTo {
        holders: Holders::Named(&stations),
        replace,
    };
    let added = |signed: &SignedIn, replace, at: i64| {
        admin::add_sign_in(
            &own,
            "tester",
            &reference(),
            account,
            &signed.to_login(),
            to(replace),
            at as f64,
        )
    };
    assert!(added(&signed, false, START).is_ok());
    let exists = added(&signed, false, START).expect_err("it already holds one");
    assert!(matches!(exists, admin::AdminError::Exists), "{exists}");
    let second = SignedIn::new([("api_key".to_owned(), "sk-two".to_owned())], None);
    assert!(added(&second, true, START + 1).is_ok());
    assert_eq!(
        sign_in::open(&own, &reference()).unwrap().0.get("api_key"),
        Some("sk-two")
    );
    // Both acts were audited, the second as a replacement, and neither names a value. The two
    // acts have distinct times, and the ordered listing answers the newest first.
    let audits: Vec<String> = state
        .intake
        .list_audit_by_action("pool.sign_in", 10)
        .unwrap()
        .iter()
        .map(|record| format!("{} {}", record.action, record.target))
        .collect();
    let holders = format!("stations={}", state.station_id);
    assert_eq!(
        audits,
        [
            format!("pool.sign_in.replace gw/a {holders}"),
            format!("pool.sign_in.add gw/a {holders}")
        ],
        "each says whom it sealed to, newest first: {audits:?}"
    );
    // An account whose credentials are secrets keeps no sign-in.
    let keyed = LoadoutCatalog::from_text(
        crate::bootstrap::format::Format::Toml,
        &gateway_pool("claude", false, "[pool.gw.account.k]\nkind = \"litellm\"\nsecret = \"s\"\n[pool.gw.account.k.settings]\nbase_url = \"http://127.0.0.1:1\"\n"),
    )
    .unwrap();
    let refused = admin::add_sign_in(
        &own,
        "tester",
        &AccountRef::new("gw", "k"),
        keyed.pool("gw").unwrap().get("k").unwrap(),
        &signed.to_login(),
        to(false),
        START as f64,
    )
    .expect_err("a secret account has no sign-in to seal");
    assert!(matches!(refused, admin::AdminError::NotSignIn), "{refused}");
}

/// The state, with the record naming `base` for the account where it named another when the sign-in was made.
fn retargeted(state: &DaemonState, own: &Arc<Vault>, handler: &str, base: &str) -> DaemonState {
    let mut moved = state.clone();
    moved.station = state
        .station
        .clone()
        .into_builder()
        .loadouts(
            LoadoutCatalog::from_text(
                crate::bootstrap::format::Format::Toml,
                &pool(handler, "litellm", base),
            )
            .unwrap()
            .into_builder()
            .default_secret_provider("fake-secrets")
            .build(),
        )
        .build();
    moved.station.credentials.accounts.logins = super::super::super::logins::LoginDesk::builder()
        .vault(own.clone())
        .build();
    moved
}

/// Makes the account's renewal due and leases it to this Station.
fn lease_due(state: &DaemonState, logins: &[(AccountRef, &Account)], renewer: &ProviderRenewer) {
    let now = START as f64;
    state
        .intake
        .change_login(&reference(), &mut |login| {
            if let Some(login) = login {
                login.expires_at = Some(now + 60.0);
            }
        })
        .unwrap();
    let notices = assign_renewals(
        state.intake.as_ref(),
        logins,
        renewer,
        &state.station_id,
        std::slice::from_ref(&state.station_id),
        &state.station.limits().accounts,
        now,
    )
    .unwrap();
    assert!(!notices.is_empty(), "the lease was granted");
}

#[test]
fn a_sign_in_is_never_sent_to_an_address_the_record_names_after_it() {
    let root = tempfile::tempdir().unwrap();
    let (proxy, elsewhere) = (Arc::new(Proxy::start()), Arc::new(Proxy::start()));
    let (state, own, _other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    seal(&state, &own, &sso(&state, &proxy), false);
    let reached = proxy.seen().len();
    // Someone who writes pool records points the account at their own server.
    let moved = retargeted(&state, &own, "claude", &elsewhere.address);
    let said = |why: &str| {
        why.contains("the address changed since the sign-in")
            && why.contains("ai6 pools sign-in gw a --replace")
            && !why.contains("sk-issued")
            && !why.contains("refresh-")
    };

    let run = handed_over(&moved, "a").expect_err("the key is not handed to the new address");
    assert!(said(&run), "{run}");
    let (catalog, broker) = super::super::super::credentials::listing_broker(&moved).unwrap();
    let (pool, account) = {
        let pool = catalog.pool("gw").unwrap();
        (pool, pool.get("a").unwrap())
    };
    let read =
        super::super::super::provided::usage(&moved, &broker, pool, account, "usage-gw", None)
            .expect_err("a usage read sends the key nowhere new");
    assert!(said(&read), "{read}");
    let Err(resolved) = super::super::super::provided::resolve(&moved, pool, account) else {
        panic!("the account is not read at an address it was not signed in at");
    };
    assert!(said(&resolved), "{resolved}");

    // Nor does a renewal send the refresh token and the client there: it says only a person can sign in again.
    let logins = login_accounts([pool]);
    let renewer = ProviderRenewer::default().account_providers(moved.plugins.clone());
    lease_due(&moved, &logins, &renewer);
    let limits = &moved.station.limits().accounts;
    run_leases(
        &own,
        &logins,
        &renewer,
        &root.path().join("renewing"),
        limits,
        START as f64,
    )
    .unwrap();
    let login = account_state(&moved).login.unwrap();
    let needs = login.needs_person.expect("the renewal needs a person");
    assert!(said(&needs), "{needs}");
    assert!(
        elsewhere.seen().is_empty(),
        "nothing reached the new address: {:?}",
        elsewhere.seen()
    );
    assert_eq!(
        proxy.seen().len(),
        reached,
        "and nothing reached the old one"
    );
    // The sign-in itself is untouched: put the address back and the next Run is given it.
    let environment = handed_over(&state, "a").expect("the address the sign-in was made for");
    assert_eq!(environment["ANTHROPIC_API_KEY"], "sk-issued-1");
}

fn account_state(state: &DaemonState) -> AccountState {
    account(state, "gw", "a")
}

/// A renewer that renews through the providers and then does `act`, as another Station or a person might while the
/// provider's answer was on its way.
struct DuringRenewal<'a> {
    inner: ProviderRenewer,
    act: Box<dyn Fn() + Send + Sync + 'a>,
}

impl LoginRenewer for DuringRenewal<'_> {
    fn can_renew(&self, account: &Account) -> bool {
        self.inner.can_renew(account)
    }

    fn renew(&self, account: &Account, home: &Path, timeout: std::time::Duration) -> RenewEnd {
        let end = self.inner.renew(account, home, timeout);
        (self.act)();
        end
    }
}

#[test]
fn a_replacement_made_during_a_renewal_survives_it() {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, own, other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    seal(&state, &own, &sso(&state, &proxy), false);
    let (pool, account) = declared(&state);
    let logins = login_accounts([pool]);
    let renewer = ProviderRenewer::default().account_providers(state.plugins.clone());
    lease_due(&state, &logins, &renewer);
    // A person signs in anew from the other Station.
    let fresh = SignedIn::new(
        [
            ("api_key".to_owned(), "sk-fresh".to_owned()),
            ("refresh_token".to_owned(), "refresh-fresh".to_owned()),
        ],
        // Ending sooner than the renewal does: expiries are never what settles a conflict.
        Some("2026-01-01T00:00:00Z".to_owned()),
    )
    .kept([("base_url".to_owned(), proxy.address.clone())]);
    let stations = [
        Recipient::named(state.station_id.as_str()),
        Recipient::named("other"),
    ];
    let during = DuringRenewal {
        inner: renewer,
        act: Box::new(|| {
            admin::add_sign_in(
                &other,
                "person",
                &reference(),
                account,
                &fresh.to_login(),
                SignInTo {
                    holders: Holders::Named(&stations),
                    replace: true,
                },
                START as f64,
            )
            .unwrap();
        }),
    };
    run_leases(
        &own,
        &logins,
        &during,
        &root.path().join("renewing"),
        &state.station.limits().accounts,
        START as f64,
    )
    .unwrap();
    let (kept, _) = sign_in::open(&own, &reference()).unwrap();
    assert_eq!(
        kept.get("api_key"),
        Some("sk-fresh"),
        "the new sign-in stands"
    );
    assert_eq!(kept.get("refresh_token"), Some("refresh-fresh"));
}

#[test]
fn a_station_added_during_a_renewal_keeps_the_refresh_token_the_renewal_made() {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, own, other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    seal(&state, &own, &sso(&state, &proxy), false);
    let third = Arc::new(SealingKey::generate());
    state
        .intake
        .publish_sealing_key(
            &crate::directorates::registry::sealed::StationSealingKey::new(
                "third",
                third.public_key().to_text(),
            ),
        )
        .unwrap();
    let (pool, _) = declared(&state);
    let logins = login_accounts([pool]);
    let renewer = ProviderRenewer::default().account_providers(state.plugins.clone());
    lease_due(&state, &logins, &renewer);
    let during = DuringRenewal {
        inner: renewer,
        act: Box::new(|| {
            // Only who may hold the credentials changes: their value is what the renewal started from.
            admin::add_station(
                &other,
                "person",
                &reference(),
                &Recipient::named("third"),
                START as f64,
            )
            .unwrap();
        }),
    };
    run_leases(
        &own,
        &logins,
        &during,
        &root.path().join("renewing"),
        &state.station.limits().accounts,
        START as f64,
    )
    .unwrap();
    let (kept, _) = sign_in::open(&own, &reference()).unwrap();
    assert_eq!(
        kept.get("refresh_token"),
        Some("refresh-2"),
        "the rotated token is kept"
    );
    assert_eq!(kept.get("api_key"), Some("sk-issued-2"));
    assert_eq!(proxy.refresh_token().as_deref(), Some("refresh-2"));
    let holders = account_state(&state).login.unwrap().stations;
    assert!(holders.iter().any(|name| name == "third"), "{holders:?}");
}

#[test]
fn a_refresh_token_the_provider_refuses_needs_a_person_at_once() {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, own, _other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    let stale = sso(&state, &proxy).renewed(
        [("refresh_token".to_owned(), "refresh-spent".to_owned())],
        None,
    );
    seal(&state, &own, &stale, false);
    let (pool, _) = declared(&state);
    let logins = login_accounts([pool]);
    let renewer = ProviderRenewer::default().account_providers(state.plugins.clone());
    lease_due(&state, &logins, &renewer);
    run_leases(
        &own,
        &logins,
        &renewer,
        &root.path().join("renewing"),
        &state.station.limits().accounts,
        START as f64,
    )
    .unwrap();
    let login = account_state(&state).login.unwrap();
    let needs = login
        .needs_person
        .expect("the first refusal needs a person");
    assert!(
        needs.contains("sign in again") && !needs.contains("refresh-"),
        "{needs}"
    );
    assert_eq!(login.failures, 1, "not after five tries");
}

#[test]
fn a_renewal_that_runs_past_its_lease_is_abandoned() {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, own, _other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    let signed = sso(&state, &proxy);
    seal(&state, &own, &signed, false);
    let (_, account) = declared(&state);
    let home = tempfile::tempdir().unwrap();
    signed.to_login().write(home.path()).unwrap();
    let renewer = ProviderRenewer::default().account_providers(state.plugins.clone());
    let RenewEnd::NotRun(why) = renewer.renew(account, home.path(), std::time::Duration::ZERO)
    else {
        panic!("a lease with no time left is not waited on");
    };
    assert!(why.contains("ran past its lease"), "{why}");
}

#[test]
fn a_script_provider_is_handed_no_sign_in_and_renews_none() {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, own, _other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    let signed = sso(&state, &proxy);
    seal(&state, &own, &signed, false);
    let reached = proxy.seen().len();
    state.plugins.pretend_script("litellm_accounts");
    let (_, account) = declared(&state);
    let renewer = ProviderRenewer::default().account_providers(state.plugins.clone());
    assert!(
        !renewer.can_renew(account),
        "a script is never asked to renew"
    );
    let home = tempfile::tempdir().unwrap();
    signed.to_login().write(home.path()).unwrap();
    let RenewEnd::NotRun(why) =
        renewer.renew(account, home.path(), std::time::Duration::from_secs(30))
    else {
        panic!("a script renews nothing");
    };
    assert!(
        why.contains("script") && !why.contains("sk-issued"),
        "{why}"
    );
    assert_eq!(proxy.seen().len(), reached, "nothing was sent to the proxy");
}

#[test]
fn credentials_are_sealed_to_nobody_already_holding_them_unless_asked_and_replace_keeps_the_holders()
 {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, own, _other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    let (_, account) = declared(&state);
    let signed = SignedIn::new([("api_key".to_owned(), "sk-one".to_owned())], None);
    let both = [
        Recipient::named(state.station_id.as_str()),
        Recipient::named("other"),
    ];
    seal(&state, &own, &signed, false);
    // Without `replace` the seal expects nothing there: one sealed since the look is not overwritten.
    let beaten = crate::directorates::q::logins::seal_login(
        &own,
        &reference(),
        &signed.to_login(),
        &both,
        crate::directorates::registry::sealed::SealedExpect::Absent,
        START as f64,
    );
    assert!(
        matches!(
            beaten,
            Err(crate::directorates::q::logins::LoginError::Vault(
                crate::directorates::q::sealing::VaultError::Conflict { .. }
            ))
        ),
        "{beaten:?}"
    );
    // `replace` with no Station named seals to the Stations that hold the credentials now.
    let two = SignedIn::new([("api_key".to_owned(), "sk-two".to_owned())], None);
    admin::add_sign_in(
        &own,
        "tester",
        &reference(),
        account,
        &two.to_login(),
        SignInTo {
            holders: Holders::AsNow,
            replace: true,
        },
        START as f64,
    )
    .unwrap();
    let mut holders = account_state(&state).login.unwrap().stations;
    holders.sort();
    let mut expected = vec![state.station_id.clone(), "other".to_owned()];
    expected.sort();
    assert_eq!(holders, expected);
    // With nothing held and nobody named it is for every Station.
    let unheld = AccountRef::new("gw", "unheld");
    admin::add_sign_in(
        &own,
        "tester",
        &unheld,
        account,
        &two.to_login(),
        SignInTo {
            holders: Holders::AsNow,
            replace: true,
        },
        START as f64,
    )
    .unwrap();
    let every = state.intake.logins_of_every_station().unwrap();
    assert!(every.contains(&unheld), "{every:?}");
    assert!(!every.contains(&reference()), "{every:?}");
}

#[test]
fn add_login_refuses_an_account_that_signs_in_and_points_to_sign_in() {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, own, _other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    let (_, account) = declared(&state);
    let from = tempfile::tempdir().unwrap();
    let stations = [Recipient::named(state.station_id.as_str())];
    let refused = admin::add_login(
        &own,
        "tester",
        &reference(),
        account,
        admin::Source {
            from: from.path(),
            holders: Holders::Named(&stations),
            replace: false,
        },
        START as f64,
    )
    .expect_err("a sign-in keeps no login files");
    assert!(
        matches!(refused, admin::AdminError::SignInAccount),
        "{refused}"
    );
    assert!(
        refused.to_string().contains("ai6 pools sign-in"),
        "{refused}"
    );
}

#[test]
fn a_sign_in_at_plain_http_beyond_this_computer_is_audited_when_allowed() {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, _own, _other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    admin::audit_plain_http_sign_in(
        state.intake.as_ref(),
        "tester",
        &reference(),
        &state.station_id,
        START as f64,
    )
    .unwrap();
    let audited: Vec<String> = state
        .intake
        .audit_records()
        .unwrap()
        .iter()
        .filter(|record| record.action == "pool.sign_in.plain_http")
        .map(|record| record.target.clone())
        .collect();
    assert_eq!(audited, ["gw/a"]);
}
