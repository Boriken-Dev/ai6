//! `ai6 pools sign-in`: an account signs in through its provider as a person at a terminal, who reads what it says,
//! opens the page it asks for and types what it asks, and what the sign-in made is what the Registry seals.

use std::io::{Cursor, Write};

use coqui_acp_litellm::standin::Proxy;
use coqui_acp_openwebui::standin::{EMAIL, OpenWebUi, PASSWORD, Switches};

use super::sign_in::{declared, pool, reference, seal, station};
use super::*;
use crate::directorates::q::logins::sealed_name;
use crate::directorates::q::sign_in::SignedIn;
use crate::provider_settings::ChosenSettings;
use crate::station::renewer::HarnessPrograms;
use crate::station::sign_in::{Hidden, Made, SignIn, Signed, Terminal, sign_in as sign_in_through};

/// What a person at the terminal sees: the prompter writes it, a test reads it.
#[derive(Clone, Default)]
struct Screen(Arc<Mutex<Vec<u8>>>);

impl Write for Screen {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Screen {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// Signs the account in through its provider as a person at a terminal who types `typed`, and plays the browser the
/// provider asks to open a page when it does.
fn sign_in_as(
    state: &DaemonState,
    method: Option<&str>,
    typed: &str,
    browse: impl FnOnce(String) + Send + 'static,
) -> Result<Signed, String> {
    let screen = Screen::default();
    let prompter = Terminal::new(
        Cursor::new(typed.as_bytes().to_vec()),
        screen.clone(),
        Hidden::shown,
    )
    .into_prompter();
    let watching = screen.clone();
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ended = done.clone();
    let browser = std::thread::spawn(move || {
        while !ended.load(Ordering::SeqCst) {
            let text = watching.text();
            if let Some(url) = text
                .lines()
                .map(str::trim)
                .find(|line| line.starts_with("http") && line.contains("/authorize?"))
            {
                browse(url.to_owned());
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    });
    let (_, account) = declared(state);
    let signed = sign_in_through(
        SignIn {
            plugins: &state.plugins,
            programs: &HarnessPrograms::DEFAULT,
            account,
            method,
            inputs: &ChosenSettings::new(),
            timeout: std::time::Duration::from_secs(30),
            allow_plain_http: false,
            home: None,
            keys: false,
        },
        prompter,
    )
    .map_err(|error| error.to_string());
    done.store(true, Ordering::SeqCst);
    let _ = browser.join();
    signed
}

fn sso(state: &DaemonState, proxy: &Arc<Proxy>) -> SignedIn {
    let proxy = proxy.clone();
    let signed = sign_in_as(state, None, "", move |url| {
        proxy.browse(&url);
    })
    .expect("the proxy signed the person in");
    made(signed)
}

/// The credentials of an account that signs in, out of what its sign-in made.
fn made(signed: Signed) -> SignedIn {
    match signed.made {
        Made::SignIn(made) => made,
        other => panic!("another login than a provider's: {other:?}"),
    }
}

#[test]
fn a_litellm_account_signs_in_through_the_proxys_sso_and_its_sealed_key_reaches_claude() {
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
        crate::directorates::q::sign_in::open(&other, &reference())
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
fn a_sign_in_account_that_also_names_a_credential_is_refused_by_the_pool_and_the_record() {
    let refused = |extra: &str| {
        crate::directorates::q::LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            &gateway_pool(
                "claude",
                false,
                &format!(
                    "[pool.gw.account.a]\nkind = \"litellm\"\ncredentials = \"sign-in\"\n{extra}"
                ),
            ),
        )
        .err()
        .map(|error| error.to_string())
    };
    let named = refused(
        "secret = \"mine\"\n[pool.gw.account.a.settings]\nbase_url = \"http://127.0.0.1:1\"\n",
    )
    .expect("a secret and a sign-in are two sources");
    assert!(named.contains("sign-in"), "{named}");
    let referenced = refused("[pool.gw.account.a.settings]\nbase_url = \"http://127.0.0.1:1\"\napi_key = { secret = \"mine\" }\n")
        .expect("a named credential and a sign-in are two sources");
    assert!(referenced.contains("sign-in"), "{referenced}");
    assert_eq!(
        refused("[pool.gw.account.a.settings]\nbase_url = \"http://127.0.0.1:1\"\n"),
        None,
        "an address and a sign-in are all it needs"
    );
    let spelled = crate::directorates::q::LoadoutCatalog::from_text(
        crate::bootstrap::format::Format::Toml,
        &gateway_pool(
            "claude",
            false,
            "[pool.gw.account.a]\nkind = \"litellm\"\ncredentials = \"keyring\"\n[pool.gw.account.a.settings]\nbase_url = \"http://127.0.0.1:1\"\n",
        ),
    )
    .expect_err("only secret and sign-in are sources")
    .to_string();
    assert!(spelled.contains("secret or sign-in"), "{spelled}");
}

#[test]
fn an_open_webui_account_signs_in_with_a_password_and_its_key_reaches_claude_and_codex() {
    let server = OpenWebUi::start(Switches::default());
    for (handler, variable) in [("claude", "ANTHROPIC_API_KEY"), ("codex", "CODEX_HOME")] {
        let root = tempfile::tempdir().unwrap();
        let (state, own, _other) =
            station(root.path(), &pool(handler, "openwebui", &server.address));
        let typed = format!("{EMAIL}\n{PASSWORD}\n");
        let signed_in = sign_in_as(&state, Some("openwebui-password"), &typed, |_| ())
            .expect("the server signed the person in");
        // The record writes the server's address; the provider keeps it as its `/api`, and a harness is given the record's.
        let (_, account) = declared(&state);
        assert_eq!(
            signed_in.differing(account),
            [(
                "base_url".to_owned(),
                format!("{}/api", server.address),
                server.address.clone()
            )]
        );
        let signed = made(signed_in);
        assert!(signed.get("api_key").is_some(), "{signed:?}");
        seal(&state, &own, &signed, false);
        let environment = handed_over(&state, "a").unwrap_or_else(|why| panic!("{handler}: {why}"));
        assert!(
            environment.contains_key(variable),
            "{handler}: {:?}",
            environment.keys()
        );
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
    }
    let leaked = server
        .seen()
        .iter()
        .filter(|seen| seen.path != "/api/v1/auths/signin")
        .any(|seen| seen.body.contains(PASSWORD) || seen.authorization.contains(PASSWORD));
    assert!(!leaked, "the password went to the sign-in and nowhere else");
}

#[test]
fn a_method_the_provider_does_not_offer_and_an_account_that_does_not_sign_in_are_refused_in_words()
{
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, _own, _other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    let why = sign_in_as(&state, Some("litellm-ldap"), "", |_| ()).expect_err("no such method");
    assert!(
        why.contains("litellm-ldap") && why.contains("litellm-sso"),
        "{why}"
    );
    let keyed = LoadoutCatalog::from_text(
        crate::bootstrap::format::Format::Toml,
        &gateway_pool("claude", false, "[pool.gw.account.k]\nkind = \"litellm\"\nsecret = \"s\"\n[pool.gw.account.k.settings]\nbase_url = \"http://127.0.0.1:1\"\n"),
    )
    .unwrap();
    let refused = sign_in_through(
        SignIn {
            plugins: &state.plugins,
            programs: &HarnessPrograms::DEFAULT,
            account: keyed.pool("gw").unwrap().get("k").unwrap(),
            method: None,
            inputs: &ChosenSettings::new(),
            timeout: std::time::Duration::from_secs(5),
            allow_plain_http: false,
            home: None,
            keys: false,
        },
        Terminal::new(Cursor::new(Vec::new()), Screen::default(), Hidden::shown).into_prompter(),
    )
    .expect_err("an account of secrets signs in to nothing");
    assert!(refused.to_string().contains("sign-in"), "{refused}");
}

#[test]
fn a_typed_secret_is_answered_as_a_secret_and_a_closed_input_cancels() {
    use coqui_acp_api::{LoginForm, LoginPrompter as _};
    let screen = Screen::default();
    let terminal = Terminal::new(
        Cursor::new(b"sk-typed-canary\n".to_vec()),
        screen.clone(),
        Hidden::shown,
    );
    let answer = terminal
        .ask(LoginForm::secret("A key", "api_key"))
        .expect("answered");
    assert_eq!(
        answer.secrets.expose().get("api_key"),
        Some("sk-typed-canary")
    );
    assert!(
        !format!("{:?}", answer.values).contains("canary") && !screen.text().contains("canary"),
        "a secret is in the answer's secrets, never its values or the screen"
    );
    let closed = terminal
        .ask(LoginForm::secret("A key", "api_key"))
        .expect_err("the input ended");
    assert!(
        closed.message().contains("cancelled"),
        "{}",
        closed.message()
    );
}

/// Signs the account in as a person typing nothing, with these options.
fn sign_in_options(
    state: &DaemonState,
    inputs: &ChosenSettings,
    allow_plain_http: bool,
) -> Result<Signed, crate::station::sign_in::SignInError> {
    let (_, account) = declared(state);
    sign_in_through(
        SignIn {
            plugins: &state.plugins,
            programs: &HarnessPrograms::DEFAULT,
            account,
            method: None,
            inputs,
            timeout: std::time::Duration::from_secs(5),
            allow_plain_http,
            home: None,
            keys: false,
        },
        Terminal::new(Cursor::new(Vec::new()), Screen::default(), Hidden::shown).into_prompter(),
    )
}

#[test]
fn an_address_that_is_plain_http_beyond_this_computer_is_refused_before_anything_runs() {
    let root = tempfile::tempdir().unwrap();
    let (state, _own, _other) = station(
        root.path(),
        &pool("claude", "litellm", "http://llm.example"),
    );
    let why = sign_in_options(&state, &ChosenSettings::new(), false)
        .expect_err("nothing crosses the network in the clear unasked");
    let why = why.to_string();
    assert!(
        why.contains("plain http") && why.contains("--allow-plain-http"),
        "{why}"
    );
    let (_, account) = declared(&state);
    assert_eq!(
        crate::station::sign_in::plain_http_address(account, &ChosenSettings::new()),
        Some("http://llm.example".to_owned())
    );
    // An address the person names with `--input` is the one judged, and this computer is no exception.
    let loopback = ChosenSettings::new().with("base_url", "http://127.0.0.1:1");
    assert_eq!(
        crate::station::sign_in::plain_http_address(account, &loopback),
        None
    );
    let beyond = ChosenSettings::new().with("base_url", "http://192.0.2.7");
    assert!(crate::station::sign_in::plain_http_address(account, &beyond).is_some());
}

#[test]
fn an_input_the_method_does_not_ask_for_is_refused_before_anything_runs() {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, _own, _other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    for name in ["nonsense", "api_key", "refresh_token"] {
        let given = ChosenSettings::new().with(name, "sk-typed-canary");
        let why = sign_in_options(&state, &given, false)
            .expect_err(name)
            .to_string();
        assert!(
            why.contains(&format!("asks no {name:?}"))
                && why.contains("base_url")
                && !why.contains("canary"),
            "{why}"
        );
    }
    assert!(proxy.seen().is_empty(), "{:?}", proxy.seen());
}

#[test]
fn a_script_provider_is_never_signed_in_at() {
    let root = tempfile::tempdir().unwrap();
    let proxy = Arc::new(Proxy::start());
    let (state, _own, _other) = station(root.path(), &pool("claude", "litellm", &proxy.address));
    state.plugins.pretend_script("litellm_accounts");
    let why = sign_in_options(&state, &ChosenSettings::new(), false)
        .expect_err("a script is no sign-in's provider")
        .to_string();
    assert!(why.contains("script"), "{why}");
    assert!(proxy.seen().is_empty(), "{:?}", proxy.seen());
}
