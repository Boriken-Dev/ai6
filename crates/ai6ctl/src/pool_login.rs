//! `ai6ctl pools login`: adds an account to a pool, or signs one in again, by the steps Outer
//! Office's **Add account** goes through: the services of `GET /v1/user/sign-in/services`, the
//! sign-in over `/v1/socket/sign-in`.
//!
//! The sign-in runs on a Station, which sends how it stands, whole, at every change. A secret is
//! read without echo, sent once and printed nowhere.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::io::{IsTerminal as _, Write as _};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use ai6::directorates::m::provider_secrets::{in_place, is_secret, leads_nowhere};
use ai6::guatiao::schema::read::{Kind, SchemaRef};
use ai6::guatiao::{Map, Secret, Value};
use ai6::wire::link::{decode, encode};
use ai6::wire::sign_in::{
    OFFERS_PATH, SOCKET_PATH, SignInAsk, SignInHello, SignInKeeps, SignInMethod, SignInOffers,
    SignInPage, SignInService, SignInStage, SignInStart, SignInState, SignInTold,
    SignInUnavailable, SignInWord,
};
use futures_util::{SinkExt as _, StreamExt as _};
use reqwest::{Client, StatusCode, Url};
use serde_json::json;
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::Message;

use crate::attach::{Socket, connect};
use crate::{plain, pool_records};

/// How long a cancelled sign-in is waited on.
const CANCEL_WAIT: Duration = Duration::from_secs(30);

#[derive(Debug, clap::Args)]
pub(crate) struct Login {
    /// The service, by its name or ID. Without it, lists the services there are and why one
    /// cannot be used now.
    service: Option<String>,
    /// The way to sign in, by its ID or name, where the service has several (default: the first
    /// that can be used).
    #[arg(long, requires = "service")]
    method: Option<String>,
    /// The pool: one there is, or the ID of a new one (default: the service's own).
    #[arg(long, requires = "service")]
    pool: Option<String>,
    /// The account's name in its pool (default: made from the service).
    #[arg(long, requires = "service")]
    account: Option<String>,
    /// A Station that may hold the login; repeat for several (default: every certified Station,
    /// later ones too). A key is a secret and cannot be kept to named Stations.
    #[arg(
        long,
        value_name = "STATION",
        requires = "service",
        conflicts_with = "again"
    )]
    station: Vec<String>,
    /// Lets a new pool that names Operations also serve M and the Stations' own charges.
    #[arg(long, requires = "service", conflicts_with = "again")]
    outside_operations: bool,
    /// How many Runs may use the account at once (default: no limit of its own).
    #[arg(
        long,
        requires = "service",
        conflicts_with = "again",
        value_parser = clap::value_parser!(u64).range(1..)
    )]
    runs: Option<u64>,
    /// Signs in again to an account that needs it: its login is replaced, nothing else changes.
    #[arg(long, requires = "service")]
    again: bool,
    /// Answers something the sign-in asks, as NAME=VALUE; never a secret. Repeat for several.
    #[arg(long = "input", value_name = "NAME=VALUE", requires = "service")]
    inputs: Vec<String>,
    /// Takes each secret the sign-in asks for from a line of standard input.
    #[arg(long, requires = "service")]
    secret_stdin: bool,
    /// Also opens the page in this machine's browser.
    #[arg(long, requires = "service")]
    open: bool,
    /// Prints each step as a line of JSON, and asks nothing.
    #[arg(long)]
    json: bool,
}

/// The gateway, as a sign-in reaches it.
pub(crate) struct Gateway<'a> {
    pub(crate) client: &'a Client,
    pub(crate) server: &'a Url,
    pub(crate) tls: Arc<rustls::ClientConfig>,
    pub(crate) token: &'a str,
    /// How long each step of opening the WebSocket may take; `None` for no limit.
    pub(crate) connect_wait: Option<Duration>,
}

/// How the command ended, when it did not fail.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    Done,
    /// The person stopped it.
    Interrupted,
}

/// Where the lines go: words for a person, or one JSON value each for a program.
#[derive(Clone, Copy)]
struct Screen {
    json: bool,
}

impl Screen {
    fn step(self, words: &str, value: &serde_json::Value) {
        if self.json {
            println!("{value}");
        } else {
            println!("{words}");
        }
    }
}

/// What a field takes.
#[derive(Clone)]
enum Takes {
    Text,
    Bool,
    Int,
    Float,
    /// The values, each with its name for people.
    Choice(Vec<(String, String)>),
}

/// One thing a method or a form asks.
#[derive(Clone)]
struct Field {
    name: String,
    title: String,
    /// Never shown while it is typed, and never taken from the command line.
    hidden: bool,
    /// Travels with the answer's secrets.
    secret: bool,
    required: bool,
    takes: Takes,
}

/// The fields of `schema`.
fn fields(schema: &Value) -> Vec<Field> {
    let schema = in_place(schema);
    let Some(read) = SchemaRef::new(&schema) else {
        return Vec::new();
    };
    read.fields()
        .map(|field| {
            let hidden = is_secret(&field);
            let takes = match field.kind() {
                Kind::Bool => Takes::Bool,
                Kind::Int { .. } => Takes::Int,
                Kind::Float { .. } => Takes::Float,
                kind @ Kind::Enum(_) => Takes::Choice(
                    kind.choices()
                        .map(|choice| (choice.value().to_owned(), choice.label().to_owned()))
                        .collect(),
                ),
                _ => Takes::Text,
            };
            let title = if field.title().is_empty() {
                field.key()
            } else {
                field.title()
            };
            Field {
                name: field.key().to_owned(),
                title: title.to_owned(),
                hidden,
                secret: hidden && !leads_nowhere(&field),
                required: field.is_required(),
                takes,
            }
        })
        .collect()
}

impl Field {
    /// The value `text` is, as the field takes it; the error holds no part of `text`.
    fn value(&self, text: &str) -> Result<Value, String> {
        match &self.takes {
            Takes::Text => Ok(Value::from(text)),
            Takes::Bool => match text.trim().to_ascii_lowercase().as_str() {
                "y" | "yes" | "true" | "1" => Ok(Value::from(true)),
                "n" | "no" | "false" | "0" => Ok(Value::from(false)),
                _ => Err("answer yes or no".to_owned()),
            },
            Takes::Int => text
                .trim()
                .parse::<i64>()
                .map(Value::from)
                .map_err(|_| "a whole number is needed".to_owned()),
            Takes::Float => text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|number| number.is_finite())
                .and_then(|number| Value::try_from(number).ok())
                .ok_or_else(|| "a number is needed".to_owned()),
            Takes::Choice(choices) => choices
                .iter()
                .find(|(value, label)| value == text || label.eq_ignore_ascii_case(text))
                .map(|(value, _)| Value::from(value.as_str()))
                .ok_or_else(|| {
                    let values: Vec<String> =
                        choices.iter().map(|(value, _)| plain(value)).collect();
                    format!("one of {} is needed", values.join(", "))
                }),
        }
    }

    fn prompt(&self) -> String {
        let choices = match &self.takes {
            Takes::Bool => " [yes/no]".to_owned(),
            Takes::Choice(choices) => {
                let values: Vec<String> = choices.iter().map(|(value, _)| plain(value)).collect();
                format!(" [{}]", values.join("/"))
            }
            _ => String::new(),
        };
        let note = match (self.hidden, self.required) {
            (true, true) => " (not shown)",
            (true, false) => " (not shown; Enter to skip)",
            (false, true) => "",
            (false, false) => " (Enter to skip)",
        };
        format!("{}{choices}{note}: ", plain(&self.title))
    }

    fn told(&self) -> serde_json::Value {
        let (takes, choices) = match &self.takes {
            Takes::Text => ("text", None),
            Takes::Bool => ("bool", None),
            Takes::Int => ("int", None),
            Takes::Float => ("float", None),
            Takes::Choice(choices) => (
                "choice",
                Some(choices.iter().map(|(value, _)| value).collect::<Vec<_>>()),
            ),
        };
        json!({
            "name": self.name,
            "title": self.title,
            "secret": self.hidden,
            "required": self.required,
            "takes": takes,
            "choices": choices,
        })
    }
}

/// Where the answers to what is asked come from.
#[derive(Clone)]
struct Sources {
    inputs: BTreeMap<String, String>,
    /// Standard input is a terminal.
    terminal: bool,
    /// The person is there to be asked: a terminal, and words for a person.
    ask: bool,
    secret_stdin: bool,
}

/// Why something asked has no answer.
enum Unanswered {
    Interrupted,
    Why(String),
}

/// What was answered.
#[derive(Default)]
struct Answers {
    values: Map,
    secrets: Vec<(String, String)>,
}

/// One line of standard input, read on a thread of its own so that Ctrl+C and the gateway are
/// still heard meanwhile; `None` at its end. A terminal shows `prompt`, and no `hidden` value.
fn read_line(
    prompt: String,
    hidden: bool,
    terminal: bool,
) -> oneshot::Receiver<std::io::Result<Option<String>>> {
    let (tell, told) = oneshot::channel();
    std::thread::spawn(move || {
        let read = if terminal && hidden {
            rpassword::prompt_password(prompt).map(Some)
        } else {
            if terminal {
                eprint!("{prompt}");
                let _ = std::io::stderr().flush();
            }
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).map(|read| {
                line.truncate(line.trim_end_matches(['\r', '\n']).len());
                (read > 0).then_some(line)
            })
        };
        let _ = tell.send(read);
    });
    told
}

/// Answers `asked` from `--input`, standard input and the person. Without anybody to ask, it
/// names what is missing before it reads anything.
async fn gather(asked: Vec<Field>, from: Sources) -> Result<Answers, Unanswered> {
    let given = |field: &Field| from.inputs.get(&field.name);
    if let Some(field) = asked
        .iter()
        .find(|field| field.secret && given(field).is_some())
    {
        return Err(Unanswered::Why(format!(
            "{} is a secret: it is typed when asked, or read with --secret-stdin, and never given with --input",
            plain(&field.name)
        )));
    }
    if !from.ask {
        let missing: Vec<&Field> = asked
            .iter()
            .filter(|field| {
                field.required && given(field).is_none() && !(field.hidden && from.secret_stdin)
            })
            .collect();
        if !missing.is_empty() {
            let named: Vec<String> = missing
                .iter()
                .map(|field| {
                    let how = if field.hidden {
                        "--secret-stdin".to_owned()
                    } else {
                        format!("--input {}=VALUE", plain(&field.name))
                    };
                    format!("{} ({how})", plain(&field.title))
                })
                .collect();
            return Err(Unanswered::Why(format!(
                "there is no terminal to ask at, and the sign-in asks for {}",
                named.join(", ")
            )));
        }
    }
    let mut answers = Answers::default();
    for field in &asked {
        let title = plain(&field.title);
        let value = if let Some(text) = given(field) {
            let value = field
                .value(text)
                .map_err(|why| Unanswered::Why(format!("--input {}: {why}", field.name)))?;
            Some((text.clone(), value))
        } else if from.ask || (field.hidden && from.secret_stdin) {
            loop {
                let read = read_line(field.prompt(), field.hidden, from.terminal)
                    .await
                    .map_err(|_| Unanswered::Why("could not read the answer".to_owned()))?;
                let text = match read {
                    Ok(Some(text)) => text,
                    Err(error)
                        if !matches!(
                            error.kind(),
                            std::io::ErrorKind::Interrupted | std::io::ErrorKind::UnexpectedEof
                        ) =>
                    {
                        return Err(Unanswered::Why(format!(
                            "could not read the answer: {}",
                            error.kind()
                        )));
                    }
                    _ if from.ask => return Err(Unanswered::Interrupted),
                    _ => {
                        return Err(Unanswered::Why(format!(
                            "standard input ended before {title} was given"
                        )));
                    }
                };
                if text.is_empty() {
                    if !field.required {
                        break None;
                    }
                    if !from.ask {
                        return Err(Unanswered::Why(format!(
                            "standard input gave an empty line for {title}"
                        )));
                    }
                    eprintln!("{title} is needed");
                    continue;
                }
                match field.value(&text) {
                    Ok(value) => break Some((text, value)),
                    Err(why) if from.ask => eprintln!("{why}"),
                    Err(why) => return Err(Unanswered::Why(format!("{title}: {why}"))),
                }
            }
        } else {
            None
        };
        let Some((text, value)) = value else {
            continue;
        };
        if field.secret {
            answers.secrets.push((field.name.clone(), text));
        } else {
            answers.values.set(field.name.as_str(), value);
        }
    }
    Ok(answers)
}

/// The terminal as it was, put back when this drops: a sign-in may end while a hidden prompt is
/// still open.
#[cfg(unix)]
struct TerminalAsItWas(Option<rustix::termios::Termios>);

#[cfg(unix)]
impl TerminalAsItWas {
    fn now() -> Self {
        Self(rustix::termios::tcgetattr(std::io::stdin()).ok())
    }
}

#[cfg(unix)]
impl Drop for TerminalAsItWas {
    fn drop(&mut self) {
        if let Some(saved) = &self.0 {
            let _ = rustix::termios::tcsetattr(
                std::io::stdin(),
                rustix::termios::OptionalActions::Now,
                saved,
            );
        }
    }
}

/// Elsewhere the console is left to the shell.
#[cfg(not(unix))]
struct TerminalAsItWas;

#[cfg(not(unix))]
impl TerminalAsItWas {
    fn now() -> Self {
        Self
    }
}

async fn ctrl_c() {
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// Runs `command`; `operations` is what `--operation` named.
pub(crate) async fn run(
    gateway: Gateway<'_>,
    command: Login,
    operations: Vec<String>,
) -> Result<Ended, String> {
    let screen = Screen { json: command.json };
    let _terminal = TerminalAsItWas::now();
    let mut interrupt = std::pin::pin!(ctrl_c());
    let unstarted = || {
        screen.step(
            "cancelled: no sign-in was started",
            &json!({"step": "cancelled", "station": null}),
        );
        Ok(Ended::Interrupted)
    };
    // Ctrl+C is asked first, so that it is listened for from here on.
    let offers = tokio::select! {
        biased;
        () = &mut interrupt => return unstarted(),
        offers = offers(&gateway) => offers?,
    };
    let Some(wanted) = &command.service else {
        list(screen, &offers);
        return Ok(Ended::Done);
    };
    let service = service_named(&offers, wanted)?;
    let method = method_of(&offers, service, command.method.as_deref(), command.again)?;

    let (pool, account) = if command.again {
        if !operations.is_empty() {
            return Err(
                "--operation does not go with --again: signing in again changes only the login"
                    .to_owned(),
            );
        }
        let (pool, account) = signed_in_again(
            &offers,
            service,
            command.pool.as_deref(),
            command.account.as_deref(),
        )?;
        (Some(pool), Some(account))
    } else {
        (command.pool.clone(), command.account.clone())
    };

    let mut inputs = BTreeMap::new();
    for given in &command.inputs {
        let (name, value) = given
            .split_once('=')
            .filter(|(name, _)| !name.is_empty())
            .ok_or("--input takes NAME=VALUE")?;
        inputs.insert(name.to_owned(), value.to_owned());
    }
    let terminal = std::io::stdin().is_terminal();
    let sources = Sources {
        inputs,
        terminal,
        ask: terminal && !command.json,
        secret_stdin: command.secret_stdin,
    };
    // A secret is asked by a form of the running sign-in only.
    let before: Vec<Field> = fields(&method.inputs)
        .into_iter()
        .filter(|field| !field.hidden)
        .collect();
    let answered = tokio::select! {
        biased;
        () = &mut interrupt => return unstarted(),
        answered = gather(before, sources.clone()) => answered,
    };
    let answered = match answered {
        Ok(answered) => answered,
        Err(Unanswered::Interrupted) => return unstarted(),
        Err(Unanswered::Why(why)) => return Err(why),
    };

    let mut start = SignInStart::new(&service.id, &method.id);
    start.inputs = Value::from(answered.values);
    start.pool = pool;
    start.account = account;
    start.operations = operations;
    start.outside_operations = command.outside_operations;
    start.station = method
        .stations
        .iter()
        .find(|station| command.station.contains(station))
        .cloned();
    start.stations = command.station.clone();
    start.runs = command.runs;
    start.again = command.again;

    let mut socket = tokio::select! {
        biased;
        () = &mut interrupt => return unstarted(),
        socket = connect(gateway.server, gateway.tls.clone(), SOCKET_PATH, gateway.connect_wait) => socket?,
    };
    let hello = SignInHello {
        token: gateway.token.to_owned(),
        ask: SignInAsk::Start(start),
    };
    send(&mut socket, encode(&hello).ok()).await?;

    let mut shown = Shown::default();
    let mut asking: Asking = Box::pin(std::future::pending());
    let done = Done {
        gateway: &gateway,
        offers: &offers,
        keeps: method.keeps,
        stations: &command.station,
        again: command.again,
    };
    loop {
        tokio::select! {
            () = &mut interrupt => {
                cancel(screen, &mut socket, &done).await?;
                return Ok(Ended::Interrupted);
            }
            told = next(&mut socket) => {
                let state = match told {
                    Ok(Some(SignInTold::State(state))) => state,
                    Ok(Some(SignInTold::Refused { code, message })) => {
                        return Err(refused(screen, &code, &message));
                    }
                    Ok(None) | Err(_) => return Err(dropped(&shown)),
                };
                if shown.first() {
                    screen.step(
                        &format!(
                            "signing in to {} ({}) at Station {}: account {} of pool {}; Ctrl+C cancels",
                            plain(&service.title),
                            plain(&method.title),
                            plain(&state.station),
                            plain(&state.account),
                            plain(&state.pool),
                        ),
                        &json!({
                            "step": "started",
                            "id": state.id,
                            "station": state.station,
                            "service": state.service,
                            "method": state.method,
                            "pool": state.pool,
                            "account": state.account,
                            "ends": state.ends,
                        }),
                    );
                }
                shown.said(screen, &state);
                shown.page(screen, &state, command.open);
                let form = state.form.as_ref().map(|form| form.number);
                if form != shown.form {
                    shown.form = form;
                    asking = match &state.form {
                        Some(form) => {
                            let asked = fields(&form.schema);
                            screen.step(
                                &plain(&form.title),
                                &json!({
                                    "step": "ask",
                                    "form": form.number,
                                    "title": form.title,
                                    "fields": asked.iter().map(Field::told).collect::<Vec<_>>(),
                                }),
                            );
                            answer(form.number, asked, sources.clone())
                        }
                        None => Box::pin(std::future::pending()),
                    };
                }
                let ended = state.ended();
                shown.state = Some(state);
                if ended && let Some(state) = &shown.state {
                    return done.end(screen, state).await.map(|()| Ended::Done);
                }
            }
            (form, answered) = &mut asking => {
                asking = Box::pin(std::future::pending());
                match answered {
                    Ok(answered) => {
                        let word = SignInWord::Answer {
                            form,
                            values: Value::from(answered.values),
                            secrets: Secret::new(answered.secrets.into_iter().collect()),
                        };
                        send(&mut socket, encode(&word).ok()).await?;
                    }
                    Err(Unanswered::Interrupted) => {
                        cancel(screen, &mut socket, &done).await?;
                        return Ok(Ended::Interrupted);
                    }
                    Err(Unanswered::Why(why)) => {
                        if let Err(error) = cancel(screen, &mut socket, &done).await {
                            eprintln!("ai6ctl: {error}");
                        }
                        return Err(why);
                    }
                }
            }
        }
    }
}

/// The answer to the form of a number, once it is there.
type Asking = Pin<Box<dyn Future<Output = (u64, Result<Answers, Unanswered>)>>>;

fn answer(form: u64, asked: Vec<Field>, from: Sources) -> Asking {
    Box::pin(async move { (form, gather(asked, from).await) })
}

/// What of a sign-in has been shown.
#[derive(Default)]
struct Shown {
    started: bool,
    said: usize,
    page: Option<(String, Option<String>)>,
    form: Option<u64>,
    state: Option<SignInState>,
}

impl Shown {
    fn first(&mut self) -> bool {
        !std::mem::replace(&mut self.started, true)
    }

    fn said(&mut self, screen: Screen, state: &SignInState) {
        for text in state.said.iter().skip(self.said) {
            screen.step(&plain(text), &json!({"step": "said", "text": text}));
        }
        self.said = self.said.max(state.said.len());
    }

    fn page(&mut self, screen: Screen, state: &SignInState, open: bool) {
        let Some(SignInPage { url, code, ends }) = &state.page else {
            return;
        };
        if self.page.as_ref() == Some(&(url.clone(), code.clone())) {
            return;
        }
        let new_address = self.page.as_ref().is_none_or(|(shown, _)| shown != url);
        self.page = Some((url.clone(), code.clone()));
        let mut words = format!("open this page in a browser:\n{}", plain(url));
        if let Some(code) = code {
            words.push_str(&format!("\ncode to type there: {}", plain(code)));
        }
        if let Some(ends) = ends {
            words.push_str(&format!(
                "\nit works until {}",
                crate::times::when(crate::describe::now(), *ends)
            ));
        }
        screen.step(
            &words,
            &json!({"step": "page", "url": url, "code": code, "ends": ends}),
        );
        if open && new_address && !open_browser(url) {
            eprintln!("ai6ctl: no browser could be opened; open the page yourself");
        }
    }
}

/// Opens a web page in this machine's browser. Only a web address: what a Station sends opens no
/// file and no other program.
fn open_browser(address: &str) -> bool {
    let Some(address) = Url::parse(address)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
    else {
        return false;
    };
    let (program, before): (&str, &[&str]) = if cfg!(windows) {
        ("rundll32", &["url.dll,FileProtocolHandler"])
    } else if cfg!(target_os = "macos") {
        ("open", &[])
    } else {
        ("xdg-open", &[])
    };
    std::process::Command::new(program)
        .args(before)
        .arg(address.as_str())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

/// What the end of a sign-in is said with.
struct Done<'a> {
    gateway: &'a Gateway<'a>,
    offers: &'a SignInOffers,
    keeps: SignInKeeps,
    stations: &'a [String],
    again: bool,
}

impl Done<'_> {
    fn kept(&self) -> &'static str {
        if self.again {
            "the account's login is as it was"
        } else {
            "nothing was kept"
        }
    }

    /// Says how an ended sign-in went; an error unless it made or replaced the login.
    async fn end(&self, screen: Screen, state: &SignInState) -> Result<(), String> {
        let station = plain(&state.station);
        match &state.stage {
            SignInStage::Done => {
                self.said(screen, state).await;
                Ok(())
            }
            SignInStage::Cancelled => {
                screen.step(
                    &format!("cancelled at Station {station}; {}", self.kept()),
                    &json!({"step": "cancelled", "station": state.station}),
                );
                Err(format!("the sign-in was cancelled at Station {station}"))
            }
            SignInStage::Failed { reason } => {
                screen.step(
                    &format!("failed at Station {station}; {}", self.kept()),
                    &json!({"step": "failed", "station": state.station, "reason": reason}),
                );
                Err(format!("the sign-in failed: {}", plain(reason)))
            }
            SignInStage::Running => Ok(()),
        }
    }

    /// The one line of a success: which account of which pool, on which Stations.
    async fn said(&self, screen: Screen, state: &SignInState) {
        let held = if self.again {
            pool_records::find_account(
                self.gateway.client,
                self.gateway.server,
                self.gateway.token,
                &self.offers.operations,
                &state.pool,
                &state.account,
            )
            .await
            .map(|found| found.login_stations)
        } else if self.keeps == SignInKeeps::Secret {
            Some(None)
        } else {
            Some(Some(self.stations.to_vec()))
        };
        let (on, stations, every) = match held {
            // A key is a secret, which no list of Stations keeps in.
            Some(None) => (
                "on every Station that reads the pool's secrets".to_owned(),
                None,
                true,
            ),
            Some(Some(named)) if !named.is_empty() => {
                let shown: Vec<String> = named.iter().map(|station| plain(station)).collect();
                (
                    format!("on Station {}", shown.join(", ")),
                    Some(named),
                    false,
                )
            }
            Some(Some(_)) if !self.again => ("on every certified Station".to_owned(), None, true),
            _ => (
                "on the Stations that held it before".to_owned(),
                None,
                false,
            ),
        };
        let did = if self.again {
            "signed in again"
        } else {
            "added"
        };
        screen.step(
            &format!(
                "{did}: account {} of pool {}, {on}",
                plain(&state.account),
                plain(&state.pool)
            ),
            &json!({
                "step": "done",
                "pool": state.pool,
                "account": state.account,
                "again": self.again,
                "stations": stations,
                "every_station": every,
            }),
        );
    }
}

/// Ends the sign-in at its Station and says how that went.
async fn cancel(screen: Screen, socket: &mut Socket, done: &Done<'_>) -> Result<(), String> {
    let unanswered = || {
        "asked to cancel and had no answer; a sign-in nobody is connected to ends by itself"
            .to_owned()
    };
    send(socket, encode(&SignInWord::Cancel).ok())
        .await
        .map_err(|_| unanswered())?;
    let ended = async {
        loop {
            match next(socket).await {
                Ok(Some(SignInTold::State(state))) if state.ended() => return Ok(state),
                Ok(Some(SignInTold::State(_))) => {}
                Ok(Some(SignInTold::Refused { code, message })) => {
                    return Err(refused(screen, &code, &message));
                }
                Ok(None) | Err(_) => return Err(unanswered()),
            }
        }
    };
    // A second Ctrl+C stops the wait. It is listened for late, so that the first is not heard twice.
    let again = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        ctrl_c().await;
    };
    let state = tokio::select! {
        ended = tokio::time::timeout(CANCEL_WAIT, ended) => ended.map_err(|_| unanswered())??,
        () = again => return Err(unanswered()),
    };
    if state.stage == SignInStage::Cancelled {
        screen.step(
            &format!(
                "cancelled at Station {}; {}",
                plain(&state.station),
                done.kept()
            ),
            &json!({"step": "cancelled", "station": state.station}),
        );
        return Ok(());
    }
    // It ended before the word arrived: say what did happen.
    eprintln!(
        "ai6ctl: the sign-in at Station {} had ended before it could be cancelled",
        plain(&state.station)
    );
    done.end(screen, &state).await
}

fn refused(screen: Screen, code: &str, message: &str) -> String {
    if screen.json {
        println!(
            "{}",
            json!({"step": "refused", "code": code, "message": message})
        );
    }
    plain(message)
}

fn dropped(shown: &Shown) -> String {
    match &shown.state {
        Some(state) => format!(
            "the connection to Universal Exports ended; the sign-in goes on at Station {} until it ends or nobody has been connected to it for too long",
            plain(&state.station)
        ),
        None => "the connection to Universal Exports ended before it answered".to_owned(),
    }
}

async fn send(socket: &mut Socket, bytes: Option<Vec<u8>>) -> Result<(), String> {
    let bytes = bytes.ok_or("could not write the sign-in request")?;
    socket
        .send(Message::Binary(bytes.into()))
        .await
        .map_err(|_| "the connection to Universal Exports ended".to_owned())
}

/// The next thing the gateway tells; `None` when the socket closed.
async fn next(socket: &mut Socket) -> Result<Option<SignInTold>, String> {
    loop {
        match socket.next().await {
            None | Some(Ok(Message::Close(_))) => return Ok(None),
            Some(Ok(Message::Binary(bytes))) => {
                return decode(&bytes)
                    .map(Some)
                    .ok_or_else(|| "the gateway sent what this ai6ctl cannot read".to_owned());
            }
            Some(Ok(_)) => {}
            Some(Err(_)) => return Err("the connection failed".to_owned()),
        }
    }
}

/// What the person can sign in to, with the pools and Operations they may use it for.
pub(crate) async fn offers(gateway: &Gateway<'_>) -> Result<SignInOffers, String> {
    let url = gateway
        .server
        .join(OFFERS_PATH)
        .map_err(|_| "Universal Exports URL cannot contain path segments".to_owned())?;
    let response = gateway
        .client
        .get(url)
        .bearer_auth(gateway.token)
        .send()
        .await
        .map_err(|error| crate::contact_failure(&error))?;
    match response.status() {
        status if status.is_success() => {
            let bytes = response
                .bytes()
                .await
                .map_err(|error| crate::contact_failure(&error))?;
            decode(&bytes).ok_or_else(|| "Universal Exports sent an invalid list".to_owned())
        }
        StatusCode::FORBIDDEN => Err("Universal Exports returned HTTP 403 Forbidden \
             (pool.manage on some Operation is required)"
            .to_owned()),
        status => Err(format!("Universal Exports returned HTTP {status}")),
    }
}

/// One reason said once where every Station gives the same, else each with its Station.
fn reasons(all: &[&SignInUnavailable]) -> String {
    let distinct: BTreeSet<&str> = all.iter().map(|each| each.why.as_str()).collect();
    match distinct.len() {
        0 => "no Station can do this now".to_owned(),
        1 => distinct.into_iter().map(plain).collect(),
        _ => all
            .iter()
            .map(|each| format!("{}: {}", plain(&each.station), plain(&each.why)))
            .collect::<Vec<_>>()
            .join("; "),
    }
}

/// Why `method` cannot be used, by a Station's word or for want of the person's right.
fn why_not(
    offers: &SignInOffers,
    service: &SignInService,
    method: &SignInMethod,
    again: bool,
) -> Option<String> {
    if method.stations.is_empty() {
        let why: Vec<&SignInUnavailable> = service
            .unavailable
            .iter()
            .filter(|each| each.method.as_ref().is_none_or(|id| *id == method.id))
            .collect();
        return Some(reasons(&why));
    }
    // Signing in again, how the account is kept is its own record's to say.
    (!again && method.keeps == SignInKeeps::Secret && !offers.may_keep_secrets)
        .then(|| "a key is stored as a secret, and you may not store secrets".to_owned())
}

/// Why none of its methods can be used.
fn why_none(offers: &SignInOffers, service: &SignInService, again: bool) -> Option<String> {
    if service
        .methods
        .iter()
        .all(|method| method.stations.is_empty())
    {
        return Some(reasons(&service.unavailable.iter().collect::<Vec<_>>()));
    }
    let mut first = None;
    for method in &service.methods {
        let why = why_not(offers, service, method, again)?;
        first.get_or_insert(why);
    }
    first
}

fn title(service: &SignInService) -> &str {
    if service.title.is_empty() {
        &service.id
    } else {
        &service.title
    }
}

fn list(screen: Screen, offers: &SignInOffers) {
    if offers.services.is_empty() && !screen.json {
        println!("no Station you may use offers a sign-in");
    }
    for service in &offers.services {
        let unavailable = why_none(offers, service, false);
        let methods: Vec<(&SignInMethod, Option<String>)> = service
            .methods
            .iter()
            .map(|method| (method, why_not(offers, service, method, false)))
            .collect();
        let mut words = format!("{} ({})", plain(title(service)), plain(&service.id));
        if let Some(why) = &unavailable {
            words.push_str(&format!("\n    cannot be used: {why}"));
        }
        if methods.len() > 1 {
            for (method, why) in &methods {
                words.push_str(&format!(
                    "\n    --method {}: {}",
                    plain(&method.id),
                    plain(&method.title)
                ));
                if unavailable.is_none()
                    && let Some(why) = why
                {
                    words.push_str(&format!(" (cannot be used: {why})"));
                }
            }
        }
        screen.step(
            &words,
            &json!({
                "step": "service",
                "id": service.id,
                "title": title(service),
                "description": service.description,
                "unavailable": unavailable,
                "methods": methods
                    .iter()
                    .map(|(method, why)| json!({
                        "id": method.id,
                        "title": method.title,
                        "unavailable": why,
                    }))
                    .collect::<Vec<_>>(),
            }),
        );
    }
}

/// The service `wanted` names, by ID first and then by name.
fn service_named<'a>(offers: &'a SignInOffers, wanted: &str) -> Result<&'a SignInService, String> {
    offers
        .services
        .iter()
        .find(|service| service.id == wanted)
        .or_else(|| {
            offers
                .services
                .iter()
                .find(|service| service.title.eq_ignore_ascii_case(wanted))
        })
        .ok_or_else(|| {
            let there: Vec<String> = offers
                .services
                .iter()
                .map(|service| format!("{} ({})", plain(title(service)), plain(&service.id)))
                .collect();
            if there.is_empty() {
                "no Station you may use offers a sign-in".to_owned()
            } else {
                format!(
                    "there is no service {wanted:?}; there are: {}",
                    there.join(", ")
                )
            }
        })
}

/// The method to use: the one named, else the first that can be used.
fn method_of<'a>(
    offers: &SignInOffers,
    service: &'a SignInService,
    wanted: Option<&str>,
    again: bool,
) -> Result<&'a SignInMethod, String> {
    let name = plain(title(service));
    let Some(wanted) = wanted else {
        return service
            .methods
            .iter()
            .find(|method| why_not(offers, service, method, again).is_none())
            .ok_or_else(|| {
                let why = why_none(offers, service, again).unwrap_or_else(|| reasons(&[]));
                format!("{name} cannot be used: {why}")
            });
    };
    let method = service
        .methods
        .iter()
        .find(|method| method.id == wanted)
        .or_else(|| {
            service
                .methods
                .iter()
                .find(|method| method.title.eq_ignore_ascii_case(wanted))
        })
        .ok_or_else(|| {
            let there: Vec<String> = service
                .methods
                .iter()
                .map(|method| plain(&method.id))
                .collect();
            format!(
                "{name} has no method {wanted:?}; it has: {}",
                there.join(", ")
            )
        })?;
    match why_not(offers, service, method, again) {
        Some(why) => Err(format!(
            "{name} cannot be used by {}: {why}",
            plain(&method.id)
        )),
        None => Ok(method),
    }
}

/// The account `--again` means, from what was named of it.
fn signed_in_again(
    offers: &SignInOffers,
    service: &SignInService,
    pool: Option<&str>,
    account: Option<&str>,
) -> Result<(String, String), String> {
    if let (Some(pool), Some(account)) = (pool, account) {
        return Ok((pool.to_owned(), account.to_owned()));
    }
    let held: Vec<(&str, &str)> = offers
        .pools
        .iter()
        .filter(|each| pool.is_none_or(|pool| each.id == pool))
        .filter(|each| service.handlers.contains(&each.handler))
        .flat_map(|each| {
            each.accounts
                .iter()
                .map(move |name| (each.id.as_str(), name.as_str()))
        })
        .filter(|(_, name)| account.is_none_or(|account| *name == account))
        .collect();
    match held.as_slice() {
        [(pool, account)] => Ok(((*pool).to_owned(), (*account).to_owned())),
        [] => Err(
            "--again needs --pool and --account: no pool you see holds such an account of this service"
                .to_owned(),
        ),
        several => {
            let named: Vec<String> = several
                .iter()
                .map(|(pool, account)| {
                    format!("--pool {} --account {}", plain(pool), plain(account))
                })
                .collect();
            Err(format!(
                "--again needs to know which account: {}",
                named.join(" or ")
            ))
        }
    }
}
