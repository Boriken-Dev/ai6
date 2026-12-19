//! `ai6ctl stations host`: read and repair a Station's host through Universal Exports.
//!
//! Each verb hits `/v1/user/stations/ID/host/*`, which mails the request to the active
//! Headquarters Station: the gateway and this command never reach the target. Needs `station.host`
//! on `station:ID`; deciding a request needs `approval.decide` and `station.host` there, and not being who asked.

use ai6::directorates::registry::repair_requests::RepairRequest;
use ai6::wire::station_host::{Ask, HostReply, Outcome};
use clap::Subcommand;
use reqwest::{Client, Method, Url};
use serde::Serialize;

use crate::access::{exchange_typed_or, url};
use crate::{plain, plain_text};

#[derive(Debug, Subcommand)]
pub(crate) enum HostCommand {
    /// The Station's status, read on its own host.
    Status,
    /// The end of the Station's log, read on its own host.
    Logs {
        /// How many lines.
        #[arg(long)]
        lines: Option<u32>,
    },
    /// Repair the Station: restart, config-check, rollback or install. The repair profile in force
    /// says whether it runs, waits for a person's decision, or is refused.
    Repair {
        /// restart, config-check, rollback or install.
        verb: String,
        /// The release to return to (rollback) or to install (install).
        #[arg(long)]
        release: Option<String>,
        /// install: the manifest's path on the host.
        #[arg(long)]
        manifest: Option<String>,
        /// install: the manifest's SHA-256, 64 hex digits: what a decision approves.
        #[arg(long)]
        manifest_sha256: Option<String>,
        /// Why; asked with a verb that waits for a person's decision.
        #[arg(long)]
        reason: Option<String>,
        /// The request a person approved for exactly these arguments.
        #[arg(long)]
        request: Option<String>,
    },
    /// The requests for a person's decision on the Station's host.
    Requests,
    /// Approve or refuse a request (needs approval.decide and station.host on the Station; not
    /// your own request). One of `--approve` and `--deny` is required.
    Decide {
        /// The request's ID.
        request: String,
        /// Approve it.
        #[arg(long, conflicts_with = "deny", required_unless_present = "deny")]
        approve: bool,
        /// Refuse it.
        #[arg(long)]
        deny: bool,
        /// What you say with the decision.
        #[arg(long)]
        note: Option<String>,
    },
}

#[derive(Serialize)]
struct RepairBody {
    ask: Ask,
    reason: String,
    request: Option<String>,
}

#[derive(Serialize)]
struct LogsBody {
    lines: Option<u32>,
}

#[derive(Serialize)]
struct DecideBody {
    approve: bool,
    note: Option<String>,
}

#[derive(serde::Deserialize)]
struct Requests {
    requests: Vec<RepairRequest>,
}

/// What a repair verb asks, from the command line.
fn ask_of(
    verb: &str,
    (release, manifest, manifest_sha256): (Option<String>, Option<String>, Option<String>),
) -> Result<Ask, String> {
    let need = |value: Option<String>, flag: &str| {
        value
            .filter(|text| !text.is_empty())
            .ok_or_else(|| format!("{verb} needs {flag}"))
    };
    Ok(match verb {
        "restart" => Ask::Restart,
        "config-check" => Ask::ConfigCheck,
        "rollback" => Ask::Rollback {
            release: release.filter(|text| !text.is_empty()),
        },
        "install" => Ask::Install {
            release: need(release, "--release")?,
            manifest: need(manifest, "--manifest")?,
            manifest_sha256: need(manifest_sha256, "--manifest-sha256")?,
        },
        other => {
            return Err(format!(
                "{other:?} is not a repair verb: restart, config-check, rollback or install"
            ));
        }
    })
}

fn host_url(server: &Url, station: &str, tail: &[&str]) -> Result<Url, String> {
    let mut segments = vec!["stations", station, "host"];
    segments.extend_from_slice(tail);
    url(server, &segments)
}

/// Prints what came of an ask; an act that ran and failed is the command's failure.
fn show(outcome: &Outcome) -> Result<(), String> {
    match outcome {
        Outcome::Ran(reply) => show_reply(reply),
        Outcome::Waiting { request, rule } => {
            println!(
                "Request {} waits for a person's decision ({}).\n\
                 A person with approval.decide on the Station runs: ai6ctl stations host {} decide {}\n\
                 Then ask again with --request {}.",
                plain(&request.id),
                plain(rule),
                plain(&request.station),
                plain(&request.id),
                plain(&request.id),
            );
            Ok(())
        }
        Outcome::Refused { reason } => Err(format!("refused: {}", plain(reason))),
        _ => Err("Headquarters answered with a result this command does not know".to_owned()),
    }
}

fn show_reply(reply: &HostReply) -> Result<(), String> {
    print!("{}", plain_text(&reply.stdout));
    if !reply.stdout.ends_with('\n') && !reply.stdout.is_empty() {
        println!();
    }
    if !reply.stderr.is_empty() {
        eprint!("{}", plain_text(&reply.stderr));
    }
    if reply.truncated {
        eprintln!("(the output was cut)");
    }
    if reply.ok {
        Ok(())
    } else if reply.timed_out {
        Err(format!("{} ran out of time on the host", reply.verb))
    } else {
        Err(format!(
            "{} ended with exit code {}",
            reply.verb,
            reply
                .code
                .map_or_else(|| "none".to_owned(), |code| code.to_string())
        ))
    }
}

/// `ai6ctl stations host STATION VERB`.
pub(crate) async fn run_host(
    client: &Client,
    server: &Url,
    token: &str,
    station: &str,
    command: HostCommand,
) -> Result<(), String> {
    let invalid = "Universal Exports sent an invalid reply";
    match command {
        HostCommand::Status => {
            let target = host_url(server, station, &["status"])?;
            let outcome: Outcome = exchange_typed_or(
                client,
                token,
                (Method::POST, target, None),
                None::<&()>,
                invalid,
            )
            .await?;
            show(&outcome)
        }
        HostCommand::Logs { lines } => {
            let target = host_url(server, station, &["logs"])?;
            let body = LogsBody { lines };
            let outcome: Outcome = exchange_typed_or(
                client,
                token,
                (Method::POST, target, None),
                Some(&body),
                invalid,
            )
            .await?;
            show(&outcome)
        }
        HostCommand::Repair {
            verb,
            release,
            manifest,
            manifest_sha256,
            reason,
            request,
        } => {
            let ask = ask_of(&verb, (release, manifest, manifest_sha256))?;
            let target = host_url(server, station, &["repair"])?;
            let body = RepairBody {
                ask,
                reason: reason.unwrap_or_default(),
                request,
            };
            let outcome: Outcome = exchange_typed_or(
                client,
                token,
                (Method::POST, target, None),
                Some(&body),
                invalid,
            )
            .await?;
            show(&outcome)
        }
        HostCommand::Requests => {
            let target = host_url(server, station, &["requests"])?;
            let held: Requests = exchange_typed_or(
                client,
                token,
                (Method::GET, target, None),
                None::<&()>,
                invalid,
            )
            .await?;
            if held.requests.is_empty() {
                println!(
                    "No request for a decision on the host of Station {}.",
                    plain(station)
                );
            }
            for request in &held.requests {
                println!(
                    "{}\t{}\t{}\tasked by {}\t{}",
                    plain(&request.id),
                    request.state,
                    plain(&request.verb),
                    plain(&request.asked_by),
                    plain(&request.reason),
                );
            }
            Ok(())
        }
        HostCommand::Decide {
            request,
            approve: _,
            deny,
            note,
        } => {
            let target = host_url(server, station, &["requests", &request, "decide"])?;
            let body = DecideBody {
                approve: !deny,
                note,
            };
            let decided: RepairRequest = exchange_typed_or(
                client,
                token,
                (Method::POST, target, None),
                Some(&body),
                invalid,
            )
            .await?;
            println!(
                "Request {} is {}. M is woken to ask again.",
                plain(&decided.id),
                decided.state
            );
            Ok(())
        }
    }
}
