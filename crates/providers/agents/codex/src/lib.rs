//! Codex app-server JSON-RPC implementation of AI6's AgentHandler contract.

#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]

ai6::guatiao::providers!(CodexHandler);

mod appserver;
mod home;
mod limits;
mod loadout;
mod policy;
mod sandbox;
mod tools;

#[cfg(test)]
mod fixed_tests;

pub use limits::LimitKind as CodexLimitKind;
pub use tools::{KEPT_FEATURES, TOOL_CHECK_ENV};

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use ai6::directorates::m::identity::RunId;
use ai6::directorates::q::terminal::{AgentTerminal, exit_code_text};
use ai6::directorates::section_00::agent::{
    AgentHandler, AgentHandlerOffers, AgentResume, AgentStart, Answer, AssistantMode, ChoiceInfo,
    ModelInfo, RunNetwork, RunRecordFile, RunRecordQuery, SessionInfo, SessionList, StartOptions,
    clearance_reads_only, clearance_runs_commands,
};
use ai6::directorates::section_00::gate::{GateClient, GateVerdict, gate};
use ai6::directorates::section_00::ledger_seed::{
    CODEX, SeedRequest, discard_transcript, new_session_id, write_transcript,
};
use ai6::directorates::section_00::listing;
use ai6::directorates::section_00::loadout::{LoadoutSupport, RunLoadout};
use ai6::directorates::section_00::records;
use ai6::guatiao::library::{Object, ProviderError};
use ai6::guatiao::{FromValue, Provider, Schema, Status, ToValue};
use ai6::{
    AgentEvent, AgentMessage, AgentSession, Bucket, BucketStatus, LIMIT_EVENT, LimitHit, Refill,
    SessionChange, SessionCommand, Spend, UsageReport, UsageSource, UsageSupport, infer_limit,
};
use appserver::{
    CommandInput, Details, Empty, Initialize, Initialized, Item, JsonObject, Message, ModelList,
    Notification, OfThread, Reply, Request, ThreadConfig, ThreadList, ThreadPolicy, WINDOWS,
    Window,
};
use coqui_acp_codex::harness::PlainSpawn;
use coqui_acp_codex::harness::event::{Content, Event as CodexEvent, Outcome, PermissionRequest};
use coqui_acp_codex::harness::mode::Mode as NeutralMode;
use coqui_acp_codex::{
    ClientInfo, CodexLaunch, CodexSession as AppServer, CodexSettings, Error as CodexError,
    ThreadStart,
};
use policy::{ConfigRead, ThreadPermissions};
use serde::Deserialize;
#[cfg(test)]
use serde_json::{Value, json};

use ai6_api::handler_terminal::{Link, TerminalSpawn};

/// The visible models in the app server's answer to `model/list` and their reasoning efforts.
fn models_of(answer: &Reply<ModelList>) -> Answer<Vec<ModelInfo>> {
    let Some(models) = answer.result().and_then(ModelList::models) else {
        return Answer::unknown("this Codex does not list its models");
    };
    let shown: Vec<_> = models
        .filter(|model| model.hidden.copied() != Some(true))
        .collect();
    Answer::listed(
        "Codex's list of models to choose from",
        shown.len(),
        shown
            .into_iter()
            .filter_map(|model| {
                let id = model.model.text().or_else(|| model.id.text())?;
                Some(ModelInfo {
                    name: model
                        .display_name
                        .text()
                        .filter(|name| *name != id)
                        .map(str::to_owned),
                    id: id.to_owned(),
                    description: model.description.text().map(str::to_owned),
                    efforts: model
                        .supported_reasoning_efforts
                        .read()
                        .into_iter()
                        .flatten()
                        .filter_map(|effort| effort.read()?.0.reasoning_effort.text())
                        .map(str::to_owned)
                        .collect(),
                })
            })
            .collect(),
    )
}

/// The efforts of every model, once each, in the order they first appear.
fn efforts_of(models: &Answer<Vec<ModelInfo>>) -> Answer<Vec<ChoiceInfo>> {
    match models {
        Answer::Known { value } => {
            let mut seen: Vec<&str> = Vec::new();
            for effort in value.iter().flat_map(|model| &model.efforts) {
                if !seen.contains(&effort.as_str()) {
                    seen.push(effort);
                }
            }
            Answer::known(seen.into_iter().map(ChoiceInfo::of).collect())
        }
        Answer::Unknown { reason } => Answer::unknown(reason.clone()),
        Answer::NotSupported => Answer::NotSupported,
    }
}

/// The threads in the app server's answer to `thread/list`. An answer that is an error is
/// unknown, saying which Codex was asked (`version`) and what it said.
fn sessions_of(listed: &ThreadList, version: Option<&str>) -> Answer<SessionList> {
    let Some(threads) = listed.threads() else {
        let said = listed.refusal().unwrap_or("no list");
        let which = version.map_or_else(
            || "this Codex".to_owned(),
            |version| format!("Codex {version}"),
        );
        return Answer::unknown(format!("{which} did not list its threads: {said}"));
    };
    Answer::known(SessionList {
        sessions: threads
            .into_iter()
            .filter_map(|thread| {
                Some(SessionInfo {
                    id: thread.id()?.to_owned(),
                    title: thread.title().map(str::to_owned),
                    directory: thread.directory().map(str::to_owned),
                    updated_at: thread.updated_at(),
                })
            })
            .collect(),
        incomplete: listed
            .has_more()
            .then(|| "Codex has more threads than its first page".to_owned()),
    })
}

/// The requests that list what Codex can start with, as the app server takes them.
fn listing_initialize() -> Request<Initialize> {
    Request::new(
        1,
        "initialize",
        Initialize::new("ai6", env!("CARGO_PKG_VERSION")),
    )
}

fn listing_initialized() -> Notification<Empty> {
    Notification::new("initialized", Empty {})
}

fn listing_models() -> Request<Empty> {
    Request::new(2, "model/list", Empty {})
}

fn listing_threads() -> Request<Empty> {
    Request::new(3, "thread/list", Empty {})
}

/// The parameters of `thread/compact/start`: the thread and nothing else.
fn compact_params(thread: &str) -> OfThread<'_> {
    OfThread::new(thread)
}

/// What Codex can start with: its models and their efforts from `model/list`, the harness-neutral
/// modes `coqui-acp-codex` maps to its approval policy and sandbox, its threads from
/// `thread/list`, and no other option.
fn start_options_of(models: Answer<Vec<ModelInfo>>, sessions: Answer<SessionList>) -> StartOptions {
    StartOptions {
        efforts: efforts_of(&models),
        models,
        modes: Answer::known(
            NeutralMode::ALL
                .into_iter()
                .map(|mode| ChoiceInfo {
                    id: mode.id().to_owned(),
                    name: Some(mode.name().to_owned()),
                    description: Some(mode.description().to_owned()),
                })
                .collect(),
        ),
        config: Answer::NotSupported,
        sessions,
    }
}

/// What the handler answers a command or file change approval request of a Run whose loadout sets
/// a sandbox (`escalation_under_sandbox`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::ai6::guatiao, rename_all = "snake_case")]
pub enum EscalationUnderSandbox {
    /// The request is declined before green ink is asked, and the timeline records it.
    #[default]
    #[schema(label = "Refuse: decline the request")]
    Refuse,
    /// The request goes to green ink as it does with no sandbox; an approved command or file
    /// change runs outside the loadout's sandbox.
    #[schema(label = "Allow: ask green ink; an approved command runs outside the sandbox")]
    Allow,
}

/// Codex app-server AgentHandler configuration.
#[derive(Debug, Clone, ToValue, FromValue, Schema)]
#[map(crate = ::ai6::guatiao)]
pub struct CodexConfig {
    /// Executable visible to the AI6-owned terminal environment.
    #[map(default = String::from("codex"))]
    pub executable: String,
    /// Bytes of one line of the app server's output a Run holds before handing over what it
    /// has. Default 67108864 (64 MiB).
    #[map(default = 64 * 1024 * 1024)]
    pub json_line_bytes: u64,
    /// Bytes of one terminal control sequence before it is dropped, from the app server's
    /// output and from the commands of the tool check. Default 64.
    #[map(default = 64)]
    pub csi_bytes: u64,
    /// Bytes an assistant's context file may hold. Default 1048576 (1 MiB).
    #[map(default = 1024 * 1024)]
    pub context_file_bytes: u64,
    /// How many of the last non-JSON lines a failed Run quotes. Default 8.
    #[map(default = 8)]
    pub tail_lines: u64,
    /// Bytes of each of those lines a failed Run quotes. Default 512.
    #[map(default = 512)]
    pub tail_line_bytes: u64,
    /// Milliseconds a closing Run waits for the app server to have exited. Default 2000.
    #[map(default = 2_000)]
    pub close_wait_ms: u64,
    /// Milliseconds the end of the output waits for the app server's exit status. Default 1000.
    #[map(default = 1_000)]
    pub exit_wait_ms: u64,
    /// Milliseconds the app server may take to answer `initialize`. Default 20000.
    #[map(default = 20_000)]
    pub start_timeout_ms: u64,
    /// Milliseconds Codex may take to start a granted MCP server of a Mission's loadout before it
    /// gives up on it; a server that is not `optional` then ends the start as
    /// `loadout-server-missing`. Default 30000.
    #[map(default = 30_000)]
    pub mcp_start_wait_ms: u64,
    /// Milliseconds the app server may take to answer a thread request (`thread/start`,
    /// `thread/resume`, `config/read`). Default 30000.
    #[map(default = 30_000)]
    pub request_timeout_ms: u64,
    /// Milliseconds the sandbox probe of an assistant's scripts may run. Default 60000.
    #[map(default = 60_000)]
    pub sandbox_probe_timeout_ms: u64,
    /// Seconds the answer of that probe stands per executable and configuration environment.
    /// Default 900.
    #[map(default = 900)]
    pub sandbox_probe_lifetime_secs: u64,
    /// Characters of the probe's last output line quoted when the sandbox did not run. Default
    /// 300.
    #[map(default = 300)]
    pub sandbox_error_chars: u64,
    /// On Unix, how many times the process table is read again when the sandbox probe's
    /// process tree is killed. Default 32; Windows ignores it.
    #[map(default = 32)]
    pub tree_scans: u64,
    /// Seconds the tool check's feature list stands for the same Codex, settings and
    /// environment. Default 900.
    #[map(default = 900)]
    pub tool_check_lifetime_secs: u64,
    /// Milliseconds one of the tool check's commands may run. Default 120000.
    #[map(default = 120_000)]
    pub tool_command_timeout_ms: u64,
    /// What a command or file change approval request of a Run whose loadout sets a sandbox
    /// (write roots or network limits) gets: `refuse` (the default) declines it before green
    /// ink is asked and records `codex.escalation_declined` on the timeline; `allow` asks
    /// green ink, and what it approves runs outside that sandbox.
    #[map(default)]
    pub escalation_under_sandbox: EscalationUnderSandbox,
    /// The kinds of allowance whose exhaustion limits the account: `usage_quota`, `rate_limit`,
    /// `credit` and `context_window`, all four by default. An error of a kind not listed is no
    /// limit and the turn goes on as the harness reports it. A refused login (`unauthorized`) is
    /// never one of these: it marks the account as needing a sign-in. A server overloaded or short
    /// of capacity fails the turn. The Station's default policy judges a list other than the
    /// default (`provider:agent/codex` `limit_kinds`).
    #[map(default = limits::default_kinds())]
    pub limit_kinds: Vec<CodexLimitKind>,
}

impl Default for CodexConfig {
    fn default() -> Self {
        Self {
            executable: String::from("codex"),
            json_line_bytes: 64 * 1024 * 1024,
            csi_bytes: 64,
            context_file_bytes: 1024 * 1024,
            tail_lines: 8,
            tail_line_bytes: 512,
            close_wait_ms: 2_000,
            exit_wait_ms: 1_000,
            start_timeout_ms: 20_000,
            request_timeout_ms: 30_000,
            mcp_start_wait_ms: 30_000,
            sandbox_probe_timeout_ms: 60_000,
            sandbox_probe_lifetime_secs: 900,
            sandbox_error_chars: 300,
            tree_scans: 32,
            tool_check_lifetime_secs: 900,
            tool_command_timeout_ms: 120_000,
            escalation_under_sandbox: EscalationUnderSandbox::default(),
            limit_kinds: limits::default_kinds(),
        }
    }
}

impl CodexConfig {
    fn millis(&self, ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// Whether a Run with `loadout` is refused the approval of a command or file change: the
    /// setting says `refuse` and the loadout sets a sandbox.
    fn refuses_escalation(&self, loadout: &RunLoadout) -> bool {
        self.escalation_under_sandbox == EscalationUnderSandbox::Refuse && loadout.sandbox.is_some()
    }
}

/// Starts and resumes Codex through its app-server protocol.
#[derive(Provider)]
#[provider(
    AgentHandler,
    id = "codex",
    name = "Codex",
    crate = ::ai6::guatiao,
    config = CodexConfig
)]
pub struct CodexHandler {
    config: CodexConfig,
}

impl TryFrom<CodexConfig> for CodexHandler {
    type Error = ProviderError;

    fn try_from(config: CodexConfig) -> Result<Self, Self::Error> {
        if config.executable.trim().is_empty() {
            return Err(refuse(
                Status::GUATIAO_ERR_BAD_VALUE,
                "Codex executable is empty",
            ));
        }
        Ok(Self { config })
    }
}

/// The format of Codex's rollout file.
pub const RECORD_FORMAT: &str = "codex-rollout-jsonl";

/// Codex's rollout of the thread `query` names, when it is on this host: `sessions/YYYY/MM/DD/
/// rollout-<time>-<thread>.jsonl` under `CODEX_HOME` (else `~/.codex`).
fn codex_record(query: &RunRecordQuery) -> Option<RunRecordFile> {
    if !records::file_safe(&query.run_id) {
        return None;
    }
    let root = records::configured_dir(&query.environment, "CODEX_HOME", ".codex")?;
    let suffix = format!("-{}.jsonl", query.run_id);
    let path = records::find_file(&root.join("sessions"), 3, &|file| {
        file.starts_with("rollout-") && file.ends_with(&suffix)
    })?;
    Some(RunRecordFile {
        path: path.to_string_lossy().into_owned(),
        format: RECORD_FORMAT.to_owned(),
    })
}

impl AgentHandler for CodexHandler {
    /// `codex app-server` speaks JSON-RPC, one message per line, over standard input and output.
    fn stdio(&self) -> Result<ai6::HarnessStdio, ProviderError> {
        Ok(ai6::HarnessStdio::Json)
    }

    /// `turn/steer` adds to the running turn.
    fn takes_mid_turn_messages(&self) -> Result<bool, ProviderError> {
        Ok(true)
    }

    /// The app server compacts a thread on request (`thread/compact/start`) and opens another
    /// thread on request (`thread/start`), which is a clear that keeps the process.
    fn session_commands(&self) -> Result<ai6::SessionCommands, ProviderError> {
        Ok(ai6::SessionCommands {
            compact: true,
            clear: true,
            unsupported_because: None,
        })
    }

    /// None: this handler gives an assistant's Run the tools of its [`AssistantMode`] and no other.
    fn assistant_tool_limit(&self) -> Result<Option<String>, ProviderError> {
        Ok(None)
    }

    /// None: a thread below `field`, and one at a clearance this handler does not know, has no
    /// command tool and a read-only sandbox, and one at `read` no `apply_patch` either.
    fn clearance_refusal(&self, _clearance: String) -> Result<Option<String>, ProviderError> {
        Ok(None)
    }

    fn read_only_refusal(&self) -> Result<Option<String>, ProviderError> {
        Ok(None)
    }

    fn program(&self) -> Result<Option<String>, ProviderError> {
        Ok(Some(self.config.executable.clone()))
    }

    /// The program Codex starts to run `exec`'s JavaScript (code mode), from its own directory.
    fn companion_programs(&self) -> Result<Vec<String>, ProviderError> {
        Ok(vec![CODE_MODE_HOST_PROGRAM.to_owned()])
    }

    /// The files the package of the executable `program` needs.
    fn companion_files(&self, program: String) -> Result<Vec<String>, ProviderError> {
        Ok(installation_files(Path::new(&program))
            .iter()
            .map(|path| ai6::directorates::section_00::programs::path_text(path))
            .collect())
    }

    /// Codex keeps each thread as a rollout file, one JSON object per line.
    fn run_record(&self, query: RunRecordQuery) -> Result<Option<RunRecordFile>, ProviderError> {
        Ok(codex_record(&query))
    }

    /// The app server's `model/list` and `thread/list`: the models Codex offers the account
    /// behind `environment` (its `CODEX_HOME` login or API key) with the efforts each takes, and
    /// the threads it holds, before any model turn. With no login it answers from the catalog it
    /// ships with, so the list is what Codex offers, not a check of the account. Its modes are
    /// the harness-neutral ones `coqui-acp-codex` maps to an approval policy and a sandbox;
    /// Codex has no other option to choose.
    fn start_options(
        &self,
        environment: std::collections::BTreeMap<String, String>,
    ) -> Result<StartOptions, ProviderError> {
        let start = self.config.millis(self.config.start_timeout_ms);
        let request = self.config.millis(self.config.request_timeout_ms);
        let asked = listing::ask(
            &self.config.executable,
            &["app-server"],
            &environment,
            start + request * 2,
            |harness| {
                harness.send(&listing_initialize())?;
                let initialized = harness
                    .next_where(|line: &JsonObject<Reply<Initialized>>| line.0.answers(1))?;
                harness.send(&listing_initialized())?;
                harness.send(&listing_models())?;
                let models =
                    harness.next_where(|line: &JsonObject<Reply<ModelList>>| line.0.answers(2))?;
                harness.send(&listing_threads())?;
                // A Codex that does not know the method answers an error with no id.
                let threads = harness.next_where(|line: &JsonObject<ThreadList>| {
                    line.0.answers(3) || line.0.is_unidentified_error()
                })?;
                Ok((initialized, models, threads))
            },
        );
        Ok(match asked {
            Ok((initialized, models, threads)) => {
                let version = initialized.0.result().and_then(Initialized::version);
                start_options_of(models_of(&models.0), sessions_of(&threads.0, version))
            }
            Err(reason) => StartOptions {
                models: Answer::unknown(reason.clone()),
                efforts: Answer::unknown(reason.clone()),
                sessions: Answer::unknown(reason),
                ..start_options_of(Answer::NotSupported, Answer::NotSupported)
            },
        })
    }

    /// Codex reports each request's tokens and the account's rate-limit windows as a turn goes,
    /// and its app server answers `account/rateLimits/read` with no turn, so a Station may poll it.
    fn usage_support(&self) -> Result<UsageSupport, ProviderError> {
        Ok(UsageSupport::new(vec![UsageSource::Reported], true))
    }

    /// Starts an app server with `environment`, reads the account's rate limits and ends it: no
    /// thread is opened and no model turn is spent. A Codex that is not signed in with an account
    /// that has allowances is an error, not an empty report.
    fn usage(
        &self,
        environment: std::collections::BTreeMap<String, String>,
    ) -> Result<UsageReport, ProviderError> {
        let mut launch = CodexLaunch::new(std::env::temp_dir());
        launch.executable = self.config.executable.clone().into();
        launch.env = environment
            .into_iter()
            .map(|(name, value)| (name.into(), value.into()))
            .collect();
        launch.clear_env = true;
        let mut settings = CodexSettings::new();
        settings.initialize_timeout = self.config.millis(self.config.start_timeout_ms);
        settings.request_timeout = self.config.millis(self.config.request_timeout_ms);
        let buckets = AppServer::read_account_usage(&launch, &PlainSpawn, settings)
            .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error.to_string()))?;
        let mut report = UsageReport::new();
        report.sources = vec![UsageSource::Reported];
        report.buckets = buckets;
        Ok(report)
    }

    /// Asks Codex to run a command in the sandbox an assistant's scripts would get (`codex
    /// sandbox -P`, no model involved; on Windows MXC), with `environment`; the answer stands
    /// 15 minutes per executable and configuration environment.
    fn assistant_scripts(
        &self,
        environment: std::collections::BTreeMap<String, String>,
    ) -> Result<Option<String>, ProviderError> {
        Ok(sandbox::unavailable(&self.config, &environment))
    }

    fn assistant_skills(&self) -> Result<Option<String>, ProviderError> {
        Ok(Some(NO_SKILL_LIST.to_owned()))
    }

    /// An assistant has no web tool, and its scripts have no network under any policy.
    fn assistant_network(&self) -> Result<Option<String>, ProviderError> {
        Ok(None)
    }

    /// Codex takes stdio MCP servers and filters their tools by name. Its command approvals do
    /// not preserve a Mission loadout's sandbox limits.
    fn loadout_support(&self) -> Result<LoadoutSupport, ProviderError> {
        Ok(loadout::support())
    }

    fn start(
        &self,
        request: AgentStart,
        terminal: Object<dyn AgentTerminal>,
    ) -> Result<Object<dyn ai6::AgentSession>, ProviderError> {
        let gate = station_gate(&request.environment);
        self.start_gated(request, terminal, gate)
    }

    fn resume(
        &self,
        request: AgentResume,
        terminal: Object<dyn AgentTerminal>,
    ) -> Result<Object<dyn ai6::AgentSession>, ProviderError> {
        let profile = scripts_profile(
            &self.config.executable,
            &request.working_directory,
            &request.environment,
            request.assistant.as_ref(),
        );
        let desk = held_to_desk(
            &request.clearance,
            request.answer_only,
            request.assistant.as_ref(),
        );
        refuse_resume_in_theater(
            &request.environment,
            desk || request.answer_only || request.assistant.is_some(),
        )?;
        let gate = station_gate(&request.environment)
            .filter(|_| !(request.answer_only || request.assistant.is_some()));
        let home = answer_only_home(
            &request.environment,
            request.mission_id.as_str(),
            request.answer_only && request.assistant.is_none(),
        )?;
        let environment = thread_environment(home.as_ref(), &request.environment);
        let loadout_overrides = loadout::apply(
            &request.loadout,
            &environment,
            &request.working_directory,
            request.answer_only || request.assistant.is_some() || desk,
            self.config.millis(self.config.mcp_start_wait_ms),
        )?;
        let run = open(Opening {
            config: &self.config,
            terminal,
            cwd: &request.working_directory,
            environment: &environment,
            mode: Mode {
                config: &self.config,
                project_settings: request.project_settings,
                answer_only: request.answer_only || request.assistant.is_some(),
                desk,
                assistant: request.assistant.as_ref(),
                model: request.model.as_deref(),
                profile: profile.as_ref(),
                web: &request.web,
            },
            thread: ThreadStart::Resume(request.run_id.as_str().to_owned()),
            model: request.model.clone(),
            effort: request.effort,
            instructions: None,
            gate,
            restriction: restriction(
                request.answer_only,
                request.assistant.as_ref(),
                desk.then_some(&request.environment),
                clearance_reads_only(&request.clearance),
            ),
            profile: profile.as_ref(),
            loadout_overrides,
            escalation_refused: self.config.refuses_escalation(&request.loadout),
            home,
        })?;
        if let Some(message) = request.message
            && let Err(error) = run.send_message(AgentMessage { text: message })
        {
            let _ = run.close();
            return Err(error);
        }
        Ok(run.into_object())
    }
}

impl AgentHandlerOffers for CodexHandler {}

impl CodexHandler {
    /// Starts a thread whose command approvals `gate` answers.
    fn start_gated(
        &self,
        request: AgentStart,
        terminal: Object<dyn AgentTerminal>,
        gate: Option<Gate>,
    ) -> Result<Object<dyn ai6::AgentSession>, ProviderError> {
        let scripts = Scripts::of(request.assistant.as_ref());
        // Codex 0.164.0 reads skills from its home and the project only: no setting and no
        // `skills/list` root added one, so an overlay's skill is the file a routing line names.
        let mut instructions = request
            .overlays
            .routed_context(&request.initial_context, false);
        let desk = held_to_desk(
            &request.clearance,
            request.answer_only,
            request.assistant.as_ref(),
        );
        if let Some(mode) = &request.assistant {
            instructions.extend(assistant_instructions(
                mode,
                scripts,
                self.config.context_file_bytes,
            )?);
        }
        if desk {
            instructions.push(DESK_READS_NOTHING.to_owned());
        }
        let profile = scripts_profile(
            &self.config.executable,
            &request.working_directory,
            &request.environment,
            request.assistant.as_ref(),
        );
        let gate = gate.filter(|_| !(request.answer_only || request.assistant.is_some()));
        let home = answer_only_home(
            &request.environment,
            request.mission_id.as_str(),
            request.answer_only && request.assistant.is_none(),
        )?;
        let environment = thread_environment(home.as_ref(), &request.environment);
        let loadout_overrides = loadout::apply(
            &request.loadout,
            &environment,
            &request.working_directory,
            request.answer_only || request.assistant.is_some() || desk,
            self.config.millis(self.config.mcp_start_wait_ms),
        )?;
        let mut written: Option<(String, std::path::PathBuf)> = None;
        let thread = if let Some(ledger) = &request.ledger {
            refuse_resume_in_theater(
                &request.environment,
                desk || request.answer_only || request.assistant.is_some(),
            )?;
            let codex_home = records::configured_dir(&environment, "CODEX_HOME", ".codex")
                .ok_or_else(|| {
                    refuse(
                        Status::GUATIAO_ERR_INTERNAL,
                        "Codex's home directory (`CODEX_HOME` or `HOME`) is not set",
                    )
                })?;
            let session = ledger.session.clone().unwrap_or_else(new_session_id);
            let document = &ledger.document;
            write_transcript(
                document,
                &SeedRequest::new(CODEX, &request.working_directory, &session),
                &codex_home,
            )
            .map_err(|why| refuse(Status::GUATIAO_ERR_BAD_VALUE, why))?;
            written = Some((session.clone(), codex_home));
            ThreadStart::Resume(session)
        } else {
            ThreadStart::New
        };
        let started = open(Opening {
            config: &self.config,
            terminal,
            cwd: &request.working_directory,
            environment: &environment,
            mode: Mode {
                config: &self.config,
                project_settings: request.project_settings,
                answer_only: request.answer_only || request.assistant.is_some(),
                desk,
                assistant: request.assistant.as_ref(),
                model: request.model.as_deref(),
                profile: profile.as_ref(),
                web: &request.web,
            },
            thread,
            model: request.model.clone(),
            effort: request.effort,
            instructions: (!instructions.is_empty()).then(|| instructions.join("\n\n")),
            gate,
            restriction: restriction(
                request.answer_only,
                request.assistant.as_ref(),
                desk.then_some(&request.environment),
                clearance_reads_only(&request.clearance),
            ),
            profile: profile.as_ref(),
            loadout_overrides,
            escalation_refused: self.config.refuses_escalation(&request.loadout),
            home,
        });
        let forget = |written: &Option<(String, std::path::PathBuf)>| {
            if let Some((session, home)) = written {
                discard_transcript(CODEX, session, home);
            }
        };
        let run = match started {
            Ok(run) => run,
            Err(error) => {
                forget(&written);
                return Err(error);
            }
        };
        if !request.prompt.is_empty()
            && let Err(error) = run.send_message(AgentMessage {
                text: request.prompt,
            })
        {
            let _ = run.close();
            forget(&written);
            return Err(error);
        }
        Ok(run.into_object())
    }
}

/// The home an answer-only thread runs with, `None` for any other thread. An assistant keeps the
/// home it is configured with: it is a standing conversation, not a one-off answer.
fn answer_only_home(
    environment: &std::collections::BTreeMap<String, String>,
    mission: &str,
    answer_only: bool,
) -> Result<Option<home::AnswerOnlyHome>, ProviderError> {
    if !answer_only {
        return Ok(None);
    }
    home::AnswerOnlyHome::prepare(environment, mission)
        .map(Some)
        .map_err(|error| {
            refuse(
                Status::GUATIAO_ERR_INTERNAL,
                format!("could not make the home of an answer-only Codex thread: {error}"),
            )
        })
}

/// The environment a thread runs with: the Run's, with `home` as `CODEX_HOME` when it has one.
fn thread_environment(
    home: Option<&home::AnswerOnlyHome>,
    environment: &std::collections::BTreeMap<String, String>,
) -> std::collections::BTreeMap<String, String> {
    home.map_or_else(|| environment.clone(), |home| home.environment(environment))
}

/// What a `desk` thread is told: Codex reads files through commands, and it has none, so what it
/// writes down about the checkout is not from reading it.
const DESK_READS_NOTHING: &str = "This conversation has no tool that reads a file, so you cannot \
     read the checkout: work from the brief and the AI6 tools only, and say in what you submit \
     which files you would have read and could not.";

/// What a restricted (answer-only, assistant or `desk`) thread may use besides answering.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Restriction {
    /// The MCP servers whose tools it may call.
    servers: Vec<String>,
    /// Whether it may run commands: an assistant with scripts.
    commands: bool,
    /// Whether it may change files through Codex's own patch tool: an assistant with scripts
    /// and directories to write, or a `desk` thread working on the Station's disk.
    file_changes: bool,
    /// Whether Codex asks before each change, and only one inside the working directory is
    /// accepted: a `desk` thread, with or without a green ink gate.
    asks_file_changes: bool,
}

/// Whether a Mission's thread at `clearance` is held to `desk`: answer-only and assistant threads
/// have limits of their own.
fn held_to_desk(clearance: &str, answer_only: bool, assistant: Option<&AssistantMode>) -> bool {
    !answer_only && assistant.is_none() && !clearance_runs_commands(clearance)
}

/// AI6's own MCP servers a Run's environment names, as [`app_server_argv`] configures them.
fn station_servers(environment: &std::collections::BTreeMap<String, String>) -> Vec<String> {
    [
        ("ai6-cables", "AI6_CABLE_MCP"),
        ("ai6-theater", "AI6_THEATER_MCP"),
    ]
    .iter()
    .filter(|(_, prefix)| {
        environment.contains_key(&format!("{prefix}_URL"))
            && environment.contains_key(&format!("{prefix}_TOKEN"))
    })
    .map(|(server, _)| (*server).to_owned())
    .collect()
}

/// What a restricted thread may use, `None` for a thread that is not restricted. `desk` is the
/// environment of a thread held to `desk`; `reads_only` holds it further, to reading until its plan
/// passes: no file change at all, so a patch ends the thread.
fn restriction(
    answer_only: bool,
    assistant: Option<&AssistantMode>,
    desk: Option<&std::collections::BTreeMap<String, String>>,
    reads_only: bool,
) -> Option<Restriction> {
    if let Some(environment) = desk {
        let changes = !is_remote_hands(environment) && !reads_only;
        return Some(Restriction {
            servers: station_servers(environment),
            commands: false,
            file_changes: changes,
            asks_file_changes: changes,
        });
    }
    match assistant {
        Some(mode) => {
            let commands = Scripts::of(Some(mode)) != Scripts::None;
            Some(Restriction {
                servers: mode
                    .mcp_servers
                    .iter()
                    .map(|server| server.name.clone())
                    .collect(),
                commands,
                file_changes: commands && (mode.unsandboxed || !mode.files.is_empty()),
                asks_file_changes: false,
            })
        }
        None => answer_only.then(Restriction::default),
    }
}

/// Where an assistant's scripts run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scripts {
    /// No scripts: no interpreter, or no assistant.
    None,
    /// In Codex's sandbox, under [`sandbox::PROFILE`].
    Sandboxed,
    /// Without a sandbox (`AssistantMode::unsandboxed`).
    Unsandboxed,
}

impl Scripts {
    fn of(assistant: Option<&AssistantMode>) -> Self {
        match assistant {
            Some(mode) if !mode.interpreters.is_empty() && mode.unsandboxed => Self::Unsandboxed,
            Some(mode) if !mode.interpreters.is_empty() => Self::Sandboxed,
            _ => Self::None,
        }
    }
}

/// Why this handler loads no skill for an assistant.
const NO_SKILL_LIST: &str = "Codex has no list of allowed skills: it loads the skills of the \
                             project, of the user's home directory and of the system, and its own \
                             bundled ones";

/// The developer instructions an assistant thread gets besides its initial context: the text
/// of its `context_file`, and what it cannot do here that its mode suggests it could.
fn assistant_instructions(
    mode: &AssistantMode,
    scripts: Scripts,
    context_file_bytes: u64,
) -> Result<Vec<String>, ProviderError> {
    let mut parts = Vec::new();
    if let Some(file) = &mode.context_file {
        let size = std::fs::metadata(file)
            .map_err(|error| {
                refuse(
                    Status::GUATIAO_ERR_BAD_VALUE,
                    format!("context file: {error}"),
                )
            })?
            .len();
        if size > context_file_bytes {
            return Err(refuse(
                Status::GUATIAO_ERR_BAD_VALUE,
                format!("the context file holds {size} bytes, more than {context_file_bytes}"),
            ));
        }
        let text = std::fs::read_to_string(file).map_err(|error| {
            refuse(
                Status::GUATIAO_ERR_BAD_VALUE,
                format!("context file: {error}"),
            )
        })?;
        parts.push(text);
    }
    if scripts == Scripts::None && !mode.files.is_empty() {
        parts.push(
            "You have no file tools in this conversation: you cannot create or change files, \
             your memory among them. Say so when the person asks you to save or remember \
             something."
                .to_owned(),
        );
    }
    if scripts == Scripts::Sandboxed && !mode.network.reaches_nothing() {
        eprintln!(
            "ai6: warning: Moneypenny's scripts run with no network under Codex: its app server enforces \
             no host list for them, so they get none"
        );
        parts.push(
            "Your scripts have no network access in this conversation: say so when the person \
             asks for something that needs it."
                .to_owned(),
        );
    }
    Ok(parts)
}

/// Decides whether a command Codex asks to run may go ahead, given its working directory.
type Gate = Arc<dyn Fn(&str, Option<&Path>) -> GateVerdict + Send + Sync>;

/// The green ink gate asking the Run's Station through its Cable endpoint. A Run with
/// no endpoint cannot ask for green ink at all, so it has no gate, as with Claude Code.
fn station_gate(environment: &std::collections::BTreeMap<String, String>) -> Option<Gate> {
    let client = GateClient::from_environment(environment)?;
    Some(Arc::new(move |command, cwd| {
        gate(command, cwd, Some(&client))
    }))
}

/// When the thread asks before running a command. Answer-only, or in remote-hands mode, it
/// never asks (its sandbox is read-only, and in remote-hands mode the Station gates
/// `theater_run`); with a green ink gate it asks (`untrusted`) for every command outside
/// Codex's own list of safe reads, so the gate sees each one.
/// An assistant with scripts never asks either, and runs them in the sandbox its app server's
/// profile describes (no `sandbox` here: Codex does not combine the two), or with none when
/// unsandboxed. A `desk` thread has no command to ask about; `untrusted` over a read-only sandbox
/// makes Codex 0.164.0 ask about each patch, so the handler decides where it lands.
fn set_approval_policy(
    params: &mut ThreadPolicy,
    environment: &std::collections::BTreeMap<String, String>,
    answer_only: bool,
    scripts: Scripts,
    desk: bool,
) {
    if answer_only {
        restrict_to_answer_only(params);
        match scripts {
            Scripts::None => {}
            Scripts::Sandboxed => params.sandbox = None,
            Scripts::Unsandboxed => params.sandbox = Some("danger-full-access"),
        }
    } else if is_remote_hands(environment) {
        restrict_to_remote_hands(params);
    } else if desk {
        params.sandbox = Some("read-only");
        params.approval_policy = Some("untrusted");
    } else if GateClient::from_environment(environment).is_some() {
        params.approval_policy = Some("untrusted");
    }
}

/// Everything `open` needs to start a thread.
struct Opening<'a> {
    config: &'a CodexConfig,
    terminal: Object<dyn AgentTerminal>,
    cwd: &'a str,
    environment: &'a std::collections::BTreeMap<String, String>,
    mode: Mode<'a>,
    thread: ThreadStart,
    model: Option<String>,
    effort: Option<String>,
    /// The developer instructions of a new thread.
    instructions: Option<String>,
    gate: Option<Gate>,
    /// For a restricted (answer-only, assistant or `desk`) thread, what it may use.
    restriction: Option<Restriction>,
    profile: Option<&'a sandbox::Profile>,
    /// App-server arguments for the Mission's loadout MCP servers and tool filters.
    loadout_overrides: Vec<String>,
    /// Whether a command or file change approval request is declined without asking green ink:
    /// the loadout sets a sandbox and `escalation_under_sandbox` is `refuse`.
    escalation_refused: bool,
    /// The home an answer-only thread runs with, released when the Run closes.
    home: Option<home::AnswerOnlyHome>,
}

/// The program Codex starts, from the directory of its own executable, to run `exec`'s JavaScript.
/// Codex 0.164.0 offers a model it has code mode for only `functions.exec`, which also reaches the
/// MCP servers' tools, and every `exec` fails with `failed to spawn code-mode host` when this
/// program is not there.
const CODE_MODE_HOST_PROGRAM: &str = "codex-code-mode-host";

/// Whether the thread `mode` describes is given the tools code mode runs. An answer-only thread
/// with no scripts has every tool switched off, code mode with them ([`tools`]); every other
/// thread reaches its shell and its MCP tools through `exec`, for a model that has code mode.
fn needs_code_mode_host(mode: &Mode<'_>) -> bool {
    !mode.answer_only || Scripts::of(mode.assistant) != Scripts::None
}

/// The file, in the directory above the executable's own, that names what a Codex package holds.
const PACKAGE_FILE: &str = "codex-package.json";

/// Where a Codex package keeps its resources (`bwrap` among them on Linux) when its
/// [`PACKAGE_FILE`] does not say.
const RESOURCES_DIR: &str = "codex-resources";

/// The directory of a Codex package that holds the tools it puts on the model's `PATH`.
const PACKAGE_PATH_DIR: &str = "codex-path";

/// What a package's [`PACKAGE_FILE`] says of it, as far as the handler judges it.
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct PackageLayout {
    /// The exec server, relative to the package's directory.
    exec_server: Option<String>,
    /// The resources directory, relative to the package's directory.
    resources_dir: Option<String>,
}

/// The files the Codex package the executable `program` belongs to needs besides the code-mode
/// host: its [`PACKAGE_FILE`], the exec server that file names, and on Linux `bwrap` in its
/// resources, which Codex runs its sandbox with. An executable that is not in a package (it has
/// none of these directories above it) is judged by none, so an older layout is not refused.
fn installation_files(program: &Path) -> Vec<std::path::PathBuf> {
    let Some(root) = program.parent().and_then(Path::parent) else {
        return Vec::new();
    };
    let package = root.join(PACKAGE_FILE);
    let layout: PackageLayout = std::fs::read(&package)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let resources = root.join(layout.resources_dir.as_deref().unwrap_or(RESOURCES_DIR));
    if !(package.is_file() || resources.is_dir() || root.join(PACKAGE_PATH_DIR).is_dir()) {
        return Vec::new();
    }
    let mut files = vec![package];
    files.extend(layout.exec_server.map(|path| root.join(path)));
    if cfg!(target_os = "linux") {
        files.push(resources.join("bwrap"));
    }
    files
}

/// Refuses a thread that `needs` Codex's tools when the Codex `executable` resolves to, as
/// `environment` finds it, lacks the code-mode host beside it or a file its package needs
/// ([`installation_files`]): the thread would run, and every tool call it made would fail. Every
/// missing path is named. An executable not found from here is not judged.
fn refuse_without_installation(
    executable: &str,
    environment: &std::collections::BTreeMap<String, String>,
    needs: bool,
) -> Result<(), ProviderError> {
    use ai6::directorates::section_00::programs::{
        missing_companion, missing_files, resolve_program,
    };
    if !needs {
        return Ok(());
    }
    let mut missing: Vec<_> = missing_companion(executable, CODE_MODE_HOST_PROGRAM, environment)
        .into_iter()
        .collect();
    if let Some(found) = resolve_program(executable, environment) {
        let files: Vec<String> = installation_files(&found)
            .iter()
            .map(|path| ai6::directorates::section_00::programs::path_text(path))
            .collect();
        missing.extend(missing_files(&found, &files));
    }
    if missing.is_empty() {
        return Ok(());
    }
    let said: Vec<String> = missing.iter().map(ToString::to_string).collect();
    Err(refuse(
        Status::GUATIAO_ERR_UNSUPPORTED,
        format!(
            "Codex's installation is incomplete: {}. Without it every `exec` call of the thread \
             fails and the thread can run no command or MCP tool; install the Codex package that \
             holds it, from the same release as the executable",
            said.join("; ")
        ),
    ))
}

/// Starts the app server on the Station's terminal and opens the thread, through
/// `coqui-acp-codex`.
fn open(opening: Opening<'_>) -> Result<CodexRun, ProviderError> {
    refuse_without_installation(
        &opening.config.executable,
        opening.environment,
        needs_code_mode_host(&opening.mode),
    )?;
    let Opening {
        config,
        terminal,
        cwd,
        environment,
        mode,
        thread,
        model,
        effort,
        instructions,
        gate,
        restriction,
        profile,
        loadout_overrides,
        escalation_refused,
        home,
    } = opening;
    let scripts = Scripts::of(mode.assistant);
    let (mut argv, weakening) = prepare(&terminal, &config.executable, cwd, environment, mode)?;
    let granted = loadout_overrides
        .iter()
        .any(|setting| setting.starts_with("mcp_servers."));
    argv.extend(loadout_overrides);
    let mut policy = ThreadPolicy::default();
    set_approval_policy(
        &mut policy,
        environment,
        mode.answer_only,
        scripts,
        mode.desk,
    );
    let mut launch = CodexLaunch::new(cwd);
    launch.executable = config.executable.clone().into();
    launch.thread = thread;
    launch.model = model;
    launch.effort = effort;
    launch.developer_instructions = instructions;
    launch.approval_policy = policy.approval_policy.map(str::to_owned);
    launch.sandbox = policy.sandbox.map(str::to_owned);
    if let Some(settings) = &policy.config {
        launch.thread_config = serde_json::to_value(settings)
            .ok()
            .and_then(|settings| settings.as_object().cloned())
            .unwrap_or_default();
    }
    launch.extra_args = argv.iter().skip(2).map(OsString::from).collect();
    if !mode.desk && !mode.answer_only {
        launch.environment = native_environment(environment);
    }
    launch.client_info = ClientInfo::new("ai6", env!("CARGO_PKG_VERSION"));

    let link = Arc::new(Link::default());
    let shared = Arc::new(Shared::new(
        gate,
        restriction,
        scripts != Scripts::None,
        Path::new(cwd).to_path_buf(),
        Arc::clone(&link),
        escalation_refused,
    ));
    shared.weakened(weakening);

    let mut settings = session_settings(config);
    if granted {
        // The thread's start answers only once its servers came up or gave up, so Codex's own word on
        // one that did not arrives before the request is given up on.
        settings.request_timeout += config.millis(config.mcp_start_wait_ms);
    }
    {
        let shared = Arc::clone(&shared);
        let kinds = config.limit_kinds.clone();
        settings.on_line = Some(Arc::new(move |raw| {
            let message = JsonObject::<Message>::deserialize(raw)
                .map(|object| object.0)
                .unwrap_or_default();
            shared.line(&message, |hint| {
                let reading = limits::read(raw, hint, &kinds);
                DriverEvent {
                    limit: reading.limit,
                    cap_refusal: (message.method() == Some("error"))
                        .then(|| {
                            reading
                                .failure
                                .or_else(|| CapError::deserialize(raw).ok()?.params.into_text())
                        })
                        .flatten(),
                    data: serde_json::to_vec(raw).ok(),
                }
            })
        }));
    }
    if let Some(profile) = profile {
        let (config_check, thread_check) = (profile.clone(), profile.clone());
        settings.check_config = Some(Arc::new(move |result| {
            let result = JsonObject::<ConfigRead>::deserialize(result).map(|object| object.0);
            config_check.check_config(&result.unwrap_or_default())
        }));
        settings.check_thread = Some(Arc::new(move |result| {
            let result =
                JsonObject::<ThreadPermissions>::deserialize(result).map(|object| object.0);
            thread_check.check_thread(&result.unwrap_or_default())
        }));
    }
    let mut limits = ai6::station::limits::TerminalOutputLimits::default();
    limits.json_line_bytes = ai6::Limit::at(config.json_line_bytes);
    limits.csi_bytes = ai6::Limit::at(config.csi_bytes);
    let spawner = TerminalSpawn {
        terminal,
        environment: environment.clone(),
        limits,
        link,
        launch_environment: false,
    };
    let sink = Arc::clone(&shared);
    let session = AppServer::start(&launch, &spawner, settings, move |event| sink.tell(event))
        .map_err(started_with)?;
    // The thread was opened with the model; a turn names none of its own.
    session.set_model(None);
    let thread_id = RunId::try_from(session.thread())
        .map_err(|error| refuse(Status::GUATIAO_ERR_BAD_VALUE, error))?;
    let session = Arc::new(session);
    *lock(&shared.session)? = Arc::downgrade(&session);
    Ok(CodexRun {
        session,
        shared,
        thread_id: Mutex::new(thread_id),
        request_wait: config.millis(config.request_timeout_ms),
        home,
    })
}

/// The app server's settings from the agent's configuration. `resume_unconfirmed_environment` stays at its
/// default (off): a thread opened again with a host-given environment is refused rather than run unconfirmed.
fn session_settings(config: &CodexConfig) -> CodexSettings {
    let mut settings = CodexSettings::new();
    settings.max_line = config.json_line_bytes;
    settings.tail_lines = usize::try_from(config.tail_lines).unwrap_or(usize::MAX);
    settings.tail_line_bytes = usize::try_from(config.tail_line_bytes).unwrap_or(usize::MAX);
    settings.initialize_timeout = config.millis(config.start_timeout_ms);
    settings.request_timeout = config.millis(config.request_timeout_ms);
    settings.exit_wait = config.millis(config.exit_wait_ms);
    settings.close_wait = config.millis(config.close_wait_ms);
    settings.list_models = false;
    settings.version_wait = Duration::ZERO;
    settings
}

/// What a failed start was, in AI6's terms.
fn started_with(error: CodexError) -> ProviderError {
    match error {
        CodexError::Refused(why) => refuse(Status::GUATIAO_ERR_UNSUPPORTED, why),
        CodexError::Timeout { .. } => {
            refuse(Status::GUATIAO_ERR_INTERNAL, "Codex app-server timed out")
        }
        CodexError::Harness(why) if why.ends_with("not the one requested") => refuse(
            Status::GUATIAO_ERR_BAD_VALUE,
            "Codex resumed a different thread than requested",
        ),
        other => {
            let words = other.to_string();
            match server_missing(&words) {
                Some(missing) => refuse(Status::GUATIAO_ERR_INTERNAL, missing),
                None => refuse(Status::GUATIAO_ERR_INTERNAL, polished(&words)),
            }
        }
    }
}

/// What Codex says when a server its thread needs does not come up, as the Run's
/// `loadout-server-missing`.
fn server_missing(words: &str) -> Option<String> {
    const SAID: &str = "required MCP servers failed to initialize";
    let at = words.find(SAID)?;
    let rest = words[at + SAID.len()..].trim_start_matches([':', ' ']);
    Some(format!(
        "{}: MCP server did not attach: Codex reports it failed to initialize: {rest}",
        ai6::SERVER_MISSING
    ))
}

/// An exit reason in the words of a Run: how the driver words it, with a negative exit code also
/// as Windows names it.
fn polished(reason: &str) -> String {
    let mut text = reason
        .replace("before completing the session", "before completing the Run")
        .replace("closed its output", "closed its terminal");
    const CODE: &str = "exited with code ";
    if let Some(at) = text.find(CODE) {
        let start = at + CODE.len();
        let digits = text[start..]
            .char_indices()
            .find(|(index, c)| !(c.is_ascii_digit() || (*index == 0 && *c == '-')))
            .map_or(text.len(), |(index, _)| start + index);
        if let Ok(code) = text[start..digits].parse::<i64>() {
            text.replace_range(start..digits, &exit_code_text(code));
        }
    }
    text
}

/// What a Run's reader thread and its caller share.
struct Shared {
    gate: Option<Gate>,
    events: Mutex<VecDeque<AgentEvent>>,
    arrived: Condvar,
    /// The events of approval requests, told once the request is answered, after the events the
    /// answer itself gave.
    held: Mutex<Vec<AgentEvent>>,
    /// The latest quota window the account reported as used up.
    exhausted: Mutex<Option<LimitHit>>,
    /// What the thread's requests have used since this process started: Codex reports each
    /// request, and its own running total survives a resume.
    spent: Mutex<Spend>,
    /// For a restricted (answer-only, assistant or `desk`) thread, what it may use.
    restricted: Option<Restriction>,
    /// Whether a command it starts is reported as the tool `exec_command`: an assistant with
    /// scripts, whose commands may read any file of her working directory and, unsandboxed,
    /// reach any host.
    reports_commands: bool,
    /// Set once a restricted thread used a tool it may not, and was ended.
    tripped: AtomicBool,
    /// The command of each command execution item the thread started, by item id.
    started: Mutex<HashMap<String, String>>,
    /// The paths of each file change item the thread started, by item id.
    started_changes: Mutex<HashMap<String, Vec<String>>>,
    /// Where a file change is the Mission's own work.
    working_directory: std::path::PathBuf,
    /// Set once the end of the app server was reported as a `failed` event.
    ended_reported: AtomicBool,
    /// Whether a command or file change approval request is declined before green ink is asked
    /// (`escalation_under_sandbox` is `refuse` and the loadout sets a sandbox).
    escalation_refused: bool,
    link: Arc<Link>,
    session: Mutex<Weak<AppServer>>,
    /// The thread's context size as the app server last said it, and what a compaction in
    /// flight started from.
    context: Mutex<Context>,
    steering: Mutex<Steering>,
}

/// The running turn and what was steered into it.
#[derive(Default)]
struct Steering {
    /// The turn's ID, as `turn/started` said it; `None` with none running.
    turn: Option<String>,
    /// The words no item of the thread holds yet, as (ID, text).
    waiting: Vec<(String, String)>,
}

/// What `thread/tokenUsage/updated` says of the thread's context, kept to tell a compaction's
/// tokens before and after.
#[derive(Default)]
struct Context {
    /// The tokens of the latest request, which is the context it held.
    latest: Option<u64>,
    /// Set from `item/started` of a `contextCompaction` to its `item/completed`: the tokens
    /// held when it began.
    compacting: Option<Option<u64>>,
    /// Whether the Station asked for the compaction in flight, or for the next one to come.
    asked: bool,
    /// Whether a compaction finished since the Station asked.
    done: bool,
}

fn failed(reason: String) -> AgentEvent {
    AgentEvent {
        kind: "failed".to_owned(),
        text: Some(reason),
        data: None,
        limit: None,
        tools: Vec::new(),
        report: None,
    }
}

impl Shared {
    fn new(
        gate: Option<Gate>,
        restricted: Option<Restriction>,
        reports_commands: bool,
        working_directory: std::path::PathBuf,
        link: Arc<Link>,
        escalation_refused: bool,
    ) -> Self {
        Self {
            gate,
            events: Mutex::new(VecDeque::new()),
            arrived: Condvar::new(),
            held: Mutex::new(Vec::new()),
            exhausted: Mutex::new(None),
            spent: Mutex::new(Spend::new("")),
            restricted,
            reports_commands,
            tripped: AtomicBool::new(false),
            started: Mutex::default(),
            started_changes: Mutex::default(),
            working_directory,
            ended_reported: AtomicBool::new(false),
            escalation_refused,
            link,
            session: Mutex::new(Weak::new()),
            context: Mutex::default(),
            steering: Mutex::default(),
        }
    }

    /// What a message says of a compaction, as the events that report it, in order. A
    /// compaction is one `contextCompaction` item in a turn of its own, whether the Station asked
    /// for it or Codex began it; the tokens after are the thread's last count in the turn.
    /// A turn the Station asked to compact that ends with no compaction reports why.
    fn compaction(&self, message: &Message) -> Vec<AgentEvent> {
        let Ok(mut context) = self.context.lock() else {
            return Vec::new();
        };
        let method = message.method();
        let item = message.item_kind();
        match (method, item) {
            (Some("thread/tokenUsage/updated"), _) => {
                if let Some(last) = message.context_tokens() {
                    context.latest = Some(last);
                }
                Vec::new()
            }
            (Some("item/started"), Some("contextCompaction")) => {
                context.compacting = Some(context.latest);
                Vec::new()
            }
            (Some("item/completed"), Some("contextCompaction")) => {
                let before = context.compacting.take().flatten();
                let trigger = if context.asked { "manual" } else { "auto" };
                context.done = true;
                vec![
                    SessionChange {
                        trigger: Some(trigger.to_owned()),
                        tokens_before: before,
                        tokens_after: context.latest,
                        session_id: None,
                    }
                    .event(ai6::COMPACTED_EVENT, None),
                ]
            }
            (Some("turn/completed" | "turn/failed"), _) if context.asked => {
                let compacted = std::mem::take(&mut context.done);
                context.asked = false;
                context.compacting = None;
                if compacted {
                    return Vec::new();
                }
                let why = message
                    .failure_text()
                    .unwrap_or("Codex ended the turn without compacting the thread");
                vec![
                    SessionChange::default().event(ai6::COMPACT_FAILED_EVENT, Some(why.to_owned())),
                ]
            }
            _ => Vec::new(),
        }
    }

    /// Follows the running turn, and reports words steered into it once an item of the thread
    /// holds them.
    fn steered(&self, message: &Message) {
        let Ok(mut steering) = self.steering.lock() else {
            return;
        };
        match message.method() {
            Some("turn/started") => {
                steering.turn = message.turn_id().map(str::to_owned);
            }
            Some("turn/completed" | "turn/failed") => *steering = Steering::default(),
            Some("item/started" | "item/completed") => {
                let Some(said) = message.user_text() else {
                    return;
                };
                if let Some(at) = steering.waiting.iter().position(|(_, text)| *text == said) {
                    let (id, _) = steering.waiting.remove(at);
                    self.push(AgentEvent {
                        kind: ai6::TAKEN_EVENT.to_owned(),
                        text: Some(id),
                        data: None,
                        limit: None,
                        tools: Vec::new(),
                        report: None,
                    });
                }
            }
            _ => {}
        }
    }

    /// Notes that the Station asked for a compaction.
    fn compaction_asked(&self) {
        if let Ok(mut context) = self.context.lock() {
            context.asked = true;
            context.done = false;
        }
    }

    fn push(&self, event: AgentEvent) {
        if let Ok(mut events) = self.events.lock() {
            events.push_back(event);
            self.arrived.notify_all();
        }
    }

    fn flush_held(&self) {
        let held = self
            .held
            .lock()
            .map(|mut held| std::mem::take(&mut *held))
            .unwrap_or_default();
        for event in held {
            self.push(event);
        }
    }

    /// Reports what a `warn` tool check found, on the Station's log and as the Run's
    /// first event (kind `weakened`).
    fn weakened(&self, weakening: Option<String>) {
        if let Some(text) = weakening {
            eprintln!("ai6: info: {text}");
            self.push(AgentEvent {
                kind: "weakened".to_owned(),
                text: Some(text),
                data: None,
                limit: None,
                tools: Vec::new(),
                report: None,
            });
        }
    }

    /// Ends a restricted thread that used `what`: the tool check confirmed before the start
    /// what Codex said it would offer, and this is the backstop for what it offered anyway.
    fn trip(&self, what: &str) {
        if self.tripped.swap(true, Ordering::AcqRel) {
            return;
        }
        let reason = format!(
            "the restricted Codex thread used {what}, which it may not use; the Run was ended"
        );
        eprintln!("ai6: {reason}");
        self.link.kill();
        self.ended_reported.store(true, Ordering::Release);
        self.push(failed(reason));
    }

    /// Takes one message the app server wrote, before the driver reads it; `false` ends the app
    /// server.
    fn line(
        &self,
        message: &Message,
        driver_event: impl FnOnce(Option<&LimitHit>) -> DriverEvent,
    ) -> bool {
        self.flush_held();
        // An answer to one of the driver's own requests.
        if !message.has_method() {
            return true;
        }
        if self.tripped.load(Ordering::Acquire) {
            return false;
        }
        if let Some(restriction) = &self.restricted
            && let Some(what) = forbidden_use(message, restriction)
        {
            self.trip(&what);
            return false;
        }
        self.steered(message);
        if message.method() == Some("item/started")
            && let Some(item) = message.item()
            && let Some(id) = item.id()
        {
            match item.kind() {
                Some("fileChange") => {
                    if let Ok(mut started) = self.started_changes.lock() {
                        started.insert(id.to_owned(), item.change_paths());
                    }
                }
                Some("commandExecution") => {
                    if let Some(command) = item.command()
                        && let Ok(mut started) = self.started.lock()
                    {
                        started.insert(id.to_owned(), command.to_owned());
                    }
                }
                _ => {}
            }
        }
        if let Some(exhausted) = exhausted_window(message)
            && let Ok(mut hint) = self.exhausted.lock()
        {
            *hint = Some(exhausted);
        }
        let hint = self.exhausted.lock().ok().and_then(|hint| hint.clone());
        let mut changes = self.compaction(message).into_iter();
        let turn_ends = matches!(message.method(), Some("turn/completed" | "turn/failed"));
        let Some(mut event) = decode_event(message, driver_event(hint.as_ref())) else {
            changes.for_each(|change| self.push(change));
            return true;
        };
        // A failed compaction is told before the turn ends, a finished one after its item.
        let told_after = if turn_ends {
            changes.by_ref().for_each(|change| self.push(change));
            Vec::new()
        } else {
            changes.collect::<Vec<_>>()
        };
        if self.reports_commands && started_item(message) == Some("commandExecution") {
            event.tools.push(COMMAND_TOOL.to_owned());
        }
        if let Some(spend) = event
            .report
            .as_mut()
            .and_then(|report| report.spend.as_mut())
            && let Ok(mut spent) = self.spent.lock()
        {
            spent.input = spent.input.saturating_add(spend.input);
            spent.output = spent.output.saturating_add(spend.output);
            spent.cache_read = spent.cache_read.saturating_add(spend.cache_read);
            spent.cache_write = spent.cache_write.saturating_add(spend.cache_write);
            *spend = spent.clone();
        }
        let asks =
            message.has_id() && matches!(message.method(), Some(COMMAND_APPROVAL | FILE_APPROVAL));
        if asks {
            if let Ok(mut held) = self.held.lock() {
                held.push(event);
            }
        } else {
            self.push(event);
        }
        if message.method() == Some("item/completed")
            && let Some(why) = message.item().and_then(|item| item.failure())
        {
            self.push(AgentEvent {
                kind: ai6::TOOL_FAILED_EVENT.to_owned(),
                text: Some(why),
                data: None,
                limit: None,
                tools: Vec::new(),
                report: None,
            });
        }
        told_after.into_iter().for_each(|change| self.push(change));
        true
    }

    /// Takes what the driver tells of the app server.
    fn tell(&self, event: CodexEvent) -> bool {
        match event {
            CodexEvent::Permission(request) => self.permission(request),
            CodexEvent::Output(text) => self.push(AgentEvent {
                kind: "output".to_owned(),
                text: Some(text),
                data: None,
                limit: None,
                tools: Vec::new(),
                report: None,
            }),
            CodexEvent::Exited(reason) => {
                self.flush_held();
                // The app server's exit ends the Run once, with the reason.
                if !self.ended_reported.swap(true, Ordering::AcqRel) {
                    let reason = polished(&reason);
                    eprintln!("ai6: {reason}");
                    self.push(failed(reason));
                }
            }
            _ => {}
        }
        true
    }

    /// Answers what the app server asks leave for. A question that is not a command or a file
    /// change is left unanswered, which the driver reports to the app server as nobody having
    /// chosen.
    fn permission(&self, request: PermissionRequest) {
        match details_of(&request).method() {
            Some(COMMAND_APPROVAL) => self.answer_command_approval(request),
            Some(FILE_APPROVAL) => self.answer_file_approval(request),
            _ => {}
        }
        self.flush_held();
    }

    /// A hold the gate did not decide: logged, and queued as a `declined` event.
    fn declined(&self, reason: &str) -> GateVerdict {
        eprintln!("ai6: {reason}");
        self.push(AgentEvent {
            kind: "declined".to_owned(),
            text: Some(reason.to_owned()),
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        });
        GateVerdict::Hold(reason.to_owned())
    }

    /// An approval request of a Run whose loadout sets a sandbox, with `escalation_under_sandbox`
    /// at `refuse`: Codex runs what is approved outside its sandbox, so the request is declined
    /// without asking green ink. `what` is the command or the paths, named on the timeline as
    /// the event `codex.escalation_declined` and in the reason steered into the turn.
    fn escalation_declined(&self, what: &str) -> GateVerdict {
        let reason = format!(
            "Escalation declined: {what}. An approved command or file change runs outside this \
             Run's sandbox, and this Agent's escalation_under_sandbox is refuse. Work inside the \
             sandbox."
        );
        eprintln!("ai6: {reason}");
        self.push(AgentEvent {
            kind: ESCALATION_DECLINED_EVENT.to_owned(),
            text: Some(reason.clone()),
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        });
        GateVerdict::Hold(reason)
    }

    /// Answers a command approval with the green ink gate: `accept` unless the gate holds the
    /// command, then `decline`, and the reason is steered into the running turn so the Agent
    /// knows to ask for green ink. With a gate, these are declined without asking it: input to
    /// a running command and a request that names no command (the gate cannot see what they
    /// run), a request whose line was rebuilt from a terminal's rendering (`rebuilt`: its
    /// command may not be what Codex wrote), and one with no command execution item started
    /// earlier under its item id with the same command. A decline the gate did not decide is
    /// also logged and queued as an event of kind `declined`. Without a gate (no Cable
    /// endpoint) everything is accepted.
    fn answer_command_approval(&self, request: PermissionRequest) {
        let input = request
            .tool
            .input
            .as_ref()
            .and_then(|input| appserver::JsonObject::<CommandInput>::deserialize(input).ok())
            .map(|input| input.0)
            .unwrap_or_default();
        let command = input.command().filter(|command| !command.is_empty());
        if self.escalation_refused {
            let verdict = self.escalation_declined(command.unwrap_or("a command"));
            self.answer_approval(request, verdict);
            return;
        }
        let cwd = input.cwd().map(Path::new);
        let details = details_of(&request);
        let kind = details.kind();
        let started = details
            .item_id()
            .and_then(|item| self.started.lock().ok()?.get(item).cloned());
        let rebuilt = self.link.rebuilt.load(Ordering::Acquire);
        let unseen = |command: &str| started.as_deref() != Some(command);
        let verdict = match (&self.gate, kind, command) {
            (None, _, _) => GateVerdict::Allow,
            (Some(_), _, _) if rebuilt => self.declined(
                "Green ink: this approval request reached AI6 rebuilt from a terminal's \
                 rendering (a line it broke, or a control inside it), so its command may not be \
                 what was asked; it is declined. Run the command again.",
            ),
            (Some(_), kind, Some(command)) if kind != Some("writeStdin") && unseen(command) => self
                .declined(
                    "Green ink: this approval request names a command no command execution \
                     item started with before it; it is declined. Run the command again.",
                ),
            (Some(_), Some("writeStdin"), _) => GateVerdict::Hold(
                "Green ink: input to a running command is declined, because the gate cannot see \
                 what it runs; run the command with all its arguments instead."
                    .to_owned(),
            ),
            (Some(_), _, None) => GateVerdict::Hold(
                "Green ink: an approval request that names no command is declined; run the \
                 command with all its arguments instead."
                    .to_owned(),
            ),
            (Some(gate), _, Some(command)) => gate(command, cwd),
        };
        self.answer_approval(request, verdict);
    }

    /// Answers a file change the way the Claude handler's gate treats an edit: green ink governs
    /// shell commands, so an edit inside the working directory is the Mission's own work and
    /// `accept`ed. Codex 0.164.0 applies what is accepted wherever it points, even from a
    /// read-only thread, so a gated thread is declined a path outside the working directory, a
    /// `grantRoot`, a request whose line was `rebuilt`, and one with no file change item started
    /// earlier under its item id, and so is a `desk` thread, gated or not. Otherwise, without a
    /// gate, everything is accepted.
    fn answer_file_approval(&self, request: PermissionRequest) {
        let details = details_of(&request);
        let paths = details
            .item_id()
            .and_then(|item| self.started_changes.lock().ok()?.get(item).cloned());
        if self.escalation_refused {
            let named = paths.as_deref().map(|paths| paths.join(", "));
            let verdict = self.escalation_declined(
                named
                    .as_deref()
                    .filter(|named| !named.is_empty())
                    .unwrap_or("a file change"),
            );
            self.answer_approval(request, verdict);
            return;
        }
        let granted = details.grants_a_root();
        let judged = self.gate.is_some()
            || self
                .restricted
                .as_ref()
                .is_some_and(|allowed| allowed.asks_file_changes);
        let rebuilt = self.link.rebuilt.load(Ordering::Acquire);
        let root = &self.working_directory;
        let verdict = match (judged, paths) {
            (false, _) => GateVerdict::Allow,
            _ if rebuilt => self.declined(
                "Green ink: this file change request reached AI6 rebuilt from a terminal's \
                 rendering, so what it changes may not be what was asked; it is declined. Apply \
                 the change again.",
            ),
            _ if granted => self.declined(
                "Green ink: a file change may not widen where this thread writes; it is \
                 declined. Keep the change inside the working directory.",
            ),
            (true, Some(paths))
                if !paths.is_empty() && paths.iter().all(|path| inside(root, path)) =>
            {
                GateVerdict::Allow
            }
            (true, Some(_)) => self.declined(
                "Green ink: this file change reaches outside the working directory; it is \
                 declined. Keep the change inside the working directory.",
            ),
            (true, None) => self.declined(
                "Green ink: this approval request names a change no file change item started \
                 with before it; it is declined. Apply the change again.",
            ),
        };
        self.answer_approval(request, verdict);
    }

    /// Writes the decision, and steers a held step's reason into the running turn.
    fn answer_approval(&self, request: PermissionRequest, verdict: GateVerdict) {
        let turn = details_of(&request).turn_id().map(str::to_owned);
        let chosen = match verdict {
            GateVerdict::Allow => coqui_acp_codex::parse::ALLOW_ONCE,
            GateVerdict::Hold(_) => coqui_acp_codex::parse::REJECT,
        };
        let _ = request
            .responder
            .answer(Outcome::Selected(chosen.to_owned()));
        if let GateVerdict::Hold(reason) = verdict
            && let Some(turn) = turn
            && let Some(session) = self
                .session
                .lock()
                .ok()
                .and_then(|session| session.upgrade())
        {
            let _ = session.steer(&turn, &[Content::Text(reason)]);
        }
    }
}

/// A started Codex thread, as one of AI6's Runs.
struct CodexRun {
    session: Arc<AppServer>,
    shared: Arc<Shared>,
    /// The thread the Run is on: the one it opened with, or the last a clear opened.
    thread_id: Mutex<RunId>,
    /// How long the app server may take to answer a request of the Station's own.
    request_wait: Duration,
    /// The home an answer-only thread runs with.
    home: Option<home::AnswerOnlyHome>,
}

/// The kind of the event that records an approval request declined under a loadout sandbox.
const ESCALATION_DECLINED_EVENT: &str = "codex.escalation_declined";

/// The tool name a scripts thread's command executions are reported under.
const COMMAND_TOOL: &str = "exec_command";

/// The type of the item an `item/started` notification starts.
fn started_item(message: &Message) -> Option<&str> {
    (message.method()? == "item/started")
        .then(|| message.item_kind())
        .flatten()
}

/// What an approval request says of itself.
fn details_of(request: &PermissionRequest) -> Details {
    appserver::JsonObject::<Details>::deserialize(&request.details)
        .map(|details| details.0)
        .unwrap_or_default()
}

/// What the app server wrote, as far as this handler reads it; a message that is no object says
/// nothing.
#[cfg(test)]
fn read_message(message: &Value) -> Message {
    if message.is_object() {
        Message::deserialize(message).unwrap_or_default()
    } else {
        Message::default()
    }
}

/// The app-server's request to approve a command before it runs.
const COMMAND_APPROVAL: &str = "item/commandExecution/requestApproval";

/// The app-server's request to approve a file change before it is applied.
const FILE_APPROVAL: &str = "item/fileChange/requestApproval";

/// Thread items a restricted thread may produce besides calls to its own MCP servers: what it
/// is told and says, its reasoning and plan, and the thread's own bookkeeping.
const RESTRICTED_ITEMS: [&str; 7] = [
    "userMessage",
    "agentMessage",
    "reasoning",
    "plan",
    "contextCompaction",
    "enteredReviewMode",
    "exitedReviewMode",
];

/// What `message` shows a restricted thread doing that it may not: any request from the server
/// but token refresh, attestation and, as `restriction` allows, a file change (approvals, tool
/// calls, questions, elicitation), or an `item/started` or `item/completed` of any other kind than
/// [`RESTRICTED_ITEMS`], an MCP call to one of its servers, and, as `restriction` allows, a command
/// execution or a file change.
fn forbidden_use(message: &Message, restriction: &Restriction) -> Option<String> {
    let servers = &restriction.servers;
    let method = message.method()?;
    if message.has_id() {
        if method == FILE_APPROVAL && restriction.asks_file_changes {
            return None;
        }
        return (!matches!(
            method,
            "account/chatgptAuthTokens/refresh" | "attestation/generate"
        ))
        .then(|| format!("a {method:?} request"));
    }
    if !matches!(method, "item/started" | "item/completed") {
        return None;
    }
    let item = message.item();
    let field = |read: fn(&Item) -> Option<&str>| item.and_then(read).unwrap_or("");
    match field(Item::kind) {
        kind if RESTRICTED_ITEMS.contains(&kind) => None,
        "commandExecution" if restriction.commands => None,
        "fileChange" if restriction.file_changes => None,
        "mcpToolCall" if servers.iter().any(|server| server == field(Item::server)) => None,
        "mcpToolCall" => Some(format!(
            "the tool {:?} of MCP server {:?}",
            field(Item::tool),
            field(Item::server)
        )),
        kind => Some(format!("a {kind:?} item")),
    }
}

/// Whether `path` lies under `root`, as far as the file system resolves either: a link inside the
/// directory that points out of it counts as outside.
fn inside(root: &Path, path: &str) -> bool {
    let path = Path::new(path);
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    if joined
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return false;
    }
    resolved(&joined).starts_with(resolved(root))
}

/// `path` with its longest existing ancestor made canonical; what does not exist yet follows it.
fn resolved(path: &Path) -> std::path::PathBuf {
    let mut existing = path;
    let mut rest = Vec::new();
    loop {
        if let Ok(found) = existing.canonicalize() {
            return rest.iter().rev().fold(found, |path, part| path.join(part));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name);
                existing = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// The ID of a Codex quota window, as `coqui-acp-codex` names the same window when it reads the
/// account: `<limit id>:<window>`, the window by its length (`five_hour`, `weekly`), else its
/// position. One name for one window keeps a turn's report and an account read from storing it twice.
fn window_name(limit: &str, window: &Window, position: &str) -> String {
    let name = match window.minutes() {
        Some(300) => "five_hour",
        Some(10_080) => "weekly",
        _ => position,
    };
    format!("{limit}:{name}")
}

/// The bucket one Codex rate-limit window is: `usedPercent` as thousandths, `resetsAt` in Unix
/// seconds, exhausted once it is used up.
fn bucket_of(limit: &str, window: &Window, position: &str) -> Bucket {
    let mut bucket = Bucket::new(window_name(limit, window, position));
    if let Some(percent) = window.used_percent() {
        bucket.limit = Some(1000);
        bucket.used = Some((percent * 10.0).round().clamp(0.0, 1000.0) as u64);
        if percent >= 100.0 {
            bucket.status = BucketStatus::Exhausted;
        }
    }
    bucket.refill = Refill::FixedWindow {
        length: window
            .unsigned_minutes()
            .map(|minutes| std::time::Duration::from_secs(minutes.saturating_mul(60))),
        resets_at: window.resets_at(),
    };
    bucket
}

/// Every quota window an `account/rateLimits/updated` notification reports: `usedPercent`
/// as thousandths, `resetsAt` in Unix seconds.
fn decode_quota(message: &Message) -> Vec<Bucket> {
    if message.method() != Some("account/rateLimits/updated") {
        return Vec::new();
    }
    WINDOWS
        .iter()
        .filter_map(|position| {
            Some(bucket_of(
                message.limit_id(),
                message.window(position)?,
                position,
            ))
        })
        .collect()
}

/// The quota window an `account/rateLimits/updated` notification reports as used up.
///
/// The usage-limit error that follows does not always repeat the reset time, so the run
/// keeps the latest exhausted window as a hint.
fn exhausted_window(message: &Message) -> Option<LimitHit> {
    if message.method()? != "account/rateLimits/updated" {
        return None;
    }
    WINDOWS
        .iter()
        .filter_map(|position| {
            let window = message.window(position)?;
            (window.used_percent()? >= 100.0).then(|| {
                let mut hit = LimitHit::new(0);
                hit.resets_at = window.resets_at();
                hit.bucket = Some(window_name(message.limit_id(), window, position));
                hit
            })
        })
        // Work resumes only when every exhausted window has reset.
        .max_by_key(|hit| hit.resets_at)
}

/// Recognises the limit Codex reports on a failed turn: the driver's reading of the message
/// ([`coqui_acp_codex::limit_of_message`]), whose reset falls back on the exhausted window the account
/// last reported, with the wait the words state.
fn stated_limit(mut hit: LimitHit) -> (LimitHit, Option<String>) {
    let text = hit.text.clone();
    // A wait the message states (`try again in 90 seconds`) is the refusal's own.
    hit.retry_after = text
        .as_deref()
        .and_then(|words| infer_limit(words, &["limit"]))
        .and_then(|stated| stated.retry_after);
    (hit, text)
}

/// The tokens one model request used, from a `thread/tokenUsage/updated` notification.
///
/// The notification also carries the thread's running total, which survives a resume, so
/// only `last` (the latest request) is read and reported as an addition. Codex reports no
/// cost. Its `inputTokens` include the cached ones, which are split out here.
fn decode_usage(message: &Message) -> Option<Spend> {
    if message.method()? != "thread/tokenUsage/updated" {
        return None;
    }
    let last = message.last_counts()?;
    let cached = last.cached_input();
    let mut spend = Spend::new("");
    spend.input = last.input().saturating_sub(cached);
    spend.output = last.output();
    spend.cache_read = cached;
    Some(spend)
}

/// The tool an `item/started` notification begins: a web search, or an MCP or dynamic
/// tool call, named the way Claude Code names it (`WebSearch`, or the tool's own name).
fn decode_tools(message: &Message) -> Vec<String> {
    if message.method() != Some("item/started") {
        return Vec::new();
    }
    let item = message.item();
    let name = match message.item_kind() {
        Some("webSearch") => Some("WebSearch"),
        Some("mcpToolCall" | "dynamicToolCall") => item.and_then(Item::tool),
        _ => None,
    };
    name.map(str::to_owned).into_iter().collect()
}

/// What a notification tells of the account's usage: one request's spend (an addition, which
/// the run turns into a running total) and the rate-limit windows.
fn decode_report(message: &Message) -> Option<UsageReport> {
    let spend = decode_usage(message);
    let buckets = decode_quota(message);
    if spend.is_none() && buckets.is_empty() {
        return None;
    }
    let mut report = UsageReport::new();
    report.spend = spend;
    report.buckets = buckets;
    Some(report)
}

/// The portion of an app-server `error` notification whose strings may contain a gateway refusal.
#[derive(Deserialize)]
struct CapError {
    params: ai6::TokenCapRefusal,
}

/// The driver's limit classification and the original payload AI6 attaches to its event.
struct DriverEvent {
    limit: Option<LimitHit>,
    cap_refusal: Option<String>,
    data: Option<Vec<u8>>,
}

fn decode_event(message: &Message, driver: DriverEvent) -> Option<AgentEvent> {
    if !message.has_method() {
        return None;
    }
    let method = message.method().unwrap_or("event");
    if let Some((limit, text)) = driver.limit.map(stated_limit) {
        return Some(AgentEvent {
            kind: LIMIT_EVENT.to_owned(),
            text,
            data: driver.data,
            limit: Some(limit),
            tools: Vec::new(),
            report: None,
        });
    }
    // Codex retries a gateway's refusal while `willRetry` is set; a token-cap refusal is the same
    // every time, so the turn ends with the gateway's own words.
    if method == "error"
        && let Some(words) = driver.cap_refusal
    {
        return Some(AgentEvent {
            kind: "failed".to_owned(),
            text: Some(words),
            data: driver.data,
            limit: None,
            tools: Vec::new(),
            report: None,
        });
    }
    let kind = match method {
        "item/agentMessage/delta" => "text",
        "turn/completed" => "completed",
        "turn/failed" => "failed",
        _ => method,
    };
    Some(AgentEvent {
        kind: kind.to_string(),
        text: message.text().map(str::to_string),
        data: driver.data,
        limit: None,
        tools: decode_tools(message),
        report: decode_report(message),
    })
}

/// [`decode_event`] of a message that is read here.
#[cfg(test)]
fn decoded(raw: &Value, hint: Option<&LimitHit>) -> Option<AgentEvent> {
    decode_event(&read_message(raw), driver_event(raw, hint))
}

#[cfg(test)]
fn driver_event(raw: &Value, hint: Option<&LimitHit>) -> DriverEvent {
    driver_event_for(raw, hint, &limits::default_kinds())
}

#[cfg(test)]
fn driver_event_for(raw: &Value, hint: Option<&LimitHit>, kinds: &[CodexLimitKind]) -> DriverEvent {
    let reading = limits::read(raw, hint, kinds);
    DriverEvent {
        limit: reading.limit,
        cap_refusal: reading.failure.or_else(|| {
            CapError::deserialize(raw)
                .ok()
                .and_then(|error| error.params.into_text())
        }),
        data: serde_json::to_vec(raw).ok(),
    }
}

impl CodexRun {
    /// Adds `steer` to the running turn (`turn/steer`). Codex refuses it for a turn that has
    /// ended; nothing is then said of it, and the Station gives it again.
    fn steer(&self, steer: ai6::Steer) {
        let turn = {
            let Ok(mut steering) = self.shared.steering.lock() else {
                return;
            };
            let Some(turn) = steering.turn.clone() else {
                return;
            };
            steering
                .waiting
                .push((steer.id.clone(), steer.text.clone()));
            turn
        };
        if self
            .session
            .steer(&turn, &[Content::Text(steer.text)])
            .is_err()
            && let Ok(mut steering) = self.shared.steering.lock()
        {
            steering.waiting.retain(|(id, _)| *id != steer.id);
        }
    }

    /// A clear: another thread on the same app server, which the session then prompts. What the
    /// old thread was counted at does not carry over. The clear is a turn of its own, ended at
    /// once.
    fn clear(&self) -> Result<(), ProviderError> {
        let opened = self
            .session
            .new_thread()
            .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error))?;
        let thread = RunId::try_from(opened)
            .map_err(|error| refuse(Status::GUATIAO_ERR_BAD_VALUE, error))?;
        *lock(&self.shared.context)? = Context::default();
        *lock(&self.thread_id)? = thread.clone();
        let change = SessionChange {
            trigger: Some("manual".to_owned()),
            session_id: Some(thread.into()),
            ..SessionChange::default()
        };
        self.shared.push(change.event(ai6::CLEARED_EVENT, None));
        self.shared.push(AgentEvent {
            kind: "completed".to_owned(),
            text: None,
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        });
        Ok(())
    }
}

impl AgentSession for CodexRun {
    fn session_id(&self) -> Result<Option<String>, ProviderError> {
        Ok(Some(lock(&self.thread_id)?.clone().into()))
    }

    fn send_message(&self, message: AgentMessage) -> Result<(), ProviderError> {
        if let Some(steer) = ai6::Steer::decode(&message.text) {
            self.steer(steer);
            return Ok(());
        }
        match SessionCommand::parse(&message.text)
            .map_err(|why| refuse(Status::GUATIAO_ERR_BAD_VALUE, why))?
        {
            // `thread/compact/start` takes the thread and nothing else, so a focus is not
            // passed on: Codex writes its own summary.
            Some(SessionCommand::Compact { .. }) => {
                self.shared.compaction_asked();
                self.session
                    .request(
                        "thread/compact/start",
                        serde_json::to_value(compact_params(&self.session.thread()))
                            .unwrap_or_default(),
                        self.request_wait,
                    )
                    .map(drop)
                    .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error))
            }
            Some(SessionCommand::Clear) => self.clear(),
            None => self
                .session
                .prompt(&[Content::Text(message.text)])
                .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error)),
        }
    }

    fn next_event(&self, timeout_ms: i64) -> Result<Option<AgentEvent>, ProviderError> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(0) as u64);
        let mut events = lock(&self.shared.events)?;
        loop {
            if let Some(event) = events.pop_front() {
                return Ok(Some(event));
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(None);
            }
            events = self
                .shared
                .arrived
                .wait_timeout(events, remaining)
                .map_err(|_| refuse(Status::GUATIAO_ERR_INTERNAL, "run lock was poisoned"))?
                .0;
        }
    }

    fn interrupt(&self) -> Result<(), ProviderError> {
        self.session
            .interrupt()
            .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error))
    }

    /// Ends the app server. The caller may remove the working directory next, which the app
    /// server holds until it has exited, so this waits for that.
    fn close(&self) -> Result<(), ProviderError> {
        self.session.close();
        if let Some(home) = &self.home {
            home.release();
        }
        Ok(())
    }
}

/// What AI6 decided about the thread's settings.
#[derive(Clone, Copy)]
struct Mode<'a> {
    project_settings: bool,
    /// Set for answer-only and assistant threads alike: both run read-only and never ask.
    answer_only: bool,
    /// Set for a Mission's thread held to `desk` ([`held_to_desk`]).
    desk: bool,
    assistant: Option<&'a AssistantMode>,
    /// The model the thread asks for; what Codex offers it depends on the model.
    model: Option<&'a str>,
    /// The sandbox of an assistant's scripts, when they run in one.
    profile: Option<&'a sandbox::Profile>,
    /// What a Mission's web search may reach; `denied` for any other thread.
    web: &'a RunNetwork,
    /// The handler's configuration: the tool check's and the sandbox probe's bounds.
    config: &'a CodexConfig,
}

/// The sandbox `assistant`'s scripts run in, `None` when they run in none.
fn scripts_profile(
    executable: &str,
    cwd: &str,
    environment: &std::collections::BTreeMap<String, String>,
    assistant: Option<&AssistantMode>,
) -> Option<sandbox::Profile> {
    assistant
        .filter(|mode| Scripts::of(Some(mode)) == Scripts::Sandboxed)
        .map(|mode| sandbox::Profile::new(executable, cwd, environment, mode))
}

/// The app server's command line, and what a `warn` tool check found. A restricted (answer-only,
/// assistant or `desk`) app server starts only after its tool check ([`tools`]).
fn prepare(
    terminal: &Object<dyn AgentTerminal>,
    executable: &str,
    cwd: &str,
    environment: &std::collections::BTreeMap<String, String>,
    mode: Mode<'_>,
) -> Result<(Vec<String>, Option<String>), ProviderError> {
    let mut argv = if let Some(assistant) = mode.assistant {
        assistant_argv(executable, environment, assistant, mode.profile)?
    } else if mode.answer_only {
        answer_only_argv(executable)
    } else if mode.desk {
        desk_argv(executable, environment)
    } else {
        field_argv(executable, environment, mode.web)
    };
    if !mode.project_settings || mode.answer_only {
        argv.extend(untrusted_project(cwd));
    }
    let scripts = Scripts::of(mode.assistant);
    let mut weakening = None;
    if mode.answer_only || mode.desk {
        let servers = if mode.desk {
            station_servers(environment)
        } else {
            mode.assistant
                .map(|assistant| {
                    assistant
                        .mcp_servers
                        .iter()
                        .map(|server| server.name.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };
        let commands = scripts != Scripts::None;
        let checked = tools::Probe {
            terminal,
            executable,
            overrides: &argv[2..],
            cwd,
            environment,
            model: mode.model,
            servers: &servers,
            code_mode: commands || mode.desk,
            commands,
            config: mode.config,
            // `apply_patch` is nested in `exec` in remote-hands mode too, where a read-only sandbox
            // that never asks refuses it.
            files: mode.desk
                || restriction(mode.answer_only, mode.assistant, None, false)
                    .is_some_and(|allowed| allowed.file_changes),
        }
        .check()?;
        argv.extend(checked.overrides);
        weakening = checked.weakening;
    }
    if let Some(assistant) = mode.assistant.filter(|_| scripts != Scripts::None) {
        let admitted = format!(
            "Codex gives Moneypenny's thread functions.exec and functions.wait (code mode): her \
             scripts may run any command {}, not only {}",
            if scripts == Scripts::Sandboxed {
                "inside Codex's sandbox"
            } else {
                "with no sandbox"
            },
            assistant.interpreters.join(", ")
        );
        weakening = Some(match weakening {
            Some(found) => format!("{admitted}; {found}"),
            None => admitted,
        });
    }
    Ok((argv, weakening))
}

/// The app server of a Mission, with AI6's servers its environment names, their tools approved
/// without asking: Codex otherwise asks about each MCP call, which fails it under approval `never`
/// and leaves it unanswered under `untrusted`. The Station checks what those tools do. In
/// remote-hands mode it has no command tool: the harness runs on the Station, where nothing it does
/// is to land, and Codex's read-only sandbox lets a command read any file there (Codex 0.164.0 on
/// Linux).
fn app_server_argv(
    executable: &str,
    environment: &std::collections::BTreeMap<String, String>,
    web: &RunNetwork,
) -> Vec<String> {
    let mut argv = vec![executable.to_string(), "app-server".to_string()];
    for (server, prefix) in [
        ("ai6-cables", "AI6_CABLE_MCP"),
        ("ai6-theater", "AI6_THEATER_MCP"),
    ] {
        if let Some(url) = environment.get(&format!("{prefix}_URL"))
            && environment.contains_key(&format!("{prefix}_TOKEN"))
        {
            argv.extend([
                "-c".to_owned(),
                format!("mcp_servers.{server}.url=\"{url}\""),
                "-c".to_owned(),
                format!("mcp_servers.{server}.bearer_token_env_var=\"{prefix}_TOKEN\""),
                "-c".to_owned(),
                format!("mcp_servers.{server}.default_tools_approval_mode=\"approve\""),
            ]);
            if let Some(seconds) = tool_timeout_secs(environment, prefix) {
                argv.extend([
                    "-c".to_owned(),
                    format!("mcp_servers.{server}.tool_timeout_sec={seconds}"),
                ]);
            }
        }
    }
    if is_remote_hands(environment) && native_environment(environment).is_none() {
        argv.extend(["-c".to_owned(), "features.shell_tool=false".to_owned()]);
    }
    argv.extend(["-c".to_owned(), web_search_setting(environment, web)]);
    argv
}

/// The app server of a Mission's thread at `field` and `00`: [`app_server_argv`] and, besides its
/// shell, none of the built-in tools a headless Run cannot use ([`NO_BUILT_IN_TOOLS`] less
/// `web_search`, which the Mission's web policy sets): the questions to a person, the
/// sub-agent tools, app connectors and a skills catalog. Without them Codex 0.166.0 renders
/// 54 KB for the thread, not 85 KB (`codex debug prompt-input`).
fn field_argv(
    executable: &str,
    environment: &std::collections::BTreeMap<String, String>,
    web: &RunNetwork,
) -> Vec<String> {
    let mut argv = app_server_argv(executable, environment, web);
    argv.extend(no_built_in_tools_but_web(true));
    argv
}

/// [`no_built_in_tools`] without `web_search`, which a Mission's thread sets from its web policy.
fn no_built_in_tools_but_web(shell: bool) -> Vec<String> {
    no_built_in_tools(shell)
        .chunks(2)
        .filter(|pair| !pair[1].starts_with("web_search="))
        .flatten()
        .cloned()
        .collect()
}

/// Codex's `web_search` for a Mission's thread: `live` when its policy is `open`, otherwise
/// `disabled`, since a search takes no host list so `limited` allows none. A trial has no web
/// search: its network is the sandbox's.
fn web_search_setting(
    environment: &std::collections::BTreeMap<String, String>,
    web: &RunNetwork,
) -> String {
    let live = web.open() && !environment.contains_key("AI6_TRIAL_MAX_TURNS");
    format!("web_search=\"{}\"", if live { "live" } else { "disabled" })
}

/// Seconds Codex's MCP client is to wait for a call of the server `prefix` names (its default is
/// 60 s, which would end a longer `theater_run` or Cable wait): the Station's `PREFIX_TIMEOUT_MS`,
/// rounded up. The Cable server's is set only when longer than the default.
fn tool_timeout_secs(
    environment: &std::collections::BTreeMap<String, String>,
    prefix: &str,
) -> Option<u64> {
    let millis: u64 = environment
        .get(&format!("{prefix}_TIMEOUT_MS"))?
        .parse()
        .ok()?;
    let seconds = millis.div_ceil(1000).max(1);
    (prefix == "AI6_THEATER_MCP" || seconds > 60).then_some(seconds)
}

/// The Theater tools a `desk` thread may not call: one runs a command, the other writes any path on
/// the Theater. Codex 0.164.0 leaves a tool named here out of `exec`.
const THEATER_TOOLS_OFF: &str = "mcp_servers.ai6-theater.disabled_tools=[\"exec\",\"fs_write\",\
                                 \"edit\",\"apply_patch\"]";

/// The app server of a Mission's thread held to `desk`: AI6's servers, and no built-in tool
/// ([`NO_BUILT_IN_TOOLS`]). With `features.shell_tool` off Codex 0.164.0 offers `functions.exec`
/// and `functions.wait` with no command tool nested, and `exec`'s JavaScript has no file system,
/// process or network of its own; the tool check ([`tools`]) confirms what a release offers.
/// That leaves the thread nothing that reads a file, since Codex reads through commands.
fn desk_argv(
    executable: &str,
    environment: &std::collections::BTreeMap<String, String>,
) -> Vec<String> {
    // The app server's own arguments already set `web_search`.
    let mut argv = app_server_argv(executable, environment, &RunNetwork::default());
    argv.extend(no_built_in_tools_but_web(false));
    if is_remote_hands(environment) {
        argv.extend(["-c".to_owned(), THEATER_TOOLS_OFF.to_owned()]);
    }
    argv
}

/// The settings that leave an answer-only or assistant thread no built-in tool that reads,
/// runs or reaches anything: no command execution (`features.shell_tool`; Codex ignores a
/// user's `features.unified_exec = false`), no web search, no sub-agents
/// (`features.multi_agent`, `agents.enabled`), no app connectors, a skills catalog too small to
/// list one (`skills.max_context_tokens`, which takes no 0), and no questions to the user. Names
/// and meanings from the Codex configuration reference
/// (learn.chatgpt.com/docs/config-file/config-reference), but for
/// `tools.experimental_request_user_input`: switched off, it removes `request_user_input` and
/// `request_user_input_async`, which no feature does (Codex 0.164.0). Every other
/// feature Codex enables, and every MCP server of the user's, is switched off by the tool check
/// ([`tools`]), and the read-only sandbox and approval policy `never` stay as a further line.
const NO_BUILT_IN_TOOLS: [&str; 7] = [
    "features.shell_tool=false",
    "web_search=\"disabled\"",
    "features.multi_agent=false",
    "agents.enabled=false",
    "features.apps=false",
    "skills.max_context_tokens=1",
    "tools.experimental_request_user_input={enabled=false}",
];

/// `-c` overrides for [`NO_BUILT_IN_TOOLS`]; with `shell`, the command tools stay on.
fn no_built_in_tools(shell: bool) -> Vec<String> {
    NO_BUILT_IN_TOOLS
        .iter()
        .filter(|setting| !(shell && setting.starts_with("features.shell_tool=")))
        .flat_map(|setting| ["-c".to_owned(), (*setting).to_owned()])
        .collect()
}

/// The app server of an answer-only thread: an empty `mcp_servers` table, AI6's servers left
/// out, and no built-in tool ([`NO_BUILT_IN_TOOLS`]). Codex merges the table into the user's
/// own servers, which the tool check switches off by name ([`tools`]). The checkout's own
/// `AGENTS.md` is no input (`project_doc_max_bytes=0`); Codex 0.166.0 has no setting that keeps its
/// home's own instructions file out, so the thread runs with a home of its own ([`home`]) whose
/// login is read from its file, since the keyring entry belongs to the home it was made for.
fn answer_only_argv(executable: &str) -> Vec<String> {
    let mut argv = vec![
        executable.to_owned(),
        "app-server".to_owned(),
        "-c".to_owned(),
        "mcp_servers={}".to_owned(),
    ];
    argv.extend(no_built_in_tools(false));
    argv.extend(["-c".to_owned(), "project_doc_max_bytes=0".to_owned()]);
    argv.extend([
        "-c".to_owned(),
        "cli_auth_credentials_store=\"file\"".to_owned(),
    ]);
    argv
}

/// The app server of an assistant thread, built from its mode's parts: `mcp_servers` set to
/// one inline table holding exactly the mode's servers, which Codex merges into the user's own
/// (the tool check switches those off by name, [`tools`]), each with its URL, the name of the
/// variable holding its bearer token and its tools approved without asking (under approval
/// `never` Codex 0.164.0 fails every MCP call it would ask about); no built-in tool
/// ([`NO_BUILT_IN_TOOLS`]); and no project instructions file (`project_doc_max_bytes=0`), since
/// its standing context is the mode's `context_file`, which the thread gets as developer
/// instructions.
///
/// With interpreters the command tools stay on and the thread's commands run under `profile`
/// ([`sandbox::Profile`]): the mode's `files` directories writable, nothing outside the working
/// directory readable, no network; unsandboxed, under none. Without interpreters `exec` is not
/// offered, so `files` gives no tool to write with. Skills are refused: Codex keeps no list of
/// allowed skills.
fn assistant_argv(
    executable: &str,
    environment: &std::collections::BTreeMap<String, String>,
    mode: &AssistantMode,
    profile: Option<&sandbox::Profile>,
) -> Result<Vec<String>, ProviderError> {
    mode.validate()
        .map_err(|reason| refuse(Status::GUATIAO_ERR_BAD_VALUE, reason))?;
    if !mode.skills.is_empty() {
        return Err(refuse(Status::GUATIAO_ERR_UNSUPPORTED, NO_SKILL_LIST));
    }
    let scripts = Scripts::of(Some(mode));
    let mut servers = Vec::new();
    for server in &mode.mcp_servers {
        let prefix = &server.env_prefix;
        let (Some(url), true) = (
            environment.get(&format!("{prefix}_URL")),
            environment.contains_key(&format!("{prefix}_TOKEN")),
        ) else {
            return Err(refuse(
                Status::GUATIAO_ERR_BAD_VALUE,
                format!(
                    "the environment carries no URL and token for MCP server {:?}",
                    server.name
                ),
            ));
        };
        // A JSON string is a valid TOML basic string.
        let url = serde_json::to_string(url).map_err(internal)?;
        let token = serde_json::to_string(&format!("{prefix}_TOKEN")).map_err(internal)?;
        servers.push(format!(
            "{}={{url={url},bearer_token_env_var={token},\
             default_tools_approval_mode=\"approve\"}}",
            server.name
        ));
    }
    let mut argv = vec![
        executable.to_owned(),
        "app-server".to_owned(),
        "-c".to_owned(),
        format!("mcp_servers={{{}}}", servers.join(",")),
    ];
    argv.extend(no_built_in_tools(scripts != Scripts::None));
    argv.extend(["-c".to_owned(), "project_doc_max_bytes=0".to_owned()]);
    if let Some(profile) = profile {
        argv.extend(profile.overrides());
    }
    Ok(argv)
}

/// Marks the working directory an untrusted project for this process, so Codex skips its
/// project `.codex/` layer: project config, hooks and rules. `projects` is set as one inline
/// table because a path holds dots, which a dotted `-c` key would split; it replaces the
/// user's own `projects` table for this process only.
fn untrusted_project(cwd: &str) -> [String; 2] {
    let path = serde_json::to_string(cwd).unwrap_or_else(|_| "\"\"".to_owned());
    [
        "-c".to_owned(),
        format!("projects={{{path}={{trust_level=\"untrusted\"}}}}"),
    ]
}

/// Whether the Station serves a Theater's tools, which is remote-hands mode.
fn is_remote_hands(environment: &std::collections::BTreeMap<String, String>) -> bool {
    environment.contains_key("AI6_THEATER_MCP_URL")
        && environment.contains_key("AI6_THEATER_MCP_TOKEN")
}

/// The Theater as Codex's own environment backend, when the Station serves one: an exec-server it registers with
/// `environment/add`, so every tool Codex has (shell, patches, file reads) acts there, whatever tool it adds later.
fn native_environment(
    environment: &std::collections::BTreeMap<String, String>,
) -> Option<coqui_acp_codex::environment::CodexEnvironment> {
    Some(coqui_acp_codex::environment::CodexEnvironment::new(
        environment.get("AI6_THEATER_EXEC_ID")?.clone(),
        environment.get("AI6_THEATER_EXEC_URL")?.clone(),
        environment.get("AI6_THEATER_EXEC_TOKEN")?.clone(),
        environment.get("AI6_THEATER_EXEC_CWD")?.clone(),
    ))
}

/// Refuses to resume a thread, or start one from a transcript, whose commands are to run in the
/// Theater's own environment (`restricted` threads have none): Codex is handed that environment
/// only as a thread starts new, so a resumed thread falls back to the Station's host and would
/// run its shell there.
fn refuse_resume_in_theater(
    environment: &std::collections::BTreeMap<String, String>,
    restricted: bool,
) -> Result<(), ProviderError> {
    if !restricted && native_environment(environment).is_some() {
        return Err(refuse(
            Status::GUATIAO_ERR_UNSUPPORTED,
            "Codex does not carry a Theater's environment into a resumed thread, so it would run \
             its commands on the Station: start a new thread instead",
        ));
    }
    Ok(())
}

/// In remote-hands mode the Theater tools are how a thread changes anything. Its command tool is off
/// ([`app_server_argv`]), and its read-only sandbox that asks nothing refuses Codex's patches, so
/// no work lands on the Station.
fn restrict_to_remote_hands(params: &mut ThreadPolicy) {
    params.sandbox = Some("read-only");
    params.approval_policy = Some("never");
}

/// A thread that only reads its prompt and answers: its app server has no built-in tool
/// ([`NO_BUILT_IN_TOOLS`]), and the thread also runs in the read-only sandbox (no writes;
/// Codex gives that sandbox no network), never asks, and has web search off.
fn restrict_to_answer_only(params: &mut ThreadPolicy) {
    restrict_to_remote_hands(params);
    params.config = Some(ThreadConfig {
        web_search: "disabled",
    });
}

fn lock<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, ProviderError> {
    mutex
        .lock()
        .map_err(|_| refuse(Status::GUATIAO_ERR_INTERNAL, "run lock was poisoned"))
}

fn internal(error: impl std::fmt::Display) -> ProviderError {
    refuse(Status::GUATIAO_ERR_INTERNAL, error)
}

fn refuse(status: Status, error: impl std::fmt::Display) -> ProviderError {
    ProviderError::new(status, &error.to_string())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod steering_tests {
    use super::*;

    fn line(shared: &Shared, message: &str) {
        let value: Value = serde_json::from_str(message).unwrap();
        shared.steered(&read_message(&value));
    }

    #[test]
    fn words_are_taken_once_a_user_message_item_of_the_turn_holds_them() {
        let shared = Shared::new(
            None,
            None,
            false,
            std::env::temp_dir(),
            Arc::new(Link::default()),
            false,
        );
        line(
            &shared,
            r#"{"method":"turn/started","params":{"turn":{"id":"turn-7"}}}"#,
        );
        assert_eq!(
            shared.steering.lock().unwrap().turn.as_deref(),
            Some("turn-7")
        );
        shared
            .steering
            .lock()
            .unwrap()
            .waiting
            .push(("1".to_owned(), "Hit the limit.".to_owned()));
        // As Codex 0.164.0 writes an input: an item when it starts and again when it is done.
        for method in ["item/started", "item/completed"] {
            line(
                &shared,
                &format!(
                    r#"{{"method":"{method}","params":{{"item":{{"type":"userMessage","id":"i","content":[{{"type":"text","text":"Hit the limit."}}]}},"turnId":"turn-7"}}}}"#
                ),
            );
        }
        let events: Vec<_> = shared
            .events
            .lock()
            .unwrap()
            .drain(..)
            .map(|event| (event.kind, event.text))
            .collect();
        assert_eq!(
            events,
            [(ai6::TAKEN_EVENT.to_owned(), Some("1".to_owned()))]
        );
        line(&shared, r#"{"method":"turn/completed","params":{}}"#);
        assert!(shared.steering.lock().unwrap().turn.is_none());
    }
}
