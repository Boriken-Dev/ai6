//! A stand-in for the commands Claude Code and Codex sign a person in with, which the tests of the Station's sign-ins
//! run: `auth login` and `auth status` as Claude Code answers them, `login --device-auth` and `login status` as Codex
//! does. It prints what they print, keeps a made-up login where they keep theirs, opens no page and reaches no network.
//! A pasted code that starts with `refused` is refused.

use std::io::Write as _;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn home(variable: &str) -> PathBuf {
    std::env::var_os(variable).map_or_else(
        || {
            eprintln!("{variable} names no folder");
            std::process::exit(1)
        },
        PathBuf::from,
    )
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis())
}

fn claude_login() -> i32 {
    let page = "https://claude.com/cai/oauth/authorize?code=true&client_id=stand-in&state=stand-in";
    println!("Opening browser to sign in\u{2026}");
    println!("If the browser didn't open, visit: \u{1b}]8;;{page}\u{1b}\\{page}\u{1b}]8;;\u{1b}\\");
    print!("Paste code here if prompted > ");
    let _ = std::io::stdout().flush();
    let mut code = String::new();
    let _ = std::io::stdin().read_line(&mut code);
    if code.trim().is_empty() || code.starts_with("refused") {
        eprintln!("Login failed: the code was not accepted");
        return 1;
    }
    let login = serde_json::json!({"claudeAiOauth": {
        "accessToken": "stand-in-access-1",
        "refreshToken": "stand-in-refresh-1",
        "expiresAt": u64::try_from(now_ms() + 8 * 3_600_000).unwrap_or(u64::MAX),
        "scopes": ["user:inference", "user:profile"],
        "subscriptionType": "max",
    }});
    let file = home("CLAUDE_CONFIG_DIR").join(".credentials.json");
    if std::fs::write(file, login.to_string()).is_err() {
        return 1;
    }
    println!("\nLogin successful.");
    0
}

fn codex_device_login() -> i32 {
    println!("Follow these steps to sign in with ChatGPT using device code authorization:\n");
    println!(
        "1. Open this link in your browser and sign in to your account\n   https://auth.openai.com/codex/device\n"
    );
    println!("2. Enter this one-time code (expires in 15 minutes)\n   ABCD-12345\n");
    let _ = std::io::stdout().flush();
    // The person confirms the code in a browser meanwhile.
    std::thread::sleep(Duration::from_millis(600));
    let login = serde_json::json!({
        "OPENAI_API_KEY": null,
        "tokens": {
            "access_token": "stand-in-access-1",
            "refresh_token": "stand-in-refresh-1",
            "account_id": "stand-in-account",
        },
        "last_refresh": "2026-01-01T00:00:00Z",
    });
    if std::fs::write(home("CODEX_HOME").join("auth.json"), login.to_string()).is_err() {
        return 1;
    }
    eprintln!("Successfully logged in");
    0
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let code = match words.as_slice() {
        ["auth", "login", ..] => claude_login(),
        ["auth", "status", ..] => {
            let signed_in = home("CLAUDE_CONFIG_DIR")
                .join(".credentials.json")
                .is_file();
            println!("{}", serde_json::json!({"loggedIn": signed_in}));
            i32::from(!signed_in)
        }
        ["login", "--device-auth", ..] => codex_device_login(),
        ["login", "status", ..] => {
            let signed_in = home("CODEX_HOME").join("auth.json").is_file();
            eprintln!(
                "{}",
                if signed_in {
                    "Logged in"
                } else {
                    "Not logged in"
                }
            );
            i32::from(!signed_in)
        }
        _ => {
            eprintln!("this stand-in signs in and nothing else");
            2
        }
    };
    std::process::exit(code);
}
