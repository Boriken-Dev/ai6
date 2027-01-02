//! A Mission Run's loadout on Codex. The app server applies MCP server overrides and tool
//! filters. Its command approvals do not preserve the loadout's filesystem and network policy.

use std::collections::BTreeMap;

use ai6::directorates::section_00::loadout::{LoadoutSupport, RunLoadout};
use ai6::guatiao::Status;
use ai6::guatiao::library::ProviderError;

use crate::{internal, is_remote_hands, refuse};

const APPROVED_COMMANDS: &str =
    "Codex can retry a command approved by green ink without its sandbox";

/// What this handler applies from a Mission Run's loadout.
pub(crate) fn support() -> LoadoutSupport {
    LoadoutSupport {
        mcp: None,
        mcp_attach: None,
        mcp_deny: None,
        sandbox_write: Some(APPROVED_COMMANDS.to_owned()),
        sandbox_no_network: Some(APPROVED_COMMANDS.to_owned()),
        sandbox_hosts: Some(format!(
            "{APPROVED_COMMANDS}; the handler has no host list control"
        )),
    }
}

fn valid_server_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// A TOML basic string (a JSON string is one).
fn text(value: &str) -> Result<String, ProviderError> {
    serde_json::to_string(value).map_err(internal)
}

/// Applies `loadout` to a thread started in `cwd` with `environment`. `restricted` is an
/// answer-only, assistant or `desk` thread, which takes no loadout.
///
/// # Errors
///
/// A part this handler cannot apply that the loadout does not accept as unenforced.
pub(crate) fn apply(
    loadout: &RunLoadout,
    environment: &BTreeMap<String, String>,
    cwd: &str,
    restricted: bool,
    start_wait: std::time::Duration,
) -> Result<Vec<String>, ProviderError> {
    if loadout.is_empty() {
        return Ok(Vec::new());
    }
    if restricted {
        return Err(refuse(
            Status::GUATIAO_ERR_UNSUPPORTED,
            "a thread that reads and answers, or works at desk, takes no loadout: its MCP servers \
             and sandbox profile are applied at field clearance",
        ));
    }
    let unenforced = loadout
        .check(&support(), is_remote_hands(environment))
        .map_err(|reason| refuse(Status::GUATIAO_ERR_UNSUPPORTED, reason))?;
    for line in unenforced {
        eprintln!("ai6: warning: Codex loadout: {line}");
    }
    let mut overrides = Vec::new();
    for server in &loadout.mcp_servers {
        if !valid_server_name(&server.name) {
            return Err(refuse(
                Status::GUATIAO_ERR_BAD_VALUE,
                format!(
                    "MCP server {:?} cannot be handed to Codex: a name is up to 64 letters, \
                     digits, '_' and '-'",
                    server.name
                ),
            ));
        }
        let command = server.command_in(cwd);
        let args = command[1..]
            .iter()
            .map(|arg| text(arg))
            .collect::<Result<Vec<_>, _>>()?;
        let key = format!("mcp_servers.{}", server.name);
        // Codex asks about each MCP call otherwise, which fails it under approval `never`.
        // A granted server that is not `optional` is `required`: Codex then ends the thread's
        // start when it does not come up, rather than going on without its tools.
        let mut settings = vec![
            ("command", text(&command[0])?),
            ("args", format!("[{}]", args.join(","))),
            ("default_tools_approval_mode", "\"approve\"".to_owned()),
            (
                "startup_timeout_sec",
                format!("{:.3}", start_wait.as_secs_f64()),
            ),
        ];
        if !server.optional {
            settings.push(("required", "true".to_owned()));
        }
        for (name, value) in settings {
            overrides.extend(["-c".to_owned(), format!("{key}.{name}={value}")]);
        }
        if !server.deny.is_empty() {
            let denied = server
                .deny
                .iter()
                .map(|tool| text(tool))
                .collect::<Result<Vec<_>, _>>()?;
            overrides.extend([
                "-c".to_owned(),
                format!("{key}.disabled_tools=[{}]", denied.join(",")),
            ]);
        }
    }
    Ok(overrides)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ai6::directorates::section_00::loadout::{
        ACCEPT_SANDBOX_NETWORK, ACCEPT_SANDBOX_WRITE, LoadoutMcp, LoadoutSandbox,
    };

    /// The start wait the loadouts here are applied with.
    const WAIT: std::time::Duration = std::time::Duration::from_millis(1_500);

    fn files(deny: &[&str]) -> LoadoutMcp {
        LoadoutMcp {
            name: "files".to_owned(),
            command: vec!["mcp-files".to_owned(), "$WORKTREE/docs".to_owned()],
            deny: deny.iter().map(|tool| (*tool).to_owned()).collect(),
            optional: false,
        }
    }

    fn go(loadout: &RunLoadout) -> Result<Vec<String>, ProviderError> {
        apply(loadout, &BTreeMap::new(), "/work", false, WAIT)
    }

    #[test]
    fn mission_sandbox_limits_require_a_control_that_holds_after_command_approval() {
        let declared = super::support();
        assert!(declared.sandbox_write.unwrap().contains("green ink"));
        assert!(declared.sandbox_no_network.unwrap().contains("green ink"));
        assert!(declared.sandbox_hosts.unwrap().contains("host list"));

        for network in [Vec::new(), vec!["example.org".to_owned()]] {
            let mut loadout = RunLoadout {
                mcp_servers: vec![files(&["withheld"])],
                sandbox: Some(LoadoutSandbox {
                    name: "tight".to_owned(),
                    read_write: vec!["$WORKTREE".to_owned()],
                    read_only: Vec::new(),
                    network,
                }),
                ..RunLoadout::default()
            };
            assert!(
                go(&loadout)
                    .unwrap_err()
                    .to_string()
                    .contains("write limit")
            );
            loadout.accepted.push(ACCEPT_SANDBOX_WRITE.to_owned());
            assert!(
                go(&loadout)
                    .unwrap_err()
                    .to_string()
                    .contains("network limit")
            );
            loadout.accepted.push(ACCEPT_SANDBOX_NETWORK.to_owned());

            let args = go(&loadout).unwrap();
            assert!(args.iter().any(|arg| arg.contains("disabled_tools")));
            assert!(args.iter().all(|arg| !arg.contains("permissions")));
        }
    }

    #[test]
    fn a_server_is_started_with_its_tools_approved_and_its_denied_tools_disabled() {
        let loadout = RunLoadout {
            mcp_servers: vec![files(&["delete", "rm"])],
            ..RunLoadout::default()
        };
        let applied = go(&loadout).unwrap();
        assert_eq!(
            applied,
            [
                "-c",
                "mcp_servers.files.command=\"mcp-files\"",
                "-c",
                "mcp_servers.files.args=[\"/work/docs\"]",
                "-c",
                "mcp_servers.files.default_tools_approval_mode=\"approve\"",
                "-c",
                "mcp_servers.files.startup_timeout_sec=1.500",
                "-c",
                "mcp_servers.files.required=true",
                "-c",
                "mcp_servers.files.disabled_tools=[\"delete\",\"rm\"]",
            ]
        );
    }

    #[test]
    fn a_restricted_thread_takes_no_loadout() {
        let loadout = RunLoadout {
            mcp_servers: vec![files(&[])],
            ..RunLoadout::default()
        };
        assert!(apply(&loadout, &BTreeMap::new(), "/work", true, WAIT).is_err());
    }

    #[test]
    fn a_thread_whose_environment_serves_a_theaters_tools_is_taken_for_remote_hands() {
        let loadout = RunLoadout {
            mcp_servers: vec![files(&[])],
            ..RunLoadout::default()
        };
        let theater = BTreeMap::from([
            (
                "AI6_THEATER_MCP_URL".to_owned(),
                "http://theater.invalid/mcp".to_owned(),
            ),
            ("AI6_THEATER_MCP_TOKEN".to_owned(), "token".to_owned()),
        ]);
        assert!(
            apply(&loadout, &theater, "/work", false, WAIT).is_err(),
            "a Theater's thread must refuse a server the Station would start"
        );
        assert!(apply(&loadout, &BTreeMap::new(), "/work", false, WAIT).is_ok());
    }
}
