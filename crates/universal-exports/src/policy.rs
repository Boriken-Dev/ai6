//! The gateway's own policy layers.
//!
//! The gateway judges what it holds against the one effective policy, as a Station does: the
//! install's shipped policies, the system file beside `unex.cfg` (or the bootstrap's
//! `policies_file`), which holds limits the stored `policies` record cannot go beyond, and the
//! root `policies` record read from the configuration provider. The system file is re-read when
//! its modification time or size changes; the record is followed at the provider's revision. A
//! change that the effective policy refuses is not applied: the policy in force stays, and the
//! refusal is told in the gateway's settings.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ai6::ConfigProvider;
use ai6::directorates::m::config::ConfigSnapshot;
use ai6::directorates::m::policies::check::PolicyCheck;
use ai6::directorates::m::policies::facts::GatewayFacts;
use ai6::directorates::m::policies::{
    EffectivePolicy, Findings, Install, LimitsFile, PoliciesRecord, PolicyError, PolicyLayers,
    SealingFacts, StationFacts, SystemFile, UnexBootstrapKeys,
};
use ai6_diptel::station::{NoticeKind, SettingsNotice, SettingsStatus};

/// What the gateway's settings are judged with besides its records: facts about how this
/// process was started, fixed until it restarts.
#[derive(Clone, Debug, Default)]
pub struct GatewaySubject {
    /// The keys of the bootstrap file it started from.
    pub bootstrap: UnexBootstrapKeys,
    /// How this process runs (the shared Station token, the address its agent link sees, where
    /// public pages are served).
    pub gateway: GatewayFacts,
    /// Its sealing trust, when it pins one.
    pub sealing: SealingFacts,
}

/// The policy layers the gateway holds and the findings of its latest accepted judgement.
#[derive(Debug, Default)]
pub struct GatewayPolicy {
    state: Mutex<State>,
    /// The install the layers are built on; the shipped one when none was given.
    install: Option<Install>,
    /// The policy in force, shared with what checks a moment (a sealing trust judging a
    /// certificate outside its dates) and replaced as the policy is.
    handle: ai6::directorates::m::policies::PolicyHandle,
}

#[derive(Debug, Default)]
struct State {
    system: Option<SystemFile>,
    /// Counts the reads of the system file that changed it, so a cached policy built from an
    /// older read is rebuilt.
    generation: u64,
    subject: GatewaySubject,
    cached: Option<Cached>,
    judged: Option<Judged>,
    /// Why the newest revision or system file was not applied; cleared by one that is.
    problem: Option<String>,
    /// The newest revision the policy refused, with what it said: asked again, it is refused again
    /// and never applied, until a newer revision or a changed system file is judged.
    refused: Option<Refused>,
    /// The rules of the stored record that the system file's limits hold, set aside.
    dropped: Vec<SettingsNotice>,
}

#[derive(Debug)]
struct Refused {
    revision: ai6::ConfigRevision,
    generation: u64,
    lines: Vec<String>,
}

#[derive(Debug)]
struct Cached {
    revision: ai6::ConfigRevision,
    generation: u64,
    effective: Arc<EffectivePolicy>,
}

#[derive(Debug)]
struct Judged {
    revision: ai6::ConfigRevision,
    generation: u64,
    policy: String,
    findings: Findings,
}

impl GatewayPolicy {
    /// A gateway whose system file is `system` (none when there is no file).
    #[must_use]
    pub fn new(system: Option<SystemFile>) -> Self {
        Self {
            state: Mutex::new(State {
                system,
                ..State::default()
            }),
            install: None,
            handle: ai6::directorates::m::policies::PolicyHandle::default(),
        }
    }

    /// The policy in force, as a handle that follows it: for a sealing trust or anything else of
    /// the gateway that checks a moment.
    #[must_use]
    pub fn handle(&self) -> ai6::directorates::m::policies::PolicyHandle {
        self.handle.clone()
    }

    /// A gateway judging with `install` in place of the shipped one: a packager's own policies and
    /// limits, and what a test builds the layers on.
    #[must_use]
    pub fn with_install(install: Install, system: Option<SystemFile>) -> Self {
        Self {
            install: Some(install),
            ..Self::new(system)
        }
    }

    fn install(&self) -> Result<Install, String> {
        match &self.install {
            Some(install) => Ok(install.clone()),
            None => Install::shipped()
                .cloned()
                .map_err(|error| error.to_string()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells what this process was started with, which its settings are judged beside.
    pub fn subject(&self, subject: GatewaySubject) {
        let mut state = self.lock();
        state.subject = subject;
        state.judged = None;
    }

    /// The limits of the system file, none without one.
    #[must_use]
    pub fn limits(&self) -> Option<LimitsFile> {
        self.lock()
            .system
            .as_ref()
            .map(|system| system.limits().clone())
    }

    /// Re-reads the system file when it changed. A file that no longer reads leaves the limits
    /// as they were and is told in [`status`](Self::status).
    fn refresh(state: &mut State) {
        let Some(system) = state.system.as_mut() else {
            return;
        };
        match system.reload_if_changed() {
            Ok(true) => state.generation += 1,
            Ok(false) => {}
            Err(error) => {
                state.problem = Some(format!("the system policy file was not applied: {error}"));
            }
        }
    }

    /// Whether `next` can be the stored `policies` record under the install's and the system
    /// file's limits.
    ///
    /// # Errors
    ///
    /// The first thing that is wrong, naming the layer that holds a key when it is one.
    pub fn check_record(&self, next: &PoliciesRecord) -> Result<(), PolicyError> {
        let limits = {
            let mut state = self.lock();
            Self::refresh(&mut state);
            state.system.as_ref().map(|system| system.limits().clone())
        };
        PolicyLayers::new(
            self.install().map_err(|reason| PolicyError::Document {
                what: "the install".to_owned(),
                reason,
            })?,
            limits,
            PoliciesRecord::default(),
        )?
        .check_record(next)
    }

    /// The policy the gateway judges with now: the install, the system file and the stored
    /// `policies` record of `source` (the shipped `default` when there is none). When the newest
    /// record or system file does not make an acceptable policy, the one in force stays and the
    /// reason is told in [`status`](Self::status).
    ///
    /// # Errors
    ///
    /// A sentence when no policy has been built yet and this one cannot be.
    pub fn effective(
        &self,
        source: Option<&dyn ConfigProvider>,
    ) -> Result<Arc<EffectivePolicy>, String> {
        let mut state = self.lock();
        Self::refresh(&mut state);
        let revision = match source {
            Some(source) => source.revision("").map_err(|error| error.to_string())?,
            None => ai6::ConfigRevision::default(),
        };
        if let Some(cached) = &state.cached
            && cached.revision == revision
            && cached.generation == state.generation
        {
            return Ok(cached.effective.clone());
        }
        let record = match source {
            Some(source) => {
                source
                    .load_degraded("")
                    .map_err(|error| error.to_string())?
                    .settings
                    .policies
            }
            None => PoliciesRecord::default(),
        };
        self.build(&mut state, revision, record)
    }

    fn build(
        &self,
        state: &mut State,
        revision: ai6::ConfigRevision,
        record: PoliciesRecord,
    ) -> Result<Arc<EffectivePolicy>, String> {
        let limits = state.system.as_ref().map(|system| system.limits().clone());
        let built = self.install().and_then(|install| {
            // A rule of the record at a key the system file holds is left out and told, so a
            // limit the machine's administrator adds never keeps the gateway from starting.
            PolicyLayers::new_setting_aside_held(install, limits, record)
                .and_then(|(layers, dropped)| layers.effective().map(|policy| (policy, dropped)))
                .map_err(|error| error.to_string())
        });
        match built {
            Ok((effective, dropped)) => {
                state.dropped = dropped;
                let effective = Arc::new(effective);
                self.handle.set(effective.clone());
                state.cached = Some(Cached {
                    revision,
                    generation: state.generation,
                    effective: effective.clone(),
                });
                state.problem = None;
                Ok(effective)
            }
            Err(error) => match &state.cached {
                Some(cached) => {
                    let kept = cached.effective.clone();
                    state.problem = Some(format!(
                        "revision {} of the configuration was not applied to the gateway's policy: {error}",
                        revision.get()
                    ));
                    // The revision is told once: it is the one in force from now on.
                    if let Some(cached) = state.cached.as_mut() {
                        cached.revision = revision;
                        cached.generation = state.generation;
                    }
                    Ok(kept)
                }
                None => Err(error),
            },
        }
    }

    /// Judges the gateway's own settings in `snapshot` (its `unex` and `registry` records and the
    /// bootstrap and facts it was started with) against the effective policy.
    ///
    /// # Errors
    ///
    /// A sentence when the policy cannot be built or a subject does not read.
    pub fn judge(
        &self,
        source: Option<&dyn ConfigProvider>,
        snapshot: &ConfigSnapshot,
    ) -> Result<(Arc<EffectivePolicy>, Findings), String> {
        let effective = self.effective(source)?;
        let subject = self.lock().subject.clone();
        let findings = Self::judge_under(&effective, &subject, snapshot)?;
        Ok((effective, findings))
    }

    /// The gateway's own settings in `snapshot` judged against `effective`, with what this process
    /// was started with.
    fn judge_under(
        effective: &EffectivePolicy,
        subject: &GatewaySubject,
        snapshot: &ConfigSnapshot,
    ) -> Result<Findings, String> {
        let mut found = Vec::new();
        found.extend(effective.judge_unex_bootstrap(&subject.bootstrap)?.found);
        found.extend(
            effective
                .judge_section("unex", &snapshot.settings.unex)?
                .found,
        );
        found.extend(
            effective
                .judge_section("registry", &snapshot.settings.registry)?
                .found,
        );
        let facts = StationFacts::default()
            .with_unex(&snapshot.settings.unex)
            .with_gateway(subject.gateway.clone())
            .with_sealing(subject.sealing.clone());
        found.extend(effective.judge_facts(&facts)?.found);
        Ok(Findings { found })
    }

    /// The policy `next` would make as the stored `policies` record, under the install's and the
    /// system file's limits, without making it the one in force.
    ///
    /// # Errors
    ///
    /// A sentence when `next` does not make a policy.
    pub fn effective_with(&self, next: &PoliciesRecord) -> Result<Arc<EffectivePolicy>, String> {
        let limits = {
            let mut state = self.lock();
            Self::refresh(&mut state);
            state.system.as_ref().map(|system| system.limits().clone())
        };
        let install = self.install()?;
        PolicyLayers::new(install, limits, next.clone())
            .and_then(|layers| layers.effective())
            .map(Arc::new)
            .map_err(|error| error.to_string())
    }

    /// What the stored configuration of `source` (the global records) would be outside `next` as
    /// the `policies` record, each finding with its response: what a program following the
    /// provider would refuse the day `next` is stored.
    ///
    /// # Errors
    ///
    /// A sentence when `next` does not make a policy, or the stored configuration does not read.
    pub fn stored_under(
        &self,
        next: &PoliciesRecord,
        source: &dyn ConfigProvider,
    ) -> Result<Findings, String> {
        let effective = self.effective_with(next)?;
        let snapshot = source
            .load_degraded("")
            .map_err(|error| error.to_string())?;
        let subject = self.lock().subject.clone();
        let mut found = Vec::new();
        for finding in Self::judge_under(&effective, &subject, &snapshot)?
            .found
            .into_iter()
            .chain(effective.judge_snapshot(&snapshot, None, None)?.found)
        {
            if !found.contains(&finding) {
                found.push(finding);
            }
        }
        Ok(Findings { found })
    }

    /// Judges `snapshot` as the gateway starting on it would, without serving anything or keeping
    /// what it judged: the layers the policy is made of, what was set aside, each finding and why
    /// the judging could not be done. [`PolicyCheck::refused`] says whether the start would stop.
    #[must_use]
    pub fn check(
        &self,
        source: Option<&dyn ConfigProvider>,
        snapshot: &ConfigSnapshot,
    ) -> PolicyCheck {
        let mut check = PolicyCheck::default();
        check.layers.push("install".to_owned());
        {
            let mut state = self.lock();
            Self::refresh(&mut state);
            check.layers.push(match &state.system {
                Some(system) => format!("system {}", system.path().display()),
                None => "no system file".to_owned(),
            });
            if let Some(problem) = &state.problem {
                check.errors.push(problem.clone());
            }
        }
        check.layers.push("record".to_owned());
        match self.judge(source, snapshot) {
            Ok((effective, findings)) => {
                check.policy = effective.name().to_owned();
                check.findings = findings;
                check.notices.extend(self.lock().dropped.iter().cloned());
            }
            Err(error) => check.errors.push(error),
        }
        check
    }

    /// Judges `snapshot` and keeps the findings when none refuses; the newest revision is told
    /// as not applied when one does, and what was kept stays. Returns the findings that refuse.
    pub fn follow(
        &self,
        source: Option<&dyn ConfigProvider>,
        snapshot: &ConfigSnapshot,
    ) -> Vec<String> {
        {
            let mut state = self.lock();
            Self::refresh(&mut state);
            if let Some(refused) = &state.refused
                && refused.revision == snapshot.revision
                && refused.generation == state.generation
            {
                return refused.lines.clone();
            }
            if let Some(judged) = &state.judged
                && judged.revision == snapshot.revision
                && judged.generation == state.generation
            {
                return Vec::new();
            }
        }
        match self.judge(source, snapshot) {
            Ok((effective, findings)) => {
                let refused: Vec<String> = findings
                    .refused()
                    .map(ai6::directorates::m::policies::SettingFinding::refusal_line)
                    .collect();
                let mut state = self.lock();
                if refused.is_empty() {
                    let previous = state.judged.as_ref().map(|judged| judged.findings.clone());
                    log_changes(previous.as_ref(), &findings);
                    state.refused = None;
                    state.judged = Some(Judged {
                        revision: snapshot.revision,
                        generation: state.generation,
                        policy: effective.name().to_owned(),
                        findings,
                    });
                } else {
                    for line in &refused {
                        tracing::error!("{line}");
                    }
                    state.problem = Some(format!(
                        "revision {} was not applied: {}",
                        snapshot.revision.get(),
                        refused.join("; ")
                    ));
                    let generation = state.generation;
                    state.refused = Some(Refused {
                        revision: snapshot.revision,
                        generation,
                        lines: refused.clone(),
                    });
                }
                refused
            }
            Err(error) => {
                let mut state = self.lock();
                state.problem = Some(error.clone());
                let generation = state.generation;
                state.refused = Some(Refused {
                    revision: snapshot.revision,
                    generation,
                    lines: vec![error.clone()],
                });
                vec![error]
            }
        }
    }

    /// Judges the configuration again when the system file changed since the last judgement and
    /// the provider has no newer revision. Returns the findings that refuse.
    pub fn recheck(&self, source: &dyn ConfigProvider) -> Vec<String> {
        {
            let mut state = self.lock();
            Self::refresh(&mut state);
            if state
                .judged
                .as_ref()
                .is_none_or(|judged| judged.generation == state.generation)
            {
                return Vec::new();
            }
        }
        match source.load_degraded("") {
            Ok(snapshot) => self.follow(Some(source), &snapshot),
            Err(error) => vec![error.to_string()],
        }
    }

    /// What the gateway's settings are against the policy in force: the policy's name, what is
    /// outside it, and why a newer revision or system file was not applied.
    #[must_use]
    pub fn status(&self, notices: Vec<SettingsNotice>) -> SettingsStatus {
        let state = self.lock();
        let mut notices = notices;
        notices.extend(state.dropped.iter().cloned());
        if let Some(problem) = &state.problem {
            notices.push(
                SettingsNotice::fallback(NoticeKind::NotApplied, "policies")
                    .detail(problem.clone()),
            );
        }
        match &state.judged {
            Some(judged) => judged.findings.to_wire(&judged.policy, notices),
            None => SettingsStatus {
                policy: state.cached.as_ref().map_or_else(
                    || ai6::directorates::m::policies::DEFAULT_POLICY.to_owned(),
                    |cached| cached.effective.name().to_owned(),
                ),
                findings: Vec::new(),
                notices,
            },
        }
    }
}

/// Logs, at `info`, each finding that was not there before.
fn log_changes(previous: Option<&Findings>, current: &Findings) {
    for finding in &current.found {
        if previous.is_none_or(|previous| !previous.found.contains(finding)) {
            tracing::info!("universal-exports: {}", finding.line());
        }
    }
}

/// `GET /v1/user/policies/effective`: needs `config.read` on `config:policies`. The policy in
/// force (the install's, the system file's limits and the stored `policies` record laid together):
/// each section's rules, with the layer each came from.
pub(crate) async fn effective_view(
    axum::extract::State(gateway): axum::extract::State<crate::Gateway>,
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<ai6::wire::policies::EffectivePolicyView>, crate::ApiError> {
    let person = crate::resolve_user(&gateway, crate::bearer(&headers)?).await?;
    if !crate::resource_action_allowed(
        &gateway,
        person,
        "config:policies".to_owned(),
        "config.read",
    )
    .await?
    {
        return Err(crate::ApiError::refused(
            axum::http::StatusCode::FORBIDDEN,
            "the policies family needs config.read on config:policies".to_owned(),
        ));
    }
    let policy = {
        let gateway = gateway.clone();
        tokio::task::spawn_blocking(move || gateway.effective_policy())
            .await
            .map_err(|_| crate::ApiError::internal())?
            .map_err(|_| crate::ApiError::unavailable())?
    };
    Ok(axum::Json(policy.view()))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use ai6::FileProvider;

    use super::*;

    const REFUSE_RUNS: &str = "[limits.unex.\"gateway.runs\"]\nexpect = \"at_least\"\nvalue = \"8\"\non_unmet = \"refuse\"\n";

    fn unex(dir: &std::path::Path, runs: u32) {
        fs::write(dir.join("unex.toml"), format!("[gateway]\nruns = {runs}\n")).unwrap();
    }

    #[test]
    fn a_refused_revision_stays_refused_until_a_newer_one_arrives() {
        let dir = crate::controls::tests::CaseDir::new();
        let config = dir.path().join("config");
        fs::create_dir(&config).unwrap();
        let system_path = dir.path().join("policies.cfg");
        fs::write(&system_path, REFUSE_RUNS).unwrap();
        let policy = GatewayPolicy::new(Some(SystemFile::read(&system_path).unwrap()));
        let provider = FileProvider::new(&config);
        let source: Option<&dyn ConfigProvider> = Some(&provider);

        unex(&config, 4);
        let first = provider.load_degraded("").unwrap();
        assert!(policy.follow(source, &first).is_empty());

        unex(&config, 64);
        let bad = provider.load_degraded("").unwrap();
        assert_ne!(bad.revision, first.revision);
        let refused = policy.follow(source, &bad);
        assert_eq!(refused.len(), 1, "{refused:?}");
        assert!(refused[0].contains("gateway.runs"), "{refused:?}");
        // The caller keeps the revision it follows from while one is refused, so the provider
        // hands the same one again at each poll: it is refused again, never applied.
        for poll in 0..3 {
            assert_eq!(policy.follow(source, &bad), refused, "poll {poll}");
        }
        assert!(
            policy
                .status(Vec::new())
                .notices
                .iter()
                .any(|notice| notice.kind == NoticeKind::NotApplied
                    && notice.line().contains("was not applied")),
            "{:?}",
            policy.status(Vec::new())
        );

        // A newer revision that stands is applied, and the refusal is gone with it.
        unex(&config, 5);
        let good = provider.load_degraded("").unwrap();
        assert!(policy.follow(source, &good).is_empty());
        assert!(policy.follow(source, &good).is_empty());
        assert!(policy.status(Vec::new()).notices.is_empty());
    }
}
