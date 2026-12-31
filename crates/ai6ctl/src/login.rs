//! `ai6ctl login` and `ai6ctl factors`: signing in to the gateway with a password and, when the
//! sign-in policy asks, a one-time code; and a person's second factor. The token, the
//! provisioning link and the recovery codes are shown once, on standard output only; prompts and
//! the methods the gateway offers go to standard error.

use std::io::{BufRead as _, Write as _};
use std::path::PathBuf;

use ai6::wire::login::{
    FactorBegun, FactorCode, FactorState, IssuedAccessToken, LoginRequest, SignInStep,
};
use clap::{Args, Subcommand};
use reqwest::{Client, Method, StatusCode, Url};
use serde::Deserialize;

use crate::access::{exchange_typed, exchange_unit, url};
use crate::plain;

/// The environment variable that holds the password, instead of a prompt.
pub(crate) const PASSWORD_ENV: &str = "UNEX_PASSWORD";
/// The environment variable that holds the first one-time code, instead of a prompt.
pub(crate) const CODE_ENV: &str = "UNEX_CODE";

#[derive(Debug, Args)]
pub(crate) struct LoginArgs {
    /// The account name to sign in as.
    #[arg(long, required_unless_present = "first_start")]
    name: Option<String>,
    /// On the host that runs a first-start gateway (one listening on loopback with no
    /// `[unex] station_token` of its own): sign in as the account that runs it, with the
    /// owner-only `station-token` file only that account (or root) can read, and no password.
    #[arg(long, conflicts_with_all = ["name", "password_file", "recovery"])]
    first_start: bool,
    /// Read the password from this file's first line. Without it the password is
    /// `UNEX_PASSWORD`, else the first line of standard input.
    #[arg(long, value_name = "FILE")]
    password_file: Option<PathBuf>,
    /// Present a recovery code, not a one-time code, at the next step.
    #[arg(long)]
    recovery: bool,
    /// Write the token to this new file (readable by you alone) instead of printing it.
    #[arg(long, value_name = "FILE")]
    output: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum FactorsCommand {
    /// Whether you have a second factor, and whether the sign-in policy lets you set one up.
    Status,
    /// Begin setting up a one-time code app, or replace the one you have: prints the
    /// provisioning link and the recovery codes, once.
    Enrol,
    /// Confirm the app with the code it shows now; until then the old factor, if any, stands.
    /// Without CODE it is asked for on standard input, which keeps it out of the shell history
    /// and the process list.
    Confirm {
        /// The code from the app.
        code: Option<String>,
    },
    /// Remove a person's second factor so that they enrol again (needs account.manage).
    Reset {
        /// The person's ID, not their account name.
        person: String,
    },
}

/// The line `prompt` asks for, after showing it, from standard input.
fn read_line(prompt: &str) -> Result<String, String> {
    eprint!("{prompt}");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|_| "could not read standard input".to_owned())?;
    let line = line.trim_end_matches(['\r', '\n']).to_owned();
    if line.is_empty() {
        return Err("nothing was entered".to_owned());
    }
    Ok(line)
}

/// A gateway's answer to a step: its status, its body and the seconds it says to wait.
pub(crate) type Reply = (StatusCode, Vec<u8>, Option<u64>);

async fn post(client: &Client, server: &Url, body: &LoginRequest) -> Result<Reply, String> {
    let mut url = server.clone();
    url.set_path("/v1/auth/login");
    let response = client
        .post(url)
        .json(body)
        .send()
        .await
        .map_err(|error| crate::contact_failure(&error))?;
    Ok(read(response).await)
}

pub(crate) async fn read(response: reqwest::Response) -> Reply {
    let status = response.status();
    let wait = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok()?.parse().ok());
    let body = response
        .bytes()
        .await
        .map(|bytes| bytes.to_vec())
        .unwrap_or_default();
    (status, body, wait)
}

fn refused(status: StatusCode, body: &[u8], wait: Option<u64>) -> String {
    #[derive(Deserialize)]
    struct Refusal {
        error: Option<String>,
    }
    let reason = serde_json::from_slice::<Refusal>(body)
        .ok()
        .and_then(|refusal| refusal.error)
        .map_or_else(String::new, |reason| format!(": {}", plain(&reason)));
    // How long a person held off waits; the gateway says it only then.
    let wait = wait.map_or_else(String::new, |seconds| format!(" (in {seconds} seconds)"));
    format!("Universal Exports returned HTTP {status}{reason}{wait}")
}

/// The person a first-start gateway made chief: the owner of the Station token file it keeps, the
/// account that runs it (the id the gateway's directory knows it by, not `person:` and the id).
#[cfg(unix)]
fn first_start_person(file: &std::path::Path) -> Result<String, String> {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(file)
        .map(|meta| meta.uid().to_string())
        .map_err(|error| format!("cannot read {}: {}", file.display(), error.kind()))
}

#[cfg(not(unix))]
fn first_start_person(_file: &std::path::Path) -> Result<String, String> {
    Err(
        "--first-start names the account by the owner of the Station token file, which this \
         system does not tell; sign in with the account's password"
            .to_owned(),
    )
}

/// The body of `POST /v1/station/access-tokens`; no lifetime asks for the gateway's own.
#[derive(serde::Serialize)]
struct Ask<'a> {
    person_id: &'a str,
}

/// Where the Station token `--first-start` presents came from, and how to name another install's.
fn token_source(file: &std::path::Path) -> String {
    format!(
        "the Station token was read from {}; for another install's gateway, name its ai6.cfg with \
         AI6_CONFIG (or --config)",
        file.display()
    )
}

/// What a refusal of the first-start sign-in says: a gateway that is not a first start (it listens
/// beyond loopback, or names a Station token or its keys) answers 403, and the way in then is the
/// account's password. It answers 403 only to a token it accepts. A 401 that says more than that a
/// sign-in is required is the gateway naming the way in, and is passed on; any other refusal says
/// which file's token was sent.
fn first_start_refusal(status: StatusCode, body: &[u8], token_file: &std::path::Path) -> String {
    if status == StatusCode::FORBIDDEN {
        return "this gateway is not a first start (it listens beyond loopback, or its \
                configuration names its Station token or keys), so it gives no sign-in without \
                a password: use `ai6ctl login --name NAME`"
            .to_owned();
    }
    let said = String::from_utf8_lossy(body);
    let said = said.trim();
    if status == StatusCode::UNAUTHORIZED
        && !said.is_empty()
        && !said.starts_with('{')
        && said != "authentication is required"
    {
        return format!("Universal Exports returned HTTP {status}: {}", plain(said));
    }
    format!(
        "{}; {}",
        refused(status, body, None),
        token_source(token_file)
    )
}

/// `login --first-start`: the token of the account that runs the gateway on this host, asked of
/// the gateway with the Station token in its state directory, which only that account can read.
/// Whoever can read the file can ask the same of the gateway by hand, so this gives no one more.
async fn first_start(
    client: &Client,
    server: &Url,
    config: Option<&std::path::Path>,
) -> Result<IssuedAccessToken, String> {
    let located = ai6::bootstrap::Bootstrap::find(config).map_err(|error| error.to_string())?;
    let state_dir = located
        .unex_state_dir()
        .map_err(|error| error.to_string())?;
    let token = ai6::bootstrap::local_token::read_station_token(&state_dir)?.ok_or_else(|| {
        format!(
            "no gateway on this host made a Station token in {}: sign in with the account's \
             password (`ai6ctl login --name`)",
            state_dir.display()
        )
    })?;
    let token_file = ai6::bootstrap::local_token::station_token_path(&state_dir);
    let person = first_start_person(&token_file)?;
    let mut url = server.clone();
    url.set_path("/v1/station/first-start-access-tokens");
    let response = client
        .post(url)
        .bearer_auth(token.as_str())
        .json(&Ask { person_id: &person })
        .send()
        .await
        .map_err(|error| crate::contact_failure(&error))?;
    let status = response.status();
    let body = response
        .bytes()
        .await
        .map(|bytes| bytes.to_vec())
        .unwrap_or_default();
    if status != StatusCode::CREATED {
        return Err(first_start_refusal(status, &body, &token_file));
    }
    serde_json::from_slice(&body).map_err(|_| "the gateway issued no token".to_owned())
}

pub(crate) async fn login(
    client: &Client,
    server: &Url,
    config: Option<&std::path::Path>,
    args: LoginArgs,
) -> Result<(), String> {
    if args.first_start {
        let issued = first_start(client, server, config).await?;
        return show_token(&issued, args.output);
    }
    let secret = match (&args.password_file, std::env::var(PASSWORD_ENV)) {
        (Some(path), _) => std::fs::read_to_string(path)
            .map_err(|error| format!("cannot read {}: {}", path.display(), error.kind()))?
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned(),
        (None, Ok(secret)) if !secret.is_empty() => secret,
        _ => read_line("Password: ")?,
    };
    let reply = post(
        client,
        server,
        &LoginRequest {
            name: args.name.unwrap_or_default(),
            secret,
            ..LoginRequest::default()
        },
    )
    .await?;
    let issued = next_steps(client, server, reply, args.recovery).await?;
    show_token(&issued, args.output)
}

/// Goes on from the answer to a sign-in's first step, asking for a code (a recovery code with
/// `recovery`) as often as the gateway does, to the token.
pub(crate) async fn next_steps(
    client: &Client,
    server: &Url,
    (mut status, mut body, mut wait): Reply,
    recovery: bool,
) -> Result<IssuedAccessToken, String> {
    let mut first_code = std::env::var(CODE_ENV).ok().filter(|code| !code.is_empty());
    while status == StatusCode::ACCEPTED {
        let step: SignInStep = serde_json::from_slice(&body)
            .map_err(|_| "the gateway asked for another step without a pending sign-in")?;
        let offered = step
            .methods
            .iter()
            .map(|method| plain(method))
            .collect::<Vec<_>>()
            .join(",");
        let method = if recovery { "recovery_code" } else { "totp" };
        if !offered.split(',').any(|offer| offer == method) {
            return Err(format!(
                "the gateway offers {offered} as the next step, not {method}"
            ));
        }
        let code = match first_code.take() {
            Some(code) => code,
            None => read_line(if recovery {
                "Recovery code: "
            } else {
                "Code: "
            })?,
        };
        (status, body, wait) = post(
            client,
            server,
            &LoginRequest {
                pending: Some(step.pending),
                method: Some(method.to_owned()),
                secret: code,
                ..LoginRequest::default()
            },
        )
        .await?;
    }
    if status != StatusCode::CREATED {
        return Err(refused(status, &body, wait));
    }
    serde_json::from_slice(&body).map_err(|_| "the gateway issued no token".to_owned())
}

/// The token, on standard output or in a new file only the person can read.
fn show_token(issued: &IssuedAccessToken, output: Option<PathBuf>) -> Result<(), String> {
    let token = issued.token.as_str();
    match output {
        Some(path) => {
            ai6::private_file::create_new(&path, format!("{token}\n").as_bytes())
                .map_err(|error| format!("cannot create {}: {}", path.display(), error.kind()))?;
            eprintln!("signed in; token written to {}", path.display());
        }
        None => println!("{token}"),
    }
    Ok(())
}

pub(crate) async fn run(
    client: &Client,
    server: &Url,
    token: &str,
    command: FactorsCommand,
) -> Result<(), String> {
    match command {
        FactorsCommand::Status => {
            let view: FactorState = exchange_typed(
                client,
                token,
                Method::GET,
                url(server, &["factors"])?,
                None,
                None::<&()>,
            )
            .await?;
            println!("configured\t{}", view.configured);
            println!("enrolled\t{}", view.enrolled);
            println!("enrolling\t{}", view.enrolling);
            println!("may enrol\t{}", view.may_enrol);
        }
        FactorsCommand::Enrol => {
            let begun: FactorBegun = exchange_typed(
                client,
                token,
                Method::POST,
                url(server, &["factors", "totp"])?,
                None,
                None::<&()>,
            )
            .await?;
            println!("{}", plain(&begun.uri));
            for code in &begun.recovery_codes {
                println!("recovery\t{}", plain(code));
            }
            eprintln!("shown once; then run `ai6ctl factors confirm` and enter the app's code");
        }
        FactorsCommand::Confirm { code } => {
            let code = match code {
                Some(code) => code,
                None => read_line("Code: ")?,
            };
            exchange_unit(
                client,
                token,
                Method::POST,
                url(server, &["factors", "totp", "confirm"])?,
                Some(&FactorCode {
                    code,
                    pending: None,
                }),
            )
            .await?;
            println!("second factor enrolled");
        }
        FactorsCommand::Reset { person } => {
            exchange_unit(
                client,
                token,
                Method::DELETE,
                url(server, &["access", "factors", &person])?,
                None::<&()>,
            )
            .await?;
            println!("{}: second factor removed", plain(&person));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gateway_that_is_not_a_first_start_says_to_use_the_password() {
        let said = first_start_refusal(
            StatusCode::FORBIDDEN,
            br#"{"error":"request is not authorized"}"#,
            std::path::Path::new("station-token"),
        );
        assert!(said.contains("not a first start"), "{said}");
        assert!(said.contains("ai6ctl login --name"), "{said}");
    }

    #[test]
    fn a_refused_first_start_token_names_its_file_and_how_to_name_another() {
        let said = first_start_refusal(
            StatusCode::UNAUTHORIZED,
            br#"{"error":"authentication is required"}"#,
            std::path::Path::new("state/station-token"),
        );
        assert_eq!(
            said,
            "Universal Exports returned HTTP 401 Unauthorized: authentication is required; the \
             Station token was read from state/station-token; for another install's gateway, name \
             its ai6.cfg with AI6_CONFIG (or --config)"
        );
    }

    #[test]
    fn a_first_start_the_gateway_answers_with_the_way_in_says_it() {
        let said = first_start_refusal(
            StatusCode::UNAUTHORIZED,
            b"this gateway takes no shared Station token: run `ai6ctl login --name NAME`",
            std::path::Path::new("station-token"),
        );
        assert_eq!(
            said,
            "Universal Exports returned HTTP 401 Unauthorized: this gateway takes no shared \
             Station token: run `ai6ctl login --name NAME`"
        );
    }

    #[test]
    fn a_person_held_off_is_told_how_long() {
        let body =
            br#"{"error":"too many login attempts; try again later","reason":"too_many_attempts"}"#;
        let said = refused(StatusCode::TOO_MANY_REQUESTS, body, Some(900));
        assert!(
            said.ends_with("too many login attempts; try again later (in 900 seconds)"),
            "{said}"
        );
        let said = refused(StatusCode::UNAUTHORIZED, b"", None);
        assert!(said.ends_with("401 Unauthorized"), "{said}");
    }
}
