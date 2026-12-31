//! `ai6ctl pools login` against this gateway and its scripted Station, and the verbs for a pool and
//! its accounts. The `ai6ctl` program is started as built.
//!
//! The scripted Station seals and records nothing: a case reads what it was asked to make, and what
//! the person was told of it.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::process::{Command, Output, Stdio};

use ai6::directorates::q::pool_draft::account_names;
use serde_json::json;

use super::*;

/// A form that asks for a code no one else may see.
fn code_form() -> Value {
    guatiao_serde::from_serde(json!({
        "type": "object",
        "required": ["code"],
        "properties": {
            "code": {"type": "string", "title": "Code", "writeOnly": true, "x-sensitive": true},
        },
    }))
    .unwrap()
}

/// A gateway with `worker` linked, which asks for a code.
async fn ready() -> (Site, Station) {
    let site = site(|_| {}).await;
    let station = station_asking(&site.served.base, "worker", code_form()).await;
    site.linked(&site.served.base).await;
    (site, station)
}

fn ai6ctl(site: &Site, args: &[&str]) -> Command {
    let mut command = Command::new(crate::test_programs::program("ai6ctl"));
    command
        // A loaded machine can take longer than the five seconds a person would wait.
        .args(["--timeout", "120", "--client-cert", "none"])
        .args(["--server", &site.served.base])
        .args(args)
        .env("UNEX_ACCESS_TOKEN", &site.served.viewer)
        .env_remove("UNEX_AUTH");
    command
}

/// Runs `args` with `typed` as all of standard input, which is never a terminal; a command that
/// waits for more than it was given fails the case.
async fn run(site: &Site, args: &[&str], typed: Option<&str>) -> Output {
    let mut command = ai6ctl(site, args);
    command
        .stdin(if typed.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    if let Some(typed) = typed {
        let mut input = child.stdin.take().unwrap();
        input.write_all(typed.as_bytes()).unwrap();
    }
    let ended = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap());
    tokio::time::timeout(WAIT, ended)
        .await
        .expect("ai6ctl ends")
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn ai6ctl_shows_the_page_and_the_code_and_says_which_account_was_made() {
    let (site, station) = ready().await;
    let output = run(
        &site,
        &[
            "pools",
            "login",
            "codex",
            "--secret-stdin",
            "--account",
            "work",
            "--station",
            "worker",
            "--operation",
            "G",
        ],
        Some(&format!("{TYPED}\n")),
    )
    .await;
    let (said, complained) = (text(&output.stdout), text(&output.stderr));
    assert!(output.status.success(), "{said}{complained}");
    assert!(said.lines().any(|line| line == PAGE), "{said}");
    assert!(
        said.contains(&format!("code to type there: {CODE}")),
        "{said}"
    );
    assert_eq!(
        said.lines().last(),
        Some("added: account work of pool codex, on Station worker"),
        "{said}"
    );
    assert!(!said.contains(TYPED) && !complained.contains(TYPED));

    let order = next(&station.orders, "to sign in");
    assert_eq!(
        (order.service.as_str(), order.method.as_str()),
        ("codex", "device")
    );
    assert_eq!(
        (order.pool.as_str(), order.account.as_str()),
        ("codex", "work")
    );
    assert_eq!(order.stations, ["worker"]);
    assert_eq!(order.operations, ["G"]);
    assert_eq!(next(&station.words, "the code"), answer());
    station.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ai6ctl_writes_a_program_a_line_per_step_and_no_secret() {
    let (site, station) = ready().await;
    let output = run(
        &site,
        &["pools", "login", "codex", "--json", "--secret-stdin"],
        Some(&format!("{TYPED}\n")),
    )
    .await;
    let (said, complained) = (text(&output.stdout), text(&output.stderr));
    assert!(output.status.success(), "{said}{complained}");
    assert!(!said.contains(TYPED) && !complained.contains(TYPED));
    let steps: Vec<serde_json::Value> = said
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let step = |name: &str| {
        steps
            .iter()
            .find(|step| step["step"] == name)
            .unwrap_or_else(|| panic!("no {name} in {said}"))
    };
    assert_eq!(step("started")["station"], "worker");
    assert_eq!(step("page")["url"], PAGE);
    assert_eq!(step("page")["code"], CODE);
    assert_eq!(step("ask")["fields"][0]["name"], "code");
    assert_eq!(step("ask")["fields"][0]["secret"], true);
    assert_eq!(step("done")["pool"], "codex");
    assert_eq!(step("done")["every_station"], true);
    station.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ai6ctl_without_a_terminal_names_what_it_would_ask_and_leaves_nothing() {
    let (site, station) = ready().await;
    let output = run(&site, &["pools", "login", "codex"], None).await;
    let (said, complained) = (text(&output.stdout), text(&output.stderr));
    assert!(!output.status.success(), "{said}{complained}");
    assert!(complained.contains("Code (--secret-stdin)"), "{complained}");
    assert!(
        said.contains("cancelled at Station worker; nothing was kept"),
        "{said}"
    );
    assert_eq!(next(&station.words, "to cancel"), SignInWord::Cancel);
    let offers = site
        .offers(&site.served.base, &site.served.viewer)
        .await
        .unwrap();
    assert!(offers.under_way.is_empty(), "{:?}", offers.under_way);
    assert!(offers.pools.is_empty(), "{:?}", offers.pools);
    station.stop().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn ctrl_c_ends_a_sign_in_of_ai6ctl_at_its_station() {
    use std::io::{BufRead as _, BufReader, Read as _};

    let (site, station) = ready().await;
    let mut command = ai6ctl(&site, &["pools", "login", "codex", "--secret-stdin"]);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    // Held open, and the code is never given.
    let typing = child.stdin.take();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let ended = tokio::task::spawn_blocking(move || {
        let mut said = String::new();
        while !said.contains("Paste the code") {
            assert!(out.read_line(&mut said).unwrap() > 0, "{said}");
        }
        let interrupted = Command::new("kill")
            .args(["-INT", &child.id().to_string()])
            .status()
            .unwrap();
        assert!(interrupted.success());
        out.read_to_string(&mut said).unwrap();
        (child.wait().unwrap(), said)
    });
    let (status, said) = tokio::time::timeout(WAIT, ended)
        .await
        .expect("ai6ctl ends")
        .unwrap();
    drop(typing);
    assert_eq!(status.code(), Some(130), "{said}");
    assert!(
        said.contains("cancelled at Station worker; nothing was kept"),
        "{said}"
    );
    assert_eq!(next(&station.words, "to cancel"), SignInWord::Cancel);
    station.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ai6ctl_says_why_a_service_cannot_be_used() {
    let (site, station) = ready().await;
    let listed = run(&site, &["pools", "login"], None).await;
    let said = text(&listed.stdout);
    assert!(listed.status.success(), "{said}{}", text(&listed.stderr));
    assert!(said.lines().any(|line| line == "codex (codex)"), "{said}");
    assert!(
        said.contains("--method browser: browser (cannot be used: it needs a browser there)"),
        "{said}"
    );

    let refused = run(
        &site,
        &["pools", "login", "codex", "--method", "browser"],
        None,
    )
    .await;
    let complained = text(&refused.stderr);
    assert!(!refused.status.success());
    assert!(
        complained.contains("codex cannot be used by browser: it needs a browser there"),
        "{complained}"
    );
    assert!(station.orders.try_recv().is_err(), "nothing was started");
    station.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ai6ctl_renames_moves_and_removes_accounts_and_pools() {
    let site = site(|_| {}).await;
    site.pool("team", &["G"]);
    site.pool("other", &["G"]);
    let pools = || -> BTreeMap<String, Vec<String>> {
        site.source
            .definitions(ConfigRecord::Pool, &ConfigScope::Global)
            .unwrap()
            .records
            .into_iter()
            .map(|(id, record)| (id, account_names(&record)))
            .collect()
    };
    let done = async |args: &[&str]| {
        let output = run(&site, args, None).await;
        let said = text(&output.stdout);
        assert!(
            output.status.success(),
            "{args:?}: {said}{}",
            text(&output.stderr)
        );
        said
    };

    done(&["pools", "rename", "team", "first", "--to", "second"]).await;
    assert_eq!(pools()["team"], ["second"]);
    done(&["pools", "rename", "team", "--to", "crew"]).await;
    assert_eq!(pools()["crew"], ["second"]);
    done(&["pools", "move", "crew", "second", "other"]).await;
    let mut held = pools()["other"].clone();
    held.sort();
    assert_eq!(held, ["first", "second"]);

    let said = done(&["pools", "remove", "other", "second", "--operation", "G"]).await;
    assert!(
        said.contains("removed account second of pool other"),
        "{said}"
    );
    assert_eq!(pools()["other"], ["first"]);
    let said = done(&["pools", "remove", "other", "first"]).await;
    assert!(said.contains("and the pool with it"), "{said}");
    assert!(!pools().contains_key("other"));
}
