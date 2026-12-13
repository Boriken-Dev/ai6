//! Signing a person in through an account provider, for an account whose credentials are `credentials = "sign-in"`.
//!
//! The provider runs its own sign-in (LiteLLM's SSO with a browser page and a loopback redirect, an Open WebUI email and
//! password or LDAP user) and relays each step through a [`LoginPrompter`]: a line to say, a page to open, a form to
//! fill. [`Terminal`] is the prompter of a person at a terminal; a form's secret fields are read with the terminal's
//! echo off where it can, and travel in the answer's `secrets`, never in its values. What the sign-in answers is the
//! [`SignedIn`] the Registry seals (`directorates::q::login_admin::add_sign_in`); no message here holds a credential.

use std::fmt;
use std::io::{BufRead, Write};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use coqui_acp_api::guatiao::Status;
use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::{
    Credentials, LoginAnswer, LoginForm, LoginPrompter, LoginRequest, OpenUrl, ProcessSpawner as _,
};
use coqui_acp_harness::LocalSpawner;
use guatiao::schema::SchemaRef;

use crate::directorates::q::Account;
use crate::directorates::q::sign_in::SignedIn;
use crate::provider_settings::ChosenSettings;
use crate::station::plugins::Plugins;

/// Why a sign-in did not produce credentials. Never holds one.
#[non_exhaustive]
#[derive(Debug)]
pub enum SignInError {
    /// The account does not take its credentials from a provider's sign-in.
    NotSignIn,
    /// The account provider is not loaded here, or does not offer the kind.
    Provider(String),
    /// The method is none the provider offers for the kind; the text names the ones it does.
    Method(String),
    /// The provider's own refusal, which holds no credential.
    Refused(String),
}

impl fmt::Display for SignInError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSignIn => f.write_str(
                "the account does not take its credentials from a sign-in: set `credentials = \"sign-in\"` on it",
            ),
            Self::Provider(why) | Self::Method(why) | Self::Refused(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for SignInError {}

/// A sign-in to run.
#[derive(Clone, Copy)]
pub struct SignIn<'a> {
    /// The account providers this Station has loaded.
    pub plugins: &'a Plugins,
    /// The account, as its pool declares it.
    pub account: &'a Account,
    /// The sign-in method, or `None` for the first the provider offers for the account's kind.
    pub method: Option<&'a str>,
    /// What the method asks first (its `inputs`), by name. The account's settings fill the ones it names; these replace
    /// or add to them.
    pub inputs: &'a [(String, String)],
    /// The longest the whole sign-in may take.
    pub timeout: Duration,
}

/// What a sign-in made: the credentials to seal, and the settings the provider keeps for the account.
#[derive(Debug)]
pub struct Signed {
    /// The credentials, to seal.
    pub credentials: SignedIn,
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

/// Runs the account's provider's sign-in, relaying its steps through `prompter`.
///
/// # Errors
///
/// [`SignInError`]: the account does not sign in, its provider or method is not available, or the provider refused
/// (the person cancelled, the time ran out, the server said no).
pub fn sign_in(
    request: SignIn<'_>,
    prompter: Object<dyn LoginPrompter>,
) -> Result<Signed, SignInError> {
    let SignIn {
        plugins,
        account,
        method,
        inputs,
        timeout,
    } = request;
    let provided = account
        .provided()
        .filter(|_| account.signs_in())
        .ok_or(SignInError::NotSignIn)?;
    let provider = plugins
        .account_provider(provided.provider_id(), None)
        .map_err(|error| {
            SignInError::Provider(format!(
                "the account provider {:?} is not available on this host: {error}",
                provided.provider_id()
            ))
        })?;
    let offer = provider.offers().map_err(|error| {
        SignInError::Provider(format!(
            "the account provider {:?}: {}",
            provided.provider_id(),
            error.message()
        ))
    })?;
    let methods: Vec<&str> = offer
        .logins
        .iter()
        .filter(|login| login.produces == provided.kind_id())
        .map(|login| login.id.as_str())
        .collect();
    let chosen = match method {
        Some(named) if methods.contains(&named) => named,
        Some(named) => {
            return Err(SignInError::Method(format!(
                "provider {:?} offers no sign-in method {named:?} for kind {:?} (it offers {})",
                provided.provider_id(),
                provided.kind_id(),
                methods.join(", ")
            )));
        }
        None => methods.first().copied().ok_or_else(|| {
            SignInError::Method(format!(
                "provider {:?} offers no sign-in for kind {:?}: give the account's credentials as secrets",
                provided.provider_id(),
                provided.kind_id()
            ))
        })?,
    };
    let mut asked = provided.chosen_settings().clone();
    for (key, value) in inputs {
        asked.insert(key, value.as_str());
    }
    let state = tempfile::tempdir().map_err(|error| {
        SignInError::Refused(format!(
            "a folder for the sign-in could not be made: {}",
            error.kind()
        ))
    })?;
    let limit = u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX);
    let login = LoginRequest::new(chosen, state.path().to_string_lossy())
        .inputs(asked.value().clone())
        .timeout_ms(limit);
    let outcome = provider
        .login(
            login,
            LocalSpawner::new().files(state.path()).into_object(),
            prompter,
        )
        .map_err(|error| {
            let message = error.message();
            SignInError::Refused(if message.is_empty() {
                format!("the sign-in ended: {:?}", error.status)
            } else {
                message.to_owned()
            })
        })?;
    if outcome.kind != provided.kind_id() {
        return Err(SignInError::Refused(format!(
            "the sign-in made an account of kind {:?}, not {:?}",
            outcome.kind,
            provided.kind_id()
        )));
    }
    let credentials = outcome
        .credentials
        .expose()
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()));
    Ok(Signed {
        credentials: SignedIn::new(credentials, outcome.expires_at),
        settings: ChosenSettings::from_value(&outcome.settings).unwrap_or_default(),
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

/// This platform's terminal is left as it is: pipe a secret on standard input to keep it off the screen.
#[cfg(not(unix))]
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
        let schema = SchemaRef::new(&form.schema).ok_or_else(|| bad("the form has no schema"))?;
        writeln!(io.1, "{}", form.title).map_err(|error| io_error(&error))?;
        let mut values = ChosenSettings::new();
        let mut secrets = Credentials::new();
        for field in schema.fields() {
            let label = if field.title().is_empty() {
                field.key()
            } else {
                field.title()
            };
            let secret = field.is_sensitive();
            let hidden = secret.then(self.hide);
            let note = match (secret, hidden.as_ref().is_some_and(Hidden::is_hidden)) {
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
            if secret {
                writeln!(io.1).map_err(|error| io_error(&error))?;
            }
            if read? == 0 {
                return Err(gone());
            }
            let answer = line.trim_end_matches(['\r', '\n']);
            if secret {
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
