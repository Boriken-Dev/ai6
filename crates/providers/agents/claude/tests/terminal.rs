//! The terminal Claude Code is started through: its launch carries the hook plugin's token to the
//! program, and a program on the real `pty` terminal provider has the echo of what is written
//! to it dropped.
#![cfg(unix)]

mod support;

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ai6::directorates::q::terminal::TerminalBridge;
use ai6::station::limits::TerminalOutputLimits;
use ai6::station::plugins::Plugins;
use ai6_api::handler_terminal::{Link, TerminalSpawn, child_environment};
use coqui_acp_claude::harness::process::{Launch, Process, Spawn, Spawned};

/// A stand-in for Claude Code's `http` hook: a shell that posts a `StopFailure` to the listener
/// with the token from its own environment, as the plugin's hook does.
fn post_stop_failure(environment: &BTreeMap<String, String>) -> String {
    const HOOK: &str = r#"exec 3<>/dev/tcp/127.0.0.1/$HOOK_PORT
body='{"hook_event_name":"StopFailure","error":"rate_limit"}'
printf 'POST /hook HTTP/1.1\r\nhost: x\r\nX-Coqui-Token: %s\r\ncontent-length: %s\r\n\r\n%s' "$COQUI_ACP_HOOK_TOKEN" "${#body}" "$body" >&3
head -n1 <&3"#;
    let out = std::process::Command::new("bash")
        .arg("-c")
        .arg(HOOK)
        .env_clear()
        .envs(environment)
        .output()
        .expect("bash runs the stand-in");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn the_hook_token_in_the_launch_reaches_claude_code_so_its_post_is_accepted() {
    use coqui_acp_claude::plugin::{HookEvent, HookReceiver, TOKEN_VARIABLE};
    let (told, arrived) = std::sync::mpsc::channel();
    let receiver = HookReceiver::start(&coqui_acp_claude::HookSettings::new(), move |event| {
        let _ = told.send(event);
    })
    .expect("the listener starts");
    let port = receiver
        .url()
        .rsplit(':')
        .next()
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .to_owned();
    let run = BTreeMap::from([
        ("PATH".to_owned(), std::env::var("PATH").unwrap_or_default()),
        ("HOOK_PORT".to_owned(), port),
    ]);
    // As the Run's environment alone: no token, so the listener refuses the post.
    let refused = post_stop_failure(&run);
    assert!(!refused.contains("200"), "no token, no hook: {refused:?}");
    let launch = Launch::new("claude").env(TOKEN_VARIABLE, receiver.token());
    let reply = post_stop_failure(&child_environment(&run, &launch));
    assert!(reply.contains("200"), "{reply}");
    let event = arrived
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the report arrives");
    assert!(matches!(event, HookEvent::StopFailure(_)), "{event:?}");
}

/// A program on the real `pty` provider that echoes each line it reads, ended `\r\n` as a
/// terminal that renders its input does, and then writes a line of its own.
#[test]
fn a_pty_program_that_echoes_a_written_line_has_the_echo_dropped() {
    const SCRIPT: &str = r#"n=0; while IFS= read -r line; do n=$((n+1)); printf '%s\r\n' "$line"; printf '{"own":%s}\n' "$n"; done"#;
    // The provider is loaded as a plugin Cargo built, as the Station does: two providers
    // cannot be linked into one binary.
    let library = support::built("ai6-terminal-pty");
    let configs = BTreeMap::from([(
        "pty".to_owned(),
        ai6::ChosenSettings::from_serde(&serde_json::json!({ "allow_root": true })).unwrap(),
    )]);
    let provider = Plugins::scan(&[library])
        .provider_configs(configs)
        .terminal("pty", None)
        .expect("the pty terminal provider loads");
    let terminal = TerminalBridge::agent_terminal(provider);
    let link = Arc::new(Link::default());
    let spawn = TerminalSpawn {
        terminal,
        environment: Default::default(),
        limits: TerminalOutputLimits::default(),
        link: Arc::clone(&link),
        launch_environment: true,
    };
    let launch = Launch::new("/bin/sh").arg("-c").arg(SCRIPT);
    let spawned = spawn.spawn(&launch).expect("the pty starts the program");
    let Spawned {
        mut stdin,
        stdout,
        process,
        ..
    } = spawned;
    let done = Arc::new(AtomicBool::new(false));
    let watchdog = {
        let (done, link) = (Arc::clone(&done), Arc::clone(&link));
        std::thread::spawn(move || {
            for _ in 0..300 {
                if done.load(Ordering::Acquire) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            link.kill();
        })
    };
    let mut stdout = io::BufReader::new(stdout);
    let written = [
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"a\nb \u001b é \"q\""}]}}"#,
        r#"{"type":"user","message":{"role":"user","content":"second"}}"#,
    ];
    for (number, line) in written.iter().enumerate() {
        stdin.write_all(format!("{line}\n").as_bytes()).unwrap();
        let mut read = String::new();
        stdout.read_line(&mut read).unwrap();
        assert_eq!(
            read.trim_end(),
            format!("{{\"own\":{}}}", number + 1),
            "the echo of {line} was dropped and only the program's own line read"
        );
    }
    done.store(true, Ordering::Release);
    let _ = process.kill();
    watchdog.join().unwrap();
}
