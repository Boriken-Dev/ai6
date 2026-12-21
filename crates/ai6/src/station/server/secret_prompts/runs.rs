//! A Run's secret tools: one `coqui_acp_secrets::Secrets` per claim, opened when the Run starts,
//! renewed at each change of claimant and ended however the Run ends.
//!
//! The secret never reaches this file: `Secrets` keeps the values and the person's device holds
//! the only key that opens what an Agent asks for. What is here is who the person is (the
//! claimant's device, from [`PromptRelay::claim`]), how a message reaches them
//! ([`PromptRelay::post`]), and what is written down (an audit row per [`Event`], never a value).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::Duration;

use coqui_acp::secret::{
    BINDING_ECDSA, Capability, Form, IdentityId, Prover, RequestParams, RequestReply, ShowDeliver,
    ShowDone, ShowOpen, ShowOpened, Verifier,
};
use coqui_acp_secrets::{
    Approval, Decision, Error, Event, Frontend, Secrets, SessionConfig, SessionTools, Settings,
};

use super::{ActiveClaim, PromptRelay, RelayError};
use crate::directorates::q::sealing::PromptKey;
use crate::station::limits::SecretPromptLimits;
use crate::station::settings_status::SettingsNotice;
use crate::wire::secret_prompts::{AcpMessage, PromptKind};

/// Asks a person whether a secret may be used as an [`Approval`] says, and answers their word.
/// The Station's is green ink (kind `secret-use`); a test stands in.
pub(in crate::station::server) trait UseApprover: Send + Sync {
    /// The person's decision, or why none could be asked.
    ///
    /// # Errors
    ///
    /// The words to report: the request was refused or could not be recorded.
    fn decide(&self, approval: &Approval) -> Result<Decision, String>;
}

/// Writes one audit row: the action (`secret.<what>`) and the target text.
pub(in crate::station::server) type AuditRow = Arc<dyn Fn(&str, String) + Send + Sync>;

/// What opens a Run's secret sessions.
pub(in crate::station::server) struct RunSecretsConfig {
    /// The Run.
    pub(in crate::station::server) run_id: String,
    /// The Run's working directory: the one root a secret may be written under or a command
    /// started in.
    pub(in crate::station::server) roots: Vec<PathBuf>,
    /// The relay of the Station, made afresh at each opening so the certificate it carries is the
    /// one that holds then.
    pub(in crate::station::server) relay:
        Box<dyn Fn() -> Result<Arc<PromptRelay>, String> + Send + Sync>,
    /// The key the Station binds its prompts with.
    pub(in crate::station::server) key: Arc<PromptKey>,
    /// How a use is asked of the person.
    pub(in crate::station::server) approver: Arc<dyn UseApprover>,
    /// `[secret_prompts]` of the `station` record.
    pub(in crate::station::server) limits: SecretPromptLimits,
    /// The crate's settings for the Run.
    pub(in crate::station::server) settings: Settings,
    /// Where an [`Event`] is written.
    pub(in crate::station::server) audit: AuditRow,
}

/// Why a Run has no secret tools.
#[derive(Debug)]
pub(in crate::station::server) enum OpenError {
    /// `[secret_prompts] longest_wait` is not below the crate's `answer_lifetime`: a request would
    /// outlive the answer's binding.
    LongestWait {
        longest_wait: Duration,
        answer_lifetime: Duration,
    },
    /// The Station cannot carry prompts (no prompt key or certificate).
    Station(String),
    /// The session could not be opened.
    Session(Error),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LongestWait {
                longest_wait,
                answer_lifetime,
            } => write!(
                f,
                "station.secret_prompts.longest_wait ({}s) is not below the answer lifetime ({}s)",
                longest_wait.as_secs(),
                answer_lifetime.as_secs()
            ),
            Self::Station(why) => f.write_str(why),
            Self::Session(error) => write!(f, "{error}"),
        }
    }
}

/// Each of `settings` that differs from the crate's default, as a notice the check-in reports as
/// a non-default value.
#[must_use]
pub(in crate::station::server) fn non_defaults(settings: &Settings) -> Vec<SettingsNotice> {
    settings
        .non_defaults()
        .into_iter()
        .map(|entry| {
            SettingsNotice::non_default(
                format!("secret_prompts.{}", entry.setting),
                entry.value,
                entry.default,
            )
        })
        .collect()
}

/// Checks that `limits.longest_wait` is below `settings.answer_lifetime`.
///
/// # Errors
///
/// [`OpenError::LongestWait`].
pub(in crate::station::server) fn check_waits(
    limits: &SecretPromptLimits,
    settings: &Settings,
) -> Result<(), OpenError> {
    if limits.longest_wait.0 < settings.answer_lifetime {
        Ok(())
    } else {
        Err(OpenError::LongestWait {
            longest_wait: limits.longest_wait.0,
            answer_lifetime: settings.answer_lifetime,
        })
    }
}

/// The audit row an [`Event`] is: its action and the names it carries, never a value.
#[must_use]
pub(in crate::station::server) fn event_row(run: &str, event: &Event) -> (&'static str, String) {
    match event {
        Event::Stored { handle, secret, .. } => {
            ("secret.stored", format!("{run} {handle} {secret}"))
        }
        Event::Asked { action, .. } => ("secret.asked", format!("{run} {action:?}")),
        Event::Bypassed { action, .. } => ("secret.bypassed", format!("{run} {action:?}")),
        Event::Answered {
            decision,
            remembered,
            ..
        } => (
            "secret.decided",
            format!("{run} {decision:?} remembered={remembered}"),
        ),
        Event::Wrote { path, .. } => ("secret.wrote", format!("{run} {}", path.display())),
        Event::Ran { command, .. } => ("secret.ran", format!("{run} {command}")),
        Event::Shown { .. } => ("secret.shown", run.to_owned()),
        Event::Recalled { handle, secret, .. } => {
            ("secret.recalled", format!("{run} {handle} {secret}"))
        }
        Event::Ended { cleared, .. } => ("secret.ended", format!("{run} cleared={cleared}")),
        _ => ("secret.event", run.to_owned()),
    }
}

/// The frontend of one claim: the person's device, reached through the Registry.
struct Person {
    run: String,
    relay: Arc<PromptRelay>,
    approver: Arc<dyn UseApprover>,
    /// The claim this frontend answers for; none while no one holds the Run.
    claim: Option<ActiveClaim>,
    /// The host's own identity: what an unclaimed session names, since nothing can answer it.
    own: IdentityId,
    longest_wait: Duration,
    limits: coqui_acp::secret::Limits,
}

/// What a Run no one holds records it was asked: the protocol's method, since the question itself
/// is not known here.
#[derive(serde::Serialize)]
struct Asked {
    method: &'static str,
}

impl Person {
    fn message(value: &impl serde::Serialize) -> AcpMessage {
        let text = serde_json::to_string(value).expect("a coqui-acp message serializes");
        AcpMessage::from_text(text).expect("serialized JSON is JSON text")
    }

    /// The person's answer, as the crate's own `from_value` reads it.
    // typed-boundary: free-form an answer in coqui-acp's secret protocol, read by the crate's own `from_value`
    fn read(answer: &AcpMessage) -> Result<serde_json::Value, Error> {
        // typed-boundary: free-form an answer in coqui-acp's secret protocol, read by the crate's own `from_value`
        serde_json::from_str(answer.as_str())
            .map_err(|_| Error::Frontend("the person's answer is not JSON"))
    }

    fn reason(error: &RelayError) -> Error {
        Error::Frontend(match error {
            RelayError::Unclaimed => "no one holds this Run's secret prompts",
            RelayError::Claimed => "someone holds this Run's secret prompts",
            RelayError::NotAllowed(_) => "the person holds no action that answers this",
            RelayError::TooLarge => "the message is larger than the Station posts",
            RelayError::TooManyPending => "too many prompts of this Run are waiting",
            RelayError::ClaimEnded => "the person's claim ended while the prompt waited",
            RelayError::RunEnded => "the Run ended",
            RelayError::InvalidRun | RelayError::Registry(_) => "the prompt could not be carried",
        })
    }

    /// Carries `message` to the claimant and returns their answer, or `None` when none came in
    /// `wait`.
    fn carry(
        &self,
        kind: PromptKind,
        message: &impl serde::Serialize,
        wait: Duration,
    ) -> Result<Option<AcpMessage>, Error> {
        self.relay
            .post(&self.run, kind, Self::message(message), wait)
            .map_err(|error| Self::reason(&error))
    }
}

impl Frontend for Person {
    fn identity(&self) -> IdentityId {
        self.claim
            .as_ref()
            .map_or(self.own, |claim| IdentityId::of(claim.device.key.spki()))
    }

    fn capability(&self) -> Capability {
        let mut capability = Capability::all();
        capability.bindings = vec![BINDING_ECDSA.to_owned()];
        if let Some(claim) = &self.claim {
            capability.request = claim.capability.request;
            capability.show = claim.capability.show;
        }
        capability
    }

    fn request(&self, params: &RequestParams) -> Result<RequestReply, Error> {
        self.request_within(params, self.longest_wait)?
            .ok_or(Error::Frontend("the person did not answer in time"))
    }

    fn request_within(
        &self,
        params: &RequestParams,
        wait: Duration,
    ) -> Result<Option<RequestReply>, Error> {
        let form = Form::parse_text(&params.context.schema, &self.limits).map_err(Error::from)?;
        if self.claim.is_none() {
            return Err(Error::Frontend("no one holds this Run's secret prompts"));
        }
        let Some(answer) = self.carry(PromptKind::Request, &params.to_value(), wait)? else {
            return Ok(None);
        };
        RequestReply::from_value(&Self::read(&answer)?, |name| {
            form.field(name).is_some_and(|f| f.secret)
        })
        .map(Some)
        .map_err(Error::from)
    }

    fn show_open(&self, open: &ShowOpen) -> Result<ShowOpened, Error> {
        let answer = self
            .carry(PromptKind::ShowOpen, &open.to_value(), self.longest_wait)?
            .ok_or(Error::Frontend("the person did not answer in time"))?;
        ShowOpened::from_value(&Self::read(&answer)?).map_err(Error::from)
    }

    fn show_deliver(&self, deliver: &ShowDeliver) -> Result<ShowDone, Error> {
        let answer = self
            .carry(
                PromptKind::ShowDeliver,
                &deliver.to_value(),
                self.longest_wait,
            )?
            .ok_or(Error::Frontend("the person did not answer in time"))?;
        ShowDone::from_value(&Self::read(&answer)?).map_err(Error::from)
    }

    fn approve(&self, approval: &Approval) -> Result<Decision, Error> {
        self.approver
            .decide(approval)
            .map_err(|_| Error::Frontend("the use could not be put to the person"))
    }

    fn attended(&self) -> bool {
        match &self.claim {
            // No one holds the Run: the Agent is answered `no_one_present` at once, and the Run is
            // listed for a person to claim. What was asked is not known here, so the record names
            // the method only; the person sees the question once they claim and the Agent asks again.
            None => {
                let asked = Asked {
                    method: coqui_acp::secret::REQUEST_METHOD,
                };
                if let Err(error) = self.relay.wanted(&self.run, Self::message(&asked)) {
                    // A claim that appeared since is no failure: the next ask finds it.
                    tracing::debug!(%error, "a Run's want of a claimant was not written");
                }
                false
            }
            Some(held) => self
                .relay
                .claim(&self.run)
                .ok()
                .flatten()
                .is_some_and(|now| now.generation == held.generation && self.relay.attended(&now)),
        }
    }

    fn longest_wait(&self) -> Option<Duration> {
        Some(self.longest_wait)
    }
}

/// What a claim is, for noticing that it changed.
#[derive(Clone, PartialEq, Eq)]
struct ClaimKey {
    generation: u64,
    device: Option<String>,
}

impl ClaimKey {
    fn of(claim: Option<&ActiveClaim>) -> Self {
        Self {
            generation: claim.map_or(0, |claim| claim.generation),
            device: claim.map(|claim| claim.device.id.clone()),
        }
    }
}

struct Open {
    key: ClaimKey,
    secrets: Secrets,
    session: String,
    tools: SessionTools,
}

/// What the watcher sleeps on between two reads of the claim.
type Wake = Arc<(Mutex<()>, Condvar)>;

struct Inner {
    config: RunSecretsConfig,
    /// The session of the claim that stands. Held only to read or swap it: never while the
    /// Registry is read, a session is built or ended, or a person is waited on.
    open: Mutex<Option<Open>>,
    /// One renewal at a time, so a session of an older claim is never installed over a newer one.
    /// Held while the Registry is read and a session built; never across a call or a wait.
    renewing: Mutex<()>,
    stop: AtomicBool,
    wake: Wake,
}

/// The secret tools of one Run.
pub(in crate::station::server) struct RunSecrets {
    inner: Arc<Inner>,
}

impl Inner {
    fn held(&self) -> MutexGuard<'_, Option<Open>> {
        self.open
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Reads the claim and, when it is no longer the one the session was opened on, ends that
    /// session and opens another on the new one.
    fn renew(&self) -> Result<(), OpenError> {
        let _one = self
            .renewing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.stop.load(Ordering::Acquire) {
            return Err(OpenError::Station(
                "the Run's secret session ended".to_owned(),
            ));
        }
        let relay = (self.config.relay)().map_err(OpenError::Station)?;
        let claim = relay
            .claim(&self.config.run_id)
            .map_err(|error| OpenError::Station(error.to_string()))?;
        let key = ClaimKey::of(claim.as_ref());
        if self.held().as_ref().is_some_and(|held| held.key == key) {
            return Ok(());
        }
        let stale = self.held().take();
        if let Some(stale) = stale {
            stale.secrets.end_session(&stale.session);
        }
        let run = self.config.run_id.clone();
        let prover = {
            let signer = Arc::clone(&self.config.key);
            Prover::signing(
                self.config.key.public_key().spki().to_vec(),
                move |message| {
                    signer
                        .sign(message)
                        .map_err(|_| coqui_acp::secret::Error::Key("the prompt key cannot sign"))
                },
            )
            .map_err(|error| OpenError::Session(error.into()))?
        };
        let own = prover.id();
        let mut verifier = Verifier::builder(own);
        if let Some(claim) = &claim {
            verifier = verifier.trust_spki(claim.device.key.spki());
        }
        let audit = Arc::clone(&self.config.audit);
        let secrets = Secrets::builder(prover, verifier.build())
            .settings(self.config.settings.clone())
            .observer(move |event| {
                let (action, target) = event_row(&run, event);
                audit(action, target);
            })
            .build();
        let frontend = Person {
            run: self.config.run_id.clone(),
            relay,
            approver: Arc::clone(&self.config.approver),
            claim,
            own,
            longest_wait: self.config.limits.longest_wait.0,
            limits: self.config.settings.limits,
        };
        let session = format!("{}/{}", self.config.run_id, key.generation);
        let tools = secrets
            .open_session(
                &session,
                SessionConfig::new(Arc::new(frontend), self.config.roots.clone()),
            )
            .map_err(OpenError::Session)?;
        let fresh = Open {
            key,
            secrets,
            session,
            tools,
        };
        let mut open = self.held();
        // `end` sets `stop` before it takes the session, so a session installed here after it is
        // ended here, and one installed before it is ended there.
        if self.stop.load(Ordering::Acquire) {
            drop(open);
            fresh.secrets.end_session(&fresh.session);
            return Err(OpenError::Station(
                "the Run's secret session ended".to_owned(),
            ));
        }
        *open = Some(fresh);
        Ok(())
    }

    fn end(&self) {
        let held = self.held().take();
        if let Some(held) = held {
            held.secrets.end_session(&held.session);
        }
    }
}

impl RunSecrets {
    /// Opens the Run's first session and starts watching the claim.
    ///
    /// # Errors
    ///
    /// [`OpenError`]: why the Run has no secret tools.
    pub(in crate::station::server) fn open(config: RunSecretsConfig) -> Result<Self, OpenError> {
        check_waits(&config.limits, &config.settings)?;
        let inner = Arc::new(Inner {
            config,
            open: Mutex::new(None),
            renewing: Mutex::new(()),
            stop: AtomicBool::new(false),
            wake: Arc::new((Mutex::new(()), Condvar::new())),
        });
        inner.renew()?;
        let (watching, wake) = (Arc::downgrade(&inner), Arc::clone(&inner.wake));
        std::thread::Builder::new()
            .name("secret-claim".to_owned())
            .spawn(move || watch(&watching, &wake))
            .map_err(|error| OpenError::Station(error.to_string()))?;
        Ok(Self { inner })
    }

    /// The tools of the claim that stands now, or none when the Run's sessions could not follow.
    pub(in crate::station::server) fn tools(&self) -> Option<SessionTools> {
        // A caller that acts on a claim looks at the claim first, so a change is never served late.
        if self.inner.renew().is_err() {
            return None;
        }
        self.inner.held().as_ref().map(|held| held.tools.clone())
    }

    /// Ends the Run's session: every secret it held is cleared. Idempotent.
    pub(in crate::station::server) fn end(&self) {
        self.inner.stop.store(true, Ordering::Release);
        self.inner.wake.1.notify_all();
        self.inner.end();
    }
}

impl Drop for RunSecrets {
    fn drop(&mut self) {
        self.end();
    }
}

/// Follows the claim every `[secret_prompts] poll` until the Run's secrets are dropped or ended.
/// The Run's state is held for a read only: the watcher sleeps holding the wake-up alone.
fn watch(inner: &Weak<Inner>, wake: &Wake) {
    loop {
        let poll = {
            let Some(strong) = inner.upgrade() else {
                return;
            };
            if strong.stop.load(Ordering::Acquire) {
                return;
            }
            if strong.renew().is_err() {
                // A claim that cannot be read ends nothing here; the next read tries again.
                tracing::debug!("secret claim of a Run could not be followed");
            }
            strong.config.limits.poll.0
        };
        let guard = wake
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = wake.1.wait_timeout(guard, poll);
    }
}

/// The Runs whose secret tools are open, by Run ID.
#[derive(Default)]
pub(in crate::station::server) struct SecretRuns {
    runs: Mutex<BTreeMap<String, Arc<RunSecrets>>>,
}

impl SecretRuns {
    /// Opens `config`'s Run, replacing any earlier opening of it.
    ///
    /// # Errors
    ///
    /// [`OpenError`].
    pub(in crate::station::server) fn attach(
        &self,
        config: RunSecretsConfig,
    ) -> Result<(), OpenError> {
        let run_id = config.run_id.clone();
        let opened = Arc::new(RunSecrets::open(config)?);
        self.runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(run_id, opened);
        Ok(())
    }

    /// Ends `run_id`'s session, however its Run ended. Its secrets are zeroed here.
    pub(in crate::station::server) fn detach(&self, run_id: &str) {
        let removed = self
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(run_id);
        if let Some(removed) = removed {
            removed.end();
        }
    }

    /// The session of `run_id` now: looked up at each call, so a new claim's session serves.
    #[must_use]
    pub(in crate::station::server) fn session(&self, run_id: &str) -> Option<SessionTools> {
        let held = self
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(run_id)
            .cloned()?;
        held.tools()
    }

    /// How many Runs have secret tools open.
    #[cfg(test)]
    #[must_use]
    pub(in crate::station::server) fn len(&self) -> usize {
        self.runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }
}

/// A frontend that is never asked: it stands in to read the tools the crate offers.
struct Probe {
    own: IdentityId,
    longest_wait: Duration,
}

impl Frontend for Probe {
    fn identity(&self) -> IdentityId {
        self.own
    }

    fn capability(&self) -> Capability {
        let mut capability = Capability::all();
        capability.bindings = vec![BINDING_ECDSA.to_owned()];
        capability
    }

    fn request(&self, _: &RequestParams) -> Result<RequestReply, Error> {
        Err(Error::Frontend("a probe is never asked"))
    }

    fn show_open(&self, _: &ShowOpen) -> Result<ShowOpened, Error> {
        Err(Error::Frontend("a probe is never asked"))
    }

    fn show_deliver(&self, _: &ShowDeliver) -> Result<ShowDone, Error> {
        Err(Error::Frontend("a probe is never asked"))
    }

    fn approve(&self, _: &Approval) -> Result<Decision, Error> {
        Ok(Decision::Deny)
    }

    fn longest_wait(&self) -> Option<Duration> {
        Some(self.longest_wait)
    }
}

/// The tools the crate offers a Run that holds both actions, read from a session of its own so
/// they can be listed before any Run has one.
///
/// # Errors
///
/// [`OpenError`]: the waits do not fit the crate's, or a root is no directory.
pub(in crate::station::server) fn probe(
    limits: &SecretPromptLimits,
    settings: &Settings,
    roots: &[PathBuf],
) -> Result<Vec<coqui_acp_secrets::ToolDefinition>, OpenError> {
    check_waits(limits, settings)?;
    let prover = coqui_acp::secret::unprotected::ecdsa_p256(&(1..=32).collect::<Vec<u8>>())
        .map_err(|error| OpenError::Session(Error::from(error)))?;
    let own = prover.id();
    let secrets = Secrets::builder(prover, Verifier::builder(own).build())
        .settings(settings.clone())
        .build();
    let tools = secrets
        .open_session(
            "probe",
            SessionConfig::new(
                Arc::new(Probe {
                    own,
                    longest_wait: limits.longest_wait.0,
                }),
                roots.to_vec(),
            ),
        )
        .map_err(OpenError::Session)?;
    let definitions = tools.definitions();
    secrets.end_session("probe");
    Ok(definitions)
}
