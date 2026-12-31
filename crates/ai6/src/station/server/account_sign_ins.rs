//! A person's sign-in to an account, run here for someone who is at the gateway.
//!
//! The gateway opens a stream with a [`SignInOrder`]; the account provider's own sign-in runs in a throwaway home, and
//! what it says, the page it opens and the form it asks are one [`SignInState`], sent whole at each change. The
//! person's words come back on the same stream. Only a sign-in that succeeded is kept, sealed and recorded in one step
//! that a failure of either half undoes; every other end leaves no account, pool, home or login behind, and a stream
//! that ends is one of them: nobody could be told how it went.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cabuya::mux::{CloseReason, LinkStream};
use coqui_acp_api::guatiao::Status;
use coqui_acp_api::guatiao::library::ProviderError;
use coqui_acp_api::{LoginAnswer, LoginForm, LoginPrompter, OpenUrl};
use guatiao::{List, Map, Value};
use zeroize::Zeroizing;

use super::DaemonState;
use crate::RosterErrorKind;
use crate::directorates::m::config::{
    ConfigProvider, ConfigRecord, ConfigScope, StoredRecord, acting_as,
};
use crate::directorates::q::inline_seal::pool_sealing;
use crate::directorates::q::login_admin::{self as admin, Holders, SignInTo};
use crate::directorates::q::login_standing as standing;
use crate::directorates::q::pool_draft::{pool_with, stand_in};
use crate::directorates::q::sealing::{REGISTRY_PROVIDER, Recipient, Scope, Vault};
use crate::directorates::q::secret_use::SecretPlace;
use crate::directorates::q::sign_in::SignedIn;
use crate::directorates::q::{Account, AccountKind, CredentialsSource, ProvidedAccount};
use crate::directorates::registry::accounts::AccountRef;
use crate::directorates::registry::sealed::SealedExpect;
use crate::provider_settings::ChosenSettings;
use crate::providers::SignInEntry;
use crate::station::renewer::{Harness, HarnessPrograms};
use crate::station::sign_in::{Made, SignIn, Signed, sign_in};
use crate::wire::link::{decode, encode};
use crate::wire::sign_in::{
    SignInForm, SignInKeeps, SignInOrder, SignInPage, SignInStage, SignInState, SignInWord,
};

/// How a sign-in's home is named, apart from the homes Runs and renewals use.
pub(super) const HOME_PREFIX: &str = "signing-in-";

/// The file of a sign-in's home that says what to undo when this Station stops between sealing and recording.
const UNDO: &str = "undo";

/// How often keeping an account is tried again when the pool's record moved meanwhile.
const TRIES: usize = 3;

/// Why a sign-in is over before its provider said so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Over {
    Cancelled,
    Away(u64),
    /// The stream to the gateway ended.
    Lost,
    /// The provider answered: a form it left open is let go.
    Finished,
}

struct Screened {
    state: SignInState,
    over: Option<Over>,
    /// The answer to the form the state shows, until the provider takes it.
    answer: Option<LoginAnswer>,
    /// The secrets typed so far, to keep them out of what a provider says of a failure.
    typed: Vec<Zeroizing<String>>,
    forms: u64,
    /// What it made is being kept, so nothing ends it any more.
    keeping: bool,
}

impl Screened {
    /// `text` with no secret the person typed in it.
    fn without_typed(&self, mut text: String) -> String {
        for typed in self.typed.iter().map(|typed| typed.trim()) {
            if !typed.is_empty() {
                text = text.replace(typed, "[typed]");
            }
        }
        text
    }
}

/// What the person sees, and what they said that the provider has not taken yet.
struct Screen {
    held: Mutex<Screened>,
    changed: Condvar,
    until: Instant,
}

fn gone() -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_GONE, "login cancelled")
}

impl Screen {
    fn new(state: SignInState, timeout: Duration) -> Self {
        Self {
            held: Mutex::new(Screened {
                state,
                over: None,
                answer: None,
                typed: Vec::new(),
                forms: 0,
                keeping: false,
            }),
            changed: Condvar::new(),
            until: Instant::now() + timeout,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Screened> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut Screened)) {
        let mut held = self.lock();
        change(&mut held);
        held.state.revision += 1;
        self.changed.notify_all();
    }

    /// Ends it for `why`, unless it is over or what it made is being kept.
    fn over(&self, why: Over) {
        let mut held = self.lock();
        if held.over.is_none() && !held.keeping {
            held.over = Some(why);
            self.changed.notify_all();
        }
    }

    /// Takes what the person said.
    fn word(&self, word: SignInWord) {
        match word {
            SignInWord::Cancel => self.over(Over::Cancelled),
            SignInWord::Away { seconds } => self.over(Over::Away(seconds)),
            SignInWord::Here => {}
            SignInWord::Answer {
                form,
                values,
                secrets,
            } => {
                let mut held = self.lock();
                let asked = held.state.form.as_ref().map(|form| form.number);
                if asked != Some(form) || held.over.is_some() {
                    return;
                }
                let secrets = secrets.into_inner();
                held.typed.extend(
                    secrets
                        .iter()
                        .map(|(_, value)| Zeroizing::new(value.clone())),
                );
                held.answer = Some(LoginAnswer::new(values, secrets));
                held.state.form = None;
                held.state.revision += 1;
                self.changed.notify_all();
            }
        }
    }

    /// The state once it is newer than `seen`.
    fn newer(&self, seen: Option<u64>) -> SignInState {
        let mut held = self.lock();
        while seen.is_some_and(|seen| held.state.revision <= seen) {
            held = self
                .changed
                .wait(held)
                .unwrap_or_else(PoisonError::into_inner);
        }
        held.state.clone()
    }

    /// Goes on to keep what was made; not when the person, or the gateway, ended it first.
    fn keep(&self) -> Result<(), Over> {
        let mut held = self.lock();
        match held.over {
            Some(why) => Err(why),
            None => {
                held.keeping = true;
                Ok(())
            }
        }
    }

    /// Shows how it ended, with nothing typed in the reason.
    fn end(&self, stage: SignInStage) {
        let mut held = self.lock();
        held.over.get_or_insert(Over::Finished);
        let stage = match stage {
            SignInStage::Failed { reason } => SignInStage::Failed {
                reason: held.without_typed(reason),
            },
            other => other,
        };
        held.typed.clear();
        held.answer = None;
        held.state.end(stage);
        self.changed.notify_all();
    }
}

/// The person, as an account provider asks them.
struct Person(Arc<Screen>);

impl LoginPrompter for Person {
    fn say(&self, text: &str) -> Result<(), ProviderError> {
        self.0.change(|held| {
            let text = held.without_typed(text.to_owned());
            held.state.said.push(text);
        });
        Ok(())
    }

    fn open_url(&self, open: OpenUrl) -> Result<(), ProviderError> {
        let ends = open
            .expires_ms
            .map(|ms| wall_clock() + Duration::from_millis(ms).as_secs_f64());
        self.0.change(|held| {
            held.state.page = Some(SignInPage {
                url: open.url.clone(),
                code: open.user_code.clone(),
                ends,
            });
        });
        Ok(())
    }

    fn ask(&self, form: LoginForm) -> Result<LoginAnswer, ProviderError> {
        let screen = &self.0;
        let mut number = 0;
        screen.change(|held| {
            held.forms += 1;
            number = held.forms;
            held.answer = None;
            held.state.form = Some(SignInForm {
                number,
                title: held.without_typed(form.title.clone()),
                schema: form.schema.clone(),
            });
        });
        let mut held = screen.lock();
        loop {
            if held.over.is_some() || held.forms != number {
                return Err(gone());
            }
            if let Some(answer) = held.answer.take() {
                return Ok(answer);
            }
            let left = screen.until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(gone());
            }
            held = screen
                .changed
                .wait_timeout(held, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn cancelled(&self) -> Result<bool, ProviderError> {
        Ok(self.0.lock().over.is_some())
    }
}

fn wall_clock() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

/// Runs the sign-in the first message of `stream` orders, until it is over or the stream is.
pub(super) fn serve(state: &DaemonState, stream: &dyn LinkStream) -> Option<AccountRef> {
    let wait = state.station.limits().publisher.request_timeout.0;
    let order: Option<SignInOrder> = stream
        .receive(Some(wait))
        .ok()
        .flatten()
        .and_then(|bytes| decode(&bytes));
    let Some(order) = order.filter(|order| uuid::Uuid::parse_str(&order.id).is_ok()) else {
        stream.close_with(CloseReason::Refused, "that is no sign-in");
        return None;
    };
    let timeout = state.station.limits().accounts.sign_in_timeout.0;
    let screen = Arc::new(Screen::new(
        SignInState {
            id: order.id.clone(),
            revision: 1,
            station: state.station_id.clone(),
            service: order.service.clone(),
            method: order.method.clone(),
            pool: order.pool.clone(),
            account: order.account.clone(),
            ends: wall_clock() + timeout.as_secs_f64(),
            said: Vec::new(),
            page: None,
            form: None,
            stage: SignInStage::Running,
        },
        timeout,
    ));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            // The end of the stream is the end of the gateway's hold on it, whichever side it came from.
            while let Ok(Some(bytes)) = stream.receive(None) {
                if let Some(word) = decode::<SignInWord>(&bytes) {
                    screen.word(word);
                }
            }
            screen.over(Over::Lost);
        });
        let shown = scope.spawn(|| {
            let mut seen = None;
            loop {
                let state = screen.newer(seen);
                let sent = encode(&state).is_ok_and(|bytes| stream.send(&bytes).is_ok());
                if !sent {
                    screen.over(Over::Lost);
                }
                if state.ended() || !sent {
                    break;
                }
                seen = Some(state.revision);
            }
        });
        let run = Run {
            state,
            order: &order,
            screen: &screen,
            timeout,
        };
        let kept = run.run();
        let _ = shown.join();
        stream.close();
        kept
    })
}

/// What a sign-in does once it is settled that it may run.
struct Plan {
    entry: SignInEntry,
    /// The account as it will be, or is, declared.
    account: Account,
    handler: String,
    /// Whether the account is, until now, a login of the Station's own user, which AI6 keeps from here on.
    adopts: bool,
}

/// What a sign-in sealed, for its undoing.
enum Sealed {
    Login,
    Secrets(Vec<(String, Scope)>),
}

struct Run<'a> {
    state: &'a DaemonState,
    order: &'a SignInOrder,
    screen: &'a Arc<Screen>,
    timeout: Duration,
}

/// Lets the name of an account go when its sign-in is over.
struct OneAtATime<'a> {
    state: &'a DaemonState,
    name: String,
    holder: String,
}

impl Drop for OneAtATime<'_> {
    fn drop(&mut self) {
        let desk = &self.state.station.credentials.accounts.logins;
        super::logins::lock(&desk.signing_in).remove(&self.holder);
        if let Err(error) = self.state.intake.lease_release(&self.name, &self.holder) {
            tracing::warn!(%error, "a sign-in's hold on its account was not let go");
        }
    }
}

impl Run<'_> {
    fn reference(&self) -> AccountRef {
        AccountRef::new(&self.order.pool, &self.order.account)
    }

    fn now(&self) -> f64 {
        self.state.clock.now() as f64
    }

    fn programs(&self) -> &HarnessPrograms {
        self.state.station.credentials.accounts.logins.programs()
    }

    fn vault(&self) -> Result<&Arc<Vault>, String> {
        self.state
            .station
            .credentials
            .accounts
            .logins
            .vault()
            .ok_or_else(|| "this Station has no sealing key, so it keeps no login".to_owned())
    }

    fn records(&self) -> Result<Arc<dyn ConfigProvider>, String> {
        self.state
            .config
            .provider()
            .ok_or_else(|| "this Station's pools are kept in no records it can change".to_owned())
    }

    fn audit(&self, action: &str) -> std::io::Result<()> {
        let order = self.order;
        standing::audit_first(
            self.state.intake.as_ref(),
            &order.by,
            action,
            &order.operation,
            &format!(
                "{} service={} method={} station={} sign-in={}",
                self.reference(),
                order.service,
                order.method,
                self.state.station_id,
                order.id
            ),
            Some(format!("pool:{}", order.pool)),
            self.now(),
        )
    }

    /// Runs it to its end, which the screen then shows; answers the account whose login it sealed.
    fn run(&self) -> Option<AccountRef> {
        let failed = |reason: String| self.screen.end(SignInStage::Failed { reason });
        let plan = match self.settle() {
            Ok(plan) => plan,
            Err(why) => {
                failed(why);
                return None;
            }
        };
        let hold = match self.hold() {
            Ok(hold) => hold,
            Err(why) => {
                failed(why);
                return None;
            }
        };
        if let Err(error) = self.audit("pool.sign_in.start") {
            tracing::warn!(%error, "a sign-in was not audited, so it did not start");
            failed("its audit record was refused, so it did not start".to_owned());
            return None;
        }
        let ended = self.sign_in(&plan);
        let (action, stage) = match &ended {
            Ok(()) => ("pool.sign_in.done", SignInStage::Done),
            Err(_) if self.screen.lock().over == Some(Over::Cancelled) => {
                ("pool.sign_in.cancelled", SignInStage::Cancelled)
            }
            Err(why) => (
                "pool.sign_in.failed",
                SignInStage::Failed {
                    reason: why.clone(),
                },
            ),
        };
        if let Err(error) = self.audit(action) {
            tracing::error!(%error, "the end of a sign-in was not audited");
        }
        drop(hold);
        self.screen.end(stage);
        (ended.is_ok() && plan.entry.keeps != SignInKeeps::Secret).then(|| self.reference())
    }

    /// Holds the account for this sign-in alone, across every Station.
    fn hold(&self) -> Result<OneAtATime<'_>, String> {
        let name = format!("account-sign-in:{}", self.reference());
        let prefix = format!("{}/", self.state.station_id);
        let holder = format!("{prefix}{}", self.order.id);
        let accounts = &self.state.station.limits().accounts;
        let desk = &self.state.station.credentials.accounts.logins;
        super::logins::lock(&desk.signing_in).insert(holder.clone());
        let running = Arc::clone(&desk.signing_in);
        // One this Station held before it stopped is nobody's any more.
        let left = |other: &str| {
            other.starts_with(&prefix) && !super::logins::lock(&running).contains(other)
        };
        let hold = OneAtATime {
            state: self.state,
            name,
            holder,
        };
        // Keeping what was made comes after the time a sign-in has.
        let ttl = self.timeout.saturating_add(accounts.login_timeout.0);
        match self
            .state
            .intake
            .lease_acquire(&hold.name, &hold.holder, ttl, &left)
        {
            Ok(Some(_)) => Ok(hold),
            Ok(None) => Err(format!(
                "somebody is signing in to {} now: one at a time",
                self.reference()
            )),
            Err(error) => Err(format!("the account could not be held: {}", error.kind())),
        }
    }

    /// Settles that the sign-in may run and what it is for, before anybody types anything.
    fn settle(&self) -> Result<Plan, String> {
        let order = self.order;
        self.vault()?;
        let entry = self
            .state
            .plugins
            .sign_in(&order.service, &order.method, self.programs())
            .ok_or_else(|| {
                format!(
                    "this Station offers no sign-in {:?} to {:?}",
                    order.method, order.service
                )
            })?;
        if let Some(why) = &entry.unavailable {
            return Err(why.clone());
        }
        let plan = if order.again {
            self.settle_again(entry)?
        } else {
            self.settle_new(entry)?
        };
        if plan.entry.keeps == SignInKeeps::Secret {
            if !order.may_keep_secrets {
                return Err("a key is kept as a secret, and storing one is not allowed to the person who started this".to_owned());
            }
            if !order.stations.is_empty() {
                return Err("a key is kept as a secret, which every Station holding its scope's key can read: it cannot be kept to named Stations".to_owned());
            }
        }
        Ok(plan)
    }

    fn settle_again(&self, mut entry: SignInEntry) -> Result<Plan, String> {
        let order = self.order;
        let reference = self.reference();
        let settings = self
            .records()?
            .load(&self.state.station_id)
            .map_err(|error| error.to_string())?
            .settings;
        let pool = settings
            .loadouts
            .pool(&order.pool)
            .ok_or_else(|| format!("there is no pool {:?} any more", order.pool))?;
        self.judged(Some((
            pool.operation_globs(),
            pool.is_open_outside_operations(),
        )))?;
        let mut account = pool
            .get(&order.account)
            .ok_or_else(|| format!("there is no account {reference} any more"))?
            .clone();
        let unkept = account.kind() == AccountKind::HarnessLogin
            && account.provided().is_none()
            && account.login_files().is_empty();
        let adopted = Harness::named(&order.service)
            .filter(|harness| unkept && harness.handler() == pool.handler());
        if let Some(harness) = adopted {
            self.pools_are_writable()?;
            account = account.files([harness.file()]);
        }
        let same = match account.provided() {
            Some(provided) => {
                provided.provider_id() == order.service && provided.kind_id() == entry.kind
            }
            None => Harness::of(&account)
                .is_some_and(|(harness, _)| Some(harness) == Harness::named(&order.service)),
        };
        if !same {
            return Err(format!(
                "{reference} is an account of another service or kind than the one signed in to"
            ));
        }
        // How it is kept is the account's to say: its record stays as it is.
        entry.keeps = match account.provided() {
            None => SignInKeeps::Login,
            Some(_) if account.signs_in() => SignInKeeps::SignIn,
            Some(_) => SignInKeeps::Secret,
        };
        Ok(Plan {
            entry,
            handler: pool.handler().to_owned(),
            account,
            adopts: adopted.is_some(),
        })
    }

    fn settle_new(&self, entry: SignInEntry) -> Result<Plan, String> {
        let order = self.order;
        let records = self.records()?;
        let pools = records
            .definitions(ConfigRecord::Pool, &ConfigScope::Global)
            .map_err(|error| error.to_string())?;
        if !pools.writable {
            return Err("this Station's pools are kept where nothing but their own files changes them: add the account there and sign in on the host".to_owned());
        }
        let pool = pools
            .records
            .into_iter()
            .find(|(id, _)| *id == order.pool)
            .map(|(_, record)| record);
        let handler = match &pool {
            Some(record) => record.get_str("handler").unwrap_or_default().to_owned(),
            None => entry.handlers.first().cloned().unwrap_or_default(),
        };
        if !entry.handlers.contains(&handler) {
            return Err(format!(
                "pool {:?} is of the handler {handler:?}, which takes no account of this service",
                order.pool
            ));
        }
        let draft = self.pool_with(pool.as_ref(), &handler, stand_in(&handler))?;
        match records.check_all(
            &ConfigScope::Global,
            &[(ConfigRecord::Pool, order.pool.clone(), draft)],
        ) {
            Err(error) if error.kind() != RosterErrorKind::ReadOnly => {
                return Err(error.to_string());
            }
            _ => {}
        }
        let account = match Harness::named(&order.service) {
            Some(harness) => {
                Account::new(&order.account, AccountKind::HarnessLogin).files([harness.file()])
            }
            None => Account::from_provider(
                &order.account,
                ProvidedAccount::new(&order.service, &entry.kind).credentials_from(
                    match entry.keeps {
                        SignInKeeps::Secret => CredentialsSource::Secret,
                        SignInKeeps::Login | SignInKeeps::SignIn => CredentialsSource::SignIn,
                    },
                ),
            ),
        };
        Ok(Plan {
            entry,
            account,
            handler,
            adopts: false,
        })
    }

    fn pools_are_writable(&self) -> Result<(), String> {
        let pools = self
            .records()?
            .definitions(ConfigRecord::Pool, &ConfigScope::Global)
            .map_err(|error| error.to_string())?;
        if pools.writable {
            return Ok(());
        }
        Err("this Station's pools are kept where nothing but their own files changes them: name the account's login file there and sign in on the host".to_owned())
    }

    /// Refuses a pool that is open to other Operations, `now`, or otherwise outside them, than when the person's
    /// right to it was judged.
    fn judged(&self, now: Option<(&[String], bool)>) -> Result<(), String> {
        let same = match (&self.order.judged, now) {
            (None, None) => true,
            (Some(judged), Some((now, outside))) => {
                let set = |of: &[String]| of.iter().cloned().collect::<BTreeSet<_>>();
                set(judged) == set(now) && self.order.judged_outside == outside
            }
            _ => false,
        };
        if same {
            Ok(())
        } else {
            Err(format!(
                "pool {:?} was made, removed or opened to other Operations meanwhile: start again",
                self.order.pool
            ))
        }
    }

    /// The record of the pool with the account `body` in it, made when there is no `stored` one.
    fn pool_with(
        &self,
        stored: Option<&StoredRecord>,
        handler: &str,
        body: Map,
    ) -> Result<StoredRecord, String> {
        let order = self.order;
        let opened = stored
            .map(|record| {
                pool_sealing(record)
                    .ok_or_else(|| format!("the record of pool {:?} cannot be read", order.pool))
            })
            .transpose()?;
        self.judged(
            opened
                .as_ref()
                .map(|pool| (pool.operations.as_slice(), pool.outside_operations)),
        )?;
        pool_with(
            stored,
            &self.reference(),
            handler,
            &order.operations,
            order.outside_operations,
            order.runs,
            body,
        )
    }

    /// Runs the provider's sign-in and keeps what it made.
    fn sign_in(&self, plan: &Plan) -> Result<(), String> {
        let desk = &self.state.station.credentials.accounts;
        let root = desk.homes()?;
        let home = sign_in_home(&root).map_err(|error| {
            format!(
                "a folder for the sign-in could not be made: {}",
                error.kind()
            )
        })?;
        let inputs = ChosenSettings::from_value(&self.order.inputs)
            .map_err(|_| "what the method asks first is no set of settings".to_owned())?;
        let ended = self
            .run_provider(plan, &inputs, home.path())
            .and_then(|signed| self.keep(plan, &signed, home.path()));
        if let Err(error) = home.close() {
            tracing::warn!(
                "a sign-in's home was not removed ({}); the next start removes it",
                error.kind()
            );
        }
        ended
    }

    fn run_provider(
        &self,
        plan: &Plan,
        inputs: &ChosenSettings,
        home: &Path,
    ) -> Result<Signed, String> {
        let signed = sign_in(
            SignIn {
                plugins: &self.state.plugins,
                programs: self.programs(),
                account: &plan.account,
                method: Some(&self.order.method),
                inputs,
                timeout: self.timeout,
                allow_plain_http: false,
                home: Some(home),
                keys: true,
            },
            Person(Arc::clone(self.screen)).into_object(),
        );
        // Whoever ended it says why better than the provider, which only knows that it ended.
        self.screen.keep().map_err(|over| match over {
            Over::Cancelled => "the person ended it".to_owned(),
            Over::Away(seconds) => format!("nobody came back to it for {seconds} seconds"),
            Over::Lost => "the link to the gateway ended before it did".to_owned(),
            Over::Finished => "it was over already".to_owned(),
        })?;
        signed.map_err(|error| {
            if Instant::now() >= self.screen.until {
                format!(
                    "it was not finished within {} seconds",
                    self.timeout.as_secs()
                )
            } else {
                error.to_string()
            }
        })
    }

    /// Keeps what the sign-in made: the login sealed, and a new account recorded.
    fn keep(&self, plan: &Plan, signed: &Signed, home: &Path) -> Result<(), String> {
        if self.order.again {
            return self.replace(plan, signed);
        }
        let vault = self.vault()?;
        let records = self.records()?;
        let named: Vec<(String, String)> = match &signed.made {
            Made::Keys(keys) => keys
                .keys()
                .map(|key| (key.to_owned(), self.place(key).sealed_name()))
                .collect(),
            Made::Login(_) | Made::SignIn(_) => Vec::new(),
        };
        let body = account_body(plan, signed, &named);
        // Written before anything is sealed, so that a Station that stops in between undoes it when it starts again.
        self.mark(home, &named)?;
        let sealed = self.seal(vault, records.as_ref(), plan, signed, &named)?;
        self.record(records.as_ref(), plan, &body, &named, &sealed)
            .inspect_err(|_| {
                undo(self.state, vault, &self.reference(), &sealed);
            })
    }

    /// The place the setting `key` of the account is written.
    fn place(&self, key: &str) -> SecretPlace {
        SecretPlace::of_account("global", &self.order.pool, &self.order.account, key)
    }

    fn mark(&self, home: &Path, named: &[(String, String)]) -> Result<(), String> {
        let mut text = format!("{}\n{}\n", self.order.pool, self.order.account);
        for (_, name) in named {
            text.push_str(name);
            text.push('\n');
        }
        crate::private_file::replace(&home.join(UNDO), text.as_bytes())
            .map_err(|error| format!("the sign-in was not kept: {}", error.kind()))
    }

    fn seal(
        &self,
        vault: &Vault,
        records: &dyn ConfigProvider,
        plan: &Plan,
        signed: &Signed,
        named: &[(String, String)],
    ) -> Result<Sealed, String> {
        let Made::Keys(keys) = &signed.made else {
            let recipients: Vec<Recipient> =
                self.order.stations.iter().map(Recipient::named).collect();
            self.seal_login(
                vault,
                plan,
                signed,
                SignInTo {
                    holders: if recipients.is_empty() {
                        Holders::Every
                    } else {
                        Holders::Named(&recipients)
                    },
                    replace: false,
                },
            )?;
            return Ok(Sealed::Login);
        };
        let scope = self.scope(records)?;
        self.scope_key(vault, &scope)?;
        let mut written = Vec::new();
        for (key, name) in named {
            let value = keys.get(key).unwrap_or_default();
            if let Err(error) =
                vault.write_value(name, &scope, value, SealedExpect::Absent, self.now())
            {
                undo(
                    self.state,
                    vault,
                    &self.reference(),
                    &Sealed::Secrets(written),
                );
                return Err(format!("the key was not sealed: {error}"));
            }
            written.push((name.clone(), scope.clone()));
        }
        Ok(Sealed::Secrets(written))
    }

    fn seal_login(
        &self,
        vault: &Vault,
        plan: &Plan,
        signed: &Signed,
        to: SignInTo<'_>,
    ) -> Result<(), String> {
        let login = signed
            .made
            .login()
            .ok_or("the sign-in made keys, which are kept as secrets")?;
        admin::add_sign_in(
            vault,
            &self.order.by,
            &self.reference(),
            &plan.account,
            &login,
            to,
            super::logins::round_now(self.state),
        )
        .map(|_| ())
        .map_err(|error| format!("the login was not sealed: {error}"))
    }

    /// The scope whose key seals the pool's credentials.
    fn scope(&self, records: &dyn ConfigProvider) -> Result<Scope, String> {
        let pools = records
            .definitions(ConfigRecord::Pool, &ConfigScope::Global)
            .map_err(|error| error.to_string())?;
        let named = pools
            .records
            .iter()
            .find(|(id, _)| *id == self.order.pool)
            .and_then(|(_, record)| pool_sealing(record))
            .map(|pool| pool.scope);
        match named {
            Some(scope) => Scope::parse(&scope).map_err(|error| error.to_string()),
            None => Ok(Scope::global()),
        }
    }

    /// Makes the key of the `global` scope where the site has none yet, for every certified Station.
    fn scope_key(&self, vault: &Vault, scope: &Scope) -> Result<(), String> {
        let refused = |error: &dyn std::fmt::Display| format!("the key was not sealed: {error}");
        if *scope != Scope::global()
            || vault
                .scope_key_info(scope)
                .map_err(|error| refused(&error))?
                .is_some()
        {
            return Ok(());
        }
        let stations = vault
            .every_station()
            .map_err(|error| refused(&error))?
            .recipients();
        vault
            .put_scope_key(scope, &stations, self.now())
            .map(|_| ())
            .map_err(|error| refused(&error))
    }

    /// Records the account, and the secrets it names, as one change over the pool as it stands.
    fn record(
        &self,
        records: &dyn ConfigProvider,
        plan: &Plan,
        body: &Map,
        named: &[(String, String)],
        sealed: &Sealed,
    ) -> Result<(), String> {
        let scope = ConfigScope::Global;
        let _person = acting_as(&self.order.by);
        let mut tries = 0;
        loop {
            tries += 1;
            let stored = records
                .definitions(ConfigRecord::Pool, &scope)
                .map_err(|error| error.to_string())?
                .records
                .into_iter()
                .find(|(id, _)| *id == self.order.pool)
                .map(|(_, record)| record);
            let pool = self.pool_with(stored.as_ref(), &plan.handler, body.clone())?;
            let operations = pool_sealing(&pool)
                .map(|pool| pool.secret_operations())
                .unwrap_or_default();
            let mut changes = vec![(ConfigRecord::Pool, self.order.pool.clone(), pool)];
            let mut expected = vec![(ConfigRecord::Pool, self.order.pool.clone(), stored)];
            if let Sealed::Secrets(written) = sealed {
                for ((key, name), (_, sealed_in)) in named.iter().zip(written) {
                    changes.push((
                        ConfigRecord::Secret,
                        name.clone(),
                        secret_record(name, &self.place(key), sealed_in, &operations),
                    ));
                    expected.push((ConfigRecord::Secret, name.clone(), None));
                }
            }
            match records.put_all_if(&scope, &changes, &expected) {
                Ok(_) => return Ok(()),
                Err(error) if error.kind() == RosterErrorKind::Conflict && tries < TRIES => {}
                Err(error) => return Err(format!("the account was not recorded: {error}")),
            }
        }
    }

    /// Replaces the login of an account there is, and nothing else.
    fn replace(&self, plan: &Plan, signed: &Signed) -> Result<(), String> {
        // The pool may have been opened to others, or the account changed, while the person signed in.
        let now = self.settle_again(plan.entry.clone())?;
        if now.account != plan.account {
            return Err(format!(
                "{} was changed meanwhile: start again",
                self.reference()
            ));
        }
        let vault = self.vault()?;
        let Made::Keys(keys) = &signed.made else {
            let recipients: Vec<Recipient> =
                self.order.stations.iter().map(Recipient::named).collect();
            self.seal_login(
                vault,
                plan,
                signed,
                SignInTo {
                    holders: match (recipients.is_empty(), plan.adopts) {
                        (false, _) => Holders::Named(&recipients),
                        (true, true) => Holders::Every,
                        (true, false) => Holders::AsNow,
                    },
                    replace: true,
                },
            )?;
            if !plan.adopts {
                return Ok(());
            }
            return self.name_files(plan).inspect_err(|_| {
                undo(self.state, vault, &self.reference(), &Sealed::Login);
            });
        };
        self.replace_keys(vault, plan, keys)
    }

    /// Writes into the account's own record the files its login is kept in, and changes nothing else there.
    fn name_files(&self, plan: &Plan) -> Result<(), String> {
        let records = self.records()?;
        let scope = ConfigScope::Global;
        let _person = acting_as(&self.order.by);
        let gone = || format!("there is no account {} any more", self.reference());
        let mut tries = 0;
        loop {
            tries += 1;
            let stored = records
                .definitions(ConfigRecord::Pool, &scope)
                .map_err(|error| error.to_string())?
                .records
                .into_iter()
                .find(|(id, _)| *id == self.order.pool)
                .map(|(_, record)| record)
                .ok_or_else(gone)?;
            let mut pool = stored.clone();
            let mut accounts: Map = pool
                .remove("account")
                .and_then(|accounts| accounts.try_into().ok())
                .ok_or_else(gone)?;
            let mut body: Map = accounts
                .remove(&self.order.account)
                .and_then(|body| body.try_into().ok())
                .ok_or_else(gone)?;
            let files = plan.account.login_files().iter().map(String::as_str);
            body.set("files", List::from_iter(files));
            accounts.set(&self.order.account, body);
            pool.insert("account", accounts);
            let place = || (ConfigRecord::Pool, self.order.pool.clone());
            let (kind, id) = place();
            let (expected_kind, expected_id) = place();
            match records.put_all_if(
                &scope,
                &[(kind, id, pool)],
                &[(expected_kind, expected_id, Some(stored))],
            ) {
                Ok(_) => return Ok(()),
                Err(error) if error.kind() == RosterErrorKind::Conflict && tries < TRIES => {}
                Err(error) => return Err(format!("the account was not recorded: {error}")),
            }
        }
    }

    /// Writes each key over the value of the secret the account names for it.
    fn replace_keys(&self, vault: &Vault, plan: &Plan, keys: &SignedIn) -> Result<(), String> {
        let settings = self
            .records()?
            .load(&self.state.station_id)
            .map_err(|error| error.to_string())?
            .settings;
        let mut writes = Vec::new();
        for (key, value) in keys.credentials() {
            let provided = plan.account.provided();
            let name = provided
                .and_then(|provided| provided.credential_secrets().get(key))
                .map(String::as_str)
                .or_else(|| plan.account.secret_name())
                .ok_or_else(|| format!("{} names no secret for its {key}", self.reference()))?;
            let secret = settings.loadouts.secret(name);
            let source = secret.source();
            if source.provider != REGISTRY_PROVIDER {
                return Err(format!(
                    "{}'s key is the secret {name:?} of the provider {:?}: change it there",
                    self.reference(),
                    source.provider
                ));
            }
            let held = vault
                .value_info(&source.key)
                .map_err(|error| error.to_string())?
                .ok_or_else(|| format!("the secret {name:?} holds no value here"))?;
            writes.push((source.key.clone(), held, value));
        }
        for (name, held, value) in writes {
            vault
                .write_value(
                    &name,
                    &held.scope,
                    value,
                    SealedExpect::Revision(held.revision),
                    self.now(),
                )
                .map_err(|error| format!("the key was not sealed: {error}"))?;
        }
        Ok(())
    }
}

/// The account's table in its pool's record, for what the sign-in made.
/// A folder under `root` for one sign-in, private to the Station's user as a Mission's home is.
fn sign_in_home(root: &Path) -> std::io::Result<tempfile::TempDir> {
    std::fs::create_dir_all(root)?;
    let home = tempfile::Builder::new()
        .prefix(HOME_PREFIX)
        .tempdir_in(root)?;
    for dir in [root, home.path()] {
        super::accounts::private(dir)?;
    }
    Ok(home)
}

fn account_body(plan: &Plan, signed: &Signed, named: &[(String, String)]) -> Map {
    let mut body = Map::new();
    let Some(provided) = plan.account.provided() else {
        body.set("kind", "harness-login");
        body.set(
            "files",
            List::from_iter(plan.account.login_files().iter().map(String::as_str)),
        );
        return body;
    };
    body.set("provider", provided.provider_id());
    body.set("kind", provided.kind_id());
    let mut settings = signed.settings.clone();
    if plan.account.signs_in() {
        body.set("credentials", "sign-in");
    }
    for (key, name) in named {
        settings.insert(key, Map::from_iter([("secret", name.as_str())]));
    }
    if !settings.is_empty() {
        body.set("settings", settings.value().clone());
    }
    body
}

/// The `[secret.<name>]` record of a key typed into a sign-in for `place`: marked as a credential moved out of an
/// account is, so that it goes when nothing names it any more.
fn secret_record(
    name: &str,
    place: &SecretPlace,
    scope: &Scope,
    operations: &[String],
) -> StoredRecord {
    let mut record = StoredRecord::new()
        .with("provider", REGISTRY_PROVIDER)
        .with("key", name)
        .with("scope", scope.as_str())
        .with("moved_from", place.to_string());
    if !operations.is_empty() {
        record.insert(
            "operations",
            Value::from(List::from_iter(operations.iter().map(String::as_str))),
        );
    }
    record
}

/// Takes back what a sign-in sealed for an account that was not recorded.
fn undo(state: &DaemonState, vault: &Vault, account: &AccountRef, sealed: &Sealed) {
    match sealed {
        Sealed::Login => {
            if let Err(error) = standing::forget(state.intake.as_ref(), account) {
                tracing::error!(%error, "the login of {account}, which is not recorded, was not forgotten");
            }
        }
        Sealed::Secrets(names) => {
            for (name, scope) in names {
                if let Err(error) = vault.remove_value_in(name, scope) {
                    tracing::error!(%error, "the secret {name:?}, which no record names, was not removed");
                }
            }
        }
    }
}

/// Removes the home of a sign-in this Station did not finish, taking back what it had sealed when no record names it.
/// The home stays when that cannot be told, for the next start.
pub(super) fn recover(state: &DaemonState, home: &Path) {
    if let Err(why) = take_back(state, home) {
        tracing::warn!("a sign-in this Station did not finish was not undone: {why}");
        return;
    }
    if let Err(error) = std::fs::remove_dir_all(home) {
        tracing::warn!(%error, "a sign-in's home was not removed");
    }
}

fn take_back(state: &DaemonState, home: &Path) -> Result<(), String> {
    let text = match std::fs::read_to_string(home.join(UNDO)) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    let mut lines = text.lines();
    let (Some(pool), Some(account)) = (lines.next(), lines.next()) else {
        return Ok(());
    };
    let reference = AccountRef::new(pool, account);
    let records = state
        .config
        .provider()
        .ok_or("this Station reads no records")?;
    let read = |record| {
        records
            .definitions(record, &ConfigScope::Global)
            .map_err(|error| error.to_string())
    };
    let secrets: Vec<&str> = lines.collect();
    let vault = state
        .station
        .credentials
        .accounts
        .logins
        .vault()
        .ok_or("this Station has no sealing key")?;
    if secrets.is_empty() {
        let recorded = read(ConfigRecord::Pool)?
            .records
            .iter()
            .find(|(id, _)| id == pool)
            .and_then(|(_, record)| {
                let accounts: &Map = guatiao::TryAsRef::try_as_ref(record.get("account")?)?;
                accounts.get(account).map(|_| ())
            })
            .is_some();
        if !recorded {
            standing::forget(state.intake.as_ref(), &reference)
                .map_err(|error| error.to_string())?;
        }
        return Ok(());
    }
    let recorded: BTreeSet<String> = read(ConfigRecord::Secret)?
        .records
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    for name in secrets.into_iter().filter(|name| !recorded.contains(*name)) {
        let held = vault.value_info(name).map_err(|error| error.to_string())?;
        if let Some(held) = held {
            vault
                .remove_value_in(name, &held.scope)
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

#[cfg(all(test, feature = "sqlite"))]
mod tests;
