//! Signing a person in to an account: `ai6 pools sign-in` at a terminal of the host, and a sign-in that travels through
//! the gateway, are both [`sign_in`] with a prompter of their own.
//!
//! The account's provider runs its own sign-in (Claude Code's and Codex's pages and codes, LiteLLM's SSO, an Open WebUI
//! password, a form for a key) and relays each step through a [`LoginPrompter`]: a line to say, a page to open, a form
//! to fill. [`Terminal`] is the prompter of a person at a terminal; a form's secret fields are read with the terminal's
//! echo off where it can, and travel in the answer's `secrets`, never in its values. What the sign-in made is what the
//! Registry seals ([`Made`]); no message here holds a credential.

use std::fmt;
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use coqui_acp_api::guatiao::Status;
use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::{
    Credentials, LoginAnswer, LoginForm, LoginMethodInfo, LoginOutcome, LoginPrompter,
    LoginRequest, OpenUrl, ProcessSpawner as _,
};
use coqui_acp_harness::LocalSpawner;
use guatiao::schema::SchemaRef;

use crate::directorates::m::provider_secrets::{in_place, is_secret, leads_nowhere};
use crate::directorates::q::logins::LoginFiles;
use crate::directorates::q::sign_in::SignedIn;
use crate::directorates::q::{Account, ProvidedAccount, plain_http_beyond_loopback};
use crate::provider_settings::ChosenSettings;
use crate::station::plugins::Plugins;
use crate::station::renewer::{Harness, HarnessPrograms};

mod offers;
pub(crate) use offers::{of_harness, of_provider};

/// Why a sign-in did not produce credentials. Never holds one.
#[non_exhaustive]
#[derive(Debug)]
pub enum SignInError {
    /// Nobody signs in to the account: its credentials are secrets, or a harness's own login on a host.
    NotSignIn,
    /// The account provider is not loaded here, or does not offer the kind.
    Provider(String),
    /// The method is none the provider offers for the kind; the text names the ones it does.
    Method(String),
    /// The provider's own refusal, which holds no credential.
    Refused(String),
    /// An input the method does not ask for, or that is a secret (a secret is typed when a form asks it only).
    Input(String),
    /// The address is plain `http` to a host that is not this computer, which nothing but a person's say-so allows.
    PlainHttp(String),
}

impl fmt::Display for SignInError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSignIn => f.write_str(
                "the account does not take its credentials from a sign-in: set `credentials = \"sign-in\"` on it, or for a Claude or Codex login name its file in `files`",
            ),
            Self::Provider(why)
            | Self::Method(why)
            | Self::Refused(why)
            | Self::Input(why)
            | Self::PlainHttp(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for SignInError {}

/// A sign-in to run.
#[derive(Clone, Copy)]
pub struct SignIn<'a> {
    /// The account providers this Station has loaded.
    pub plugins: &'a Plugins,
    /// The programs of the harnesses that sign in by their own.
    pub programs: &'a HarnessPrograms,
    /// The account, as its pool declares it.
    pub account: &'a Account,
    /// The sign-in method, or `None` for the first the provider offers for the account's kind.
    pub method: Option<&'a str>,
    /// What the method asks first (its `inputs`), by name. The account's settings fill the ones it names; these replace
    /// or add to them.
    pub inputs: &'a ChosenSettings,
    /// The longest the whole sign-in may take.
    pub timeout: Duration,
    /// Whether an address that is plain `http` beyond this computer may be signed in at: the person said so.
    pub allow_plain_http: bool,
    /// The empty folder the sign-in may keep files in while it runs, which its caller removes; a temporary one of its
    /// own when `None`.
    pub home: Option<&'a Path>,
    /// Whether the account's credentials may be secrets, whose keys the caller then keeps as such.
    pub keys: bool,
}

/// The address `account` would sign in at (its `base_url`, or the one `inputs` gives) when it is plain `http` to a host
/// that is not this computer, which only a person's say-so allows.
pub fn plain_http_address(account: &Account, inputs: &ChosenSettings) -> Option<String> {
    let address = inputs
        .get_str("base_url")
        .or_else(|| account.provided().and_then(ProvidedAccount::base_url))?;
    plain_http_beyond_loopback(address).then(|| address.to_owned())
}

/// What a sign-in made, as it is kept. `Debug` names files and keys alone.
#[derive(Debug)]
pub enum Made {
    /// The login of Claude Code or Codex, as the files a pool keeps it in.
    Login(LoginFiles),
    /// The credentials of an account whose `credentials` are its sign-in.
    SignIn(SignedIn),
    /// The keys of an account whose credentials are secrets, by the names its kind gives them.
    Keys(SignedIn),
}

impl Made {
    /// The files the Registry seals for it; none for keys, each of which is a secret of its own.
    pub fn login(&self) -> Option<LoginFiles> {
        match self {
            Self::Login(files) => Some(files.clone()),
            Self::SignIn(signed) => Some(signed.to_login()),
            Self::Keys(_) => None,
        }
    }
}

/// What a sign-in made, and the settings the provider keeps for the account.
#[derive(Debug)]
pub struct Signed {
    /// What to seal.
    pub made: Made,
    /// The account's settings as the provider keeps them, which may be written another way in the record (Open WebUI
    /// completes a server's address to its `/api`). A harness is given the record's.
    pub settings: ChosenSettings,
}

impl Signed {
    /// The settings the provider keeps another way than `account`'s record writes them, as `(key, kept, written)`:
    /// what a person should write there, since Claude Code and Codex are given the record's address as it is.
    pub fn differing(&self, account: &Account) -> Vec<(String, String, String)> {
        let Some(provided) = account.provided() else {
            return Vec::new();
        };
        self.settings
            .iter()
            .filter_map(|(key, kept)| {
                let kept = <&str>::try_from(kept).ok()?;
                let written = provided.chosen_settings().get_str(key)?;
                (kept != written).then(|| (key.to_owned(), kept.to_owned(), written.to_owned()))
            })
            .collect()
    }
}

/// What the provider is given to sign in: `asked`, the answers its method asks first, apart from
/// `settings`, what the account's record says.
fn login_request(
    method: &str,
    state: &str,
    asked: &ChosenSettings,
    settings: &ChosenSettings,
    timeout: Duration,
) -> LoginRequest {
    LoginRequest::new(method, state)
        .inputs(asked.value().clone())
        .settings(settings.value().clone())
        .timeout_ms(u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX))
}

/// The method `named` of `methods`, which are what `offered` offers, or the first of them.
fn choose<'m>(
    methods: &'m [LoginMethodInfo],
    named: Option<&str>,
    offered: &str,
) -> Result<&'m LoginMethodInfo, SignInError> {
    let Some(named) = named else {
        return methods.first().ok_or_else(|| {
            SignInError::Method(format!(
                "{offered} offers no sign-in: give the account's credentials as secrets"
            ))
        });
    };
    methods
        .iter()
        .find(|method| method.id == named)
        .ok_or_else(|| {
            let ids: Vec<&str> = methods.iter().map(|method| method.id.as_str()).collect();
            SignInError::Method(format!(
                "{offered} offers no sign-in method {named:?} (it offers {})",
                ids.join(", ")
            ))
        })
}

/// Refuses an input `method` does not ask first, and one that is a secret, which is typed when a form asks it.
fn check_inputs(method: &LoginMethodInfo, inputs: &ChosenSettings) -> Result<(), SignInError> {
    let schema = in_place(&method.inputs);
    let schema = SchemaRef::new(&schema);
    for (key, _) in inputs.iter() {
        match schema.as_ref().and_then(|schema| schema.find(key)) {
            None => {
                let takes: Vec<&str> = schema
                    .iter()
                    .flat_map(|schema| schema.fields())
                    .map(|field| field.key())
                    .collect();
                return Err(SignInError::Input(format!(
                    "sign-in method {:?} asks no {key:?} first (it asks {})",
                    method.id,
                    if takes.is_empty() {
                        "nothing".to_owned()
                    } else {
                        takes.join(", ")
                    }
                )));
            }
            // One that leads nowhere is asked as a value: only an input may give it.
            Some(field) if is_secret(&field) && !leads_nowhere(&field) => {
                return Err(SignInError::Input(format!(
                    "{key:?} is a secret: it is typed when the sign-in asks for it and never given before, where shell history and process lists show it"
                )));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// Refuses `address` when it carries a login or is one the site's policy refuses, and when it is plain `http` beyond
/// this computer without the person's say-so.
fn judge_address(
    plugins: &Plugins,
    address: &str,
    allow_plain_http: bool,
) -> Result<(), SignInError> {
    plugins
        .effective_policy()
        .judge_address_login(address)
        .map_err(SignInError::Refused)?;
    if plain_http_beyond_loopback(address) && !allow_plain_http {
        return Err(SignInError::PlainHttp(
            "the address is plain http to a host that is not this computer, so what is typed and made there crosses the network in the clear: sign in at an https address, or run `ai6 pools sign-in` on the Station's host with --allow-plain-http".to_owned(),
        ));
    }
    Ok(())
}

fn refusal(error: &ProviderError) -> SignInError {
    let message = error.message();
    SignInError::Refused(if message.is_empty() {
        format!("the sign-in ended: {:?}", error.status)
    } else {
        message.to_owned()
    })
}

/// Runs the sign-in of the account's provider, relaying its steps through `prompter`. Which one it is follows from the
/// account: a harness's own login by that harness, any other by the provider the account names.
///
/// # Errors
///
/// [`SignInError`]: nobody signs in to the account, its provider or method is not available, or the provider refused
/// (the person cancelled, the time ran out, the server said no).
pub fn sign_in(
    request: SignIn<'_>,
    prompter: Object<dyn LoginPrompter>,
) -> Result<Signed, SignInError> {
    let provided = request.account.provided();
    if provided.is_some() && !request.account.signs_in() && !request.keys {
        return Err(SignInError::NotSignIn);
    }
    let own;
    let home = match request.home {
        Some(home) => home,
        None => {
            own = tempfile::tempdir().map_err(|error| {
                SignInError::Refused(format!(
                    "a folder for the sign-in could not be made: {}",
                    error.kind()
                ))
            })?;
            own.path()
        }
    };
    match (provided, Harness::of(request.account)) {
        (Some(provided), _) => through_provider(request, provided, home, prompter),
        (None, Some((harness, file))) => through_harness(request, harness, file, home, prompter),
        (None, None) => Err(SignInError::NotSignIn),
    }
}

fn through_harness(
    request: SignIn<'_>,
    harness: Harness,
    file: &str,
    home: &Path,
    prompter: Object<dyn LoginPrompter>,
) -> Result<Signed, SignInError> {
    if request.account.login_files().len() != 1 {
        return Err(SignInError::Method(format!(
            "the account keeps more files than `{file}`, which is all a sign-in makes: sign in with `{}` on a host and add them with `ai6 pools add-login`",
            harness.program()
        )));
    }
    let methods = harness.methods();
    let method = choose(&methods, request.method, harness.program())?;
    check_inputs(method, request.inputs)?;
    let (kind, key) = harness.kind();
    let login = login_request(
        &method.id,
        &home.to_string_lossy(),
        request.inputs,
        &ChosenSettings::new(),
        request.timeout,
    );
    let outcome = harness
        .login(
            request.programs,
            login,
            LocalSpawner::new().files(home).into_object(),
            prompter,
        )
        .map_err(|error| refusal(&error))?;
    made_kind(&outcome, kind)?;
    let text = outcome
        .credentials
        .expose()
        .get(key)
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| SignInError::Refused("the sign-in made no login".to_owned()))?;
    Ok(Signed {
        made: Made::Login(LoginFiles::from_file(file, text.as_bytes().to_vec())),
        settings: ChosenSettings::new(),
    })
}

fn made_kind(outcome: &LoginOutcome, wanted: &str) -> Result<(), SignInError> {
    if outcome.kind == wanted {
        return Ok(());
    }
    Err(SignInError::Refused(format!(
        "the sign-in made an account of kind {:?}, not {wanted:?}",
        outcome.kind
    )))
}

fn through_provider(
    request: SignIn<'_>,
    provided: &ProvidedAccount,
    home: &Path,
    prompter: Object<dyn LoginPrompter>,
) -> Result<Signed, SignInError> {
    let SignIn {
        plugins, account, ..
    } = request;
    let id = provided.provider_id();
    // A sign-in hands what the person types, and what the provider makes, to the provider: never to a script.
    if plugins.is_script(id) {
        return Err(SignInError::Provider(format!(
            "the account provider {id:?} is a script, and a script is never handed a sign-in"
        )));
    }
    let provider = plugins.account_provider(id, None).map_err(|error| {
        SignInError::Provider(format!(
            "the account provider {id:?} is not available on this host: {error}"
        ))
    })?;
    let mut methods = provider
        .offers()
        .map_err(|error| {
            SignInError::Provider(format!("the account provider {id:?}: {}", error.message()))
        })?
        .logins;
    methods.retain(|method| method.produces == provided.kind_id());
    let method = choose(
        &methods,
        request.method,
        &format!("provider {id:?} for kind {:?}", provided.kind_id()),
    )?;
    check_inputs(method, request.inputs)?;
    let mut asked = provided.chosen_settings().clone();
    for (key, value) in request.inputs.iter() {
        asked.insert(key, value.clone());
    }
    if let Some(address) = asked.get_str("base_url") {
        judge_address(plugins, address, request.allow_plain_http)?;
    }
    let login = login_request(
        &method.id,
        &home.to_string_lossy(),
        &asked,
        provided.chosen_settings(),
        request.timeout,
    );
    // A script was refused above, and a native provider is lent no host: the one this slot takes looks nothing up.
    let host =
        ai6_api::account::NoAccountHost::object(ai6_api::account::AccountHostContext::default());
    let outcome = provider
        .login(
            login,
            LocalSpawner::new().files(home).into_object(),
            prompter,
            host,
        )
        .map_err(|error| refusal(&error))?;
    made_kind(&outcome, provided.kind_id())?;
    let kept = ChosenSettings::from_value(&outcome.settings).unwrap_or_default();
    let address = kept.get_str("base_url");
    // The person may have typed the address in a form, which nothing has judged yet.
    if let Some(address) = address {
        judge_address(plugins, address, request.allow_plain_http)?;
    }
    let credentials = outcome
        .credentials
        .expose()
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()));
    // What was made is sealed with the address the provider kept: it is the only one the credentials are ever sent to.
    let made = SignedIn::new(credentials, outcome.expires_at.clone()).kept(kept.iter().filter_map(
        |(key, value)| Some((key.to_owned(), <&str>::try_from(value).ok()?.to_owned())),
    ));
    let named = provided.base_url().or_else(|| asked.get_str("base_url"));
    let sealed_whole = account.signs_in();
    let elsewhere = match named {
        Some(named) => !made.made_for(Some(named)),
        // A key of a service with one address of its own names none; a sign-in goes to the address it was made at.
        None => sealed_whole && !made.made_for(address),
    };
    if elsewhere {
        return Err(SignInError::Refused(
            "the sign-in was made at another address than the account's `base_url`, so it is not sealed".to_owned(),
        ));
    }
    Ok(Signed {
        made: if sealed_whole {
            Made::SignIn(made)
        } else {
            Made::Keys(made)
        },
        settings: kept,
    })
}

/// A person at a terminal: what the provider says and the page it asks them to open go to `out`, and the answers to its
/// forms are read a line each from `input`. A secret field is read with the terminal's echo off where `hide` can.
pub struct Terminal<I, O> {
    io: Mutex<(I, O)>,
    hide: fn() -> Hidden,
}

/// Echo off for as long as it lives.
pub struct Hidden(Option<Box<dyn FnOnce() + Send>>);

impl Drop for Hidden {
    fn drop(&mut self) {
        if let Some(restore) = self.0.take() {
            restore();
        }
    }
}

impl Hidden {
    /// Nothing is hidden: the terminal echoes, or the input is not a terminal.
    pub fn shown() -> Self {
        Self(None)
    }

    /// A guard that runs `restore` when it drops: the echo is off until then.
    #[cfg(any(windows, test))]
    fn restoring(restore: Box<dyn FnOnce() + Send>) -> Self {
        Self(Some(restore))
    }

    /// Whether the echo is off.
    pub fn is_hidden(&self) -> bool {
        self.0.is_some()
    }
}

/// Turns the terminal's echo off for standard input, when it is a terminal and this platform can.
#[cfg(unix)]
pub fn hide_echo() -> Hidden {
    use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};
    let stdin = std::io::stdin();
    let Ok(saved) = tcgetattr(&stdin) else {
        return Hidden::shown();
    };
    let mut quiet = saved.clone();
    quiet.local_modes.remove(LocalModes::ECHO);
    if tcsetattr(&stdin, OptionalActions::Now, &quiet).is_err() {
        return Hidden::shown();
    }
    Hidden(Some(Box::new(move || {
        let _ = tcsetattr(std::io::stdin(), OptionalActions::Now, &saved);
    })))
}

/// Turns the console's echo off for standard input, when it is a console.
#[cfg(windows)]
pub fn hide_echo() -> Hidden {
    windows::hide_echo()
}

#[cfg(windows)]
mod windows;

/// This platform's terminal is left as it is: pipe a secret on standard input to keep it off the screen.
#[cfg(not(any(unix, windows)))]
pub fn hide_echo() -> Hidden {
    Hidden::shown()
}

impl<I: BufRead + Send, O: Write + Send> Terminal<I, O> {
    /// A person reading `out` and typing into `input`, whose secrets are hidden by `hide`.
    pub fn new(input: I, out: O, hide: fn() -> Hidden) -> Self {
        Self {
            io: Mutex::new((input, out)),
            hide,
        }
    }

    fn io(&self) -> MutexGuard<'_, (I, O)> {
        self.io.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn io_error(error: &std::io::Error) -> ProviderError {
    ProviderError::new(
        Status::GUATIAO_ERR_INTERNAL,
        &format!("the terminal failed: {}", error.kind()),
    )
}

/// The person closed the input before answering, which is a cancellation.
fn gone() -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_GONE, "login cancelled")
}

impl<I: BufRead + Send + 'static, O: Write + Send + 'static> LoginPrompter for Terminal<I, O> {
    fn say(&self, text: &str) -> Result<(), ProviderError> {
        writeln!(self.io().1, "{text}").map_err(|error| io_error(&error))
    }

    fn open_url(&self, open: OpenUrl) -> Result<(), ProviderError> {
        let mut io = self.io();
        writeln!(
            io.1,
            "Open this page in a browser on this computer:\n  {}",
            open.url
        )
        .map_err(|error| io_error(&error))?;
        if let Some(code) = &open.user_code {
            writeln!(io.1, "and confirm the code {code}").map_err(|error| io_error(&error))?;
        }
        if let Some(ms) = open.expires_ms {
            writeln!(io.1, "(it is good for {} seconds)", ms / 1000)
                .map_err(|error| io_error(&error))?;
        }
        Ok(())
    }

    fn ask(&self, form: LoginForm) -> Result<LoginAnswer, ProviderError> {
        let mut io = self.io();
        let bad = |why: &str| ProviderError::new(Status::GUATIAO_ERR_BAD_VALUE, why);
        let schema = in_place(&form.schema);
        let schema = SchemaRef::new(&schema).ok_or_else(|| bad("the form has no schema"))?;
        writeln!(io.1, "{}", form.title).map_err(|error| io_error(&error))?;
        let mut values = ChosenSettings::new();
        let mut secrets = Credentials::new();
        for field in schema.fields() {
            let label = if field.title().is_empty() {
                field.key()
            } else {
                field.title()
            };
            let shut = is_secret(&field);
            let hidden = shut.then(self.hide);
            let note = match (shut, hidden.as_ref().is_some_and(Hidden::is_hidden)) {
                (false, _) => "",
                (true, true) => " (hidden)",
                (true, false) => " (not hidden)",
            };
            write!(io.1, "{label}{note}: ")
                .and_then(|()| io.1.flush())
                .map_err(|error| io_error(&error))?;
            let mut line = String::new();
            let read = io.0.read_line(&mut line).map_err(|error| io_error(&error));
            drop(hidden);
            if shut {
                writeln!(io.1).map_err(|error| io_error(&error))?;
            }
            if read? == 0 {
                return Err(gone());
            }
            let answer = line.trim_end_matches(['\r', '\n']);
            // The provider reads a credential where its schema marks one, so an answer nothing describes is a value.
            if shut && !leads_nowhere(&field) {
                secrets.insert(field.key(), answer);
            } else {
                values.insert(field.key(), answer);
            }
            zeroize::Zeroize::zeroize(&mut line);
        }
        Ok(LoginAnswer::new(values.value().clone(), secrets))
    }

    fn cancelled(&self) -> Result<bool, ProviderError> {
        Ok(false)
    }
}

impl<I: BufRead + Send + 'static, O: Write + Send + 'static> Terminal<I, O> {
    /// This prompter as the object a provider is handed.
    pub fn into_prompter(self) -> Object<dyn LoginPrompter> {
        self.into_object()
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::Arc;

    use serde_json::json;

    use super::*;

    #[derive(Clone, Default)]
    struct Screen(Arc<Mutex<Vec<u8>>>);

    impl Write for Screen {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// What a form asks by a reference that leads nowhere is typed unseen, and is answered as the value it was.
    #[test]
    fn an_answer_nothing_describes_is_hidden_and_stays_a_value() {
        let screen = Screen::default();
        let prompter = Terminal::new(
            Cursor::new(b"ada\nplanted-pin\nplanted-lost\n".to_vec()),
            screen.clone(),
            || Hidden::restoring(Box::new(|| ())),
        );
        let schema = guatiao_serde::from_serde(json!({"type": "object", "properties": {
            "user": {"type": "string"},
            "pin": {"type": "string", "x-sensitive": true},
            "lost": {"$ref": "#/$defs/Nowhere"}}}))
        .unwrap();
        let form = LoginForm::new("Sign in", schema);
        let answer = prompter.ask(form).unwrap();
        let values = ChosenSettings::from_value(&answer.values).unwrap();
        assert_eq!(values.get_str("user"), Some("ada"));
        assert_eq!(values.get_str("lost"), Some("planted-lost"));
        assert!(!values.contains_key("pin"));
        assert_eq!(answer.secrets.expose().keys().collect::<Vec<_>>(), ["pin"]);
        let said = String::from_utf8(screen.0.lock().unwrap().clone()).unwrap();
        assert!(
            said.contains("user: ") && said.contains("lost (hidden): "),
            "{said}"
        );
    }

    #[test]
    fn a_provider_is_given_what_the_record_says_apart_from_what_was_typed() {
        let mut settings = ChosenSettings::new();
        settings.insert("base_url", "https://mine.invalid");
        settings.insert("organization", "acme");
        let mut asked = settings.clone();
        asked.insert("base_url", "https://typed.invalid");
        let request = login_request("m", "/state", &asked, &settings, Duration::from_secs(5));
        let text = |of: &guatiao::Value, key: &str| {
            ChosenSettings::from_value(of)
                .unwrap()
                .get_str(key)
                .map(str::to_owned)
        };
        let typed = Some("https://typed.invalid".to_owned());
        assert_eq!(text(&request.inputs, "base_url"), typed);
        let own = Some("https://mine.invalid".to_owned());
        assert_eq!(text(&request.settings, "base_url"), own);
        assert_eq!(
            text(&request.settings, "organization"),
            Some("acme".to_owned())
        );
        assert_eq!(request.timeout_ms, 5_000);
    }
}
