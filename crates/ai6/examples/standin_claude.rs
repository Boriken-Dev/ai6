//! A stand-in for Claude Code that does the work a first-run test's Missions ask, with no model, no
//! account and no network. It speaks Claude Code's stream-json dialect, as the handler drives it,
//! and is run as a program named `claude` on the `PATH` of the host under test.
//!
//! What a prompt says decides the turn:
//!
//! - `STANDIN WRITE <file>`: the work. It writes `<file>` in its working directory (the Mission's
//!   safe house) and commits it, then answers that it did.
//! - `STANDIN HANG`: with `WRITE`, the first run of that file stops where it is, after it has
//!   written its process ID to `standin-state/<file>.pid` beside this program, and waits to be
//!   killed. A run that finds the `.pid` file there goes on to the work.
//! - A charge's turn (the Cable server it is given names a `verify_mission` tool): it decides every
//!   Mission whose ID the prompt names `done`, as a charge that has read the work would.
//!
//! Resumed, it first ends a turn of its own, as Claude Code 2.1.358 does for a background task the last
//! run left unfinished: a `result` that answers no message, before the one that waits is started.
//!
//! A line it receives and sends is appended to `standin-state/log.txt`, so a failed test can say
//! what it was asked. It signs in to nothing.
#![allow(clippy::print_stdout, reason = "a program of the stream-json dialect")]

use std::io::{BufRead as _, Write as _};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

const VERSION: &str = "2.1.318";
const MODEL: &str = "claude-standin";

fn state_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
        .join("standin-state");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn log(line: &str) {
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(state_dir().join("log.txt"))
    {
        let _ = writeln!(file, "[{}] {line}", std::process::id());
    }
}

fn emit(value: &Value) {
    log(&format!("-> {value}"));
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}

fn uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

struct Session {
    id: String,
    /// The conversation is one of before, which this program was started with.
    resumed: bool,
    /// The `uuid` of the message being answered.
    asked: Value,
    started: bool,
    turns: u64,
}

impl Session {
    fn answer(id: &str, response: &Value) {
        emit(&json!({"type": "control_response", "response": {
            "subtype": "success", "request_id": id, "response": response}}));
    }

    fn init() -> Value {
        json!({
            "commands": [], "agents": [],
            "models": [{"value": "default", "resolvedModel": MODEL, "displayName": "Default",
                "description": "A stand-in model", "supportsEffort": true,
                "supportedEffortLevels": ["low", "medium", "high"]}],
            "account": {"tokenSource": "none", "apiKeySource": "ANTHROPIC_API_KEY",
                "apiProvider": "firstParty"},
            "claude_code_version": VERSION,
            "current_permission_mode": "default",
            "session_state": "idle",
        })
    }

    fn say(&mut self, text: &str) {
        let extra = json!({"session_id": self.id, "parent_tool_use_id": null, "uuid": uuid()});
        let usage = json!({"input_tokens": 11, "output_tokens": 7,
            "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0});
        let mut assistant = json!({"type": "assistant", "message": {
            "id": format!("msg_standin_{}", self.turns), "type": "message", "role": "assistant",
            "model": MODEL, "content": [{"type": "text", "text": text}],
            "stop_reason": null, "stop_sequence": null, "usage": usage}});
        let mut result = json!({"type": "result", "subtype": "success", "is_error": false,
            "result": text, "stop_reason": "end_turn", "terminal_reason": "completed",
            "total_cost_usd": 0.0, "usage": usage, "modelUsage": {}, "permission_denials": [],
            "num_turns": self.turns});
        for line in [&mut assistant, &mut result] {
            if let (Some(line), Some(extra)) = (line.as_object_mut(), extra.as_object()) {
                line.extend(extra.clone());
            }
        }
        result["user_message_uuids"] = json!([self.asked]);
        emit(&assistant);
        emit(&result);
    }

    /// Says where the message being answered is: `queued`, then `started`.
    fn message_is(&self, state: &str) {
        emit(
            &json!({"type": "command_lifecycle", "command_uuid": self.asked, "state": state,
            "uuid": uuid(), "session_id": self.id}),
        );
    }

    /// The end of a turn nobody asked for, with nothing said in it.
    fn end_own_turn(&self) {
        emit(
            &json!({"type": "result", "subtype": "success", "is_error": false, "num_turns": 0,
            "result": "", "stop_reason": null, "origin": {"kind": "task-notification"},
            "uuid": uuid(), "session_id": self.id}),
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--version") {
        println!("{VERSION} (Claude Code)");
        return;
    }
    if args.first().is_some_and(|first| first == "auth") {
        println!("{{\"loggedIn\":true}}");
        return;
    }
    log(&format!("start {args:?}"));
    let resumed = args.iter().any(|arg| arg.starts_with("--resume="));
    let id = args
        .iter()
        .find_map(|arg| {
            arg.strip_prefix("--resume=")
                .or_else(|| arg.strip_prefix("--session-id="))
        })
        .map_or_else(uuid, str::to_owned);
    let mut session = Session {
        id,
        resumed,
        asked: Value::Null,
        started: false,
        turns: 0,
    };
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        log(&format!("<- {line}"));
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        match message["type"].as_str() {
            Some("control_request") => {
                let id = message["request_id"].as_str().unwrap_or_default();
                if message["request"]["subtype"] == "initialize" {
                    Session::answer(id, &Session::init());
                } else {
                    Session::answer(id, &json!({}));
                }
            }
            Some("user") => {
                session.asked = message["uuid"].clone();
                turn(&mut session, &text_of(&message));
            }
            _ => {}
        }
    }
}

fn text_of(message: &Value) -> String {
    let content = &message["message"]["content"];
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    content
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn turn(session: &mut Session, prompt: &str) {
    session.turns += 1;
    session.message_is("queued");
    if !session.started {
        session.started = true;
        emit(&json!({"type": "system", "subtype": "init",
            "cwd": std::env::current_dir().unwrap_or_default().to_string_lossy(),
            "session_id": session.id, "tools": [], "mcp_servers": [], "model": MODEL,
            "permissionMode": "default", "claude_code_version": VERSION, "uuid": uuid(),
            "capabilities": ["msg_lifecycle_v1"]}));
        if session.resumed {
            session.end_own_turn();
        }
    }
    session.message_is("started");
    let cable = std::env::var("AI6_CABLE_MCP_URL")
        .ok()
        .zip(std::env::var("AI6_CABLE_MCP_TOKEN").ok());
    if let Some((url, token)) = cable
        && let Some(said) = decide(&url, &token, prompt)
    {
        session.say(&said);
    } else if let Some(file) = work_file(prompt) {
        session.say(&work(&file, prompt.contains("STANDIN HANG")));
    } else {
        session.say("nothing asked of the stand-in");
    }
}

/// The file a `STANDIN WRITE` line names, else the one a stopped run left unfinished: a resumed
/// run is told to go on, not what the task was.
fn work_file(prompt: &str) -> Option<String> {
    if let Some(rest) = prompt.split("STANDIN WRITE ").nth(1) {
        return rest.split_whitespace().next().map(str::to_owned);
    }
    std::fs::read_dir(state_dir())
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter_map(|name| name.strip_suffix(".pid").map(str::to_owned))
        .find(|file| !state_dir().join(format!("{file}.done")).exists())
}

fn work(file: &str, hang: bool) -> String {
    let pid = state_dir().join(format!("{file}.pid"));
    if hang && !pid.exists() {
        let _ = std::fs::write(&pid, std::process::id().to_string());
        // Stopped where it is, until a person's kill ends this program.
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }
    if std::fs::write(file, format!("written by the stand-in: {file}\n")).is_err() {
        return format!("could not write {file}");
    }
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args([
                "-c",
                "user.name=stand-in",
                "-c",
                "user.email=stand-in@example.invalid",
            ])
            .args(args)
            .status()
            .is_ok_and(|status| status.success())
    };
    let committed = git(&["add", "--all"]) && git(&["commit", "--quiet", "-m", file]);
    let _ = std::fs::write(state_dir().join(format!("{file}.done")), "");
    format!("wrote {file} and committed it: {committed}")
}

/// A charge's decision on each Mission its prompt names, through the Cable server's tools.
fn decide(url: &str, token: &str, prompt: &str) -> Option<String> {
    let mut client = Mcp::open(url, token)?;
    let tools = client.call_rpc("tools/list", &json!({}))?;
    if !tools.to_string().contains("verify_mission") {
        return None;
    }
    let pattern =
        regex::Regex::new("[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}").ok()?;
    let mut missions: Vec<String> = pattern
        .find_iter(prompt)
        .map(|found| found.as_str().to_owned())
        .collect();
    missions.sort();
    missions.dedup();
    let mut said = Vec::new();
    for mission in missions {
        let answer = client.call_rpc(
            "tools/call",
            &json!({"name": "verify_mission", "arguments": {
                "mission": mission, "decision": "done",
                "reason": "the stand-in read the work and it is there"}}),
        );
        said.push(format!(
            "{mission}: {}",
            answer.map_or_else(String::new, |a| a.to_string())
        ));
    }
    Some(format!("decided: {}", said.join("; ")))
}

/// Just enough of an MCP client over Streamable HTTP to list and call tools.
struct Mcp {
    url: String,
    token: String,
    session: Option<String>,
    next: u64,
}

impl Mcp {
    fn open(url: &str, token: &str) -> Option<Self> {
        let mut client = Self {
            url: url.to_owned(),
            token: token.to_owned(),
            session: None,
            next: 0,
        };
        client.call_rpc(
            "initialize",
            &json!({"protocolVersion": "2025-03-26", "capabilities": {},
                "clientInfo": {"name": "standin", "version": "1"}}),
        )?;
        client.post(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        Some(client)
    }

    fn post(&mut self, body: &Value) -> Option<String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .into();
        let mut request = agent
            .post(&self.url)
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json");
        if let Some(session) = &self.session {
            request = request.header("Mcp-Session-Id", session);
        }
        let mut response = match request.send(body.to_string()) {
            Ok(response) => response,
            Err(error) => {
                log(&format!("mcp {body} not sent: {error}"));
                return None;
            }
        };
        log(&format!("mcp {body} answered {}", response.status()));
        if let Some(session) = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
        {
            self.session = Some(session.to_owned());
        }
        let text = response.body_mut().read_to_string().ok()?;
        Some(text)
    }

    /// The `result` of a request, from a JSON answer or the `data:` line of an event stream.
    fn call_rpc(&mut self, method: &str, params: &Value) -> Option<Value> {
        self.next += 1;
        let text = self.post(&json!({"jsonrpc": "2.0", "id": self.next, "method": method,
            "params": params}))?;
        let data = text
            .lines()
            .filter_map(|line| line.strip_prefix("data:").map(str::trim))
            .find(|data| !data.is_empty())
            .unwrap_or(text.trim());
        serde_json::from_str::<Value>(data)
            .ok()
            .map(|reply| reply["result"].clone())
    }
}
