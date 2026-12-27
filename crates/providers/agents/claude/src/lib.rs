//! Claude Code's stream-json implementation of AI6's AgentHandler contract.

#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

ai6::guatiao::providers!(ClaudeHandler);

mod loadout;
mod settings;
mod stream;

#[cfg(test)]
mod fixed;

use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use ai6::directorates::m::assistant::SKILLS_PLUGIN;
use ai6::directorates::m::identity::RunId;
use ai6::directorates::q::terminal::{AgentTerminal, exit_code_text};
use ai6::directorates::section_00::agent::{
    AgentHandler, AgentResume, AgentStart, Answer, AssistantMode, ChoiceInfo, ModelInfo,
    RunOverlays, RunRecordFile, RunRecordQuery, StartOptions, clearance_reads_only,
    clearance_runs_commands,
};
use ai6::directorates::section_00::assistant::{SCRIPT_ENVIRONMENT, credential_dir_var};
use ai6::directorates::section_00::denied::DenyList;
use ai6::directorates::section_00::gate::{GATE_PROGRAM_ENV, WEB_GATE_ARGS};
use ai6::directorates::section_00::ledger_seed::{
    CLAUDE, SeedRequest, discard_transcript, new_session_id, write_transcript,
};
use ai6::directorates::section_00::listing;
use ai6::directorates::section_00::loadout::{LoadoutSupport, RunLoadout};
use ai6::directorates::section_00::programs;
use ai6::directorates::section_00::records;
use ai6::guatiao::library::{Object, ProviderError};
use ai6::guatiao::{FromValue, Provider, Schema, Status, ToValue};
use ai6::micro_usd;
#[cfg(test)]
use ai6::station::settings_status::lines;
use ai6::station::settings_status::{SettingsNotice, allowed_tool};
use ai6::{
    AgentEvent, AgentMessage, AgentSession, Bucket, BucketStatus, CacheLifetime, DENIED_EVENT,
    LIMIT_EVENT, LimitHit, LimitKind, Refill, RunNetwork, SessionChange, SessionCommand, Spend,
    UsageReport, UsageSource, UsageSupport, infer_limit,
};
use coqui_acp_claude::harness::event::{Content, Event as ClaudeEvent, TurnEnd};
use coqui_acp_claude::harness::mode::Mode as NeutralMode;
use coqui_acp_claude::{
    ClaudeLaunch, ClaudeSession as Session, ClaudeSettings as DriverSettings, Error as ClaudeError,
    SessionStart,
};
use serde::Deserialize;
#[cfg(test)]
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use settings::{
    Credentials, Denied, DeniedFile, HookCommand, HookGroup, HttpServer, InitializeRequest,
    McpConfig, McpServer, Permissions, Sandbox, ScriptFilesystem, ScriptNetwork, ScriptSandbox,
    SettingsDocument, UserLine,
};
use stream::{InitializeAnswer, JsonObject, StreamLine};

use ai6_api::handler_terminal::{Link, TerminalSpawn};

/// Claude Code AgentHandler configuration.
#[derive(Debug, Clone, ToValue, FromValue, Schema)]
#[map(crate = ::ai6::guatiao, deny_unknown_fields)]
pub struct ClaudeConfig {
    /// Executable visible to the AI6-owned terminal environment.
    #[map(default = String::from("claude"))]
    pub executable: String,
    /// Bytes of one line of Claude Code's output the Run holds before handing over what it
    /// has. Default 67108864 (64 MiB).
    #[map(default = 64 * 1024 * 1024)]
    pub json_line_bytes: u64,
    /// Bytes of one terminal control sequence before it is dropped. Default 64.
    #[map(default = 64)]
    pub csi_bytes: u64,
    /// How many of the last non-JSON lines a failed Run quotes. Default 8.
    #[map(default = 8)]
    pub tail_lines: u64,
    /// Bytes of each of those lines a failed Run quotes. Default 512.
    #[map(default = 512)]
    pub tail_line_bytes: u64,
    /// Milliseconds a closing Run waits for Claude Code to have exited. Default 2000.
    #[map(default = 2_000)]
    pub close_wait_ms: u64,
    /// Milliseconds the end of the output waits for Claude Code's exit status. Default 1000.
    #[map(default = 1_000)]
    pub exit_wait_ms: u64,
    /// Milliseconds a listing of the models an account may use waits for Claude Code to answer.
    /// Default 30000.
    #[map(default = 30_000)]
    pub models_wait_ms: u64,
    /// Milliseconds a starting Run waits for Claude Code to answer its `initialize` request.
    /// Claude Code answers only after its `SessionStart` hooks have run, so a slow host or a
    /// user with several hooks needs more. Default 30000.
    #[map(default = 30_000)]
    pub initialize_wait_ms: u64,
    /// Claude Code permission rules added to the allow list of a Mission's tools. A rule for a
    /// tool the list keeps out (`WebFetch(domain:example.com)`, or `Bash` at `desk`) offers that
    /// tool and lifts its default denial. Each rule starts with a letter.
    #[schema(section = "agent")]
    #[map(default)]
    pub allowed_tools: Vec<String>,
    /// Permission rules added to the deny list; a deny rule beats an allow rule.
    #[schema(section = "agent")]
    #[map(default)]
    pub denied_tools: Vec<String>,
    /// Loads `coqui-acp`'s hook plugin into each Run, so Claude Code's own events reach the Station: the error that ended
    /// a failed turn, the subagents and compactions of a turn and a model switch, which the Run ledger keeps on the line
    /// that ends the turn. A report is advice: a failure it calls a limit moves the Run to another account only when the
    /// turn's own result line agrees with it. Off by default, and on only for a Claude Code that runs on the handler's own
    /// host: for a Run placed on a Theater (under the field runner or the detached wrapper) it stays off, and the Run says
    /// so. The listener's token is in Claude Code's environment, which the Run's own commands can read, so turning it on
    /// is reported as a weakening.
    #[map(default)]
    pub hook_plugin: bool,
    /// Milliseconds the end of a failed turn waits for the plugin's report of why it failed. Default 500.
    #[map(default = 500)]
    pub hook_wait_ms: u64,
}

impl Default for ClaudeConfig {
    fn default() -> Self {
        Self {
            executable: String::from("claude"),
            json_line_bytes: 64 * 1024 * 1024,
            csi_bytes: 64,
            tail_lines: 8,
            tail_line_bytes: 512,
            close_wait_ms: 2_000,
            exit_wait_ms: 1_000,
            models_wait_ms: 30_000,
            initialize_wait_ms: 30_000,
            allowed_tools: Vec::new(),
            denied_tools: Vec::new(),
            hook_plugin: false,
            hook_wait_ms: 500,
        }
    }
}

/// What an Agent's `handler_settings` change about a Mission's tools, on top of [`FIELD_ALLOWED`]
/// and [`FIELD_DENIED`] and, at `desk`, [`DESK_DENIED`]. Answer-only and assistant Runs ignore
/// them. Unknown keys are refused.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ClaudeSettings {
    /// Claude Code permission rules added to the allow list. A rule for a tool the list keeps
    /// out (`WebFetch(domain:example.com)`, or `Bash` at `desk`) offers that tool and lifts its
    /// default denial.
    allowed_tools: Vec<String>,
    /// Claude Code permission rules added to the deny list; a deny rule beats an allow rule.
    denied_tools: Vec<String>,
}

impl ClaudeSettings {
    /// Reads an Agent's settings. Each rule must start with a letter, so that none is read as
    /// another option of the variadic flag it goes in.
    fn of(config: &ClaudeConfig) -> Result<Self, String> {
        let settings = Self {
            allowed_tools: config.allowed_tools.clone(),
            denied_tools: config.denied_tools.clone(),
        };
        for rule in settings.allowed_tools.iter().chain(&settings.denied_tools) {
            if !rule.starts_with(|first: char| first.is_ascii_alphabetic()) {
                return Err(format!("{rule:?} is not a Claude Code permission rule"));
            }
        }
        Ok(settings)
    }
}

/// The `request_id` of the `initialize` request that lists models.
const MODELS_REQUEST: &str = "ai6-models";

/// The one line a model check asks.
const CHECK_LINE: &str = "Reply with the single word: ready";

/// The format of Claude Code's Run transcript.
pub const RECORD_FORMAT: &str = "claude-code-jsonl";

/// Claude Code's transcript of the Run `query` names, when it is on this host.
fn claude_record(query: &RunRecordQuery) -> Option<RunRecordFile> {
    if !records::file_safe(&query.run_id) {
        return None;
    }
    let root = records::configured_dir(&query.environment, "CLAUDE_CONFIG_DIR", ".claude")?;
    let name = format!("{}.jsonl", query.run_id);
    let path = records::find_file(&root.join("projects"), 1, &|file| file == name)?;
    Some(RunRecordFile {
        path: path.to_string_lossy().into_owned(),
        format: RECORD_FORMAT.to_owned(),
    })
}

/// The efforts `--effort` takes (Claude Code 2.1.318); a model takes them only where it says so.
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// The models in Claude Code's answer to `initialize`, unknown when the answer has no list.
fn models_of(listed: &InitializeAnswer) -> Answer<Vec<ModelInfo>> {
    if !listed.succeeded() {
        return Answer::unknown("Claude Code refused the request to list its models");
    }
    let Some(models) = listed.models() else {
        return Answer::unknown("this Claude Code does not list its models");
    };
    Answer::known(
        models
            .filter_map(|model| {
                let id = model.value.text()?;
                let resolved = model
                    .resolved_model
                    .text()
                    .filter(|resolved| *resolved != id);
                let description = match (model.description.text(), resolved) {
                    (Some(text), Some(resolved)) => {
                        Some(format!("{text} (resolves to {resolved})"))
                    }
                    (Some(text), None) => Some(text.to_owned()),
                    (None, Some(resolved)) => Some(format!("resolves to {resolved}")),
                    (None, None) => None,
                };
                // A model that says it takes effort and names no levels takes the CLI's own.
                let mut efforts: Vec<_> = (model.supports_effort.copied() == Some(true))
                    .then(|| model.supported_effort_levels.get())
                    .flatten()
                    .into_iter()
                    .flatten()
                    .filter_map(|effort| effort.text().map(str::to_owned))
                    .collect();
                if efforts.is_empty()
                    && listed.models().is_some_and(|mut models| {
                        models.any(|entry| {
                            entry.value.text() == Some(id)
                                && entry.supports_effort.copied() == Some(true)
                        })
                    })
                {
                    efforts.extend(EFFORTS.map(str::to_owned));
                }
                Some(ModelInfo {
                    name: model
                        .display_name
                        .text()
                        .filter(|name| *name != id)
                        .map(str::to_owned),
                    id: id.to_owned(),
                    description,
                    efforts,
                })
            })
            .collect(),
    )
}

/// What Claude Code can start with: its models from `initialize` (each with the efforts it
/// takes), the efforts its command line takes, the modes `coqui-acp-claude` maps to its
/// permission modes, and nothing else, since it has no other option to choose and no command
/// that lists its sessions.
fn start_options_of(models: Answer<Vec<ModelInfo>>) -> StartOptions {
    StartOptions {
        models,
        efforts: Answer::known(EFFORTS.iter().map(|id| ChoiceInfo::of(*id)).collect()),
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
        sessions: Answer::NotSupported,
    }
}

/// Starts and resumes Claude Code streams for AI6 Agent Runs.
#[derive(Provider)]
#[provider(
    AgentHandler,
    id = "claude",
    name = "Claude Code",
    crate = ::ai6::guatiao,
    config = ClaudeConfig
)]
pub struct ClaudeHandler {
    config: ClaudeConfig,
    settings: ClaudeSettings,
}

impl TryFrom<ClaudeConfig> for ClaudeHandler {
    type Error = ProviderError;

    fn try_from(config: ClaudeConfig) -> Result<Self, Self::Error> {
        if config.executable.trim().is_empty() {
            return Err(refuse(
                Status::GUATIAO_ERR_BAD_VALUE,
                "Claude executable is empty",
            ));
        }
        let settings = ClaudeSettings::of(&config).map_err(|reason| {
            refuse(
                Status::GUATIAO_ERR_BAD_VALUE,
                format!("handler_settings: {reason}"),
            )
        })?;
        Ok(Self { config, settings })
    }
}

impl AgentHandler for ClaudeHandler {
    /// Claude Code states its usage only in a turn's events: a `result` carries the process's
    /// running spend and a `rate_limit_event` a window. Nothing reads it between turns, so a
    /// Station keeps a timed retry for a limited account instead of polling.
    fn usage_support(&self) -> Result<UsageSupport, ProviderError> {
        Ok(UsageSupport::new(vec![UsageSource::Reported], true).needs_turn(true))
    }

    /// Claude Code with `-p` and stream-json reads JSON lines from standard input, which must not
    /// be a terminal: on one it exits at once.
    fn stdio(&self) -> Result<ai6::HarnessStdio, ProviderError> {
        Ok(ai6::HarnessStdio::Json)
    }

    /// `/compact` and `/clear` are slash commands Claude Code runs as user turns in stream-json
    /// input, in the process that holds the conversation.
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

    /// None: a Run below `field`, and one at a clearance this handler does not know, is offered no
    /// command tool, and one at `read` no tool that changes a file.
    fn clearance_refusal(&self, _clearance: String) -> Result<Option<String>, ProviderError> {
        Ok(None)
    }

    fn read_only_refusal(&self) -> Result<Option<String>, ProviderError> {
        Ok(None)
    }

    fn program(&self) -> Result<Option<String>, ProviderError> {
        Ok(Some(self.config.executable.clone()))
    }

    /// Claude Code takes stdio MCP servers (`--mcp-config`) and filters a server's tools by rule; its
    /// sandbox, where one runs (macOS, Linux and WSL2 with `bwrap` and `socat`), limits the commands
    /// a Run starts to the profile's writes and hosts.
    fn loadout_support(&self) -> Result<LoadoutSupport, ProviderError> {
        Ok(loadout::support(std::env::var_os("PATH")))
    }

    /// stream-json's user message takes base64 `image` blocks beside its text.
    fn image_input(&self) -> Result<Option<String>, ProviderError> {
        Ok(None)
    }

    /// Claude Code keeps each Run as `projects/<directory>/<run>.jsonl` under its
    /// configuration directory (`CLAUDE_CONFIG_DIR`, else `~/.claude`), one JSON object per
    /// line.
    fn run_record(&self, query: RunRecordQuery) -> Result<Option<RunRecordFile>, ProviderError> {
        Ok(claude_record(&query))
    }

    /// Claude Code's sandbox runs on macOS (Seatbelt, built in) and on Linux and WSL2 with
    /// `bwrap` and `socat` on the harness's `PATH`; on native Windows it runs commands
    /// unsandboxed (code.claude.com/docs/en/sandboxing). WSL1 passes this check and is caught
    /// by `failIfUnavailable`, which makes Claude Code exit at start.
    fn assistant_scripts(
        &self,
        environment: BTreeMap<String, String>,
    ) -> Result<Option<String>, ProviderError> {
        Ok(script_sandbox_missing(
            std::env::consts::OS,
            environment
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("PATH"))
                .map(|(_, path)| std::ffi::OsString::from(path))
                .or_else(|| std::env::var_os("PATH")),
        ))
    }

    /// An assistant's web tools are offered only to the hosts its network lists, and its scripts
    /// run in the sandbox with those hosts and no other.
    fn assistant_network(&self) -> Result<Option<String>, ProviderError> {
        Ok(None)
    }

    /// Under `--restricted`, Claude Code 2.1.311 loads skills only from a `--plugin-dir`
    /// plugin, which holds exactly the assistant's.
    fn assistant_skills(&self) -> Result<Option<String>, ProviderError> {
        Ok(None)
    }

    /// Each rule of `allowed_tools` that a default list does not hold. A rule the settings deny as
    /// well allows nothing, so it is not one. A rule for what only `desk` keeps out is one however
    /// the Agent is configured, since any Agent can come to work at `desk`.
    fn weakenings(&self) -> Result<Vec<SettingsNotice>, ProviderError> {
        let denied = &self.settings.denied_tools;
        let plugin = self.config.hook_plugin.then(|| {
            SettingsNotice::non_default("hook_plugin", true, false).detail(
                "each Run's Claude Code reports turn failures and subagent output to a loopback listener whose token the Run's commands can read, so a Run can claim a limit and move to another account",
            )
        });
        Ok(plugin
            .into_iter()
            .chain(
                self.settings
                    .allowed_tools
                    .iter()
                    .filter(|rule| !denied.contains(rule))
                    .filter_map(|rule| {
                        if DESK_DENIED.contains(&rule_tool(rule)) {
                            Some(allowed_tool(rule, "desk", None))
                        } else if READ_TOOLS.contains(&rule.as_str()) {
                            Some(allowed_tool(
                                rule,
                                "desk",
                                Some("it lifts the working-directory rooting of their reads"),
                            ))
                        } else if FIELD_ALLOWED.contains(&rule.as_str()) {
                            None
                        } else {
                            Some(allowed_tool(rule, "field", None))
                        }
                    }),
            )
            .collect())
    }

    /// Claude Code answers an `initialize` control request with the models its account may
    /// pick (`models[].value`, `displayName`, `resolvedModel`, the efforts each takes), before
    /// any model turn and with no network. The list follows the kind of login the environment
    /// gives it (an API key, a subscription, a gateway), not a check of the account's standing.
    /// Its efforts and permission modes are what its command line takes; it has no other
    /// option to choose and no command that lists its sessions, so those are not supported.
    fn start_options(
        &self,
        environment: BTreeMap<String, String>,
    ) -> Result<StartOptions, ProviderError> {
        let wait = std::time::Duration::from_millis(self.config.models_wait_ms);
        let asked = listing::ask(
            &self.config.executable,
            &[
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
            ],
            &environment,
            wait,
            |harness| {
                harness.send(&InitializeRequest::new(MODELS_REQUEST))?;
                harness.next_where(|line: &JsonObject<InitializeAnswer>| {
                    line.0.answers(MODELS_REQUEST)
                })
            },
        );
        Ok(start_options_of(match asked {
            Ok(answer) => models_of(&answer.0),
            Err(reason) => Answer::unknown(reason),
        }))
    }

    /// One user line to Claude Code on `model`, limited to one turn: the model is there when its
    /// `result` line is not an error. The reason never repeats what Claude Code printed, which
    /// may echo the environment.
    fn check_model(
        &self,
        environment: BTreeMap<String, String>,
        model: Option<String>,
    ) -> Result<Option<String>, ProviderError> {
        let wait = std::time::Duration::from_millis(self.config.models_wait_ms);
        let mut arguments = vec![
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--max-turns",
            "1",
        ];
        if let Some(model) = model.as_deref() {
            arguments.extend(["--model", model]);
        }
        let asked = listing::ask(
            &self.config.executable,
            &arguments,
            &environment,
            wait,
            |harness| {
                harness.send(&UserLine::new(CHECK_LINE))?;
                harness.next_where(|line: &JsonObject<StreamLine>| {
                    line.0.kind.text() == Some("result")
                })
            },
        );
        Ok(match asked {
            Ok(line) if line.0.is_error.copied() != Some(true) => None,
            Ok(_) => Some("its model answered the one-line question with an error".to_owned()),
            Err(reason) => Some(reason),
        })
    }

    fn start(
        &self,
        request: AgentStart,
        terminal: Object<dyn AgentTerminal>,
    ) -> Result<Object<dyn ai6::AgentSession>, ProviderError> {
        let minimum_version = request
            .environment
            .get(THEATER_PLUGIN_MIN_VERSION_ENV)
            .cloned();
        let mut argv = Vec::new();
        // With no first message to carry it (the Station sends it itself), the Run's own part
        // stays in the file.
        let (stable, own) = split_context(
            &request.overlays,
            &request.initial_context,
            !request.prompt.is_empty(),
        );
        let private = add_context(&mut argv, &stable, request.assistant.as_ref())?;
        add_launch_options(
            &mut argv,
            request.model.as_deref(),
            request.effort.as_deref(),
        );
        add_budget(&mut argv, request.max_cost_micro_usd);
        if let Some(turns) = request
            .environment
            .get(TRIAL_MAX_TURNS_ENV)
            .and_then(|turns| turns.parse::<std::num::NonZeroU32>().ok())
        {
            argv.extend(["--max-turns".to_owned(), turns.to_string()]);
        }
        let mode = Mode {
            project_settings: request.project_settings,
            project_mcp: request.project_mcp,
            answer_only: request.answer_only,
            commands: clearance_runs_commands(&request.clearance),
            reads_only: clearance_reads_only(&request.clearance),
            web: &request.web,
        };
        add_settings(
            &mut argv,
            &request.environment,
            &request.working_directory,
            mode,
            &self.settings,
            request.assistant.as_ref(),
            &request.overlays,
        )?;
        loadout::apply(
            &mut argv,
            &request.loadout,
            &request.environment,
            &request.working_directory,
            request.answer_only
                || request.assistant.is_some()
                || clearance_reads_only(&request.clearance),
        )?;
        // Where a transcript was written, so a start that fails leaves none behind.
        let mut written = None;
        let (session, expected_run_id) = if let Some(ledger) = &request.ledger {
            let config_dir = records::configured_dir(
                &request.environment,
                "CLAUDE_CONFIG_DIR",
                ".claude",
            )
            .ok_or_else(|| {
                refuse(
                    Status::GUATIAO_ERR_INTERNAL,
                    "Claude Code's configuration directory (`CLAUDE_CONFIG_DIR` or `HOME`) is not set",
                )
            })?;
            let session = ledger.session.clone().unwrap_or_else(new_session_id);
            let expected = RunId::try_new(session.clone())
                .map_err(|error| refuse(Status::GUATIAO_ERR_BAD_VALUE, error.to_string()))?;
            let document = &ledger.document;
            let seed = SeedRequest::new(CLAUDE, &request.working_directory, &session);
            write_transcript(document, &seed, &config_dir)
                .map_err(|why| refuse(Status::GUATIAO_ERR_BAD_VALUE, why))?;
            written = Some((session.clone(), config_dir));
            (SessionStart::Resume(session), Some(expected))
        } else {
            (SessionStart::Chosen, None)
        };
        let started = open(Opening {
            config: &self.config,
            terminal,
            flags: argv,
            cwd: &request.working_directory,
            environment: with_cache_lifetime(
                harness_environment(
                    &request.environment,
                    request.answer_only || request.assistant.is_some(),
                    request.assistant.as_ref(),
                ),
                request.cache_lifetime,
            ),
            session,
            expected_run_id,
            restricted: restriction(request.answer_only, request.assistant.as_ref()),
            private,
            minimum_version,
            loadout: request.loadout.clone(),
        });
        let operation = match started {
            Ok(operation) => operation,
            Err(error) => {
                if let Some((session, config_dir)) = &written {
                    discard_transcript(CLAUDE, session, config_dir);
                }
                return Err(error);
            }
        };
        // An empty prompt is the Station holding the first message until the hook that turns this Run's tools to
        // its Theater is in force; it sends the message itself then.
        if !request.prompt.is_empty()
            && let Err(error) = operation.send(&with_run_context(&own, &request.prompt))
        {
            let _ = operation.close();
            if let Some((session, config_dir)) = &written {
                discard_transcript(CLAUDE, session, config_dir);
            }
            return Err(error);
        }
        Ok(operation.into_object())
    }

    fn resume(
        &self,
        request: AgentResume,
        terminal: Object<dyn AgentTerminal>,
    ) -> Result<Object<dyn ai6::AgentSession>, ProviderError> {
        let minimum_version = request
            .environment
            .get(THEATER_PLUGIN_MIN_VERSION_ENV)
            .cloned();
        let expected_run_id = request.run_id.clone();
        let mut argv = Vec::new();
        // Claude Code 2.1.310 reuses the system prompt it recorded with the Run
        // (`--system-prompt-snapshot`, on by default) until the Run is compacted; after
        // that, or with the snapshot off, it builds the prompt from this launch's flags.
        // As at a start, the stable part is the file and the Run's own part (new for this launch)
        // leads the message; with no message to carry it, or no boundary, all of it stays in the file.
        let (stable, own) = split_context(
            &request.overlays,
            &request.initial_context,
            request.message.is_some(),
        );
        let private = add_context(&mut argv, &stable, request.assistant.as_ref())?;
        add_launch_options(
            &mut argv,
            request.model.as_deref(),
            request.effort.as_deref(),
        );
        add_budget(&mut argv, request.max_cost_micro_usd);
        // Flags, not the Run's record, decide the tools: Claude Code 2.1.316 resumed a Run
        // started with `Bash` and without it on the flags of each launch, either way round.
        let mode = Mode {
            project_settings: request.project_settings,
            project_mcp: request.project_mcp,
            answer_only: request.answer_only,
            commands: clearance_runs_commands(&request.clearance),
            reads_only: clearance_reads_only(&request.clearance),
            web: &request.web,
        };
        add_settings(
            &mut argv,
            &request.environment,
            &request.working_directory,
            mode,
            &self.settings,
            request.assistant.as_ref(),
            &request.overlays,
        )?;
        loadout::apply(
            &mut argv,
            &request.loadout,
            &request.environment,
            &request.working_directory,
            request.answer_only
                || request.assistant.is_some()
                || clearance_reads_only(&request.clearance),
        )?;
        let operation = open(Opening {
            config: &self.config,
            terminal,
            flags: argv,
            cwd: &request.working_directory,
            environment: with_cache_lifetime(
                harness_environment(
                    &request.environment,
                    request.answer_only || request.assistant.is_some(),
                    request.assistant.as_ref(),
                ),
                request.cache_lifetime,
            ),
            session: SessionStart::Resume(request.run_id.to_string()),
            expected_run_id: Some(expected_run_id),
            restricted: restriction(request.answer_only, request.assistant.as_ref()),
            private,
            minimum_version,
            loadout: request.loadout.clone(),
        })?;
        if let Some(message) = request.message
            && let Err(error) = operation.send(&with_run_context(&own, &message))
        {
            let _ = operation.close();
            return Err(error);
        }
        Ok(operation.into_object())
    }
}

/// Divides a Run's start-up context, routing lines placed, at `routing_after`: the part that is
/// the same for every Run of an Agent and role, then the Run's own part (the routing lines, a
/// hand-off, the briefing, notices). The handler puts the first in the system prompt and the
/// second in front of the first user message, so the system prompt, which Claude Code caches as
/// one unit, does not change from Run to Run and a cache can read it again. With `routing_after`
/// unset, or when `movable` is false, the Run has no own part and everything is the first.
fn split_context(
    overlays: &ai6::RunOverlays,
    context: &[String],
    movable: bool,
) -> (Vec<String>, Vec<String>) {
    let mut routed = overlays.routed_context(context, true);
    let Some(after) = overlays.routing_after.filter(|_| movable) else {
        return (routed, Vec::new());
    };
    let at = usize::try_from(after)
        .unwrap_or(usize::MAX)
        .min(context.len());
    let own = routed.split_off(at.min(routed.len()));
    (routed, own)
}

/// `prompt` with the Run's own context part in front, in a `<run-context>` block, so the
/// system prompt stays the same for every Run of an Agent and role (see [`split_context`]). A
/// message in AI6's content form keeps its form: the block goes in front of its text.
fn with_run_context(own: &[String], prompt: &str) -> String {
    if own.is_empty() {
        return prompt.to_owned();
    }
    let block = format!("<run-context>\n{}\n</run-context>\n\n", own.join("\n\n"));
    match ai6::MessageContent::decode(prompt) {
        Some(mut content) => {
            content.text = format!("{block}{}", content.text);
            content.encode()
        }
        None => format!("{block}{prompt}"),
    }
}

/// Gives Claude Code the Run's standing context: `parts`, then the assistant mode's context file
/// when it has one, as one `--append-system-prompt-file`. A command line holds 32,767 characters
/// on Windows and a charge's logbook alone can pass that, so the text goes through a file in a
/// directory of its own (owner-only), which the returned guard removes when the Run ends.
/// `None` when there is no context.
fn add_context(
    argv: &mut Vec<String>,
    parts: &[String],
    assistant: Option<&AssistantMode>,
) -> Result<Option<tempfile::TempDir>, ProviderError> {
    let mut text = parts.join("\n\n");
    if let Some(path) = assistant.and_then(|mode| mode.context_file.as_ref()) {
        let file = std::fs::read(path).map_err(|error| {
            refuse(
                Status::GUATIAO_ERR_INTERNAL,
                format!("the assistant's context file: {error}"),
            )
        })?;
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&String::from_utf8_lossy(&file));
    }
    if text.is_empty() {
        return Ok(None);
    }
    let directory = tempfile::Builder::new()
        .prefix("ai6-claude-")
        .tempdir()
        .map_err(|error| {
            refuse(
                Status::GUATIAO_ERR_INTERNAL,
                format!("the Run's private directory: {error}"),
            )
        })?;
    #[cfg(unix)]
    std::fs::set_permissions(
        directory.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .map_err(|error| {
        refuse(
            Status::GUATIAO_ERR_INTERNAL,
            format!("the Run's private directory: {error}"),
        )
    })?;
    let path = directory.path().join("context.md");
    write_private(&path, text.as_bytes()).map_err(|error| {
        refuse(
            Status::GUATIAO_ERR_INTERNAL,
            format!("the Run's context file: {error}"),
        )
    })?;
    argv.extend([
        "--append-system-prompt-file".to_owned(),
        path.to_string_lossy().into_owned(),
    ]);
    Ok(Some(directory))
}

/// Writes `bytes` to a new file only its owner may read.
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(bytes)
}

/// Adds the model and effort, each as one `--flag=VALUE` argument: a value that starts with `-`
/// is then never read as another option.
fn add_launch_options(argv: &mut Vec<String>, model: Option<&str>, effort: Option<&str>) {
    if let Some(model) = model {
        argv.push(format!("--model={model}"));
    }
    if let Some(effort) = effort {
        argv.push(format!("--effort={effort}"));
    }
}

/// The environment variable that names the plugin whose hook turns Claude Code's shell tools to the Theater: the
/// take-over. The Station writes the plugin and its hook command; Claude Code only loads it.
const THEATER_PLUGIN_ENV: &str = "AI6_THEATER_PLUGIN_DIR";

/// The oldest Claude Code whose hook refuses a call when it fails, which the Station names beside the plugin: an
/// older one lets a call go on when the hook cannot start, so a Run on it is refused.
const THEATER_PLUGIN_MIN_VERSION_ENV: &str = "AI6_THEATER_PLUGIN_MIN_VERSION";

/// Claude's shell tools: with the take-over they stay on in remote-hands mode, since the plugin's hook runs each
/// command in the Theater.
const SHELL_TOOLS: [&str; 2] = ["Bash", "PowerShell"];

/// Claude's own shell and file tools, turned off in remote-hands mode so that nothing the
/// harness does lands on the Station (the shell tools only when there is no take-over).
const OWN_TOOLS: [&str; 8] = [
    "Bash",
    "PowerShell",
    "Edit",
    "Write",
    "NotebookEdit",
    "Read",
    "Glob",
    "Grep",
];

/// The built-in tools a Mission's Run is offered at `field` and `00` (`--tools`), and at `desk`
/// less [`DESK_DENIED`]. `dontAsk` does not stop a tool that
/// needs no approval: without this list Claude Code 2.1.316 ran `Agent`, `CronCreate` and
/// `SendMessage` under it, and fetched `docs.python.org` with `WebFetch`, its rules empty. By
/// default it offers the four `Task` tools in place of `TodoWrite`
/// (code.claude.com/docs/en/tools-reference, "Task tool availability"), so both are named.
const FIELD_TOOLS: [&str; 13] = [
    "Read",
    "Glob",
    "Grep",
    "Edit",
    "Write",
    "NotebookEdit",
    "Bash",
    "PowerShell",
    "TodoWrite",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskUpdate",
];

/// The built-in tool that finds a deferred tool. Naming it in `--tools` makes Claude Code defer every
/// MCP tool and the `Task` and `NotebookEdit` tools: only their names reach the model until it
/// searches, which cut a field Run's first request from 29.4k to 16.5k tokens (Claude Code
/// 2.1.330). A Run that holds the Cable tools is offered it, except in remote-hands mode, where
/// the Theater's tools stay loaded, and when an Agent's `denied_tools` rule names it.
const TOOL_SEARCH: &str = "ToolSearch";

/// A Mission Run's allow rules at `field` and `00`, besides its own MCP servers, and at `desk`
/// less [`DESK_DENIED`]. `Edit(/**)` is rooted at the
/// working directory for a rule given as a flag, and covers `Write` and `NotebookEdit`
/// (code.claude.com/docs/en/permissions, "Read and Edit").
const FIELD_ALLOWED: [&str; 11] = [
    "Read",
    "Glob",
    "Grep",
    "Edit(/**)",
    "Bash",
    "PowerShell",
    "TodoWrite",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskUpdate",
];

/// What a field Run is denied by name, besides not being offered it: a deny rule beats any
/// allow rule the user's or a pinned project's settings hold.
const FIELD_DENIED: [&str; 3] = ["WebFetch", "WebSearch", "Agent"];

/// What a `desk` Run is denied besides [`FIELD_DENIED`]: anything that runs a command, and
/// the Theater's own writing tools, which take any path on the Theater where `Edit(/**)` stays in the working
/// directory. A rule in `allowed_tools` lifts each, as a weakening.
const DESK_DENIED: [&str; 6] = [
    "Bash",
    "PowerShell",
    "mcp__ai6-theater__exec",
    "mcp__ai6-theater__fs_write",
    "mcp__ai6-theater__edit",
    "mcp__ai6-theater__apply_patch",
];

/// Every tool an answer-only Run is denied by name, besides `--tools=` turning the
/// built-in ones off: Claude's own tools, its web and sub-agent tools, and any MCP tool.
const ANSWER_ONLY_DENIED: &str = "Bash,PowerShell,Edit,Write,NotebookEdit,Read,Glob,Grep,\
                                  WebFetch,WebSearch,Task,Agent,TodoWrite,mcp__*";

/// Turns off Claude Code's server-side advisor tool, which the API runs outside any MCP
/// server and which neither `--restricted`, `--tools=` nor a deny rule removes
/// (code.claude.com/docs/en/advisor; read by Claude Code 2.1.310 from its environment).
const DISABLE_ADVISOR_ENV: &str = "CLAUDE_CODE_DISABLE_ADVISOR_TOOL";

/// Turns off Claude Code's auto memory, which would keep notes under the user's own
/// `~/.claude/projects/` beside the assistant's memory in her repository
/// (code.claude.com/docs/en/memory, read 2026-10-27).
const DISABLE_AUTO_MEMORY_ENV: &str = "CLAUDE_CODE_DISABLE_AUTO_MEMORY";

/// Stops Claude Code loading any `CLAUDE.md` memory file, the user's own among them: with
/// `--setting-sources user` alone the global one still reached the model
/// (Claude Code 2.1.326, probed against the loopback stand-in).
const DISABLE_CLAUDE_MDS_ENV: &str = "CLAUDE_CODE_DISABLE_CLAUDE_MDS";

/// Turns WebFetch off altogether (code.claude.com/docs/en/env-vars, Claude Code 2.1.285 or
/// later), beside leaving it out of `--tools`.
const DISABLE_WEB_FETCH_ENV: &str = "CLAUDE_CODE_DISABLE_WEB_FETCH";

/// Milliseconds Claude Code's MCP client waits for a tool call (default 60 s, which would end a
/// longer `theater_run`); the Station names the longest call in `AI6_THEATER_MCP_TIMEOUT_MS`.
const MCP_TOOL_TIMEOUT_ENV: &str = "MCP_TOOL_TIMEOUT";

/// Turns off every connection Claude Code makes besides the model's and its MCP servers':
/// telemetry (event logging to api.anthropic.com), feature-flag fetches, update checks and
/// feedback. Measured with Claude Code 2.1.335 on Linux in a namespace with only loopback: with
/// `ANTHROPIC_BASE_URL` on loopback it still dialled api.anthropic.com:443 at start, and with this
/// set it dialled nothing (`DISABLE_TELEMETRY` alone left one attempt under an OAuth login).
const DISABLE_NONESSENTIAL_TRAFFIC_ENV: &str = "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC";

/// The harness's environment: `environment`, with the advisor turned off for a restricted
/// (answer-only or assistant) Run, instruction files off for an answer-only one, auto memory off
/// and nonessential traffic off ([`DISABLE_NONESSENTIAL_TRAFFIC_ENV`], unless the environment
/// sets it) for an assistant, and WebFetch off for an assistant whose network reaches no host. A Run with
/// the Theater tools gets [`MCP_TOOL_TIMEOUT_ENV`] set to the longest call, unless the Agent's own
/// environment sets it.
fn harness_environment(
    environment: &BTreeMap<String, String>,
    restricted: bool,
    assistant: Option<&AssistantMode>,
) -> BTreeMap<String, String> {
    let mut environment = environment.clone();
    if has_endpoint(&environment, "AI6_THEATER_MCP")
        && let Some(timeout) = environment.get("AI6_THEATER_MCP_TIMEOUT_MS").cloned()
    {
        environment
            .entry(MCP_TOOL_TIMEOUT_ENV.to_owned())
            .or_insert(timeout);
    }
    if is_trial(&environment) {
        environment.insert(DISABLE_WEB_FETCH_ENV.to_owned(), "1".to_owned());
    }
    if restricted {
        environment.insert(DISABLE_ADVISOR_ENV.to_owned(), "1".to_owned());
    }
    if restricted && assistant.is_none() {
        environment.insert(DISABLE_CLAUDE_MDS_ENV.to_owned(), "1".to_owned());
    }
    if let Some(mode) = assistant {
        environment.insert(DISABLE_AUTO_MEMORY_ENV.to_owned(), "1".to_owned());
        // The Agent's own environment wins, so an operator can turn it back on.
        environment
            .entry(DISABLE_NONESSENTIAL_TRAFFIC_ENV.to_owned())
            .or_insert_with(|| "1".to_owned());
        if mode.network.reaches_nothing() {
            environment.insert(DISABLE_WEB_FETCH_ENV.to_owned(), "1".to_owned());
        }
    }
    environment
}

/// What `CLAUDE_CODE_PROMPT_CACHE_TTL` and its sub-agent twin are set to for a Run asking for
/// [`CacheLifetime::Short`]: Claude Code's 5-minute write, which costs 1.25 times the input price.
const SHORT_CACHE_TTL: &str = "5m";

/// The same for [`CacheLifetime::Long`]: the 1-hour write, 2 times the input price.
const LONG_CACHE_TTL: &str = "1h";

/// Claude Code's variables for how long its prompt cache lives, for the conversation and for its
/// sub-agents, compaction and helpers (code.claude.com/docs/en/env-vars, 2.1.242 or later).
const CACHE_TTL_ENVS: [&str; 2] = [
    "CLAUDE_CODE_PROMPT_CACHE_TTL",
    "CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL",
];

/// Turns Claude Code's prompt cache off altogether.
const DISABLE_PROMPT_CACHING_ENV: &str = "DISABLE_PROMPT_CACHING";

/// `environment` with the prompt cache lifetime the Station asked for, as coqui-acp's Claude
/// provider maps it: `short` sets both lifetime variables to `5m`, `long` to `1h`, `off` sets
/// [`DISABLE_PROMPT_CACHING_ENV`], and `default` sets nothing. A value the Agent's own
/// environment already holds wins, so an operator can still choose.
fn with_cache_lifetime(
    mut environment: BTreeMap<String, String>,
    lifetime: CacheLifetime,
) -> BTreeMap<String, String> {
    let ttl = match lifetime {
        CacheLifetime::Short => SHORT_CACHE_TTL,
        CacheLifetime::Long => LONG_CACHE_TTL,
        CacheLifetime::Off => {
            environment
                .entry(DISABLE_PROMPT_CACHING_ENV.to_owned())
                .or_insert_with(|| "1".to_owned());
            return environment;
        }
        _ => return environment,
    };
    for name in CACHE_TTL_ENVS {
        environment
            .entry(name.to_owned())
            .or_insert_with(|| ttl.to_owned());
    }
    environment
}

/// What a restricted (answer-only or assistant) Run may call: its MCP servers' tools, and
/// the built-in tools its mode offers ([`offered_tools`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Allowed {
    servers: Vec<String>,
    builtins: Vec<&'static str>,
}

/// What a restricted Run may call, `None` for a Run that is not restricted.
fn restriction(answer_only: bool, assistant: Option<&AssistantMode>) -> Option<Allowed> {
    match assistant {
        Some(mode) => Some(Allowed {
            servers: mode
                .mcp_servers
                .iter()
                .map(|server| server.name.clone())
                .collect(),
            builtins: offered_tools(mode),
        }),
        None => answer_only.then(Allowed::default),
    }
}

/// The built-in tools an assistant's mode offers: the file tools with directories to write,
/// `Bash` with interpreters, `WebFetch` when the network reaches a host, `WebSearch` only
/// when it is open (a search takes no host list), and `Skill` with skills.
fn offered_tools(mode: &AssistantMode) -> Vec<&'static str> {
    let mut tools = Vec::new();
    if !mode.files.is_empty() {
        tools.extend(ASSISTANT_FILE_TOOLS.split(','));
    }
    if !mode.interpreters.is_empty() {
        tools.push("Bash");
    }
    if !mode.network.reaches_nothing() {
        tools.push("WebFetch");
    }
    if mode.network.open() {
        tools.push("WebSearch");
    }
    if !mode.skills.is_empty() {
        tools.push(SKILL_TOOL);
    }
    tools
}

/// The built-in tool that loads a skill, offered to an assistant with skills.
const SKILL_TOOL: &str = "Skill";

/// What AI6 decided about the Run's settings.
#[derive(Clone, Copy)]
struct Mode<'a> {
    project_settings: bool,
    project_mcp: bool,
    answer_only: bool,
    /// Whether the clearance allows a command tool ([`clearance_runs_commands`]).
    commands: bool,
    /// Whether the Run is held to reading until its plan passes ([`clearance_reads_only`]).
    reads_only: bool,
    /// What the Run's web tools may reach (a Mission's; `denied` for any other Run).
    web: &'a RunNetwork,
}

/// Every built-in tool an assistant Run is denied by name, besides `--tools=` turning the
/// built-in ones off. Unlike [`ANSWER_ONLY_DENIED`] it leaves MCP tools alone: the assistant's
/// servers are how it works.
const ASSISTANT_DENIED: &str = "Bash,PowerShell,Edit,Write,NotebookEdit,Read,Glob,Grep,\
                                WebFetch,WebSearch,Task,Agent,TodoWrite,Skill";

/// The built-in tools of an assistant whose mode names directories to write.
const ASSISTANT_FILE_TOOLS: &str = "Read,Write,Edit,Glob,Grep";

/// The rules that deny writing any path with a name starting with `.` (`.git`,
/// `.gitattributes`, `.claude`), whatever the allow rules say. Measured with Claude Code
/// 2.1.310 on Windows against a loopback stand-in for the API: Write and Edit to `.git/config`,
/// `.GIT/config`, `.git./config`, `PERSONAL\.git\config`, `.gitattributes`, `notes/.hidden`
/// and `scratch/.x` were refused, and so were writes through 8.3 short names (`GIT~1\config`,
/// `GITATT~1`), even after a read.
const DOT_PATHS_DENIED: [&str; 2] = ["Edit(**/.*)", "Edit(**/.*/**)"];

/// Model credentials Claude Code reads (code.claude.com/docs/en/env-vars), removed from every
/// script's environment even when the harness's own environment does not name them.
const MODEL_CREDENTIALS: [&str; 3] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
];

/// Adds the settings flags: assistant ([`add_assistant`]), answer-only ([`add_answer_only`]),
/// or the project settings AI6 allowed, the Station's MCP servers and the green ink gate.
fn add_settings(
    argv: &mut Vec<String>,
    environment: &BTreeMap<String, String>,
    working_directory: &str,
    mode: Mode<'_>,
    settings: &ClaudeSettings,
    assistant: Option<&AssistantMode>,
    overlays: &RunOverlays,
) -> Result<(), ProviderError> {
    if let Some(assistant) = assistant {
        add_assistant(argv, environment, working_directory, assistant)?;
    } else if mode.answer_only {
        add_answer_only(argv);
    } else if mode.reads_only {
        add_no_settings(argv);
        add_read_only_tools(argv, environment);
        add_mcp(argv, environment);
        add_overlay_skills(argv, overlays);
        add_mission_settings(argv, environment, overlays, mode.web);
    } else {
        if mode.commands {
            add_project_settings(argv, mode.project_settings, mode.project_mcp);
        } else {
            add_desk_settings(argv, mode.project_settings, mode.project_mcp);
        }
        add_field_tools(argv, environment, settings, mode.commands, mode.web);
        add_mcp(argv, environment);
        add_overlay_skills(argv, overlays);
        add_mission_settings(argv, environment, overlays, mode.web);
    }
    Ok(())
}

/// Whether the launch has a native overlay skill to load: a plugin directory and a skill for it.
fn loads_overlay_skills(overlays: &RunOverlays) -> bool {
    overlays.plugin_dir.is_some() && overlays.skills.iter().any(|skill| skill.native)
}

/// Loads a Mission's overlay skills: `Skill` joins `--tools`, closed by the next flag, each skill is
/// allowed as `Skill(ai6:<name>)`, and the Station's plugin directory is `--plugin-dir`. Claude Code
/// 2.1.318 listed and launched the plugin's skills with this under `dontAsk`, at `field` and `desk`,
/// and with no `Skill` in `--tools` it answered `No such tool available`.
fn add_overlay_skills(argv: &mut Vec<String>, overlays: &RunOverlays) {
    let Some(dir) = overlays
        .plugin_dir
        .as_ref()
        .filter(|_| loads_overlay_skills(overlays))
    else {
        return;
    };
    let mut add_to = |flag: &str, added: &str| {
        if let Some(at) = argv.iter().position(|arg| arg == flag)
            && let Some(list) = argv.get_mut(at + 1)
        {
            if !list.is_empty() {
                list.push(',');
            }
            list.push_str(added);
        }
    };
    add_to("--tools", SKILL_TOOL);
    let rules: Vec<String> = overlays
        .skills
        .iter()
        .filter(|skill| skill.native)
        .map(|skill| format!("{SKILL_TOOL}({SKILLS_PLUGIN}:{})", skill.name))
        .collect();
    add_to("--allowedTools", &rules.join(","));
    argv.extend(["--plugin-dir".to_owned(), dir.clone()]);
}

/// The one `--settings` a Mission's Run gets: the green ink gate when it has a Station to ask, the
/// WebFetch gate whenever `WebFetch` is in `--tools` (the policy's, or an Agent's own
/// `allowed_tools` rule), and, with overlay skills, no skill's injected command: a skill Claude
/// Code ships or the user's directory holds is not one the Station checked, and its command would
/// run before the gate saw it.
fn add_mission_settings(
    argv: &mut Vec<String>,
    environment: &BTreeMap<String, String>,
    overlays: &RunOverlays,
    web: &RunNetwork,
) {
    let mut settings = gate_of(environment).unwrap_or_default();
    if let Some(web_gate) = mission_web_gate(argv, environment, &sanitized_web(web)) {
        settings.merge(web_gate);
    }
    add_overlay_hooks(&mut settings, environment, overlays);
    if loads_overlay_skills(overlays) {
        settings.disable_skill_shell_execution();
    }
    pin_proxy(&mut settings, environment, web);
    if !settings.is_empty() {
        argv.extend(["--settings".to_owned(), settings.to_text()]);
    }
}

/// The variables that send a harness's requests through the Station's proxy for the Run.
const PROXY_VARIABLES: [&str; 2] = ["HTTP_PROXY", "HTTPS_PROXY"];

/// Puts the Station's proxy for the Run in the `env` of `settings`, with an empty `NO_PROXY`: a
/// settings file's own `env` (the user's, or the project's) would otherwise name no proxy, or
/// except every host from it, and `--settings` outranks them. Nothing when the Run's web reaches
/// no host or the Station gave it no proxy.
fn pin_proxy(
    settings: &mut SettingsDocument,
    environment: &BTreeMap<String, String>,
    web: &RunNetwork,
) {
    if web.reaches_nothing() {
        return;
    }
    let proxies: Vec<(&str, &String)> = PROXY_VARIABLES
        .iter()
        .filter_map(|name| environment.get(*name).map(|value| (*name, value)))
        .collect();
    if proxies.len() != PROXY_VARIABLES.len() {
        return;
    }
    for (name, value) in proxies {
        settings.set_env(name, value);
    }
    settings.set_env("NO_PROXY", "");
}

/// Adds the hooks of the Run's overlays that are on to `settings`: one entry per Claude Code event,
/// running `ai6 overlay-hook` with that event's hooks, which runs them as the specification says and
/// answers in what Claude Code reads. They sit beside the green ink gate, whose deny stands over any
/// of their answers; an overlay's allow is never passed on.
fn add_overlay_hooks(
    settings: &mut SettingsDocument,
    environment: &BTreeMap<String, String>,
    overlays: &RunOverlays,
) {
    use ai6::directorates::section_00::overlay_hook::claude_event_named;
    if overlays.hooks.is_empty() {
        return;
    }
    let Some(program) = hook_program(environment) else {
        return;
    };
    let mut events: Vec<(&str, Vec<&ai6::RunHook>)> = Vec::new();
    for hook in &overlays.hooks {
        let Some(name) = claude_event_named(&hook.event) else {
            continue;
        };
        match events.iter_mut().find(|(held, _)| *held == name) {
            Some((_, group)) => group.push(hook),
            None => events.push((name, vec![hook])),
        }
    }
    settings.set_disable_all_hooks(false);
    for (name, group) in events {
        let limit: u64 = group.iter().map(|hook| hook.timeout).sum::<u64>() + 5;
        let tool = matches!(name, "PreToolUse" | "PostToolUse");
        let hooks = serde_json::to_string(&group).unwrap_or_default();
        let command = HookCommand::new(
            &program,
            [
                "overlay-hook",
                "--harness",
                "claude-code",
                "--hooks",
                &hooks,
            ]
            .map(str::to_owned)
            .to_vec(),
            limit,
            group.iter().any(|hook| hook.refuse),
        );
        settings.push_hook_group(
            name,
            HookGroup::of_overlay(vec![command], tool.then_some("*")),
        );
    }
}

/// An assistant Run, built from its mode's parts: answer-only's restrictions
/// (`--restricted`, only the user's settings) with exactly the mode's MCP servers connected
/// (`--strict-mcp-config`) and their tools allowed without a prompt (`--allowedTools
/// mcp__<name>`), and only the built-in tools [`offered_tools`] names (`--tools`; none is
/// `--tools=`), each other one denied by name.
///
/// With any built-in tool the Run runs under `--permission-mode dontAsk`, which denies
/// every call no rule allows (code.claude.com/docs/en/permissions):
///
/// - `files`: the file tools, which `--restricted` confines to the working directory; reading
///   is allowed anywhere there, writing only under each directory (`Edit(/<dir>/**)`, relative
///   to the working directory; Edit rules cover Write), never to a path with a name starting
///   with `.`.
/// - `interpreters`: `Bash`, allowed only as `Bash(<interpreter> *)`, inside the sandbox
///   [`script_settings`] describes.
/// - network `limited` with hosts: `WebFetch`, allowed as `WebFetch(domain:<host>)` for each
///   host (which also lets the sandbox's scripts reach it); `open`: `WebFetch(domain:*)` and
///   `WebSearch`. WebFetch runs outside the sandbox, so its rules are its only limit.
/// - `skills`: `Skill`, each skill allowed as `Skill(ai6:<name>)`, and the mode's `skills_dir`
///   as `--plugin-dir`: under `--restricted`, Claude Code 2.1.311 loads no skill from the
///   working directory, the user's directory or an installed plugin, and does load a
///   `--plugin-dir` plugin's. Only the skills installed there can load, since an allow rule
///   does not keep another skill out. Without `skill_commands`, `disableSkillShellExecution`
///   keeps a skill's injected commands from running.
///
/// Every setting the parts call for goes in one `--settings` value. A `context_file` is joined
/// to the standing context by [`add_context`].
fn add_assistant(
    argv: &mut Vec<String>,
    environment: &BTreeMap<String, String>,
    working_directory: &str,
    mode: &AssistantMode,
) -> Result<(), ProviderError> {
    mode.validate()
        .map_err(|reason| refuse(Status::GUATIAO_ERR_BAD_VALUE, reason))?;
    let mut servers = McpConfig::default();
    let mut allowed = Vec::new();
    for server in &mode.mcp_servers {
        if !has_endpoint(environment, &server.env_prefix) {
            return Err(refuse(
                Status::GUATIAO_ERR_BAD_VALUE,
                format!(
                    "the environment carries no URL and token for MCP server {:?}",
                    server.name
                ),
            ));
        }
        servers.add(&server.name, http_server(&server.env_prefix));
        allowed.push(format!("mcp__{}", server.name));
    }
    let offered = offered_tools(mode);
    if let Some(found) = managed_settings_at(std::env::consts::OS, std::path::Path::exists) {
        eprintln!(
            "ai6: warning: Claude Code managed settings at {} apply to Moneypenny's harness too: they \
             merge with AI6's sandbox and permissions, and `allowManagedHooksOnly` there would \
             drop the WebFetch gate",
            found.display()
        );
    }
    // Under `dontAsk` Claude Code 2.1.310 still fetches its own documentation domains
    // (docs.python.org, developer.mozilla.org) when no rule names them, and WebFetch runs
    // outside the sandbox, so a hook gates every WebFetch: a `limited` mode to its listed
    // hosts, both off the deny list, by name and by the addresses a name resolves to.
    let web_gate = if offered.contains(&"WebFetch") {
        Some(hook_program(environment).ok_or_else(|| {
            refuse(
                Status::GUATIAO_ERR_UNSUPPORTED,
                "no program to run as the assistant's WebFetch gate",
            )
        })?)
    } else {
        None
    };
    let mut denied: Vec<String> = ASSISTANT_DENIED
        .split(',')
        .filter(|tool| !offered.contains(tool))
        .map(str::to_owned)
        .collect();
    argv.push("--restricted".to_owned());
    if offered.is_empty() {
        argv.push("--tools=".to_owned());
    } else {
        argv.extend([
            "--tools".to_owned(),
            offered.join(","),
            "--permission-mode".to_owned(),
            "dontAsk".to_owned(),
        ]);
    }
    if !mode.files.is_empty() {
        denied.extend(DOT_PATHS_DENIED.map(str::to_owned));
        allowed.extend(["Read".to_owned(), "Glob".to_owned(), "Grep".to_owned()]);
        allowed.extend(mode.files.iter().map(|path| format!("Edit(/{path}/**)")));
    }
    allowed.extend(
        mode.interpreters
            .iter()
            .map(|interpreter| format!("Bash({interpreter} *)")),
    );
    if mode.network.open() {
        allowed.extend(["WebFetch(domain:*)".to_owned(), "WebSearch".to_owned()]);
    } else if !mode.network.reaches_nothing() {
        allowed.extend(
            mode.network
                .allowed_hosts
                .iter()
                .map(|host| format!("WebFetch(domain:{host})")),
        );
    }
    allowed.extend(
        mode.skills
            .iter()
            .map(|name| format!("{SKILL_TOOL}({SKILLS_PLUGIN}:{name})")),
    );
    argv.extend([
        "--disallowedTools".to_owned(),
        denied.join(","),
        "--allowedTools".to_owned(),
        allowed.join(","),
        "--setting-sources".to_owned(),
        "user".to_owned(),
        "--strict-mcp-config".to_owned(),
        "--mcp-config".to_owned(),
        servers.to_text(),
    ]);
    let skills_dir = mode.skills_dir.as_ref().filter(|_| !mode.skills.is_empty());
    if let Some(dir) = skills_dir {
        argv.extend(["--plugin-dir".to_owned(), dir.clone()]);
    }
    let mut settings = SettingsDocument::default();
    if !mode.interpreters.is_empty() {
        settings.merge(script_settings(mode, working_directory, environment)?);
    }
    if skills_dir.is_some() && !mode.skill_commands {
        settings.disable_skill_shell_execution();
    }
    if let Some(program) = web_gate {
        // A limited network allows exactly its hosts; an open one allows any but the denied.
        let allow = if mode.network.open() {
            Vec::new()
        } else {
            mode.network.allowed_hosts.clone()
        };
        settings.merge(web_gate_settings(&program, &allow, &mode.network.denied));
    }
    if !settings.is_empty() {
        argv.extend(["--settings".to_owned(), settings.to_text()]);
    }
    Ok(())
}

/// The paths a sandboxed script may read on `os`, besides the working directory and the
/// install directories of its interpreters: the system's programs and libraries, only the
/// files under `/etc` that an interpreter, its resolver and TLS need, and the device files a
/// program opens. Anything else stays unreadable under `denyRead: ["/"]`: the Station's
/// configuration and secrets under `/etc`, `/opt`, `/var`, the home directory, `/proc` of other
/// processes. Measured for `python3` (stdlib, `ssl`, `sqlite3`, `os.urandom`, HTTPS through the
/// sandbox's proxy) on Linux with Claude Code 2.1.310; the macOS list is inferred. Other
/// platforms have no sandbox and never reach here.
fn script_read_roots(os: &str) -> &'static [&'static str] {
    match os {
        "macos" => &[
            "/usr",
            "/bin",
            "/sbin",
            "/System",
            "/Library/Developer/CommandLineTools",
            "/private/var/db/xcode_select_link",
            "/private/var/select",
            "/private/etc/ssl",
            "/private/etc/hosts",
            "/private/etc/resolv.conf",
            "/private/etc/localtime",
            "/private/etc/passwd",
            "/private/etc/group",
            "/private/etc/services",
            "/private/etc/protocols",
            "/dev/null",
            "/dev/zero",
            "/dev/random",
            "/dev/urandom",
            "/dev/tty",
        ],
        // Linux and WSL2. The two `/tmp` entries are the sandbox's own network relay sockets (a
        // script reaches its proxy only through them; measured with Claude Code 2.1.310), where
        // they are when the Run has no `CLAUDE_CODE_TMPDIR` of its own: re-opened by name,
        // so the rest of `/tmp`, AI6's own IPC sockets among it, stays unreadable.
        "linux" => &[
            "/usr",
            "/bin",
            "/sbin",
            "/lib",
            "/lib64",
            "/etc/ld.so.cache",
            "/etc/ld.so.conf",
            "/etc/ld.so.conf.d",
            "/etc/ssl",
            "/etc/pki",
            "/etc/crypto-policies",
            "/etc/ca-certificates",
            "/etc/localtime",
            "/etc/hosts",
            "/etc/resolv.conf",
            "/etc/nsswitch.conf",
            "/etc/host.conf",
            "/etc/gai.conf",
            "/etc/services",
            "/etc/protocols",
            "/etc/passwd",
            "/etc/group",
            "/etc/alternatives",
            "/dev/null",
            "/dev/zero",
            "/dev/random",
            "/dev/urandom",
            "/dev/tty",
            "/tmp/claude-http-*.sock",
            "/tmp/srt-mux-*.sock",
        ],
        _ => &[],
    }
}

/// The Claude Code settings that confine an assistant's scripts (code.claude.com/docs/en/
/// sandboxing and /settings-reference): the sandbox on, Claude Code exiting at start when it
/// cannot run it (`failIfUnavailable`), every command still checked against the allow rules
/// (`autoAllowBashIfSandboxed: false`) and none retried outside it
/// (`allowUnsandboxedCommands: false`). Reads are denied everywhere (`denyRead: ["/"]`) but the
/// working directory, the system paths an interpreter needs ([`script_read_roots`]) and the
/// interpreters' own install directories, with the Station's own paths denied again
/// ([`programs::station_paths`]). Scripts write only the mode's directories, never `read_only`, `.claude`
/// or a `.git` under the working directory (which an unsandboxed git could act on); reach only
/// the mode's hosts (every host under `open`) less the deny list's names and addresses
/// (`deniedDomains`); see no environment variable but [`SCRIPT_ENVIRONMENT`]
/// (`credentials.envVars`); and read no directory a credential variable names
/// (`credentials.files`). The file tools are kept to the working directory too
/// (`blockReadsOutsideWorkingDirectories`). With `unsandboxed` the sandbox is off and none of
/// these applies to scripts.
///
/// Refused: a deny list with a network or a category wider than one address while scripts
/// reach a host, since the sandbox's proxy matches `deniedDomains` by name and by single
/// address, not by network; and a variable of the environment `credentials.envVars` cannot
/// name, which would reach scripts.
fn script_settings(
    mode: &AssistantMode,
    working_directory: &str,
    environment: &BTreeMap<String, String>,
) -> Result<SettingsDocument, ProviderError> {
    let permissions = Permissions {
        block_reads_outside_working_directories: true,
    };
    if mode.unsandboxed {
        let mut settings = SettingsDocument::default();
        settings.set_sandbox(Sandbox::Script(ScriptSandbox {
            enabled: false,
            fail_if_unavailable: None,
            auto_allow_bash_if_sandboxed: None,
            allow_unsandboxed_commands: None,
            filesystem: None,
            network: None,
            credentials: None,
        }));
        settings.set_permissions(permissions);
        return Ok(settings);
    }
    let denied = DenyList::parse(&mode.network.denied)
        .map_err(|reason| refuse(Status::GUATIAO_ERR_BAD_VALUE, reason))?;
    let ranges = denied.ranges();
    if !mode.network.reaches_nothing() && !ranges.is_empty() {
        let named: Vec<String> = ranges.iter().map(|entry| format!("{entry:?}")).collect();
        return Err(refuse(
            Status::GUATIAO_ERR_UNSUPPORTED,
            format!(
                "Claude Code's sandbox proxy refuses hosts by name and by single address, not by \
                 network, so scripts cannot be kept from {}; deny single addresses and host \
                 names, or run no interpreter",
                named.join(", ")
            ),
        ));
    }
    if let Some(name) = environment.keys().find(|name| !variable_name(name)) {
        return Err(refuse(
            Status::GUATIAO_ERR_BAD_VALUE,
            format!(
                "the harness's environment has {name:?}, which Claude Code's sandbox cannot hide \
                 from scripts (credentials.envVars takes letters, digits and '_')"
            ),
        ));
    }
    let root = std::path::Path::new(working_directory);
    let under = |path: &str| root.join(path).to_string_lossy().into_owned();
    let mut deny_write: Vec<String> = mode.read_only.iter().map(|path| under(path)).collect();
    deny_write.push(under(".claude"));
    // A script could plant a `.git/config` with `core.fsmonitor` or a hook that the Station's
    // own unsandboxed git would run; her repositories' git directories live outside the
    // working directory, so nothing here needs a writable `.git`.
    deny_write.push(under(".git"));
    deny_write.extend(mode.files.iter().map(|dir| under(&format!("{dir}/.git"))));
    let interpreters: Vec<&str> = mode.interpreters.iter().map(String::as_str).collect();
    let program_dirs = programs::program_dirs(&interpreters, root, environment);
    let mut allow_read: Vec<String> = vec![working_directory.to_owned()];
    allow_read.extend(
        script_read_roots(std::env::consts::OS)
            .iter()
            .map(|dir| (*dir).to_owned()),
    );
    allow_read.extend(
        program_dirs
            .iter()
            .map(|dir| dir.to_string_lossy().into_owned()),
    );
    // With a temporary directory of the Run's own, Claude Code 2.1.310 puts the sandbox's
    // network relay sockets there instead of `/tmp`: they are re-opened by name, since
    // re-opening the whole directory read-only covers the writable `$TMPDIR` under it and
    // `bwrap` then fails to start.
    if let Some(temp) = environment
        .get("CLAUDE_CODE_TMPDIR")
        .filter(|temp| std::path::Path::new(temp.as_str()).is_absolute())
    {
        let temp = std::path::Path::new(temp.as_str());
        for socket in ["claude-http-*.sock", "srt-mux-*.sock"] {
            allow_read.push(temp.join(socket).to_string_lossy().into_owned());
        }
    }
    let mut deny_read = vec!["/".to_owned()];
    deny_read.extend(
        programs::station_paths(root, &program_dirs, &mode.station_paths)
            .iter()
            .map(|path| path.to_string_lossy().into_owned()),
    );
    // Claude Code 2.1.310 does not open the sandbox to `WebFetch(domain:*)` given in
    // `--allowedTools`, so an open network names every host here itself.
    let hosts: Vec<&str> = match mode.network.policy {
        ai6::NetworkPolicy::Open => vec!["*"],
        ai6::NetworkPolicy::Limited => mode
            .network
            .allowed_hosts
            .iter()
            .map(String::as_str)
            .collect(),
        _ => Vec::new(),
    };
    let mut hidden: std::collections::BTreeSet<&str> = MODEL_CREDENTIALS.into_iter().collect();
    hidden.extend(environment.keys().map(String::as_str).filter(|name| {
        !SCRIPT_ENVIRONMENT
            .iter()
            .any(|kept| kept.eq_ignore_ascii_case(name))
    }));
    let files: Vec<DeniedFile> = environment
        .iter()
        .filter(|(name, _)| credential_dir_var(name))
        .map(|(_, path)| DeniedFile {
            path: path.clone(),
            mode: "deny".to_owned(),
        })
        .collect();
    let mut settings = SettingsDocument::default();
    settings.set_sandbox(Sandbox::Script(ScriptSandbox {
        enabled: true,
        fail_if_unavailable: Some(true),
        auto_allow_bash_if_sandboxed: Some(false),
        allow_unsandboxed_commands: Some(false),
        filesystem: Some(ScriptFilesystem {
            allow_write: mode.files.iter().map(|path| under(path)).collect(),
            deny_write,
            deny_read,
            allow_read,
        }),
        network: Some(ScriptNetwork {
            allowed_domains: hosts.into_iter().map(str::to_owned).collect(),
            denied_domains: denied.names_and_addresses(),
            strict_allowlist: true,
        }),
        credentials: Some(Credentials {
            env_vars: hidden
                .into_iter()
                .map(|name| Denied {
                    name: name.to_owned(),
                    mode: "deny".to_owned(),
                })
                .collect(),
            files,
        }),
    }));
    settings.set_permissions(permissions);
    Ok(settings)
}

/// The Claude Code settings that keep an assistant's WebFetch to `allow` and off `deny`: a
/// `PreToolUse` hook on `WebFetch` running `PROGRAM assistant web-gate [--hosts …] [--deny …]`,
/// which denies a fetch the deployment does not allow
/// (`ai6::directorates::section_00::gate::web_fetch_gate`), with hooks on whatever the user's
/// settings say and a hook that fails to run blocking the fetch (`onFailure`, Claude Code
/// 2.1.295 or later), as the green ink gate's. An empty `allow` (an open network) allows every
/// host but the denied ones.
fn web_gate_settings(program: &str, allow: &[String], deny: &[String]) -> SettingsDocument {
    let mut args: Vec<String> = WEB_GATE_ARGS.map(str::to_owned).to_vec();
    if !allow.is_empty() {
        args.extend(["--hosts".to_owned(), allow.join(",")]);
    }
    if !deny.is_empty() {
        args.extend(["--deny".to_owned(), deny.join(",")]);
    }
    let mut settings = SettingsDocument::default();
    settings.set_disable_all_hooks(false);
    settings.push_hook_group(
        "PreToolUse",
        HookGroup::matching("WebFetch", vec![HookCommand::new(program, args, 60, true)]),
    );
    settings
}

/// The program a harness hook runs as AI6's gate: `AI6_GREEN_INK_GATE` from the Run
/// environment (which only the Agent's roster can set) when not blank, else the executable
/// hosting this handler (`ai6` on a Station or field runner).
fn hook_program(environment: &BTreeMap<String, String>) -> Option<String> {
    environment
        .get(GATE_PROGRAM_ENV)
        .filter(|program| !program.trim().is_empty())
        .cloned()
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .map(|path| path.to_string_lossy().into_owned())
        })
}

/// The file-based Claude Code managed settings on `os` that `exists` finds, the first of
/// `managed-settings.json` and `managed-settings.d` in its system directory
/// (code.claude.com/docs/en/managed-settings). Settings delivered by MDM or the claude.ai
/// console are not files here and are not found.
fn managed_settings_at(
    os: &str,
    exists: impl Fn(&std::path::Path) -> bool,
) -> Option<std::path::PathBuf> {
    let dir = match os {
        "macos" => "/Library/Application Support/ClaudeCode",
        "linux" => "/etc/claude-code",
        "windows" => r"C:\Program Files\ClaudeCode",
        _ => return None,
    };
    ["managed-settings.json", "managed-settings.d"]
        .into_iter()
        .map(|name| std::path::Path::new(dir).join(name))
        .find(|path| exists(path))
}

/// Why Claude Code's sandbox cannot run on `os` with programs found on `path`, or `None` when
/// it can.
fn script_sandbox_missing(os: &str, path: Option<std::ffi::OsString>) -> Option<String> {
    match os {
        "macos" => None,
        "linux" => {
            let missing: Vec<&str> = ["bwrap", "socat"]
                .into_iter()
                .filter(|program| {
                    !path.as_ref().is_some_and(|path| {
                        std::env::split_paths(path).any(|dir| dir.join(program).is_file())
                    })
                })
                .collect();
            (!missing.is_empty()).then(|| {
                format!(
                    "Claude Code's sandbox needs bubblewrap (bwrap) and socat on the harness's \
                     PATH, and {} is not there",
                    missing.join(" and ")
                )
            })
        }
        "windows" => Some(
            "Claude Code runs commands unsandboxed on native Windows; its sandbox runs on \
             macOS, Linux and WSL2"
                .to_owned(),
        ),
        other => Some(format!("Claude Code has no sandbox on {other}")),
    }
}

/// Whether `name` is a variable `credentials.envVars` accepts: a letter or `_`, then
/// letters, digits and `_`.
fn variable_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A Run that only reads its prompt and answers: `--restricted` (Claude Code 2.1.248 or
/// later: no shell or code tools, no WebFetch, only managed settings and AI6's), no built-in
/// tool at all (`--tools=`), the tools above denied by name, no MCP server (an empty strict
/// MCP config) and only the user's settings file besides. An older Claude Code that does not
/// know a flag refuses to start, which ends the Run without an answer.
fn add_answer_only(argv: &mut Vec<String>) {
    argv.extend([
        "--restricted".to_owned(),
        "--tools=".to_owned(),
        "--disallowedTools".to_owned(),
        ANSWER_ONLY_DENIED.to_owned(),
        "--setting-sources".to_owned(),
        "user".to_owned(),
        "--strict-mcp-config".to_owned(),
        "--mcp-config".to_owned(),
        McpConfig::default().to_text(),
    ]);
}

/// Whether `environment` carries an MCP endpoint's URL and token under `prefix`.
fn has_endpoint(environment: &BTreeMap<String, String>, prefix: &str) -> bool {
    environment.contains_key(&format!("{prefix}_URL"))
        && environment.contains_key(&format!("{prefix}_TOKEN"))
}

/// One HTTP MCP server entry whose URL and bearer token come from the environment, so the
/// token never appears in the command line.
fn http_server(prefix: &str) -> McpServer {
    McpServer::Http(HttpServer::from_environment(prefix))
}

/// Set by the Station on a trial Run: the turn cap the Run is held to.
const TRIAL_MAX_TURNS_ENV: &str = "AI6_TRIAL_MAX_TURNS";

/// The tools a trial never has, by name.
const TRIAL_DENIED: [&str; 2] = ["WebFetch", "WebSearch"];

/// Whether `environment` is a trial Run's.
fn is_trial(environment: &BTreeMap<String, String>) -> bool {
    environment.contains_key(TRIAL_MAX_TURNS_ENV)
}

/// The tool a permission rule is for: `WebFetch` for `WebFetch(domain:example.com)`.
fn rule_tool(rule: &str) -> &str {
    rule.split('(').next().unwrap_or(rule).trim()
}

/// A field Run's tools, each list closed by the next flag since all are variadic: under
/// `--permission-mode dontAsk` a call no rule allows is denied, with no prompt nobody is there to
/// answer (code.claude.com/docs/en/permissions). In remote-hands mode, when the Station serves a
/// Theater's tools, Claude's own shell and file tools are neither offered nor allowed and stay
/// denied whatever the settings say, so that nothing the harness does lands on the Station. With
/// `commands` false, the clearance's, the tools of [`DESK_DENIED`] are neither offered nor allowed
/// and are denied by name, unless a rule of the settings names one.
fn add_field_tools(
    argv: &mut Vec<String>,
    environment: &BTreeMap<String, String>,
    settings: &ClaudeSettings,
    commands: bool,
    web: &RunNetwork,
) {
    let sanitized = sanitized_web(web);
    let web = &sanitized;
    // A trial keeps no web tool whatever the Agent's settings allow: its network is the sandbox's.
    let trial_settings;
    let settings = if is_trial(environment) {
        trial_settings = ClaudeSettings {
            allowed_tools: Vec::new(),
            denied_tools: settings
                .denied_tools
                .iter()
                .cloned()
                .chain(TRIAL_DENIED.iter().map(|tool| (*tool).to_owned()))
                .collect(),
        };
        &trial_settings
    } else {
        settings
    };
    // Under a locked ancestor's `web`, an Agent's own rule beyond it is dropped.
    let ceiling_settings;
    let settings = if web.locked {
        let (kept, dropped): (Vec<_>, Vec<_>) = settings
            .allowed_tools
            .iter()
            .cloned()
            .partition(|rule| rule_within_web(rule, web));
        for rule in &dropped {
            eprintln!(
                "ai6: warning: Claude Code allowed_tools rule {rule} is dropped: it reaches \
                 further than the web policy an ancestor Operation locks"
            );
        }
        ceiling_settings = ClaudeSettings {
            allowed_tools: kept,
            denied_tools: settings.denied_tools.clone(),
        };
        &ceiling_settings
    } else {
        settings
    };
    let web_tools = mission_web_tools(environment, web, commands);
    let remote_hands = has_endpoint(environment, "AI6_THEATER_MCP");
    let taken_over = remote_hands && environment.contains_key(THEATER_PLUGIN_ENV);
    let own = |tool: &str| {
        remote_hands && OWN_TOOLS.contains(&tool) && !(taken_over && SHELL_TOOLS.contains(&tool))
    };
    let kept_out = |tool: &str| !commands && DESK_DENIED.contains(&tool);
    let mut offered: Vec<&str> = FIELD_TOOLS
        .iter()
        .copied()
        .filter(|tool| !own(tool) && !kept_out(tool))
        .collect();
    offered.extend(web_tools.iter().copied());
    for tool in settings.allowed_tools.iter().map(|rule| rule_tool(rule)) {
        if !tool.starts_with("mcp__") && !own(tool) && !offered.contains(&tool) {
            offered.push(tool);
        }
    }
    let defers_tools = has_endpoint(environment, "AI6_CABLE_MCP")
        && !remote_hands
        && !settings
            .denied_tools
            .iter()
            .any(|rule| rule_tool(rule) == TOOL_SEARCH);
    if defers_tools && !offered.contains(&TOOL_SEARCH) {
        offered.push(TOOL_SEARCH);
    }
    let desk_denied = DESK_DENIED.iter().copied().filter(|tool| {
        kept_out(tool) && !own(tool) && (remote_hands || !tool.starts_with("mcp__"))
    });
    let mut denied: Vec<&str> = FIELD_DENIED
        .iter()
        .copied()
        .chain(desk_denied)
        .filter(|tool| {
            !web_tools.contains(tool)
                && !settings
                    .allowed_tools
                    .iter()
                    .any(|rule| rule_tool(rule) == *tool)
        })
        .collect();
    if remote_hands {
        denied.extend(OWN_TOOLS.iter().filter(|tool| own(tool)));
    }
    denied.extend(settings.denied_tools.iter().map(String::as_str));
    let mut allowed = Vec::new();
    for (prefix, rule) in [
        ("AI6_CABLE_MCP", "mcp__ai6-cables"),
        ("AI6_THEATER_MCP", "mcp__ai6-theater"),
    ] {
        if has_endpoint(environment, prefix) {
            allowed.push(rule);
        }
    }
    allowed.extend(
        FIELD_ALLOWED
            .iter()
            .copied()
            .filter(|rule| !own(rule_tool(rule)) && !kept_out(rule_tool(rule)))
            .filter_map(|rule| {
                // At desk nothing else bounds a read (no shell), so it is rooted at the working
                // directory as the read clearance's is; the one rule covers `Glob` and `Grep`.
                if commands || !READ_TOOLS.contains(&rule) {
                    Some(rule)
                } else {
                    (rule == "Read").then_some(READ_WITHIN_CHECKOUT)
                }
            }),
    );
    let web_rules = mission_web_rules(&web_tools, web);
    allowed.extend(web_rules.iter().map(String::as_str));
    allowed.extend(settings.allowed_tools.iter().map(String::as_str));
    argv.extend([
        "--tools".to_owned(),
        offered.join(","),
        "--permission-mode".to_owned(),
        "dontAsk".to_owned(),
        "--disallowedTools".to_owned(),
        denied.join(","),
        "--allowedTools".to_owned(),
        allowed.join(","),
    ]);
}

/// `web` with the hosts that are no host name dropped, each one logged. The hosts become permission
/// rules and the gate's comma-separated `--hosts`, so a name with a comma, a parenthesis or a
/// space would inject rules; the Station checks them already, and this keeps the handler safe
/// when it is handed any other value.
fn sanitized_web(web: &RunNetwork) -> RunNetwork {
    let mut clean = web.clone();
    clean.allowed_hosts.retain(|host| {
        let fine = ai6::directorates::section_00::assistant::host_pattern(host);
        if !fine {
            eprintln!(
                "ai6: warning: Claude Code web host {host:?} is dropped: it is not a host name or *.name"
            );
        }
        fine
    });
    clean
}

/// The program that runs a Mission's WebFetch gate: the one `AI6_GREEN_INK_GATE` names for
/// the Agent, or, when an ancestor Operation locks `web`, the executable hosting this handler,
/// whatever the Agent's environment says.
fn web_gate_program(environment: &BTreeMap<String, String>, web: &RunNetwork) -> Option<String> {
    if web.locked {
        std::env::current_exe()
            .ok()
            .map(|path| path.to_string_lossy().into_owned())
    } else {
        hook_program(environment)
    }
}

/// The web tools a Mission's Run is offered: `WebFetch` when its policy reaches a host, and
/// `WebSearch` too when it is `open`, since a search takes no host list. None for a trial, none
/// at `desk` (a thread that reads and reports, as Codex's is), and none when there is no program
/// to run the WebFetch gate, since a fetch the gate cannot check is refused.
fn mission_web_tools(
    environment: &BTreeMap<String, String>,
    web: &RunNetwork,
    commands: bool,
) -> Vec<&'static str> {
    if is_trial(environment)
        || !commands
        || web.reaches_nothing()
        || web_gate_program(environment, web).is_none()
    {
        return Vec::new();
    }
    if web.open() {
        vec!["WebFetch", "WebSearch"]
    } else {
        vec!["WebFetch"]
    }
}

/// The allow rules of a Mission's web tools: `WebFetch(domain:<host>)` for each host of a
/// `limited` policy, `WebFetch(domain:*)` and `WebSearch` for an `open` one.
fn mission_web_rules(tools: &[&str], web: &RunNetwork) -> Vec<String> {
    let mut rules = Vec::new();
    if tools.contains(&"WebFetch") {
        if web.open() {
            rules.push("WebFetch(domain:*)".to_owned());
        } else {
            rules.extend(
                web.allowed_hosts
                    .iter()
                    .map(|host| format!("WebFetch(domain:{host})")),
            );
        }
    }
    if tools.contains(&"WebSearch") {
        rules.push("WebSearch".to_owned());
    }
    rules
}

/// Whether the permission rule reaches no further than `web` lets a Mission's web tools: a rule
/// for another tool always does; `WebSearch` and a `WebFetch` with no domain only under `open`; a
/// `WebFetch(domain:<host>)` for a host `web` lists, or under `open`.
fn rule_within_web(rule: &str, web: &RunNetwork) -> bool {
    match rule_tool(rule) {
        "WebSearch" => web.open(),
        "WebFetch" => {
            web.open()
                || rule
                    .split_once("(domain:")
                    .and_then(|(_, rest)| rest.strip_suffix(')'))
                    .is_some_and(|host| {
                        !web.reaches_nothing()
                            && ai6::directorates::m::web::host_within(host, &web.allowed_hosts)
                    })
        }
        _ => true,
    }
}

/// The settings that gate a Mission's WebFetch whenever `WebFetch` is among the `--tools` in
/// `argv`, whether the policy offers it or an Agent's own `allowed_tools` rule does: the hook of
/// [`web_gate_settings`], to the policy's hosts unless it is `open`, and always off what it
/// denies. The check resolves the name before the fetch; it does not see a redirect or a later
/// change of the address.
fn mission_web_gate(
    argv: &[String],
    environment: &BTreeMap<String, String>,
    web: &RunNetwork,
) -> Option<SettingsDocument> {
    let tools = argv
        .iter()
        .position(|argument| argument == "--tools")
        .and_then(|at| argv.get(at + 1))?;
    if !tools.split(',').any(|tool| tool == "WebFetch") {
        return None;
    }
    let allow = if web.open() {
        Vec::new()
    } else {
        web.allowed_hosts.clone()
    };
    let Some(program) = web_gate_program(environment, web) else {
        eprintln!("ai6: warning: Claude Code offers WebFetch but no program can run its gate");
        return None;
    };
    Some(web_gate_settings(&program, &allow, &web.denied))
}

/// The tools of a Run held to reading until its plan passes: reading and searching, and AI6's
/// Cable server, whose only tool it then has is `submit_plan`. Reading is allowed as `Read(/**)`,
/// which Claude Code roots at the working directory when given as a flag and applies to `Glob` and
/// `Grep` too, so nothing outside the checkout is read (Claude Code 2.1.326, probed against the
/// loopback stand-in). What could change anything is denied by name, and no setting adds to the
/// list: `allowed_tools` is a field Run's. A resume at the
/// Mission's clearance builds the field list again, since each launch passes its own flags
/// (`--resume` keeps the conversation, not the tools).
fn add_read_only_tools(argv: &mut Vec<String>, environment: &BTreeMap<String, String>) {
    let mut allowed = vec![READ_WITHIN_CHECKOUT];
    if has_endpoint(environment, "AI6_CABLE_MCP") {
        allowed.insert(0, "mcp__ai6-cables");
    }
    let denied = FIELD_DENIED
        .iter()
        .chain(READ_ONLY_DENIED.iter())
        .copied()
        .collect::<Vec<_>>();
    argv.extend([
        "--tools".to_owned(),
        "Read,Glob,Grep".to_owned(),
        "--permission-mode".to_owned(),
        "dontAsk".to_owned(),
        "--disallowedTools".to_owned(),
        denied.join(","),
        "--allowedTools".to_owned(),
        allowed.join(","),
    ]);
}

/// The allow rule for reading under the working directory only.
const READ_WITHIN_CHECKOUT: &str = "Read(/**)";

/// The built-in tools that read, which [`READ_WITHIN_CHECKOUT`] roots.
const READ_TOOLS: [&str; 3] = ["Read", "Glob", "Grep"];

/// What a Run held to reading is denied besides [`FIELD_DENIED`]: everything that writes or runs.
const READ_ONLY_DENIED: [&str; 14] = [
    "Edit",
    "Write",
    "NotebookEdit",
    "Bash",
    "PowerShell",
    "TodoWrite",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskUpdate",
    "mcp__ai6-theater__exec",
    "mcp__ai6-theater__fs_write",
    "mcp__ai6-theater__edit",
    "mcp__ai6-theater__apply_patch",
];

/// Adds the Station's MCP servers: Cable tools, and, when the Station serves a Theater's tools
/// (remote-hands mode), those. [`add_field_tools`] allows them by server.
fn add_mcp(argv: &mut Vec<String>, environment: &BTreeMap<String, String>) {
    let mut servers = McpConfig::default();
    if has_endpoint(environment, "AI6_CABLE_MCP") {
        servers.add("ai6-cables", http_server("AI6_CABLE_MCP"));
    }
    if has_endpoint(environment, "AI6_THEATER_MCP") {
        servers.add("ai6-theater", http_server("AI6_THEATER_MCP"));
    }
    if !servers.is_empty() {
        argv.extend(["--mcp-config".to_owned(), servers.to_text()]);
    }
    if has_endpoint(environment, "AI6_THEATER_MCP")
        && let Some(plugin) = environment.get(THEATER_PLUGIN_ENV)
    {
        argv.push(format!("--plugin-dir={plugin}"));
    }
}

/// The Claude Code settings that hold a shell command taking a governed step until green ink
/// covers it: a `PreToolUse` hook on the shell tools running `PROGRAM green-ink gate
/// --cable-url URL`. The URL is in the hook's own arguments so a project's settings (`env`)
/// cannot point the gate at another endpoint; the token stays in the environment, out of every
/// command line, and a redirected token only makes the gate hold. A hook that fails to run
/// blocks the command (`onFailure`, Claude Code 2.1.295 or later), and hooks stay on whatever
/// the project's settings say.
fn gate_settings(program: &str, cable_url: &str) -> SettingsDocument {
    let mut settings = SettingsDocument::default();
    settings.set_disable_all_hooks(false);
    settings.push_hook_group(
        "PreToolUse",
        HookGroup::matching(
            "Bash|PowerShell",
            vec![HookCommand::new(
                program,
                ["green-ink", "gate", "--cable-url", cable_url]
                    .map(str::to_owned)
                    .to_vec(),
                60,
                true,
            )],
        ),
    );
    settings
}

/// The green ink gate when the Run has a Station to ask (its Cable endpoint). The gate is the
/// `ai6` program hosting this handler, or the one `AI6_GREEN_INK_GATE` names.
fn gate_of(environment: &BTreeMap<String, String>) -> Option<SettingsDocument> {
    let cable_url = environment
        .get("AI6_CABLE_MCP_URL")
        .filter(|_| has_endpoint(environment, "AI6_CABLE_MCP"))?;
    hook_program(environment).map(|program| gate_settings(&program, cable_url))
}

/// Keeps the working directory's own settings out of the harness unless AI6 allowed them:
/// only the user's settings file loads (`--setting-sources user`, so no project or local
/// hooks), and only the MCP servers AI6 passes (`--strict-mcp-config`, so no `.mcp.json`).
/// AI6's `--settings` and `--mcp-config` apply either way.
fn add_project_settings(argv: &mut Vec<String>, allowed: bool, mcp: bool) {
    if !allowed {
        argv.extend(["--setting-sources".to_owned(), "user".to_owned()]);
    }
    if !(allowed && mcp) {
        argv.push("--strict-mcp-config".to_owned());
    }
}

/// Loads no settings file of any source, the Station user's own included: a Run held to reading
/// has only the rules AI6 passes, which `permissions.allow` or `additionalDirectories` in
/// `~/.claude/settings.json` would otherwise widen beyond `Read(/**)`. The empty list is accepted by
/// Claude Code 2.1.345, and AI6's `--settings` and `--mcp-config` still apply. It is one token,
/// so no argument is left empty for a terminal to lose.
fn add_no_settings(argv: &mut Vec<String>) {
    argv.extend([
        "--setting-sources=".to_owned(),
        "--strict-mcp-config".to_owned(),
    ]);
}

/// The settings a `desk` Run loads: none of the Station user's (`--setting-sources=`), and the working
/// directory's own only when AI6 allowed them, as the `project` source. A Run with no command reads under its
/// working directory by `Read(/**)`, which the user's `permissions.allow` or `additionalDirectories` would
/// otherwise widen. `--strict-mcp-config` is added unless both `allowed` and `mcp` hold.
fn add_desk_settings(argv: &mut Vec<String>, allowed: bool, mcp: bool) {
    argv.push(
        if allowed {
            "--setting-sources=project"
        } else {
            "--setting-sources="
        }
        .to_owned(),
    );
    if !(allowed && mcp) {
        argv.push("--strict-mcp-config".to_owned());
    }
}

/// Gives Claude Code its own spend ceiling for this process (print mode only).
fn add_budget(argv: &mut Vec<String>, max_cost_micro_usd: Option<u64>) {
    if let Some(micro) = max_cost_micro_usd {
        argv.extend([
            "--max-budget-usd".to_owned(),
            format!("{}.{:06}", micro / 1_000_000, micro % 1_000_000),
        ]);
    }
}

/// The usage a `result` event reports: `usage` token counts and `total_cost_usd`, both
/// running totals for the Claude Code process.
fn decode_usage(line: &StreamLine) -> Option<Spend> {
    if line.kind_text()? != "result" {
        return None;
    }
    let (counts, cost) = line.spend()?;
    let mut spend = Spend::new("");
    spend.input = counts.input;
    spend.output = counts.output;
    spend.cache_read = counts.cache_read;
    spend.cache_write = counts.cache_write;
    spend.cost_micro_usd = cost.map(micro_usd);
    Some(spend)
}

/// What an event tells of the account's usage: the Claude Code process's running spend on a
/// `result`, and the window of a `rate_limit_event`.
fn decode_report(line: &StreamLine) -> Option<UsageReport> {
    let spend = decode_usage(line);
    let buckets = decode_quota(line);
    if spend.is_none() && buckets.is_empty() {
        return None;
    }
    let mut report = UsageReport::new();
    report.spend = spend;
    report.buckets = buckets;
    Some(report)
}

/// Everything `open` needs to start Claude Code.
struct Opening<'a> {
    config: &'a ClaudeConfig,
    terminal: Object<dyn AgentTerminal>,
    /// The flags after those the driver always passes, as AI6 builds them.
    flags: Vec<String>,
    cwd: &'a str,
    environment: BTreeMap<String, String>,
    session: SessionStart,
    /// The Run a resumed launch must report.
    expected_run_id: Option<RunId>,
    /// For a restricted (answer-only or assistant) Run, what it may call.
    restricted: Option<Allowed>,
    /// The oldest Claude Code the Run may use, when its tools are taken over by a hook.
    minimum_version: Option<String>,
    /// The servers the Run is granted, each checked against Claude Code's own report.
    loadout: RunLoadout,
    /// The directory of the context file in `flags`, removed when the Run is dropped.
    private: Option<tempfile::TempDir>,
}

/// Starts Claude Code on the Station's terminal through `coqui-acp-claude`, and waits for it to
/// answer its `initialize` request.
fn open(opening: Opening<'_>) -> Result<ClaudeRun, ProviderError> {
    let Opening {
        config,
        terminal,
        flags,
        cwd,
        environment,
        session,
        expected_run_id,
        restricted,
        private,
        minimum_version,
        loadout,
    } = opening;
    let mut launch = ClaudeLaunch::new(cwd);
    launch.executable = config.executable.clone().into();
    launch.session = session;
    // AI6 reads the stream's whole messages, and decides each permission by flags and settings.
    launch.partial_messages = false;
    launch.permission_prompts = false;
    launch.extra_args = flags.into_iter().map(OsString::from).collect();

    // A Run placed on a Theater (its tools served from there, or its Claude Code under the wrapper) runs away from the
    // listener the plugin's hooks post to.
    let placed_on_a_theater = on_a_theater(&environment);
    let link = Arc::new(Link::default());
    let shared = Arc::new(Shared::new(restricted, expected_run_id, Arc::clone(&link)));
    if let Ok(mut granted) = shared.granted.lock() {
        *granted = loadout;
    }
    let mut settings = DriverSettings::new();
    settings.max_line = config.json_line_bytes;
    settings.tail_lines = usize::try_from(config.tail_lines).unwrap_or(usize::MAX);
    settings.tail_line_bytes = usize::try_from(config.tail_line_bytes).unwrap_or(usize::MAX);
    settings.exit_wait = Duration::from_millis(config.exit_wait_ms);
    settings.close_wait = Duration::from_millis(config.close_wait_ms);
    settings.version_wait = Duration::ZERO;
    settings.initialize_timeout = Duration::from_millis(config.initialize_wait_ms);
    if config.hook_plugin {
        if placed_on_a_theater {
            shared.push(event(
                "notice",
                Some(
                    "hook_plugin is off for this Run: its Claude Code does not run on the handler's own host, so the plugin's hooks could not reach the Station"
                        .to_owned(),
                ),
            ));
        } else {
            let mut hooks = coqui_acp_claude::HookSettings::new();
            hooks.wait = Duration::from_millis(config.hook_wait_ms);
            settings.hooks = Some(hooks);
            shared.holds_failures.store(true, Ordering::Release);
        }
    }
    {
        let shared = Arc::clone(&shared);
        settings.on_line = Some(Arc::new(move |raw| {
            let line = JsonObject::<StreamLine>::deserialize(raw)
                .map(|object| object.0)
                .unwrap_or_default();
            shared.line(
                &line,
                || coqui_acp_claude::limit_of_line(raw),
                || ai6::TokenCapRefusal::deserialize(raw).ok()?.into_text(),
            )
        }));
    }
    let mut limits = ai6::station::limits::TerminalOutputLimits::default();
    limits.json_line_bytes = ai6::Limit::at(config.json_line_bytes);
    limits.csi_bytes = ai6::Limit::at(config.csi_bytes);
    let spawner = TerminalSpawn {
        terminal,
        environment,
        limits,
        link,
        launch_environment: true,
    };
    let sink = Arc::clone(&shared);
    let session = match Session::start(&launch, &spawner, settings, move |event| sink.tell(event)) {
        Ok(session) => Some(session),
        // It ended, or refused to start, before it answered: the Run reports how, as one that
        // ends later does.
        Err(ClaudeError::Harness(reason)) => {
            shared.ended(&reason);
            None
        }
        Err(ClaudeError::Refused(why)) => {
            return Err(refuse(Status::GUATIAO_ERR_UNSUPPORTED, why));
        }
        Err(other) => {
            return Err(refuse(
                Status::GUATIAO_ERR_INTERNAL,
                polished(&other.to_string()),
            ));
        }
    };
    if let (Some(minimum), Some(running)) = (&minimum_version, &session) {
        let found = running.version();
        if found
            .as_deref()
            .is_none_or(|found| older_than(found, minimum))
        {
            running.close();
            return Err(refuse(
                Status::GUATIAO_ERR_UNSUPPORTED,
                format!(
                    "Claude Code {} cannot take over its tools: its hook must refuse a call when it fails, \n                     which needs {minimum} or later",
                    found.as_deref().unwrap_or("of an unknown version"),
                ),
            ));
        }
    }
    Ok(ClaudeRun {
        session,
        shared,
        _private: private,
    })
}

/// Whether the Claude Code version `found` (`2.1.326`, as it reports itself) is older than `minimum`. A version that
/// is not dotted numbers counts as older: nothing is known of its hooks.
fn older_than(found: &str, minimum: &str) -> bool {
    fn numbers(version: &str) -> Option<Vec<u64>> {
        let words = version.split_whitespace().next()?;
        let mut parts = words
            .split('.')
            .map(|part| part.parse::<u64>().ok())
            .collect::<Option<Vec<_>>>()?;
        parts.resize(parts.len().max(3), 0);
        Some(parts)
    }
    match (numbers(found), numbers(minimum)) {
        (Some(found), Some(minimum)) => found < minimum,
        _ => true,
    }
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

/// The `failed` event of a turn that ended in an error, and the HTTP status its result line gave.
struct Held {
    event: AgentEvent,
    status: Option<u64>,
}

/// Whether a limit the plugin reported is one the turn's own result line bears out: a report is advice, which anything
/// that can read the listener's token could post, so a failure the stream gives another status is no such limit.
fn corroborated(hit: &LimitHit, status: Option<u64>) -> bool {
    matches!(
        (&hit.kind, status),
        (Some(LimitKind::RateLimit), Some(429))
            | (Some(LimitKind::Credit), Some(402))
            | (Some(LimitKind::Unclassified), Some(401 | 403))
            | (Some(LimitKind::ContextWindow), Some(400))
    )
}

/// Whether the Run's Claude Code is placed on a Theater, so it runs away from the handler's own host.
fn on_a_theater(environment: &BTreeMap<String, String>) -> bool {
    environment
        .keys()
        .any(|name| name.starts_with("AI6_THEATER_"))
}

/// What a Run's reader thread and its caller share.
struct Shared {
    events: Mutex<VecDeque<AgentEvent>>,
    arrived: Condvar,
    /// The provider ID, once Claude has reported it.
    run_id: Mutex<Option<RunId>>,
    /// The session a resumed launch must report, until a clear the Station asked for gives the
    /// Run another.
    expected_run_id: Mutex<Option<RunId>>,
    /// Set when the Station asked for a clear, until Claude Code's `conversation_reset` answers it.
    clear_asked: AtomicBool,
    /// Why the Run ended on a line Claude wrote, for the caller of `next_event` to be told once.
    refused: Mutex<Option<ProviderError>>,
    /// For a restricted (answer-only or assistant) Run, what it may call.
    restricted: Option<Allowed>,
    /// Set once a restricted Run called a tool it may not, and was ended: nothing it
    /// wrote after that is read.
    tripped: AtomicBool,
    /// Set once the end of Claude Code was reported as a `failed` event, or needs none.
    ended_reported: AtomicBool,
    /// Set when the hook plugin is on: a turn that failed is not reported until the plugin has said why, since the
    /// reason may be a limit.
    holds_failures: AtomicBool,
    /// The `failed` event of the turn that ended in an error, until the driver reports how the turn ended.
    held: Mutex<Option<Held>>,
    /// The servers the Run's loadout grants, checked against what Claude Code's `init` reports.
    granted: Mutex<RunLoadout>,
    link: Arc<Link>,
}

impl Shared {
    fn new(restricted: Option<Allowed>, expected_run_id: Option<RunId>, link: Arc<Link>) -> Self {
        Self {
            events: Mutex::new(VecDeque::new()),
            arrived: Condvar::new(),
            run_id: Mutex::new(None),
            expected_run_id: Mutex::new(expected_run_id),
            clear_asked: AtomicBool::new(false),
            refused: Mutex::new(None),
            restricted,
            tripped: AtomicBool::new(false),
            ended_reported: AtomicBool::new(false),
            holds_failures: AtomicBool::new(false),
            held: Mutex::new(None),
            granted: Mutex::new(RunLoadout::default()),
            link,
        }
    }

    /// Checks Claude Code's own report of its MCP servers (`system/init`) against the loadout's.
    ///
    /// A granted server that is absent or not `connected` ends Claude Code at once, before its
    /// first model request, with a `failed` event naming the server and Claude Code's words; an
    /// `optional` one is told as a [`ai6::SERVER_OPTIONAL_MISSING`] event and the Run goes on.
    /// `false` ends the Run.
    fn servers_attached(&self, reported: &[ai6::ServerReport]) -> bool {
        let checked = match self.granted.lock() {
            Ok(granted) if !granted.mcp_servers.is_empty() => granted.verify_attached(reported),
            _ => return true,
        };
        match checked {
            Ok(optional) => {
                for line in optional {
                    self.push(event(ai6::SERVER_OPTIONAL_MISSING, Some(line)));
                }
                true
            }
            Err(reason) => {
                eprintln!("ai6: {reason}");
                self.link.kill();
                self.tripped.store(true, Ordering::Release);
                self.ended_reported.store(true, Ordering::Release);
                self.push(event("failed", Some(reason)));
                false
            }
        }
    }

    fn push(&self, event: AgentEvent) {
        if let Ok(mut events) = self.events.lock() {
            events.push_back(event);
            self.arrived.notify_all();
        }
    }

    /// The `failed` event that ends a restricted Run whose `seen` event calls a tool outside
    /// its servers (`mcp__<server>__<tool>`) and the built-in tools its mode offers, after
    /// closing it; `None` when it calls none. The flags it was started with are meant to make
    /// this impossible; this backs them up. Which paths, commands and hosts a built-in tool may
    /// reach is the permission rules' and the sandbox's to enforce.
    fn tripped(&self, seen: &AgentEvent, line: &StreamLine) -> Option<AgentEvent> {
        let allowed = self.restricted.as_ref()?;
        let mut forbidden = seen
            .tools
            .iter()
            .filter(|tool| {
                !(allowed
                    .servers
                    .iter()
                    .any(|server| tool.starts_with(&format!("mcp__{server}__")))
                    || allowed.builtins.iter().any(|builtin| builtin == *tool))
            })
            .cloned()
            .collect::<Vec<_>>();
        for block in unexpected_blocks(line) {
            if !forbidden.contains(&block) {
                forbidden.push(block);
            }
        }
        if forbidden.is_empty() {
            return None;
        }
        let reason = format!(
            "the restricted Claude Code Run called {}, which it may not use; the Run \
             was ended",
            forbidden.join(", ")
        );
        eprintln!("ai6: {reason}");
        self.link.kill();
        self.tripped.store(true, Ordering::Release);
        self.ended_reported.store(true, Ordering::Release);
        Some(event("failed", Some(reason)))
    }

    /// Takes one line Claude Code wrote, before the driver reads it; `false` ends Claude Code.
    fn line(
        &self,
        line: &StreamLine,
        limit: impl FnOnce() -> Option<LimitHit>,
        refusal: impl FnOnce() -> Option<String>,
    ) -> bool {
        if self.tripped.load(Ordering::Acquire) {
            return false;
        }
        if let Some(id) = line.session_id.text() {
            let run_id = match RunId::try_from(id.to_string()) {
                Ok(run_id) => run_id,
                Err(error) => return self.refuse(refuse(Status::GUATIAO_ERR_BAD_VALUE, error)),
            };
            let different = self
                .expected_run_id
                .lock()
                .map(|expected| {
                    expected
                        .as_ref()
                        .is_some_and(|expected| expected != &run_id)
                })
                .unwrap_or(false);
            // Kept even when it is the wrong one: `run_id` is how the Station learns that.
            if let Ok(mut known) = self.run_id.lock() {
                *known = Some(run_id);
            }
            if different {
                return self.refuse(refuse(
                    Status::GUATIAO_ERR_BAD_VALUE,
                    "Claude resumed a different Run than requested",
                ));
            }
        }
        let kind = line.kind_text();
        // The clear the Station asked for makes a new session: the next id is the Run's.
        if kind == Some("conversation_reset")
            && self.clear_asked.swap(false, Ordering::AcqRel)
            && let Ok(mut expected) = self.expected_run_id.lock()
        {
            *expected = None;
        }
        if kind == Some("control_response") {
            control_answered(line);
        }
        if let Some(reported) = line.mcp_reports()
            && !self.servers_attached(&reported)
        {
            return false;
        }
        if let Some(changed) = session_event(line) {
            self.push(changed);
            return true;
        }
        if matches!(kind, Some("user" | "control_response")) {
            return true;
        }
        let text = self
            .link
            .last
            .lock()
            .map(|last| last.clone())
            .unwrap_or_default();
        if let Some(event) = decode_event(line, text, limit, refusal) {
            if let Some(ended) = self.tripped(&event, line) {
                self.push(ended);
                return false;
            }
            if let Some(denied) = decode_denials(line) {
                self.push(denied);
            }
            if event.kind == "failed"
                && line.kind_text() == Some("result")
                && self.holds_failures.load(Ordering::Acquire)
                && let Ok(mut held) = self.held.lock()
            {
                // The turn's reason arrives with the plugin's `StopFailure`, and may make it a limit.
                *held = Some(Held {
                    event,
                    status: line.api_error_status.copied(),
                });
            } else {
                self.push(event);
            }
        }
        true
    }

    /// Reports the turn that failed as the driver now says it ended: a limit when the plugin's `StopFailure` states
    /// one (a billing or authentication failure, a context window), the failure the line said otherwise.
    fn settle(&self, end: &TurnEnd) {
        let Some(Held {
            event: failed,
            status,
        }) = self.held.lock().ok().and_then(|mut held| held.take())
        else {
            return;
        };
        let TurnEnd::Limited(hit) = end else {
            self.push(failed);
            return;
        };
        if !corroborated(hit, status) {
            self.push(failed);
            return;
        }
        let (limit, text) = stated_limit(hit.clone());
        self.push(AgentEvent {
            kind: LIMIT_EVENT.to_owned(),
            text: text.or(failed.text),
            data: failed.data,
            limit: Some(limit),
            tools: Vec::new(),
            report: failed.report,
        });
    }

    /// Queues a report of the turn's facts. Each holds all the harness knows of the turn so far, so one still waiting
    /// is replaced by the newer: the queue holds at most one per turn, whatever is posted.
    fn push_facts(&self, event: AgentEvent) {
        if let Ok(mut events) = self.events.lock() {
            match events
                .iter_mut()
                .find(|queued| queued.kind == ai6::TURN_FACTS_EVENT)
            {
                Some(queued) => *queued = event,
                None => events.push_back(event),
            }
            self.arrived.notify_all();
        }
    }

    /// Ends the Run on a line it should not have written; the caller of `next_event` is told why.
    fn refuse(&self, error: ProviderError) -> bool {
        if let Ok(mut refused) = self.refused.lock() {
            refused.get_or_insert(error);
        }
        self.ended_reported.store(true, Ordering::Release);
        // Waking the caller is how it learns.
        if let Ok(_events) = self.events.lock() {
            self.arrived.notify_all();
        }
        false
    }

    /// Takes what the driver tells of Claude Code.
    fn tell(&self, told: ClaudeEvent) -> bool {
        match told {
            ClaudeEvent::Output(text) => self.push(AgentEvent {
                kind: "output".to_owned(),
                text: Some(text),
                data: None,
                limit: None,
                tools: Vec::new(),
                report: None,
            }),
            ClaudeEvent::TurnMeta(meta) => {
                let facts = ai6::TurnFacts::from_meta(&meta);
                if !facts.is_empty() {
                    self.push_facts(facts.event());
                }
            }
            ClaudeEvent::TurnEnd(end) => self.settle(&end),
            ClaudeEvent::Exited(reason) => {
                // A turn held for its reason ends with what its line said, before the Run does.
                if let Some(held) = self.held.lock().ok().and_then(|mut held| held.take()) {
                    self.push(held.event);
                }
                self.ended(&reason);
            }
            _ => {}
        }
        true
    }

    /// The end of Claude Code ends the Run once, with the reason.
    fn ended(&self, reason: &str) {
        if !self.ended_reported.swap(true, Ordering::AcqRel) {
            let reason = polished(reason);
            eprintln!("ai6: {reason}");
            self.push(event("failed", Some(reason)));
        }
    }
}

/// A started Claude Code, as one of AI6's Runs.
struct ClaudeRun {
    /// `None` for a Claude Code that ended before it was started: its Run only reports that.
    session: Option<Session>,
    shared: Arc<Shared>,
    /// Holds the Run's private directory until the Run is dropped.
    _private: Option<tempfile::TempDir>,
}

impl ClaudeRun {
    fn command(&self, command: &SessionCommand) -> Result<(), ProviderError> {
        // A resumed Run holds the session it was asked for; a clear gives it another, which is
        // then the one it holds.
        if *command == SessionCommand::Clear {
            self.shared.clear_asked.store(true, Ordering::Release);
        }
        match &self.session {
            Some(session) => session
                .prompt(&[Content::Text(command_text(command))])
                .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error)),
            None => Ok(()),
        }
    }

    fn send(&self, text: &str) -> Result<(), ProviderError> {
        match &self.session {
            Some(session) => session
                .prompt(&contents(text))
                .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error)),
            None => Ok(()),
        }
    }
}

/// The user message that asks Claude Code for `command`: its own slash command, which stream-json
/// input runs as a turn of its own (`/compact` ends in a `compact_boundary`, `/clear` in a
/// `conversation_reset`, each followed by a `result`).
fn command_text(command: &SessionCommand) -> String {
    match command {
        SessionCommand::Compact { focus } => {
            let focus = focus
                .as_deref()
                .map(|focus| focus.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|focus| !focus.is_empty());
            match focus {
                Some(focus) => format!("/compact {focus}"),
                None => "/compact".to_owned(),
            }
        }
        SessionCommand::Clear => "/clear".to_owned(),
    }
}

/// What a line of Claude Code's says of a conversation changing, as the event that reports
/// it: `system/compact_boundary` (with the tokens before and after), a `system/status` that
/// reports a compaction failed, and `conversation_reset`. Any other line is no change.
fn session_event(line: &StreamLine) -> Option<AgentEvent> {
    let kind = line.kind_text()?;
    let subtype = line.subtype.text();
    match (kind, subtype) {
        ("system", Some("compact_boundary")) => {
            let meta = line.compaction();
            Some(
                SessionChange {
                    trigger: meta.trigger.text().map(str::to_owned),
                    tokens_before: meta.pre_tokens.copied(),
                    tokens_after: meta.post_tokens.copied(),
                    session_id: None,
                }
                .event(ai6::COMPACTED_EVENT, None),
            )
        }
        ("system", Some("status")) if line.compact_result.text() == Some("failed") => {
            let why = line
                .compact_error
                .text()
                .unwrap_or("Claude Code did not compact the conversation");
            Some(SessionChange::default().event(ai6::COMPACT_FAILED_EVENT, Some(why.to_owned())))
        }
        ("conversation_reset", _) => Some(
            SessionChange {
                trigger: line.trigger.text().map(str::to_owned),
                ..SessionChange::default()
            }
            .event(ai6::CLEARED_EVENT, None),
        ),
        _ => None,
    }
}

/// A message in AI6's content form as the driver's blocks: the images it carries, then its text.
fn contents(text: &str) -> Vec<Content> {
    match ai6::MessageContent::decode(text) {
        Some(content) => content
            .images
            .iter()
            .map(|image| Content::Image {
                mime_type: image.media_type.clone(),
                data: image.data.clone(),
            })
            .chain([Content::Text(content.text)])
            .collect(),
        None => vec![Content::Text(text.to_owned())],
    }
}

/// Logs a `control_response` that reports an error; a success needs nothing. Claude Code
/// 2.1.310 answers an interrupt with `success` (`{"still_queued":[]}`) even when no turn is
/// running, and a request it does not support with `error` and its reason.
fn control_answered(line: &StreamLine) {
    if let Some(error) = line.control_refusal() {
        eprintln!("ai6: Claude Code refused a control request: {error}");
    }
}

impl ai6::AgentSession for ClaudeRun {
    fn session_id(&self) -> Result<Option<String>, ProviderError> {
        Ok(lock(&self.shared.run_id)?.clone().map(String::from))
    }

    fn send_message(&self, message: AgentMessage) -> Result<(), ProviderError> {
        match SessionCommand::parse(&message.text)
            .map_err(|why| refuse(Status::GUATIAO_ERR_BAD_VALUE, why))?
        {
            Some(command) => self.command(&command),
            None => self.send(&message.text),
        }
    }

    fn next_event(&self, timeout_ms: i64) -> Result<Option<AgentEvent>, ProviderError> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(0) as u64);
        let mut events = lock(&self.shared.events)?;
        loop {
            if let Some(event) = events.pop_front() {
                return Ok(Some(event));
            }
            if let Some(error) = lock(&self.shared.refused)?.take() {
                return Err(error);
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

    /// Stops the running turn with stream-json's `interrupt` control request, in the Agent
    /// SDK's shape; the `control_response` Claude answers with is read and dropped.
    fn interrupt(&self) -> Result<(), ProviderError> {
        match &self.session {
            Some(session) => session
                .interrupt()
                .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error)),
            None => Ok(()),
        }
    }

    /// Ends Claude Code. The caller may remove the working directory next, which it holds until
    /// it has exited, so this waits for that.
    fn close(&self) -> Result<(), ProviderError> {
        // The exit this causes is no failure, and the Station's log does not say it is one.
        self.shared.ended_reported.store(true, Ordering::Release);
        if let Some(session) = &self.session {
            session.close();
        }
        Ok(())
    }
}

/// A user message in stream-json's shape: its text, after the images a message in AI6's
/// content form carries, each as a base64 `image` block.
/// A user message as the driver writes it, for the tests that hold its shape.
#[cfg(test)]
fn user_input(text: &str) -> Value {
    let blocks = coqui_acp_claude::user_blocks(&contents(text)).unwrap();
    json!({"type": "user", "message": {"role": "user", "content": blocks}})
}

fn event(kind: &str, text: Option<String>) -> AgentEvent {
    AgentEvent {
        kind: kind.to_string(),
        text,
        data: None,
        limit: None,
        tools: Vec::new(),
        report: None,
    }
}

/// Recognises Claude Code's refusal to continue until a quota resets: the driver's reading of the line
/// ([`coqui_acp_claude::limit_of_line`]), with the wait the words state and the one limit that follows the
/// work and not the account.
fn stated_limit(mut limit: LimitHit) -> (LimitHit, Option<String>) {
    let text = limit.text.clone();
    // A wait the words state (`retry after 90 seconds`) is the refusal's own.
    limit.retry_after = text
        .as_deref()
        .and_then(|words| {
            infer_limit(
                words,
                &["429", "usage limit", "limit reached", "hit your limit"],
            )
        })
        .and_then(|stated| stated.retry_after);
    (limit, text)
}

#[cfg(test)]
fn decode_limit(value: &Value) -> Option<(LimitHit, Option<String>)> {
    coqui_acp_claude::limit_of_line(value).map(stated_limit)
}

/// The quota a `rate_limit_event` reports, whatever its status: the window
/// (`rateLimitType`), the status, `resetsAt`, and `utilization` as thousandths when it is a
/// fraction between 0 and 1.
fn decode_quota(line: &StreamLine) -> Vec<Bucket> {
    if line.kind_text() != Some("rate_limit_event") {
        return Vec::new();
    }
    let Some(info) = line.rate_limit() else {
        return Vec::new();
    };
    let mut bucket = Bucket::new(info.window.text().unwrap_or("unknown"));
    if let Some(used) = info
        .utilization
        .copied()
        .filter(|fraction| (0.0..=1.0).contains(fraction))
    {
        bucket.limit = Some(1000);
        bucket.used = Some((used * 1000.0).round() as u64);
    }
    bucket.refill = Refill::FixedWindow {
        length: None,
        resets_at: info.resets_at.copied().map(unix_seconds),
    };
    bucket.status = match info.status.text() {
        Some("allowed") => BucketStatus::Ok,
        Some("allowed_warning") => BucketStatus::Warning,
        Some("rejected") => BucketStatus::Exhausted,
        _ => BucketStatus::Unknown,
    };
    vec![bucket]
}

/// A Unix timestamp that may be in seconds or milliseconds.
fn unix_seconds(value: i64) -> i64 {
    if value > 100_000_000_000 {
        value / 1000
    } else {
        value
    }
}

fn decode_event(
    line: &StreamLine,
    bytes: Vec<u8>,
    limit: impl FnOnce() -> Option<LimitHit>,
    refusal: impl FnOnce() -> Option<String>,
) -> Option<AgentEvent> {
    let event_type = line.kind_text().unwrap_or("event");
    if event_type == "user" {
        return None;
    }
    if let Some((limit, text)) = limit().map(stated_limit) {
        return Some(AgentEvent {
            kind: LIMIT_EVENT.to_owned(),
            text,
            data: Some(bytes),
            limit: Some(limit),
            tools: Vec::new(),
            report: decode_report(line),
        });
    }
    // Claude Code retries a gateway's refusal for hours (`api_retry`); a token-cap refusal is the
    // same every time, so the turn ends with the gateway's own words.
    if event_type == "system"
        && line.subtype.text() == Some("api_retry")
        && let Some(words) = refusal()
    {
        return Some(AgentEvent {
            data: Some(bytes),
            ..event("failed", Some(words))
        });
    }
    let tools = decode_tools(line);
    let error_result = event_type == "result" && result_is_error(line);
    let kind = match event_type {
        "result" if error_result => "failed",
        "result" => "completed",
        "error" => "failed",
        "assistant" if !tools.is_empty() => "tool",
        "assistant" | "stream_event" => "text",
        other => other,
    };
    let text = line
        .text()
        .map(str::to_string)
        .or_else(|| error_result.then(|| result_errors(line)).flatten());
    Some(AgentEvent {
        kind: kind.to_string(),
        text,
        data: Some(bytes),
        limit: None,
        tools,
        report: decode_report(line),
    })
}

/// [`decode_event`] of a line that is read here.
#[cfg(test)]
fn decoded(value: &Value, bytes: Vec<u8>) -> Option<AgentEvent> {
    decode_event(
        &read_line(value),
        bytes,
        || coqui_acp_claude::limit_of_line(value),
        || ai6::TokenCapRefusal::deserialize(value).ok()?.into_text(),
    )
}

/// What a line holds of the members this handler reads; a line that is no object holds none.
#[cfg(test)]
fn read_line(value: &Value) -> StreamLine {
    if value.is_object() {
        StreamLine::deserialize(value).unwrap_or_default()
    } else {
        StreamLine::default()
    }
}

/// The event for the calls a `result` lists under `permission_denials`, a turn that otherwise
/// reads as a success: its text names each tool once, in the order first refused, and its data
/// lists every call as `{"tool", "target"}`, the target being the one field of the call's input
/// that says what it reached (a path, a command, an address or a pattern). The rest of the input
/// stays out, since it may hold anything the model wrote; the reader cuts and screens the target.
fn decode_denials(line: &StreamLine) -> Option<AgentEvent> {
    if line.kind_text() != Some("result") {
        return None;
    }
    let calls = line.denied_calls()?;
    let mut tools: Vec<&str> = Vec::new();
    for call in &calls {
        if !tools.contains(&call.tool) {
            tools.push(call.tool);
        }
    }
    let mut denied = (!tools.is_empty()).then(|| event(DENIED_EVENT, Some(tools.join(", "))))?;
    denied.data = serde_json::to_vec(&calls).ok();
    Some(denied)
}

/// Whether a `result` reports that the turn did not do its work: `is_error`, which Claude Code
/// 2.1.316 sets with `subtype: success` when no login reached a model, or an `error_*` subtype.
fn result_is_error(line: &StreamLine) -> bool {
    line.is_error.copied() == Some(true)
        || line
            .subtype
            .text()
            .is_some_and(|subtype| subtype.starts_with("error"))
}

/// The `errors` of a `result` with no `result` text, one per line.
fn result_errors(line: &StreamLine) -> Option<String> {
    let errors = line.error_texts();
    (!errors.is_empty()).then(|| errors.join("\n"))
}

/// The tools an `assistant` message calls, one per tool-call content block: a `tool_use`
/// block (a tool Claude Code runs) by its `name`; any other `*_tool_use` block, which the
/// Messages API runs itself (`server_tool_use` for the advisor, web search or code execution,
/// `mcp_tool_use` for its MCP connector), as `TYPE:NAME`, which no `mcp__` rule matches.
fn decode_tools(line: &StreamLine) -> Vec<String> {
    if line.kind_text() != Some("assistant") {
        return Vec::new();
    }
    line.block_kinds()
        .into_iter()
        .filter_map(|(kind, name)| {
            let kind = kind?;
            let name = name.unwrap_or("");
            match kind {
                "tool_use" => Some(name.to_owned()),
                kind if kind.ends_with("_tool_use") => Some(format!("{kind}:{name}")),
                _ => None,
            }
        })
        .collect()
}

/// The content block types an `assistant` message of a restricted Run may hold: prose,
/// reasoning, and a call of a tool Claude Code runs (checked by name).
const EXPECTED_BLOCKS: [&str; 4] = ["text", "thinking", "redacted_thinking", "tool_use"];

/// Every content block of an `assistant` message whose type is not [`EXPECTED_BLOCKS`], as
/// `TYPE` or `TYPE:NAME`: a call the Messages API runs itself (`server_tool_use`,
/// `mcp_tool_use`), its result (`web_search_tool_result`, `mcp_tool_result`), a block with no
/// type, or one of a type Claude Code adds later.
fn unexpected_blocks(line: &StreamLine) -> Vec<String> {
    if line.kind_text() != Some("assistant") {
        return Vec::new();
    }
    line.block_kinds()
        .into_iter()
        .filter_map(|(kind, name)| {
            let kind = kind.unwrap_or("");
            if EXPECTED_BLOCKS.contains(&kind) {
                return None;
            }
            let kind = if kind.is_empty() { "untyped" } else { kind };
            Some(match name {
                Some(name) => format!("{kind}:{name}"),
                None => kind.to_owned(),
            })
        })
        .collect()
}

fn lock<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, ProviderError> {
    mutex
        .lock()
        .map_err(|_| refuse(Status::GUATIAO_ERR_INTERNAL, "run lock was poisoned"))
}

#[cfg(test)]
fn internal(error: impl std::fmt::Display) -> ProviderError {
    refuse(Status::GUATIAO_ERR_INTERNAL, error)
}

fn refuse(status: Status, error: impl std::fmt::Display) -> ProviderError {
    ProviderError::new(status, &error.to_string())
}

#[cfg(test)]
mod tests;
