//! A person's sign-in to an account, from their screen to the Station that runs it.
//!
//! The sign-in runs on a Station. What its screen shows is one [`SignInState`], sent whole at every change, so a screen
//! that comes back after its connection dropped needs nothing it missed. What the person says travels the other way as a
//! [`SignInWord`]. The state never holds a typed code, password or key, nor what the sign-in made; the page to open and
//! its one-time code are in it, and are shown to the person who started it and to nobody else.
//!
//! The same messages travel on both legs, each a guatiao value in its wire form ([`encode`](super::link::encode)):
//! between the person and Universal Exports on [`SOCKET_PATH`] or a [`SIGN_IN`] stream of the person's link (a
//! [`SignInHello`], then a [`SignInWord`] at a time; [`SignInTold`] back), and between Universal Exports and the Station
//! on a [`SIGN_IN`] stream of the Station's link (a [`SignInOrder`], then [`SignInWord`]s; [`SignInState`]s back).

use std::fmt;

use coqui_acp_api::Credentials;
use guatiao::{FromValue, Map, Schema, Secret, ToValue, TryAsRef as _, Value};
use serde::{Deserialize, Serialize};

/// The link stream token of a sign-in: opened by a person on their link, and by the gateway on the Station's.
pub const SIGN_IN: &str = "sign-in/1";

/// The WebSocket a person signs in over (`GET`), relative to the gateway's origin; each message is binary.
pub const SOCKET_PATH: &str = "v1/socket/sign-in";

/// The route that answers a [`SignInOffers`] (`GET`), relative to the gateway's origin.
pub const OFFERS_PATH: &str = "v1/user/sign-in/services";

fn nothing() -> Value {
    Value::from(Map::new())
}

/// The names a value of settings holds, for a `Debug` that shows no value.
struct Names<'a>(&'a Value);

impl fmt::Debug for Names<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let map: Option<&Map> = self.0.try_as_ref();
        f.debug_set()
            .entries(
                map.iter()
                    .flat_map(|map| map.iter())
                    .map(|entry| entry.key().to_owned()),
            )
            .finish()
    }
}

/// How a sign-in keeps what it made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema)]
#[serde(rename_all = "snake_case")]
#[map(rename_all = "snake_case")]
pub enum SignInKeeps {
    /// The files a harness signs in with, sealed as `ai6 pools add-login` seals them.
    Login,
    /// The credentials a provider made, sealed as `ai6 pools sign-in` seals them.
    SignIn,
    /// A key the person typed, as a sealed secret the account names. It takes the right every secret's write takes.
    Secret,
}

/// One way to sign in to a service, as its provider describes it.
#[derive(Debug, Clone, PartialEq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct SignInMethod {
    /// The method's ID.
    pub id: String,
    /// Its name for people.
    pub title: String,
    /// What it does, for people.
    #[map(default)]
    pub description: String,
    /// The steps it takes, as its provider names them: `open_url`, `user_code`, `ask`, `paste_code`.
    #[map(default)]
    pub steps: Vec<String>,
    /// The schema of what it asks before it runs: an object that may be empty.
    #[map(default = nothing())]
    pub inputs: Value,
    /// How what it makes is kept.
    pub keeps: SignInKeeps,
    /// The Stations it can be done at, of those the person may use.
    #[map(default)]
    pub stations: Vec<String>,
}

/// Something a person can add an account of.
#[derive(Debug, Clone, PartialEq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct SignInService {
    /// Its ID: the account provider's.
    pub id: String,
    /// Its name for people.
    pub title: String,
    /// What it is, for people.
    #[map(default)]
    pub description: String,
    /// The handlers a pool of its accounts may be for; the first is what a new pool gets.
    pub handlers: Vec<String>,
    /// The ways to sign in, the one to offer first at the front.
    #[map(default)]
    pub methods: Vec<SignInMethod>,
    /// Where it cannot be signed in to now, by Station, and why, in its provider's words where it gave any.
    #[map(default)]
    pub unavailable: Vec<SignInUnavailable>,
}

/// What a Station says of a service whose program it lacks. The gateway recognizes it, to say it of them all.
pub const NOT_INSTALLED: &str = "it is not installed on this Station";

/// Why a service cannot be signed in to at a Station.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct SignInUnavailable {
    /// The Station.
    pub station: String,
    /// The method, or none for the service.
    pub method: Option<String>,
    /// Why, for people.
    pub why: String,
}

/// A pool an account could be added to.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct SignInPool {
    /// The pool's ID.
    pub id: String,
    /// The handler its accounts are for.
    pub handler: String,
    /// The Operations it is open to, as it declares them: none for every Operation.
    #[map(default)]
    pub operations: Vec<String>,
    /// Whether it also serves what is in no Operation: M and the Stations' own charges.
    #[map(default)]
    pub outside_operations: bool,
    /// The names of its accounts.
    #[map(default)]
    pub accounts: Vec<String>,
    /// Whether this person may add an account to it, or sign one of its accounts in again: they hold `pool.manage` on
    /// every Operation it is open to.
    pub may_add: bool,
}

/// A sign-in this person started that has not been cleared yet.
#[derive(Debug, Clone, PartialEq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct SignInUnderWay {
    /// Its ID, which a [`SignInAsk::Resume`] names.
    pub id: String,
    /// The Station it runs at.
    pub station: String,
    /// The service.
    pub service: String,
    /// The pool of the account.
    pub pool: String,
    /// The account.
    pub account: String,
    /// When it ends at the latest, as Unix seconds.
    pub ends: f64,
}

/// What a person can sign in to, with what they may do with it.
#[derive(Debug, Clone, Default, PartialEq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct SignInOffers {
    /// The services, by name.
    #[map(default)]
    pub services: Vec<SignInService>,
    /// The pools of the Operations this person sees.
    #[map(default)]
    pub pools: Vec<SignInPool>,
    /// The Operations a new pool of this person's may be open to. A pool started from no Operation is open to these.
    #[map(default)]
    pub operations: Vec<String>,
    /// Whether they hold `pool.manage` on every Operation, so that a new pool may be open to every one (`*`).
    pub everywhere: bool,
    /// Whether they may store a secret, which a method that keeps one takes.
    pub may_keep_secrets: bool,
    /// The person's own sign-ins under way.
    #[map(default)]
    pub under_way: Vec<SignInUnderWay>,
}

/// What a person asks for. Everything but the service and the method has a default.
#[derive(Clone, PartialEq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct SignInStart {
    /// The service.
    pub service: String,
    /// The method, one of the service's.
    pub method: String,
    /// What the method asks before it runs.
    #[map(default = nothing())]
    pub inputs: Value,
    /// The account's name in its pool; made from the service when absent.
    pub account: Option<String>,
    /// The pool: one there is, or the ID of a new one. The service's ID when absent.
    pub pool: Option<String>,
    /// The Operation the sign-in was started for, whose people read its audit records.
    pub operation: Option<String>,
    /// The Operations a new pool is open to, or `*` for every one. When empty: `operation`, or without one every
    /// Operation the person may manage pools of.
    #[map(default)]
    pub operations: Vec<String>,
    /// Lets a new pool that names Operations also serve M and the Stations' own charges, which are
    /// in no Operation.
    #[map(default)]
    pub outside_operations: bool,
    /// The Stations that may hold the login. Every Station with a certificate, now or later, when empty.
    #[map(default)]
    pub stations: Vec<String>,
    /// How many Runs may use the account at once; no limit of its own when absent.
    pub runs: Option<u64>,
    /// The Station to sign in at; one that offers the method when absent.
    pub station: Option<String>,
    /// Signs in again to an account there is: its login is replaced and nothing else changes.
    #[map(default)]
    pub again: bool,
}

impl fmt::Debug for SignInStart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignInStart")
            .field("service", &self.service)
            .field("method", &self.method)
            .field("inputs", &Names(&self.inputs))
            .field("account", &self.account)
            .field("pool", &self.pool)
            .field("operation", &self.operation)
            .field("operations", &self.operations)
            .field("outside_operations", &self.outside_operations)
            .field("stations", &self.stations)
            .field("runs", &self.runs)
            .field("station", &self.station)
            .field("again", &self.again)
            .finish()
    }
}

impl SignInStart {
    /// Signs in to `service` by `method`, with every default.
    #[must_use]
    pub fn new(service: impl Into<String>, method: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            method: method.into(),
            inputs: nothing(),
            account: None,
            pool: None,
            operation: None,
            operations: Vec::new(),
            outside_operations: false,
            stations: Vec::new(),
            runs: None,
            station: None,
            again: false,
        }
    }
}

/// What a person's connection starts with.
#[derive(Debug, Clone, PartialEq, ToValue, FromValue, Schema)]
#[map(tag = "ask", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum SignInAsk {
    /// Starts a sign-in.
    Start(SignInStart),
    /// Comes back to one of the person's own.
    Resume {
        /// Its ID.
        id: String,
    },
}

/// The first message of a person's connection.
#[derive(Clone, PartialEq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct SignInHello {
    /// The person's access token.
    pub token: String,
    /// What they want.
    pub ask: SignInAsk,
}

impl fmt::Debug for SignInHello {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignInHello")
            .field("ask", &self.ask)
            .finish_non_exhaustive()
    }
}

/// What the gateway has a Station run, as it settled it: the first message of the Station's stream.
#[derive(Clone, PartialEq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct SignInOrder {
    /// The sign-in's ID.
    pub id: String,
    /// Who asked, as an audit record names them.
    pub by: String,
    /// The service.
    pub service: String,
    /// The method.
    pub method: String,
    /// What the method asks before it runs.
    #[map(default = nothing())]
    pub inputs: Value,
    /// The pool.
    pub pool: String,
    /// The account.
    pub account: String,
    /// The Operation the audit records are filed under; empty for none.
    #[map(default)]
    pub operation: String,
    /// The Operations a pool made by it is open to; `*` for every one.
    #[map(default)]
    pub operations: Vec<String>,
    /// Whether a pool made by it also serves what is in no Operation.
    #[map(default)]
    pub outside_operations: bool,
    /// The Operations the pool was open to when the person's right to add to it was judged; none for a pool there was
    /// not. A pool that is open to others by the time the sign-in ends takes no account from it.
    pub judged: Option<Vec<String>>,
    /// Whether that pool also served what is in no Operation when it was judged.
    #[map(default)]
    pub judged_outside: bool,
    /// The Stations that may hold the login; every certified one when empty.
    #[map(default)]
    pub stations: Vec<String>,
    /// How many Runs may use the account at once.
    pub runs: Option<u64>,
    /// Whether it replaces the login of an account there is.
    #[map(default)]
    pub again: bool,
    /// Whether the person may store a secret, as a method that keeps one needs.
    #[map(default)]
    pub may_keep_secrets: bool,
}

impl fmt::Debug for SignInOrder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignInOrder")
            .field("id", &self.id)
            .field("by", &self.by)
            .field("service", &self.service)
            .field("method", &self.method)
            .field("inputs", &Names(&self.inputs))
            .field("pool", &self.pool)
            .field("account", &self.account)
            .field("operation", &self.operation)
            .field("operations", &self.operations)
            .field("outside_operations", &self.outside_operations)
            .field("judged", &self.judged)
            .field("judged_outside", &self.judged_outside)
            .field("stations", &self.stations)
            .field("runs", &self.runs)
            .field("again", &self.again)
            .field("may_keep_secrets", &self.may_keep_secrets)
            .finish()
    }
}

/// A page the person opens, and the code they confirm there when it has one.
#[derive(Clone, PartialEq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct SignInPage {
    /// The page's address.
    pub url: String,
    /// The one-time code to confirm on it.
    pub code: Option<String>,
    /// When the page and the code stop working, as Unix seconds, when the service said.
    pub ends: Option<f64>,
}

impl fmt::Debug for SignInPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignInPage")
            .field("has_code", &self.code.is_some())
            .field("ends", &self.ends)
            .finish_non_exhaustive()
    }
}

/// A form the sign-in waits for the person to fill.
#[derive(Debug, Clone, PartialEq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct SignInForm {
    /// Which form of the sign-in it is, which its answer names.
    pub number: u64,
    /// What it asks, for people.
    pub title: String,
    /// The schema of its fields. A secret field is marked `writeOnly` and `x-sensitive`.
    #[map(default = nothing())]
    pub schema: Value,
}

/// Where a sign-in stands.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(tag = "stage", rename_all = "snake_case")]
pub enum SignInStage {
    /// It runs.
    Running,
    /// The account is made and its login sealed, or replaced.
    Done,
    /// It ended without one, and left nothing.
    Failed {
        /// Why, for people; it holds no address, code or key.
        reason: String,
    },
    /// The person ended it, and it left nothing.
    Cancelled,
}

/// A sign-in as it stands, whole.
#[derive(Clone, PartialEq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct SignInState {
    /// The sign-in's ID.
    pub id: String,
    /// Rises with every change, so the newer of two is known.
    pub revision: u64,
    /// The Station it runs at.
    pub station: String,
    /// The service.
    pub service: String,
    /// The method.
    pub method: String,
    /// The pool of the account.
    pub pool: String,
    /// The account.
    pub account: String,
    /// When it ends at the latest, as Unix seconds.
    pub ends: f64,
    /// What it said, oldest first.
    #[map(default)]
    pub said: Vec<String>,
    /// The page to open, while there is one.
    pub page: Option<SignInPage>,
    /// The form to fill, while it waits for one.
    pub form: Option<SignInForm>,
    /// Where it stands.
    pub stage: SignInStage,
}

impl fmt::Debug for SignInState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignInState")
            .field("id", &self.id)
            .field("revision", &self.revision)
            .field("station", &self.station)
            .field("service", &self.service)
            .field("method", &self.method)
            .field("pool", &self.pool)
            .field("account", &self.account)
            .field("ends", &self.ends)
            .field("said", &self.said.len())
            .field("page", &self.page)
            .field("form", &self.form)
            .field("stage", &self.stage)
            .finish()
    }
}

impl SignInState {
    /// Whether the sign-in is over.
    #[must_use]
    pub fn ended(&self) -> bool {
        self.stage != SignInStage::Running
    }

    /// The state it ends in: `stage`, with no page to open and no form to fill.
    pub fn end(&mut self, stage: SignInStage) {
        self.revision += 1;
        self.page = None;
        self.form = None;
        self.stage = stage;
    }
}

/// What a person says to a sign-in under way.
#[derive(Clone, PartialEq, ToValue, FromValue, Schema)]
#[map(tag = "say", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum SignInWord {
    /// A filled form.
    Answer {
        /// The [`SignInForm::number`] it answers; an answer to another form is dropped.
        form: u64,
        /// The fields that are no secrets, an object.
        #[map(default = nothing())]
        values: Value,
        /// The secret fields, by name.
        #[map(default)]
        secrets: Secret<Credentials>,
    },
    /// Ends it.
    Cancel,
    /// The person is there. The gateway sends it on; it keeps the sign-in from ending because they are away.
    Here,
    /// The gateway ends it: the person has been away for the time given.
    Away {
        /// How long, in seconds.
        seconds: u64,
    },
}

impl fmt::Debug for SignInWord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Answer { form, .. } => f
                .debug_struct("Answer")
                .field("form", form)
                .finish_non_exhaustive(),
            Self::Cancel => f.write_str("Cancel"),
            Self::Here => f.write_str("Here"),
            Self::Away { seconds } => f.debug_struct("Away").field("seconds", seconds).finish(),
        }
    }
}

/// What the gateway tells a person's connection.
#[derive(Debug, Clone, PartialEq, ToValue, FromValue, Schema)]
#[map(tag = "told", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum SignInTold {
    /// The sign-in as it stands.
    State(SignInState),
    /// The gateway will not do what was asked; the connection closes.
    Refused {
        /// A word for a program: `unauthorized`, `forbidden`, `not_found`, `taken` (the name is), `full` (the person has
        /// as many sign-ins under way as they may), `unavailable`, `bad_request`, `policy`.
        code: String,
        /// Why, for people.
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::super::link::{decode, encode};
    use super::*;

    const SECRET: &str = "sk-typed-0451";

    fn state() -> SignInState {
        SignInState {
            id: "s-1".to_owned(),
            revision: 3,
            station: "hq".to_owned(),
            service: "codex".to_owned(),
            method: "chatgpt-device".to_owned(),
            pool: "codex".to_owned(),
            account: "work".to_owned(),
            ends: 1_790_000_600.0,
            said: vec!["Waiting for the page".to_owned()],
            page: Some(SignInPage {
                url: "https://auth.example/device".to_owned(),
                code: Some("ABCD-12345".to_owned()),
                ends: Some(1_790_000_900.0),
            }),
            form: Some(SignInForm {
                number: 1,
                title: "Paste the code".to_owned(),
                schema: nothing(),
            }),
            stage: SignInStage::Running,
        }
    }

    fn answer() -> SignInWord {
        SignInWord::Answer {
            form: 1,
            values: nothing(),
            secrets: Secret::new([("code", SECRET)].into_iter().collect()),
        }
    }

    #[test]
    fn every_message_of_a_sign_in_is_read_back_from_its_wire_form() {
        fn round<T: guatiao::Walk + guatiao::FromWalk + PartialEq + fmt::Debug>(message: &T) {
            let bytes = encode(message).unwrap();
            assert_eq!(decode::<T>(&bytes).as_ref(), Some(message));
        }
        round(&SignInTold::State(state()));
        round(&SignInTold::Refused {
            code: "forbidden".to_owned(),
            message: "no".to_owned(),
        });
        for stage in [
            SignInStage::Done,
            SignInStage::Cancelled,
            SignInStage::Failed {
                reason: "the code was refused".to_owned(),
            },
        ] {
            let mut ended = state();
            ended.end(stage);
            assert!(ended.ended() && ended.page.is_none() && ended.form.is_none());
            round(&ended);
        }
        for word in [
            answer(),
            SignInWord::Cancel,
            SignInWord::Here,
            SignInWord::Away { seconds: 300 },
        ] {
            round(&word);
        }
        round(&SignInHello {
            token: "t".to_owned(),
            ask: SignInAsk::Start(SignInStart::new("claude", "subscription")),
        });
        round(&SignInHello {
            token: "t".to_owned(),
            ask: SignInAsk::Resume {
                id: "s-1".to_owned(),
            },
        });
    }

    #[test]
    fn a_debug_of_a_sign_in_shows_no_code_key_page_or_token() {
        let mut start = SignInStart::new("gateway", "api-gateway");
        let mut inputs = Map::new();
        inputs.set("base_url", SECRET);
        start.inputs = Value::from(inputs);
        let hello = SignInHello {
            token: SECRET.to_owned(),
            ask: SignInAsk::Start(start),
        };
        let shown = format!("{:?} {:?} {hello:?}", answer(), SignInTold::State(state()));
        for hidden in [SECRET, "auth.example", "ABCD-12345"] {
            assert!(!shown.contains(hidden), "{shown}");
        }
        assert!(shown.contains("base_url"), "the names are shown: {shown}");
    }

    #[test]
    fn a_state_has_no_place_for_what_a_person_typed() {
        let schema = guatiao_serde::SerdeValue::from(SignInState::schema().unwrap());
        let text = serde_json::to_string(&schema).unwrap();
        assert!(text.contains("revision"), "the schema was read: {text}");
        // As a field's own mark: the words of a description may name it.
        for mark in ["x-sensitive", "writeOnly"] {
            assert!(!text.contains(&format!("\"{mark}\":")), "{text}");
        }
    }
}
