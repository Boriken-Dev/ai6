//! The harness gate: before a shell command runs, it names the governed steps the command
//! would take ([`classify`]) and asks the Run's Station whether a live green ink approval
//! covers each one; a step that needs one and has none holds the command, with a message
//! telling the Agent to call `request_approval`.
//!
//! The Station is reached through the Run's Cable endpoint (`AI6_CABLE_MCP_URL` and
//! `AI6_CABLE_MCP_TOKEN` in the harness environment), so a gate works wherever the harness
//! runs. Claude Code and the Antigravity CLI run `ai6 green-ink gate` as a `PreToolUse` hook; the
//! Codex handler calls [`gate`] for each command approval the app-server asks for; the Station's
//! `exec` Theater tool applies [`decide`] itself. Best effort only: a command that hides its
//! arguments is not seen, so the guarantee is the credential, which Q leases only against an
//! approval.
//!
//! [`classify`]: crate::directorates::m::approvals::classify
//! [`gate`]: crate::directorates::section_00::gate::gate

use crate::directorates::m::approvals::{ActionScope, GitContext, Repository};

/// The variable, in an Agent's roster environment, naming the program a harness hook runs as
/// the gate with `green-ink gate`. Unset, a handler names the `ai6` program hosting it: the
/// Station, or the field runner on the Theater. A Station drops it from a start or resume
/// request's environment and reports a roster value.
pub const GATE_PROGRAM_ENV: &str = "AI6_GREEN_INK_GATE";
/// The variable carrying the Run's Cable endpoint URL.
pub const CABLE_URL_ENV: &str = "AI6_CABLE_MCP_URL";
/// The variable carrying the Run's Cable endpoint bearer token.
pub const CABLE_TOKEN_ENV: &str = "AI6_CABLE_MCP_TOKEN";
/// The variable carrying the seconds one exchange with the Station may take, the Station's
/// `[green_ink] gate_timeout`; unset, the default of 30.
pub const GATE_TIMEOUT_ENV: &str = "AI6_GREEN_INK_TIMEOUT";
/// The variable carrying how deep the gate follows nested shells and git aliases, the
/// Station's `[approvals] classify_nesting`; unset, the default of 4.
pub const GATE_NESTING_ENV: &str = "AI6_GREEN_INK_NESTING";

/// The variables a Station sets in a Run's environment so its gate runs as the
/// `station` record says: [`GATE_TIMEOUT_ENV`] and [`GATE_NESTING_ENV`].
pub fn settings_environment(
    green_ink: &crate::station::limits::GreenInkLimits,
    approvals: &crate::station::limits::ApprovalLimits,
) -> [(String, String); 2] {
    [
        (
            GATE_TIMEOUT_ENV.to_owned(),
            green_ink.gate_timeout.0.as_secs_f64().to_string(),
        ),
        (
            GATE_NESTING_ENV.to_owned(),
            approvals.classify_nesting.to_string(),
        ),
    ]
}

/// What the gate decides about a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateVerdict {
    /// The command takes no governed step, or every one is covered or needs no green ink.
    Allow,
    /// The command is held; the text tells the Agent why and what to do.
    Hold(String),
}

/// What the Station answers for each step: its status (`approved`, `not_required`,
/// `needs_approval` or `refused`) and, for a refusal, why.
pub type Answers = Vec<(String, Option<String>)>;

/// Decides about a command from what [`classify`] made of it, asking `check` about the steps
/// it takes. It allows a command that takes no governed step, or one whose every step is
/// `approved` or `not_required`; anything else holds it, including a step `classify` could not
/// name and a `check` that fails.
///
/// [`classify`]: crate::directorates::m::approvals::classify
pub fn decide(
    classified: Result<Vec<ActionScope>, String>,
    check: impl FnOnce(&[ActionScope]) -> Result<Answers, String>,
) -> GateVerdict {
    let steps = match classified {
        Ok(steps) if steps.is_empty() => return GateVerdict::Allow,
        Ok(steps) => steps,
        Err(reason) => {
            return GateVerdict::Hold(format!(
                "Green ink: {reason}. No request was filed: the command's steps were not named, \
                 so the Station was not asked."
            ));
        }
    };
    let named = steps
        .iter()
        .map(|step| format!("{} {}", step.kind, step.target))
        .collect::<Vec<_>>()
        .join(", ");
    let answers = match check(&steps) {
        Ok(answers) if answers.len() == steps.len() => answers,
        Ok(_) => {
            return GateVerdict::Hold(format!(
                "Green ink: this command would {named}; it is held because the Station answered \
                 for other steps than asked. No request was filed: the answer did not match the \
                 steps."
            ));
        }
        Err(error) => {
            return GateVerdict::Hold(format!(
                "Green ink: this command would {named}; it is held because green ink could not \
                 be checked: {error}. No request was filed: the check did not reach the \
                 Station's answer."
            ));
        }
    };
    let mut held = Vec::new();
    for (step, (status, message)) in steps.iter().zip(answers) {
        match status.as_str() {
            "approved" | "not_required" => {}
            "needs_approval" => held.push(match message {
                Some(filed) => format!(
                    "it would {} {}, which needs green ink: {filed}; run the command again once \
                     it is approved",
                    step.kind, step.target
                ),
                None => format!(
                    "it would {kind} {target}, which needs green ink: call request_approval with \
                     kind \"{kind}\" and target \"{target}\", wait until it is approved, then run \
                     the command again",
                    kind = step.kind,
                    target = step.target
                ),
            }),
            _ => held.push(format!(
                "it would {} {}: {}",
                step.kind,
                step.target,
                message.unwrap_or_else(|| format!("the Station answered {status}"))
            )),
        }
    }
    if held.is_empty() {
        GateVerdict::Allow
    } else {
        GateVerdict::Hold(format!("Green ink: {}.", held.join("; ")))
    }
}

/// The decision a Claude Code `PreToolUse` hook prints to deny a call, with `reason` for
/// Claude.
pub fn deny(reason: &str) -> String {
    let decision = ClaudeDenial {
        hook_specific_output: ClaudeDecision {
            hook_event_name: "PreToolUse",
            permission_decision: "deny",
            permission_decision_reason: reason,
        },
    };
    serde_json::to_string(&decision).expect("a denial is text and serializes")
}

/// The decision Claude Code's `PreToolUse` hook reads.
#[derive(serde::Serialize)]
struct ClaudeDenial<'a> {
    #[serde(rename = "hookSpecificOutput")]
    hook_specific_output: ClaudeDecision<'a>,
}

#[derive(serde::Serialize)]
struct ClaudeDecision<'a> {
    #[serde(rename = "hookEventName")]
    hook_event_name: &'static str,
    #[serde(rename = "permissionDecision")]
    permission_decision: &'static str,
    #[serde(rename = "permissionDecisionReason")]
    permission_decision_reason: &'a str,
}

/// The decision the Antigravity CLI's hook reads: `decision` and `reason`.
#[cfg(feature = "gate")]
#[derive(serde::Serialize)]
struct AntigravityDenial<'a> {
    decision: &'static str,
    reason: &'a str,
}

/// The Antigravity CLI's denial of a call, with `reason` for it.
#[cfg(feature = "gate")]
fn deny_antigravity(reason: &str) -> String {
    let decision = AntigravityDenial {
        decision: "deny",
        reason,
    };
    serde_json::to_string(&decision).expect("a denial is text and serializes")
}

/// What `run` answers for one git invocation: whether it succeeded, and its standard output.
pub type GitOutput = (bool, String);

/// A [`Repository`] read by running `git`, wherever `run` runs it: in a process on this host,
/// or over a Theater's transport. `base` is where the command line runs; a [`GitContext`]'s
/// directories are followed from there, and one the gate cannot follow (`$VAR`, `~`, `-`) is
/// an error, so the command is held.
pub struct GitRepository<F> {
    base: Option<String>,
    run: F,
}

impl<F> GitRepository<F>
where
    F: Fn(&[String]) -> Result<GitOutput, String>,
{
    /// A repository found from `base` that runs git through `run`, which gets git's arguments
    /// (without the program).
    pub fn new(base: Option<String>, run: F) -> Self {
        Self { base, run }
    }

    /// `git` arguments that act where `at` says.
    fn place(&self, at: &GitContext) -> Result<Vec<String>, String> {
        let mut dir = self.base.clone();
        for step in &at.dirs {
            if step.contains(['$', '`', '%']) || step.starts_with('~') || step == "-" {
                return Err(format!(
                    "the command changes to {step:?}, which the gate cannot follow"
                ));
            }
            let absolute = step.starts_with('/')
                || step.starts_with('\\')
                || step.as_bytes().get(1) == Some(&b':');
            dir = Some(match dir {
                Some(dir) if !absolute => format!("{}/{step}", dir.trim_end_matches(['/', '\\'])),
                _ => step.clone(),
            });
        }
        let mut args = Vec::new();
        if let Some(dir) = dir {
            args.extend(["-C".to_owned(), dir]);
        }
        for (flag, value) in [("--git-dir", &at.git_dir), ("--work-tree", &at.work_tree)] {
            if let Some(value) = value {
                if value.contains(['$', '`', '%']) || value.starts_with('~') {
                    return Err(format!("{flag} {value:?} cannot be followed by the gate"));
                }
                args.push(format!("{flag}={value}"));
            }
        }
        Ok(args)
    }

    fn git(&self, at: &GitContext, command: &[&str]) -> Result<GitOutput, String> {
        let mut args = self.place(at)?;
        args.extend(command.iter().map(|arg| (*arg).to_owned()));
        (self.run)(&args)
    }
}

impl<F> Repository for GitRepository<F>
where
    F: Fn(&[String]) -> Result<GitOutput, String>,
{
    fn full_name(&self, at: &GitContext, name: &str) -> Result<Option<String>, String> {
        if name.starts_with('-') {
            return Ok(None);
        }
        let (named, output) = self.git(at, &["rev-parse", "--symbolic-full-name", name])?;
        let full = output.lines().next().unwrap_or_default().trim();
        if named && full.starts_with("refs/") {
            return Ok(Some(full.to_owned()));
        }
        // A name that is no ref fails the same way as a directory that is no repository.
        match self.git(at, &["rev-parse", "--git-dir"])? {
            (true, _) => Ok(None),
            (false, _) => Err("it is not a git repository".to_owned()),
        }
    }

    fn config(&self, at: &GitContext, key: &str) -> Result<Vec<String>, String> {
        let (found, output) = self.git(at, &["config", "--get-all", key])?;
        if found {
            return Ok(output.lines().map(str::to_owned).collect());
        }
        match self.git(at, &["rev-parse", "--git-dir"])? {
            (true, _) => Ok(Vec::new()),
            (false, _) => Err("it is not a git repository".to_owned()),
        }
    }
}

#[cfg(feature = "gate")]
pub use client::{GateClient, gate, local_git, pre_tool_use};

#[cfg(feature = "gate")]
mod client {
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    use rmcp::ServiceExt;
    use rmcp::model::{
        CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation, ProtocolVersion,
    };
    use rmcp::service::{ClientInitializeError, ServiceError};
    use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
    use rmcp::transport::{DynamicTransportError, StreamableHttpClientTransport};
    use serde::{Deserialize, Serialize};
    use serde_json::Value;
    use tokio::time::{Instant, timeout, timeout_at};

    use super::super::overlay_hook::HookInput;

    use super::{
        Answers, CABLE_TOKEN_ENV, CABLE_URL_ENV, GATE_NESTING_ENV, GATE_TIMEOUT_ENV, GateVerdict,
        GitOutput, GitRepository, decide, deny, deny_antigravity,
    };
    use crate::directorates::m::approvals::{ActionScope, classify};
    use crate::http::Undelivered;
    use crate::station::limits::{ApprovalLimits, GreenInkLimits};

    /// The most bytes one event of the Station's answer may hold.
    const ANSWER_BYTES: usize = 10 * 1024 * 1024;
    /// The most time ending the MCP run may take, once the answer is in hand.
    const CLOSE: Duration = Duration::from_secs(5);

    /// The arguments of the Station's `check_approval` tool.
    #[derive(Serialize)]
    struct CheckApproval<'a> {
        steps: &'a [ActionScope],
    }

    /// What the Station answers for one step of `check_approval`.
    #[derive(Deserialize)]
    struct StepVerdict {
        status: Option<String>,
        #[serde(default)]
        message: Option<String>,
    }

    /// A client of the Station's `check_approval` tool on the Run's Cable endpoint.
    pub struct GateClient {
        url: String,
        token: String,
        timeout: Duration,
        /// How deep a command's nested shells and git aliases are followed.
        nesting: usize,
    }

    /// The exchange timeout and nesting depth `lookup` names, else their defaults.
    fn settings(lookup: impl Fn(&str) -> Option<String>) -> (Duration, usize) {
        let timeout = lookup(GATE_TIMEOUT_ENV)
            .and_then(|seconds| seconds.trim().parse::<f64>().ok())
            .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
            .unwrap_or(GreenInkLimits::default().gate_timeout.0);
        let nesting = lookup(GATE_NESTING_ENV)
            .and_then(|depth| depth.trim().parse::<usize>().ok())
            .unwrap_or(ApprovalLimits::default().classify_nesting);
        (timeout, nesting)
    }

    impl std::fmt::Debug for GateClient {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("GateClient")
                .field("url", &self.url)
                .finish_non_exhaustive()
        }
    }

    impl GateClient {
        /// The client for the endpoint `environment` names; `None` without one.
        pub fn from_environment(environment: &BTreeMap<String, String>) -> Option<Self> {
            Some(Self::new(
                environment.get(CABLE_URL_ENV)?.clone(),
                environment.get(CABLE_TOKEN_ENV)?.clone(),
                settings(|name| environment.get(name).cloned()),
            ))
        }

        /// The client for the endpoint this process's environment names, at `url` when given
        /// (the hook passes the URL the handler saw, so a project's settings cannot point the
        /// gate at another endpoint); `None` without a URL or a token.
        pub fn from_process_environment(url: Option<String>) -> Option<Self> {
            Some(Self::new(
                url.or_else(|| std::env::var(CABLE_URL_ENV).ok())?,
                std::env::var(CABLE_TOKEN_ENV).ok()?,
                settings(|name| std::env::var(name).ok()),
            ))
        }

        /// The client for the Cable endpoint at `url`, which `token` opens, waiting `timeout` for
        /// an exchange (`[green_ink] gate_timeout`) and with the default nesting depth.
        pub fn for_endpoint(
            url: impl Into<String>,
            token: impl Into<String>,
            timeout: Duration,
        ) -> Self {
            Self::new(
                url.into(),
                token.into(),
                (timeout, ApprovalLimits::default().classify_nesting),
            )
        }

        fn new(url: String, token: String, (timeout, nesting): (Duration, usize)) -> Self {
            Self {
                url,
                token,
                timeout,
                nesting,
            }
        }

        /// Asks the Station about each step: the statuses it answers, in order (`approved`,
        /// `not_required`, `needs_approval` or `refused`), each with the Station's message.
        ///
        /// # Errors
        ///
        /// Why the Station could not be asked or did not answer.
        pub fn check(&self, steps: &[ActionScope]) -> Result<Answers, String> {
            let text = self.call_tool("check_approval", &CheckApproval { steps })?;
            let answers: Vec<StepVerdict> =
                serde_json::from_str(&text).map_err(|_| text.trim().to_owned())?;
            if answers.len() != steps.len() {
                return Err("the Station answered for other steps than asked".to_owned());
            }
            answers
                .into_iter()
                .map(|answer| {
                    let status = answer.status.ok_or("the Station's answer has no status")?;
                    Ok((status, answer.message))
                })
                .collect()
        }

        /// Calls an MCP tool on the Run's Cable endpoint, with `arguments` as its argument struct,
        /// and returns its first text content.
        ///
        /// # Errors
        ///
        /// Why the Station could not be reached or refused the tool call.
        pub fn call_tool<A: Serialize>(&self, name: &str, arguments: &A) -> Result<String, String> {
            // typed-boundary: free-form rmcp takes a tool's arguments as a JSON object
            let Ok(Value::Object(arguments)) = serde_json::to_value(arguments) else {
                return Err(format!("the arguments of {name} are not an object"));
            };
            let call = CallToolRequestParams::new(name.to_owned()).with_arguments(arguments);
            let http = crate::http::Network::system().mcp_client()?;
            crate::http::block_on(self.exchange(http, call))?
        }

        /// One MCP run over `http`, in no more than the client's timeout: `initialize`, `call`
        /// and the end of the run.
        async fn exchange(
            &self,
            http: reqwest::Client,
            call: CallToolRequestParams,
        ) -> Result<String, String> {
            let name = call.name.clone();
            let deadline = Instant::now() + self.timeout;
            let late = |_| {
                let seconds = self.timeout.as_secs_f64();
                format!("the Station did not answer within {seconds} s")
            };
            let config = StreamableHttpClientTransportConfig::with_uri(self.url.as_str())
                .auth_header(self.token.as_str())
                .max_sse_event_size(ANSWER_BYTES);
            let hello = ClientConfig::new(
                ClientCapabilities::default(),
                Implementation::new("ai6-green-ink-gate", env!("CARGO_PKG_VERSION")),
            )
            .with_protocol_version(ProtocolVersion::V_2025_06_18);
            let transport = StreamableHttpClientTransport::with_client(http, config);
            let client = timeout_at(deadline, hello.serve(transport))
                .await
                .map_err(late)?
                .map_err(|error| initialize_failure(&error))?;
            let answer = timeout_at(deadline, client.call_tool(call)).await;
            // Ending the MCP run is a courtesy; the Station drops idle ones itself.
            let _ = timeout(self.timeout.min(CLOSE), client.cancel()).await;
            let result = answer
                .map_err(late)?
                .map_err(|error| call_failure(&name, error))?;
            result
                .content
                .first()
                .and_then(|block| block.as_text())
                .map(|text| text.text.clone())
                .ok_or_else(|| "the Station's answer has no text".to_owned())
        }
    }

    /// Why a request did not get through, without the body the endpoint sent.
    fn transport_failure(error: &DynamicTransportError) -> String {
        match Undelivered::of(error) {
            Undelivered::Status(status) => format!("the Station's endpoint answered {status}"),
            Undelivered::Malformed => "the Station's answer is not what MCP defines".to_owned(),
            Undelivered::Unreached(why) => format!("the Station could not be reached: {why}"),
        }
    }

    fn initialize_failure(error: &ClientInitializeError) -> String {
        match error {
            ClientInitializeError::TransportError { error, .. } => transport_failure(error),
            ClientInitializeError::JsonRpcError(error) => {
                format!("the Station refused initialize: {}", error.message)
            }
            ClientInitializeError::ConnectionClosed(_) => {
                "the Station closed the connection before it answered".to_owned()
            }
            _ => "the Station's answer is not what MCP defines".to_owned(),
        }
    }

    fn call_failure(name: &str, error: ServiceError) -> String {
        match error {
            ServiceError::McpError(error) => {
                format!("the Station refused {name}: {}", error.message)
            }
            ServiceError::TransportSend(error) => transport_failure(&error),
            ServiceError::UnexpectedResponse => {
                "the Station's answer is not what MCP defines".to_owned()
            }
            _ => "the Station did not answer the call".to_owned(),
        }
    }

    /// Runs `git` with `args` in a process on this host.
    ///
    /// # Errors
    ///
    /// Why git could not be started.
    pub fn local_git(args: &[String]) -> Result<GitOutput, String> {
        let output = Command::new("git")
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|error| format!("git could not be run: {error}"))?;
        Ok((
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        ))
    }

    /// Answers a `PreToolUse` hook of Claude Code or the Antigravity CLI: `input` is the JSON the
    /// hook reads on standard input. For a shell command [`gate`] holds, and for input that is not
    /// a hook call with a command, the decision to print, which denies the call and gives the
    /// harness the reason, in the form the harness's input shows it reads; `None` (print nothing,
    /// let the call go on) otherwise.
    pub fn pre_tool_use(input: &str, client: Option<&GateClient>) -> Option<String> {
        let Ok(input) = HookInput::parse(input) else {
            return Some(deny(
                "Green ink: the hook input could not be read, so the command is held.",
            ));
        };
        let deny: fn(&str) -> String = if input.is_antigravity() {
            deny_antigravity
        } else {
            deny
        };
        let Some(command) = input.shell_command() else {
            return Some(deny(
                "Green ink: the hook input names no command, so the call is held.",
            ));
        };
        let cwd = input.shell_directory().map(Path::new);
        match gate(&command, cwd, client) {
            GateVerdict::Allow => None,
            GateVerdict::Hold(reason) => Some(deny(&reason)),
        }
    }

    /// Decides whether `command`, run in `cwd`, may go ahead, asking the repository there with
    /// `git` and the Station through `client`; see [`decide`]. Nested shells and git aliases
    /// are followed as deep as the client's environment says. Without a client a governed
    /// step is held.
    pub fn gate(command: &str, cwd: Option<&Path>, client: Option<&GateClient>) -> GateVerdict {
        let repository =
            GitRepository::new(cwd.map(|cwd| cwd.to_string_lossy().into_owned()), local_git);
        let nesting = client.map_or(ApprovalLimits::default().classify_nesting, |client| {
            client.nesting
        });
        decide(
            classify(command, &repository, nesting),
            |steps| match client {
                Some(client) => client.check(steps),
                None => Err("this Run has no Station to check green ink with".to_owned()),
            },
        )
    }

    #[cfg(test)]
    mod tests {
        use std::path::PathBuf;

        use serde_json::{Value, json};

        use super::*;
        use crate::directorates::m::approvals::classify;

        #[test]
        fn a_hold_that_never_reached_the_station_says_no_request_was_filed() {
            let step = ActionScope {
                kind: "push".to_owned(),
                target: "origin:refs/heads/main".to_owned(),
            };
            let classify_error = decide(Err("it cannot be named".to_owned()), |_| Ok(Vec::new()));
            let check_error = decide(Ok(vec![step]), |_| Err("timed out".to_owned()));
            let no_client = gate("git push origin HEAD:refs/heads/main", None, None);
            for verdict in [classify_error, check_error, no_client] {
                let GateVerdict::Hold(reason) = verdict else {
                    panic!("held");
                };
                assert!(reason.contains("No request was filed"), "{reason}");
            }
        }

        /// A repository with a tag `v1` and a branch `work`, made with the local git.
        fn repository() -> tempfile::TempDir {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().to_string_lossy().into_owned();
            for args in [
                vec!["init", "-q", "-b", "work"],
                vec![
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@example.com",
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    "first",
                ],
                vec!["tag", "v1"],
            ] {
                let mut full = vec!["-C".to_owned(), path.clone()];
                full.extend(args.into_iter().map(str::to_owned));
                assert!(local_git(&full).unwrap().0, "git {full:?}");
            }
            dir
        }

        fn steps(command: &str, cwd: &Path) -> Result<Vec<String>, String> {
            let repository =
                GitRepository::new(Some(cwd.to_string_lossy().into_owned()), local_git);
            classify(command, &repository, 4).map(|steps| {
                steps
                    .into_iter()
                    .map(|step| format!("{} {}", step.kind, step.target))
                    .collect()
            })
        }

        #[test]
        fn refs_are_resolved_in_the_repository_the_command_moves_to() {
            let repo = repository();
            let elsewhere = tempfile::tempdir().unwrap();
            let path = repo.path().to_string_lossy().replace('\\', "/");
            for command in [
                format!("cd '{path}' && git push origin v1"),
                format!("git -C '{path}' push origin v1"),
                format!("git --git-dir='{path}/.git' push origin v1"),
                format!("GIT_DIR='{path}/.git' git push origin v1"),
            ] {
                assert_eq!(
                    steps(&command, elsewhere.path()).unwrap(),
                    ["push origin:refs/tags/v1"],
                    "{command}"
                );
            }
            // Asked where the hook runs instead, `v1` is no ref there and the push is held.
            assert!(steps("git push origin v1", elsewhere.path()).is_err());
            assert_eq!(
                steps("git push", repo.path()).unwrap(),
                ["push origin:refs/heads/work"]
            );
            let error = steps("cd $HOME && git push origin v1", repo.path()).unwrap_err();
            assert!(error.contains("cannot follow"), "{error}");
        }

        #[test]
        fn input_the_hook_cannot_read_is_denied() {
            for input in ["not json", "{\"tool_input\": {}}", ""] {
                let output: Value =
                    serde_json::from_str(&pre_tool_use(input, None).expect("denied")).unwrap();
                assert_eq!(output["hookSpecificOutput"]["permissionDecision"], "deny");
            }
            let quiet = json!({ "cwd": PathBuf::from("."), "tool_input": { "command": "ls" } });
            assert_eq!(pre_tool_use(&quiet.to_string(), None), None);
        }

        /// The input as the Antigravity CLI 1.4.12 writes it for `run_command`.
        fn antigravity_input(command: &str, workspace: &Path) -> String {
            json!({
                "artifactDirectoryPath": "/home/agent/.gemini/antigravity-cli/brain/c",
                "conversationId": "c",
                "lastUserInput": "go",
                "modelName": "gemini-3.8-flash-low",
                "stepIdx": 2,
                "toolCall": {
                    "args": {"CommandLine": command, "WaitMsBeforeAsync": 2000, "toolSummary": "t"},
                    "name": "run_command"
                },
                "transcriptPath": "/home/agent/.gemini/antigravity-cli/brain/c/transcript.jsonl",
                "workspacePaths": [workspace, "/after/it"],
            })
            .to_string()
        }

        #[test]
        fn the_antigravity_clis_hook_is_answered_in_its_own_words() {
            let repo = repository();
            // No Station to ask, so the governed step is held; the first workspace is where the
            // command runs, so `git push` finds that repository's refs.
            let input = antigravity_input("git push origin v1", repo.path());
            let output: Value =
                serde_json::from_str(&pre_tool_use(&input, None).expect("held")).unwrap();
            assert_eq!(output["decision"], "deny");
            assert!(output["reason"].as_str().unwrap().contains("Green ink"));
            assert!(output.get("hookSpecificOutput").is_none());

            let quiet = antigravity_input("ls", repo.path());
            assert_eq!(
                pre_tool_use(&quiet, None),
                None,
                "empty output runs the call"
            );

            let nameless = json!({ "toolCall": { "name": "run_command", "args": {} } });
            let output: Value =
                serde_json::from_str(&pre_tool_use(&nameless.to_string(), None).expect("held"))
                    .unwrap();
            assert_eq!(output["decision"], "deny");
        }

        #[test]
        fn the_decisions_a_hook_prints_are_fixed() {
            assert_eq!(
                deny("why"),
                r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"why"}}"#
            );
            let nameless = json!({ "toolCall": { "name": "run_command", "args": {} } });
            assert_eq!(
                pre_tool_use(&nameless.to_string(), None).as_deref(),
                Some(
                    r#"{"decision":"deny","reason":"Green ink: the hook input names no command, so the call is held."}"#
                )
            );
        }

        /// One request a stand-in endpoint took: its method, the MCP headers and its body.
        #[derive(Debug)]
        struct Taken {
            method: String,
            session: Option<String>,
            version: Option<String>,
            body: String,
        }

        /// Reads one HTTP request off `stream`; `None` when the client left first.
        fn take(stream: &std::net::TcpStream) -> Option<Taken> {
            use std::io::{BufRead, BufReader, Read};

            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).ok()?;
            let method = line.split(' ').next()?.to_owned();
            let (mut length, mut session, mut version) = (0, None, None);
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).ok()?;
                let header = header.trim_end();
                if header.is_empty() {
                    break;
                }
                let (name, value) = header.split_once(':')?;
                let value = value.trim().to_owned();
                match name.to_ascii_lowercase().as_str() {
                    "content-length" => length = value.parse().ok()?,
                    "mcp-session-id" => session = Some(value),
                    "mcp-protocol-version" => version = Some(value),
                    _ => {}
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).ok()?;
            Some(Taken {
                method,
                session,
                version,
                body: String::from_utf8(body).ok()?,
            })
        }

        fn reply(mut stream: std::net::TcpStream, head: &str, body: &str) {
            use std::io::Write;

            let _ = write!(
                stream,
                "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }

        /// An MCP endpoint answering `initialize` with protocol revision `2025-03-26` and a run
        /// `run-1`, and `check_approval` with `answer` as its text. It serves until the run is
        /// ended, and hands back what it took, the event stream's GET aside.
        fn endpoint(answer: &'static str) -> (String, std::thread::JoinHandle<Vec<Taken>>) {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/mcp", listener.local_addr().unwrap());
            let serving = std::thread::spawn(move || {
                let mut taken = Vec::new();
                loop {
                    let (stream, _) = listener.accept().unwrap();
                    let Some(request) = take(&stream) else {
                        continue;
                    };
                    if request.method == "GET" {
                        reply(stream, "405 Method Not Allowed", "");
                        continue;
                    }
                    let said: Value = serde_json::from_str(&request.body).unwrap_or(Value::Null);
                    let result = match said["method"].as_str() {
                        Some("initialize") => json!({
                            "protocolVersion": "2025-03-26",
                            "capabilities": {},
                            "serverInfo": {"name": "stand-in", "version": "1"},
                        }),
                        Some("tools/call") => json!({
                            "content": [{"type": "text", "text": answer}],
                            "isError": false,
                        }),
                        _ => Value::Null,
                    };
                    if result.is_null() {
                        reply(stream, "202 Accepted", "");
                    } else {
                        let session = if said["method"] == "initialize" {
                            "\r\nMcp-Session-Id: run-1"
                        } else {
                            ""
                        };
                        reply(
                            stream,
                            &format!("200 OK\r\nContent-Type: application/json{session}"),
                            &json!({"jsonrpc": "2.0", "id": said["id"], "result": result})
                                .to_string(),
                        );
                    }
                    let ended = request.method == "DELETE";
                    taken.push(request);
                    if ended {
                        return taken;
                    }
                }
            });
            (url, serving)
        }

        fn a_step() -> [ActionScope; 1] {
            [ActionScope {
                kind: "push".to_owned(),
                target: "origin:refs/heads/main".to_owned(),
            }]
        }

        /// What the gate sends a Station: the handshake, the call and the end of the run, with
        /// the protocol revision the Station chose carried onward.
        #[test]
        fn the_gate_speaks_the_messages_fixed_for_it() {
            let (url, serving) = endpoint(r#"[{"status":"approved","message":"go on"}]"#);
            let client = GateClient::new(url, "token".to_owned(), (Duration::from_secs(20), 3));
            let answers = client.check(&a_step()).unwrap();
            assert_eq!(
                answers,
                vec![("approved".to_owned(), Some("go on".to_owned()))]
            );
            let taken = serving.join().unwrap();
            let bodies: Vec<Value> = taken
                .iter()
                .take(3)
                .map(|request| {
                    let mut body: Value = serde_json::from_str(&request.body).unwrap();
                    body.as_object_mut().unwrap().remove("id");
                    if let Some(params) = body.get_mut("params").and_then(Value::as_object_mut) {
                        params.remove("_meta");
                    }
                    body
                })
                .collect();
            assert_eq!(
                bodies,
                [
                    json!({"jsonrpc": "2.0", "method": "initialize", "params": {
                        "protocolVersion": "2025-06-18",
                        "capabilities": {},
                        "clientInfo": {
                            "name": "ai6-green-ink-gate",
                            "version": env!("CARGO_PKG_VERSION"),
                        },
                    }}),
                    json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
                    json!({"jsonrpc": "2.0", "method": "tools/call", "params": {
                        "name": "check_approval",
                        "arguments": {"steps": [
                            {"kind": "push", "target": "origin:refs/heads/main"},
                        ]},
                    }}),
                ]
            );
            let heads: Vec<_> = taken
                .iter()
                .map(|request| {
                    (
                        request.method.as_str(),
                        request.session.as_deref(),
                        request.version.as_deref(),
                    )
                })
                .collect();
            assert_eq!(
                heads,
                [
                    ("POST", None, None),
                    ("POST", Some("run-1"), Some("2025-03-26")),
                    ("POST", Some("run-1"), Some("2025-03-26")),
                    ("DELETE", Some("run-1"), Some("2025-03-26")),
                ]
            );
        }

        /// What `check` says of an endpoint that answers every request with `head` and `body`.
        fn refusal(head: String, body: &'static str) -> String {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/mcp", listener.local_addr().unwrap());
            std::thread::spawn(move || {
                for stream in listener.incoming().map_while(Result::ok) {
                    if take(&stream).is_some() {
                        reply(stream, &head, body);
                    }
                }
            });
            GateClient::for_endpoint(url, "the-token", Duration::from_secs(20))
                .check(&a_step())
                .unwrap_err()
        }

        #[test]
        fn a_refusal_names_the_status_and_carries_neither_the_body_nor_the_token() {
            for status in ["401 Unauthorized", "500 Internal Server Error"] {
                assert_eq!(
                    refusal(status.to_owned(), "you sent Bearer the-token"),
                    format!("the Station's endpoint answered {status}")
                );
            }
        }

        #[test]
        fn a_redirect_is_refused_and_not_followed() {
            let elsewhere = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let location = format!("http://{}/mcp", elsewhere.local_addr().unwrap());
            assert_eq!(
                refusal(
                    format!("307 Temporary Redirect\r\nLocation: {location}"),
                    ""
                ),
                "the Station's endpoint answered 307 Temporary Redirect"
            );
            elsewhere.set_nonblocking(true).unwrap();
            assert!(
                elsewhere.accept().is_err(),
                "nothing asked the other address"
            );
        }

        #[test]
        fn a_station_that_never_answers_holds_the_gate_no_longer_than_its_timeout() {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/mcp", listener.local_addr().unwrap());
            let client = GateClient::for_endpoint(url, "t", Duration::from_millis(200));
            let asked = std::time::Instant::now();
            assert_eq!(
                client.check(&a_step()).unwrap_err(),
                "the Station did not answer within 0.2 s"
            );
            assert!(asked.elapsed() < Duration::from_secs(10));
        }
    }
}

/// The `ai6` subcommand an assistant's `PreToolUse` hook runs to keep WebFetch to the hosts
/// the deployment allows: `PROGRAM assistant web-gate [--hosts H,…] [--deny H,…]`.
pub const WEB_GATE_ARGS: [&str; 2] = ["assistant", "web-gate"];

#[cfg(feature = "gate")]
pub use web::{Resolver, WebFetchGate, host_in, web_fetch_gate};

#[cfg(feature = "gate")]
mod web {
    use std::net::IpAddr;

    use super::deny;
    use crate::directorates::section_00::denied::{DenyEntry, DenyList};
    use crate::directorates::section_00::overlay_hook::HookInput;

    /// Whether `host` matches one of `patterns`: an exact lowercased name, or a `*.example.com`
    /// entry covering every name under `example.com` but not `example.com` itself, as Claude
    /// Code's own `WebFetch(domain:…)` rules do.
    pub fn host_in(host: &str, patterns: &[String]) -> bool {
        patterns
            .iter()
            .any(|pattern| match pattern.strip_prefix("*.") {
                Some(parent) => host
                    .strip_suffix(parent)
                    .is_some_and(|sub| sub.ends_with('.') && sub.len() > 1),
                None => host == pattern,
            })
    }

    /// Answers Claude Code's `PreToolUse` hook for WebFetch, `input` being the JSON the hook
    /// reads: the decision that denies the fetch when its URL's host, or an address it resolves
    /// to, is in `deny` (entries as
    /// [`DenyEntry`](crate::directorates::section_00::denied::DenyEntry) reads them), or, when
    /// `allow` is not empty, the host is not one of `allow` (so a host Claude Code would fetch
    /// without a rule, such as its documentation domains, is refused too); `None` (let the
    /// fetch go on) otherwise. An empty `allow` and an empty `deny`, an `open` network with no
    /// deny list, let every fetch go on, to an address too. Input it cannot read, a URL with no
    /// host, a deny list it cannot read and a name it cannot resolve while `deny` holds
    /// addresses are denied.
    pub fn web_fetch_gate(input: &str, allow: &[String], deny: &[String]) -> Option<String> {
        WebFetchGate::new(allow, deny).decide(input)
    }

    /// The name resolver a [`WebFetchGate`] asks.
    pub type Resolver<'a> = dyn Fn(&str) -> std::io::Result<Vec<std::net::IpAddr>> + 'a;

    /// The hosts a deployment lets WebFetch reach: [`web_fetch_gate`] with the resolver a caller
    /// chooses, the system's by default.
    #[derive(Clone, Copy)]
    #[must_use]
    pub struct WebFetchGate<'a> {
        allow: &'a [String],
        deny: &'a [String],
        resolve: Option<&'a Resolver<'a>>,
    }

    impl<'a> WebFetchGate<'a> {
        /// A gate for the `allow` and `deny` lists [`web_fetch_gate`] reads, resolving names
        /// with the system's resolver.
        pub fn new(allow: &'a [String], deny: &'a [String]) -> Self {
            Self {
                allow,
                deny,
                resolve: None,
            }
        }

        /// Takes the addresses of a name from `resolve`.
        pub fn resolver(mut self, resolve: &'a Resolver<'a>) -> Self {
            self.resolve = Some(resolve);
            self
        }

        fn addresses(&self, host: &str) -> std::io::Result<Vec<IpAddr>> {
            match self.resolve {
                Some(resolve) => resolve(host),
                None => {
                    use std::net::ToSocketAddrs;
                    Ok((host, 0)
                        .to_socket_addrs()?
                        .map(|address| address.ip())
                        .collect())
                }
            }
        }

        /// Answers the hook as [`web_fetch_gate`] does.
        pub fn decide(&self, input: &str) -> Option<String> {
            let (allow, deny_entries) = (self.allow, self.deny);
            let refused = |why: String| {
                Some(deny(&format!(
                    "WebFetch is limited by this deployment; {why}"
                )))
            };
            let Ok(input) = HookInput::parse(input) else {
                return refused(
                    "the hook input could not be read, so the fetch is refused.".to_owned(),
                );
            };
            let Some(url) = input.fetch_url() else {
                return refused("the hook input names no URL, so the fetch is refused.".to_owned());
            };
            let url = url.as_str();
            let denied = match DenyList::parse(deny_entries) {
                Ok(denied) => denied,
                Err(reason) => return refused(format!("its deny list is not readable: {reason}.")),
            };
            let (host, address) = match url::Url::parse(url)
                .ok()
                .and_then(|url| url.host().map(|h| h.to_owned()))
            {
                Some(url::Host::Domain(domain)) => {
                    (domain.trim_end_matches('.').to_ascii_lowercase(), None)
                }
                Some(url::Host::Ipv4(v4)) => (v4.to_string(), Some(IpAddr::V4(v4))),
                Some(url::Host::Ipv6(v6)) => (format!("[{v6}]"), Some(IpAddr::V6(v6))),
                None => {
                    return refused("the URL names no host, so the fetch is refused.".to_owned());
                }
            };
            let named_denied = match address {
                Some(address) => denied.denies_address(address),
                None => denied.denies_name(&host),
            };
            if named_denied {
                return refused(format!("{host} is not one it may reach."));
            }
            if !allow.is_empty() && (address.is_some() || !host_in(&host, allow)) {
                return refused(format!(
                    "{host} is not among the hosts it may reach ({}).",
                    allow.join(", ")
                ));
            }
            let checks_addresses = denied
                .entries()
                .iter()
                .any(|entry| !matches!(entry, DenyEntry::Host(_)));
            if address.is_none() && checks_addresses {
                match self.addresses(&host) {
                    Ok(addresses) => {
                        if let Some(found) = addresses.iter().find(|a| denied.denies_address(**a)) {
                            return refused(format!(
                                "{host} resolves to {found}, which it may not reach."
                            ));
                        }
                    }
                    Err(error) => {
                        return refused(format!(
                            "{host} could not be resolved to check its addresses ({error})."
                        ));
                    }
                }
            }
            None
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn fetch(url: &str) -> String {
            serde_json::json!({ "tool_name": "WebFetch", "tool_input": { "url": url } }).to_string()
        }

        #[test]
        fn an_allow_list_keeps_fetches_to_its_hosts() {
            let allow = vec!["docs.python.org".to_owned(), "*.pypi.org".to_owned()];
            for allowed in [
                "https://docs.python.org/3/",
                "http://DOCS.python.org./x",
                "https://files.pypi.org/a",
                "https://a.b.pypi.org/",
                "https://user@docs.python.org:8443/x",
            ] {
                assert_eq!(
                    web_fetch_gate(&fetch(allowed), &allow, &[]),
                    None,
                    "{allowed}"
                );
            }
            for refused in [
                "https://developer.mozilla.org/en-US/",
                "https://pypi.org/",
                "https://evilpypi.org/",
                "https://docs.python.org.evil.example/",
                "https://127.0.0.1/",
                "https://[::1]/",
                "file:///etc/passwd",
                "not a url",
            ] {
                let decision = web_fetch_gate(&fetch(refused), &allow, &[]).expect(refused);
                assert!(decision.contains("\"deny\""), "{refused}: {decision}");
            }
            assert!(web_fetch_gate("{", &allow, &[]).is_some());
            assert!(web_fetch_gate("{\"tool_input\":{}}", &allow, &[]).is_some());
            // No allow list: every host but a denied one goes on, for an open network.
            assert_eq!(
                web_fetch_gate(&fetch("https://any.example/"), &[], &[]),
                None
            );
        }

        #[test]
        fn a_hook_input_that_is_not_a_fetch_is_answered_as_recorded() {
            let allow = vec!["b.example".to_owned()];
            let mut text = String::new();
            for input in [
                "",
                "{",
                "null",
                "5",
                "[]",
                "{}",
                r#"{"tool_input":null}"#,
                r#"{"tool_input":[]}"#,
                r#"{"tool_input":"x"}"#,
                r#"{"tool_input":{"url":5}}"#,
                r#"{"tool_input":{"url":null}}"#,
                r#"{"tool_input":{"url":"https://a.example/"},"extra":[1,2]}"#,
                r#"{"tool_input":{"url":"https://a.example/","url":"https://b.example/"}}"#,
                r#"{"tool_input":{"url":"https://b.example/"},"tool_input":{}}"#,
            ] {
                text.push_str(&format!(
                    "{input}\n  {:?}\n",
                    web_fetch_gate(input, &allow, &[])
                ));
            }
            crate::golden::check("web_fetch_gate_inputs.txt", &text);
        }

        /// A resolver that answers from a table, as public DNS answers these names.
        fn table(host: &str) -> std::io::Result<Vec<IpAddr>> {
            let address = match host {
                "localtest.me" | "127.0.0.1.nip.io" | "spoof.example" => "127.0.0.1",
                "lan.nip.io" => "10.1.2.3",
                "meta.example" => "169.254.169.254",
                "v6.example" => "::ffff:127.0.0.2",
                "docs.python.org" | "example.com" => "151.101.0.223",
                _ => return Err(std::io::Error::other("no such host")),
            };
            Ok(vec![address.parse().unwrap()])
        }

        fn gate(url: &str, allow: &[&str], deny: &[&str]) -> Option<String> {
            let strings = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
            WebFetchGate::new(&strings(allow), &strings(deny))
                .resolver(&table)
                .decide(&fetch(url))
        }

        #[test]
        fn a_deny_list_refuses_its_hosts_even_with_no_allow_list() {
            let deny = [
                "localhost",
                "127.0.0.1",
                "169.254.169.254",
                "gateway.ai6.internal",
            ];
            for refused in [
                "https://localhost/",
                "http://127.0.0.1:8080/",
                "https://169.254.169.254/latest/meta-data/",
                "https://gateway.ai6.internal/v1/moneypenny/mcp",
                "http://localtest.me/",
            ] {
                let decision = gate(refused, &[], &deny).expect(refused);
                assert!(decision.contains("\"deny\""), "{refused}: {decision}");
            }
            assert_eq!(gate("https://docs.python.org/", &[], &deny), None);
            // A denied host is refused even when an allow list would admit it.
            assert!(
                gate(
                    "https://gateway.ai6.internal/",
                    &["gateway.ai6.internal"],
                    &deny
                )
                .is_some()
            );
        }

        /// `open` with no deny list is open: the Station's own machine and its network too.
        #[test]
        fn an_open_network_with_no_deny_list_refuses_nothing() {
            for url in [
                "http://127.0.0.1:7081/",
                "http://localhost/",
                "http://10.1.2.3/",
                "http://169.254.169.254/",
                "http://[::1]/",
                "http://localtest.me/",
            ] {
                assert_eq!(gate(url, &[], &[]), None, "{url}");
            }
        }

        /// The disguises of a loopback address, by spelling and by name, are all caught when
        /// the deny list names `loopback`; names are checked by the addresses they resolve to.
        #[test]
        fn a_denied_category_catches_every_spelling_and_resolving_name() {
            for url in [
                "http://0.0.0.0:7081/",
                "http://127.0.0.2/",
                "http://[::ffff:127.0.0.1]/",
                "http://[::1]/",
                "http://2130706433/",
                "http://0x7f.1/",
                "http://127.1/",
                "http://localtest.me/",
                "http://127.0.0.1.nip.io/",
                "http://v6.example/",
                "http://a.localhost/",
            ] {
                let decision = gate(url, &[], &["loopback"]).expect(url);
                assert!(decision.contains("\"deny\""), "{url}: {decision}");
            }
            assert_eq!(gate("http://example.com/", &[], &["loopback"]), None);
            assert!(gate("http://lan.nip.io/", &[], &["private"]).is_some());
            assert!(gate("http://meta.example/", &[], &["metadata"]).is_some());
            assert!(gate("http://metadata.google.internal/", &[], &["metadata"]).is_some());
            assert!(gate("http://[fd00:ec2::254]/", &[], &["metadata"]).is_some());
            assert!(gate("http://lan.nip.io/", &[], &["10.0.0.0/8"]).is_some());
            // A listed host that resolves into a denied range is refused too.
            assert!(gate("http://localtest.me/", &["localtest.me"], &["loopback"]).is_some());
            // A name that cannot be resolved cannot be checked, so it is refused.
            assert!(gate("http://unknown.example/", &[], &["loopback"]).is_some());
            // With only names denied, no name is resolved.
            assert_eq!(
                gate("http://unknown.example/", &[], &["intranet.example"]),
                None
            );
            // A deny list it cannot read refuses every fetch.
            assert!(gate("http://example.com/", &[], &["lan"]).is_some());
        }
    }
}
