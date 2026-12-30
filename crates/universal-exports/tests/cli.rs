use std::process::Command;

/// The gateway's keys, named as files beside ai6.cfg; [`make_keys`] makes them, as the gateway
/// makes no key at start.
const KEYS: &str = concat!(
    "agent_link_identity = { provider = \"file\", key = \"keys/agent-link\" }\n",
    "browser_link_identity = { provider = \"file\", key = \"keys/browser-link\" }\n",
    "pages_key = { provider = \"file\", key = \"keys/pages\" }\n",
);

fn gateway() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_universal-exports"));
    command.env_remove("AI6_CONFIG");
    command
}

/// Runs `config make-keys` on `config` and answers what it printed; it must succeed.
fn make_keys(config: &std::path::Path) -> String {
    let made = gateway()
        .args(["config", "make-keys", "--config"])
        .arg(config)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&made.stdout).into_owned();
    assert!(made.status.success(), "{said} {:?}", made.stderr);
    said
}

#[test]
fn help_names_the_bootstrap_file_and_its_overrides() {
    let output = gateway().arg("--help").output().unwrap();

    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    for named in [
        "ai6.cfg",
        "AI6_CONFIG",
        "station_token",
        "--config",
        "--provider",
        "--registry",
        "--listen",
        "--public-origin",
        "--plugin-path",
        "--plugin-profile",
    ] {
        assert!(help.contains(named), "{named}");
    }
    for removed in [
        "--port",
        &["--", "roster"].concat(),
        &["--plugin", "-pins"].concat(),
        "--authenticator",
        "unex.cfg",
        "UNEX_CONFIG",
    ] {
        assert!(!help.contains(removed), "{removed}");
    }
}

#[test]
fn a_missing_station_token_fails_without_echoing_a_value() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("ai6.cfg");
    std::fs::write(
        &config,
        "[unex]\npublic_origin = \"https://localhost\"\nstate_dir = \"state\"\nstation_token = { provider = \"file\", key = \"token\" }\n",
    )
    .unwrap();
    let run = || {
        let output = gateway().arg("--config").arg(&config).output().unwrap();
        (
            output.status.code(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };

    let (code, error) = run();
    assert_eq!(code, Some(1));
    assert!(
        error.contains("station_token") && error.contains("token"),
        "{error}"
    );

    std::fs::write(
        &config,
        "[unex]\npublic_origin = \"https://localhost\"\nstation_token = { provider = \"inline\", value = \"inline-secret-value\" }\nport = 1\n",
    )
    .unwrap();
    let (code, error) = run();
    assert_eq!(code, Some(1));
    assert!(error.contains("port"), "an unknown key is named: {error}");
    assert!(!error.contains("inline-secret-value"), "{error}");
}

#[test]
fn a_named_bootstrap_file_that_does_not_exist_fails() {
    let dir = tempfile::tempdir().unwrap();
    let output = gateway()
        .arg("--config")
        .arg(dir.path().join("absent.cfg"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("does not exist")
    );
}

#[test]
fn ai6_cfg_and_the_provider_alone_start_the_gateway_on_the_listener_it_names() {
    let dir = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    std::fs::write(dir.path().join("token"), "t".repeat(48)).unwrap();
    std::fs::write(
        dir.path().join("ai6.cfg"),
        format!(
            "[unex]\nlisten = \"127.0.0.1:{port}\"\npublic_origin = \"https://localhost\"\n\
             state_dir = \"state\"\nstation_token = {{ provider = \"file\", key = \"token\" }}\n{KEYS}"
        ),
    )
    .unwrap();
    std::fs::write(dir.path().join("unex.toml"), "assistant = false\n").unwrap();
    make_keys(&dir.path().join("ai6.cfg"));
    let mut gateway = gateway()
        .arg("--config")
        .arg(dir.path().join("ai6.cfg"))
        .env(["AI6", "EXPORTS", "PORT"].join("_"), "1")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut healthy = false;
    while std::time::Instant::now() < deadline {
        if let Some(mut stream) = connect_to(port) {
            use std::io::{Read, Write};
            let _ = stream
                .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
            let mut answer = String::new();
            let _ = stream.read_to_string(&mut answer);
            if answer.starts_with("HTTP/1.1 ") {
                healthy = true;
                break;
            }
        }
        if gateway.try_wait().unwrap().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let _ = gateway.kill();
    let output = gateway.wait_with_output().unwrap();
    assert!(
        healthy,
        "the gateway answers on [unex] listen whatever the old port variable says: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Writes the one file every program starts from in `dir`, with the addresses it needs.
fn one_file(dir: &std::path::Path, port: u16) -> std::path::PathBuf {
    std::fs::create_dir_all(dir.join("config")).unwrap();
    std::fs::write(dir.join("config").join("unex.toml"), "assistant = false\n").unwrap();
    std::fs::write(dir.join("station-token"), "t".repeat(48)).unwrap();
    let text = include_str!("../../ai6/tests/one_file.cfg")
        .replace("[unex]\n", &format!("[unex]\n{KEYS}"))
        .replace("UNEX_URL", "http://127.0.0.1:9")
        .replace("GATEWAY_LISTEN", &format!("127.0.0.1:{port}"))
        .replace("STATION_LISTEN", "127.0.0.1:9");
    let path = dir.join("ai6.cfg");
    std::fs::write(&path, text).unwrap();
    make_keys(&path);
    path
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A connection to the gateway's port, or none while nothing listens there. Before the gateway
/// binds the port, Windows may hand the client that same port and connect it to itself, which
/// would then wait forever for its own answer, so such a stream is dropped, and reads time out.
fn connect_to(port: u16) -> Option<std::net::TcpStream> {
    let stream = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
    if stream.local_addr().ok()? == stream.peer_addr().ok()? {
        return None;
    }
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .ok()?;
    stream
        .set_write_timeout(Some(std::time::Duration::from_secs(10)))
        .ok()?;
    Some(stream)
}

/// What a program said as it stopped: its exit code and standard error. A program that goes on
/// serving past the deadline is killed, and has no exit code to report.
fn stopped(command: &mut Command) -> (Option<i32>, String) {
    let mut child = command
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while child.try_wait().unwrap().is_none() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let code = child.try_wait().unwrap().and_then(|status| status.code());
    let _ = child.kill();
    let output = child.wait_with_output().unwrap();
    (code, String::from_utf8_lossy(&output.stderr).into_owned())
}

/// What a program that goes on serving said on standard error up to the first line holding
/// `until`; it is killed once it has said it, or at the deadline.
fn serving_until(command: &mut Command, until: &str) -> String {
    use std::io::{BufRead, BufReader};
    let mut child = command
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let (lines, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let mut said = String::new();
    while let Ok(line) =
        heard.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
    {
        said.push_str(&line);
        said.push('\n');
        if line.contains(until) {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    said
}

#[test]
fn the_gateway_starts_from_the_one_file_every_program_shares() {
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    let config = one_file(dir.path(), port);
    let mut gateway = gateway()
        .arg("--config")
        .arg(&config)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let mut listening = false;
    while std::time::Instant::now() < deadline && gateway.try_wait().unwrap().is_none() {
        if connect_to(port).is_some() {
            listening = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = gateway.kill();
    let output = gateway.wait_with_output().unwrap();
    assert!(
        listening,
        "the gateway listens on [unex] listen: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !dir.path().join("station-state").exists(),
        "the Station's directory is not the gateway's"
    );
}

#[test]
fn the_gateway_starts_degraded_naming_a_key_nobody_knows_and_does_not_repeat_its_value() {
    let dir = tempfile::tempdir().unwrap();
    let config = one_file(dir.path(), free_port());
    let text = std::fs::read_to_string(&config).unwrap();
    for (document, key) in [
        (
            format!("nobody_knows = \"pl4nted\"\n{text}"),
            "nobody_knows",
        ),
        (
            text.replace("[station]", "[station]\nnobody = \"pl4nted\""),
            "station.nobody",
        ),
        (
            text.replace("[unex]", "[unex]\nnobody = \"pl4nted\""),
            "unex.nobody",
        ),
    ] {
        std::fs::write(&config, document).unwrap();
        let said = serving_until(gateway().arg("--config").arg(&config), "starting degraded");
        assert!(said.contains("starting degraded"), "{said}");
        assert!(said.contains(key), "names {key}: {said}");
        assert!(said.contains("ai6.cfg"), "names the file: {said}");
        assert!(!said.contains("pl4nted"), "{said}");
    }
}

/// A certificate and key for `localhost` in `dir`, which let a gateway listen beyond loopback.
fn tls_files(dir: &std::path::Path) -> String {
    let key = rcgen::KeyPair::generate().unwrap();
    let certificate = rcgen::CertificateParams::new(vec!["localhost".to_owned()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let (pem, private) = (dir.join("tls.pem"), dir.join("tls.key"));
    std::fs::write(&pem, certificate.pem()).unwrap();
    std::fs::write(&private, key.serialize_pem()).unwrap();
    format!(
        "[unex.tls]\ncertificate = '{}'\nkey = '{}'\n",
        pem.display(),
        private.display()
    )
}

/// Beyond loopback a gateway has no keys of its own to make: each is named, or the start stops.
#[test]
fn a_gateway_beyond_loopback_names_each_key_it_needs_and_the_file_does_not_hold() {
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    let config = one_file(dir.path(), port);
    let text = std::fs::read_to_string(&config)
        .unwrap()
        .replace(&format!("127.0.0.1:{port}"), &format!("0.0.0.0:{port}"))
        + &tls_files(dir.path());
    for (document, key) in [
        (
            text.replace("public_origin = \"https://localhost\"\n", ""),
            "public_origin",
        ),
        (
            text.replace(
                "station_token = { provider = \"file\", key = \"station-token\" }\n",
                "",
            ),
            "station_token",
        ),
    ] {
        std::fs::write(&config, document).unwrap();
        let (code, said) = stopped(gateway().arg("--config").arg(&config));
        assert_eq!(code, Some(1), "{said}");
        assert!(said.contains(key), "names {key}: {said}");
    }
    assert!(
        !dir.path().join("state").join("station-token").exists(),
        "no token is made beyond loopback"
    );
}

/// A key another release or a restored backup left open to other users is closed when the gateway
/// starts, once, and the gateway says which files it closed.
#[cfg(unix)]
#[test]
fn a_gateway_closes_its_key_files_that_are_open_to_other_users_and_says_which() {
    use std::os::unix::fs::PermissionsExt as _;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    std::fs::create_dir_all(state.join("pages")).unwrap();
    // Neither file is a key the gateway can open, so it stops after the start this test looks at.
    let files = [
        state.join("browser-link-identity"),
        state.join("pages").join(".key"),
    ];
    for file in &files {
        std::fs::write(file, b"not a key").unwrap();
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    let config = dir.path().join("ai6.cfg");
    std::fs::write(
        &config,
        format!(
            "[unex]\npublic_origin = \"https://localhost\"\nlisten = \"127.0.0.1:0\"\n\
             state_dir = {state:?}\n\
             station_token = {{ provider = \"inline\", value = \"{}\" }}\n",
            "s".repeat(48)
        ),
    )
    .unwrap();
    let mut child = gateway()
        .arg("--config")
        .arg(&config)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            child.kill().unwrap();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output().unwrap();
    let said = String::from_utf8(output.stderr).unwrap();

    for file in &files {
        let mode = std::fs::metadata(file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{}: {said}", file.display());
    }
    let lines: Vec<_> = said
        .lines()
        .filter(|line| {
            line.contains("private files = ")
                && line.contains(": made readable by their owner alone")
        })
        .collect();
    assert_eq!(lines.len(), 1, "{said}");
    assert!(lines[0].contains("INFO"), "{said}");
    assert!(lines[0].contains("browser-link-identity"), "{said}");
    assert!(lines[0].contains(".key"), "{said}");
}

#[test]
fn a_start_is_refused_by_the_system_policy_file_naming_its_layer_and_rule() {
    let dir = tempfile::tempdir().unwrap();
    let config = one_file(dir.path(), free_port());
    // This machine's own limit: the Station token is named in the shared configuration, never a file.
    std::fs::write(
        dir.path().join("policies.cfg"),
        "[limits.unex_bootstrap.\"unex.station_token\"]\nexpect = \"one_of\"\nvalues = [\"named\"]\n\
         on_unmet = \"refuse\"\nnote = \"this machine takes its Station token by name\"\n",
    )
    .unwrap();
    let (code, error) = stopped(gateway().arg("--config").arg(&config));
    assert_eq!(code, Some(1), "{error}");
    assert!(
        error.contains("refused by policy \"default\": ")
            && error.contains("Set in the system layer.")
            && error.contains("unex_bootstrap unex.station_token")
            && error.contains("this machine takes its Station token by name"),
        "{error}"
    );

    // A file that does not read stops the start as an unreadable bootstrap does.
    std::fs::write(
        dir.path().join("policies.cfg"),
        "[limits.station]\nnot a table\n",
    )
    .unwrap();
    let (code, error) = stopped(gateway().arg("--config").arg(&config));
    assert_eq!(code, Some(1), "{error}");
    assert!(error.contains("policies.cfg"), "{error}");
}

#[test]
fn config_check_judges_the_gateways_policy_and_fails_only_on_a_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("ai6.cfg");
    std::fs::write(
        &config,
        format!(
            "[unex]\npublic_origin = \"https://localhost\"\nstate_dir = \"state\"\n{KEYS}\
             station_token = {{ provider = \"inline\", value = \"inline-secret-value-of-some-length\" }}\n"
        ),
    )
    .unwrap();
    make_keys(&config);
    let check = || {
        gateway()
            .args(["config", "check", "--config"])
            .arg(&config)
            .output()
            .unwrap()
    };
    let clean = check();
    let said = String::from_utf8_lossy(&clean.stdout).into_owned();
    assert!(clean.status.success(), "{said} {:?}", clean.stderr);
    assert!(
        said.contains("policy \"default\": layers install, no system file, record"),
        "{said}"
    );
    assert!(
        said.contains("0 refused, ") && said.contains(", 0 errors"),
        "{said}"
    );

    // A system file's refusing limit on a setting the record leaves at its default.
    std::fs::write(
        dir.path().join("policies.cfg"),
        "[limits.unex.\"gateway.runs\"]\nexpect = \"at_least\"\nvalue = \"8\"\non_unmet = \"refuse\"\n",
    )
    .unwrap();
    let refused = check();
    let said = String::from_utf8_lossy(&refused.stdout).into_owned();
    assert_eq!(refused.status.code(), Some(1), "{said}");
    assert!(
        said.contains("refuse refused by policy \"default\": unex gateway.runs is")
            && said.contains("1 refused"),
        "{said}"
    );

    // What would stop the start is an `error` line, and the check fails.
    std::fs::remove_file(dir.path().join("policies.cfg")).unwrap();
    std::fs::write(
        &config,
        format!(
            "[unex]\nlisten = \"0.0.0.0:7082\"\nstate_dir = \"state\"\n{KEYS}\
             station_token = {{ provider = \"inline\", value = \"inline-secret-value-of-some-length\" }}\n{}",
            tls_files(dir.path())
        ),
    )
    .unwrap();
    let stopped = check();
    let said = String::from_utf8_lossy(&stopped.stdout).into_owned();
    assert_eq!(stopped.status.code(), Some(1), "{said}");
    assert!(
        said.contains("error [unex] public_origin is required"),
        "{said}"
    );
}

/// Starts the gateway on `config` and answers whether it listened on `port` and what it said.
fn listens_on(command: &mut Command, port: u16) -> (bool, String) {
    let mut gateway = command
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let mut listening = false;
    while std::time::Instant::now() < deadline && gateway.try_wait().unwrap().is_none() {
        if connect_to(port).is_some() {
            listening = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = gateway.kill();
    let output = gateway.wait_with_output().unwrap();
    (
        listening,
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// A gateway whose configuration is `unex` (the keys it names) and the minimum else.
fn keyed_gateway(dir: &std::path::Path, port: u16, unex: &str) -> std::path::PathBuf {
    std::fs::write(dir.join("token"), "t".repeat(48)).unwrap();
    std::fs::write(dir.join("unex.toml"), "assistant = false\n").unwrap();
    let config = dir.join("ai6.cfg");
    std::fs::write(
        &config,
        format!(
            "[unex]\nlisten = \"127.0.0.1:{port}\"\npublic_origin = \"https://localhost\"\n\
             state_dir = \"state\"\nstation_token = {{ provider = \"file\", key = \"token\" }}\n{unex}"
        ),
    )
    .unwrap();
    config
}

#[test]
fn keys_held_by_a_secret_provider_start_a_gateway_with_no_key_file() {
    use cabuya::auth::{Identity, Method};
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    let config = keyed_gateway(
        dir.path(),
        port,
        "agent_link_identity = { provider = \"env\", key = \"UNEX_TEST_AGENT_KEY\" }\n\
         browser_link_identity = { provider = \"env\", key = \"UNEX_TEST_BROWSER_KEY\" }\n\
         pages_key = { provider = \"env\", key = \"UNEX_TEST_PAGES_KEY\" }\n",
    );
    let pem = |_: ()| {
        universal_exports::identity_text(&Identity::generate(Method::Noise).unwrap())
            .unwrap()
            .as_str()
            .to_owned()
    };
    let (listening, said) = listens_on(
        gateway()
            .arg("--config")
            .arg(&config)
            .env("UNEX_TEST_AGENT_KEY", pem(()))
            .env("UNEX_TEST_BROWSER_KEY", pem(()))
            .env(
                "UNEX_TEST_PAGES_KEY",
                universal_exports::PagesKey::generate().text(),
            ),
        port,
    );
    assert!(
        listening,
        "the gateway listens with its keys held elsewhere: {said}"
    );
    let state = dir.path().join("state");
    for kept in [
        state.join("browser-link-identity"),
        state.join("moneypenny").join("agent-link-identity"),
        state.join("pages").join(".key"),
    ] {
        assert!(!kept.exists(), "no key file was made at {}", kept.display());
    }
}

#[test]
fn a_gateway_stops_at_a_key_that_is_neither_named_nor_present_and_makes_none() {
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    let config = keyed_gateway(dir.path(), port, "");
    let (code, said) = stopped(gateway().arg("--config").arg(&config));
    assert_eq!(code, Some(1), "{said}");
    assert!(
        said.contains("[unex] agent_link_identity is neither named in ai6.cfg nor present"),
        "{said}"
    );
    assert!(
        said.contains("provider"),
        "it says how to name the key: {said}"
    );
    let state = dir.path().join("state");
    assert!(
        !state
            .join("moneypenny")
            .join("agent-link-identity")
            .exists()
            && !state.join("browser-link-identity").exists()
            && !state.join("pages").join(".key").exists(),
        "nothing was made"
    );
}

#[test]
fn a_named_key_not_there_stops_the_start_until_make_keys_makes_it_once() {
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    let config = keyed_gateway(dir.path(), port, KEYS);
    let keys = dir.path().join("keys");
    let (code, said) = stopped(gateway().arg("--config").arg(&config));
    assert_eq!(code, Some(1), "{said}");
    assert!(
        said.contains("[unex] agent_link_identity names") && said.contains("config make-keys"),
        "the start names the setting and the command: {said}"
    );
    assert!(!keys.exists(), "the start made nothing");

    let made = make_keys(&config);
    for setting in [
        "[unex] agent_link_identity",
        "[unex] browser_link_identity",
        "[unex] pages_key",
    ] {
        assert!(made.contains(&format!("made {setting}")), "{made}");
    }
    let before: Vec<Vec<u8>> = ["agent-link", "browser-link", "pages"]
        .iter()
        .map(|name| std::fs::read(keys.join(name)).unwrap())
        .collect();
    let again = make_keys(&config);
    assert!(
        !again.contains("made "),
        "a held key is not made again: {again}"
    );
    let (listening, said) = listens_on(gateway().arg("--config").arg(&config), port);
    assert!(listening, "{said}");
    let after: Vec<Vec<u8>> = ["agent-link", "browser-link", "pages"]
        .iter()
        .map(|name| std::fs::read(keys.join(name)).unwrap())
        .collect();
    assert_eq!(before, after, "a key that is there is the key");
}

#[test]
fn config_check_says_how_a_deployment_moves_its_key_files_and_fails_on_one_that_is_missing() {
    use cabuya::auth::{Identity, Method};
    let dir = tempfile::tempdir().unwrap();
    let config = keyed_gateway(dir.path(), free_port(), "");
    let state = dir.path().join("state");
    // An existing deployment: the key files earlier releases made, at their places.
    std::fs::create_dir_all(state.join("moneypenny")).unwrap();
    std::fs::create_dir_all(state.join("pages")).unwrap();
    for file in [
        state.join("moneypenny").join("agent-link-identity"),
        state.join("browser-link-identity"),
    ] {
        let key = Identity::generate(Method::Noise).unwrap();
        std::fs::write(
            file,
            universal_exports::identity_text(&key).unwrap().as_str(),
        )
        .unwrap();
    }
    std::fs::write(state.join("pages").join(".key"), [3u8; 32]).unwrap();
    let check = gateway()
        .args(["config", "check", "--config"])
        .arg(&config)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&check.stdout).into_owned();
    assert!(check.status.success(), "{said} {:?}", check.stderr);
    for setting in [
        "[unex] agent_link_identity",
        "[unex] browser_link_identity",
        "[unex] pages_key",
    ] {
        assert!(
            said.contains(&format!("key {setting}: not named")),
            "{setting}: {said}"
        );
    }
    assert!(said.contains("store its contents there"), "{said}");
    assert!(
        said.contains("base64"),
        "the pages key moves as text: {said}"
    );
    assert!(
        said.contains("provider = \"NAME\", key = \"KEY\""),
        "it says which setting to set: {said}"
    );

    std::fs::remove_file(state.join("browser-link-identity")).unwrap();
    let check = gateway()
        .args(["config", "check", "--config"])
        .arg(&config)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&check.stdout).into_owned();
    assert_eq!(check.status.code(), Some(1), "{said}");
    assert!(
        said.contains("error [unex] browser_link_identity is neither named in ai6.cfg nor present"),
        "{said}"
    );
}

/// The environment of a gateway with no `ai6.cfg` anywhere it looks: the user's configuration
/// and state directories are empty ones in `home`.
#[cfg(unix)]
fn bare_host(command: &mut Command, home: &std::path::Path) {
    command
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_STATE_HOME", home.join("state"));
}

/// The library `fragment` names that Cargo built beside this test, in `deps` or in a package's
/// build output.
#[cfg(unix)]
fn built_library(fragment: &str) -> Option<std::path::PathBuf> {
    let deps = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let profile = deps.parent()?.to_path_buf();
    let mut homes = vec![deps];
    for package in std::fs::read_dir(profile.join("build"))
        .into_iter()
        .flatten()
        .flatten()
    {
        for hash in std::fs::read_dir(package.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            homes.push(hash.path().join("out"));
        }
    }
    homes
        .iter()
        .flat_map(|home| std::fs::read_dir(home).into_iter().flatten().flatten())
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == std::env::consts::DLL_EXTENSION)
                && path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().contains(fragment))
        })
        .max_by_key(|path| std::fs::metadata(path).and_then(|m| m.modified()).ok())
}

/// With no `ai6.cfg`, no public origin and no token, a gateway on loopback starts: it makes its
/// Station token in its state directory for its owner alone, and says nothing of its value.
#[cfg(unix)]
#[test]
fn a_gateway_with_no_ai6_cfg_starts_on_loopback_and_keeps_its_station_token_for_its_owner_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let home = tempfile::tempdir().unwrap();
    let port = free_port();
    let mut command = gateway();
    bare_host(&mut command, home.path());
    command.args(["--listen", &format!("127.0.0.1:{port}")]);
    let (listening, said) = listens_on(&mut command, port);
    assert!(listening, "{said}");
    let token = home.path().join("state").join("AI6").join("station-token");
    let value = std::fs::read_to_string(&token).expect("the gateway made its token");
    assert!(value.trim().len() >= 32, "a token as long as the floor");
    let mode = std::fs::metadata(&token).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "only its owner opens the token");
    assert!(!said.contains(value.trim()), "the token is never printed");
}

/// The same host, but the listener is beyond loopback: nothing is made, and it is refused as it
/// is without the keys.
#[cfg(unix)]
#[test]
fn a_gateway_beyond_loopback_with_no_keys_is_refused_and_makes_no_token() {
    let home = tempfile::tempdir().unwrap();
    let mut command = gateway();
    bare_host(&mut command, home.path());
    command.args(["--listen", "10.1.2.3:7082"]);
    let (code, said) = stopped(&mut command);
    assert_eq!(code, Some(1), "{said}");
    assert!(
        said.contains("listen must be a 127.0.0.1 address") || said.contains("public_origin"),
        "{said}"
    );
    assert!(
        !home
            .path()
            .join("state")
            .join("AI6")
            .join("station-token")
            .exists()
    );
}

/// The host's own accounts sign people in on a first start: a password the host does not accept
/// is refused as wrong (401), not as a gateway with no sign-in (503).
#[cfg(unix)]
#[test]
fn a_gateway_with_no_ai6_cfg_signs_the_host_s_own_accounts_in() {
    use std::io::{Read as _, Write as _};
    let Some(library) = built_library("coqui_access_system_plugin") else {
        panic!("the system accounts library is built beside this test (a dev-dependency)");
    };
    let home = tempfile::tempdir().unwrap();
    let plugins = home.path().join("libraries");
    std::fs::create_dir_all(&plugins).unwrap();
    std::fs::copy(&library, plugins.join(library.file_name().unwrap())).unwrap();
    let port = free_port();
    let mut command = gateway();
    bare_host(&mut command, home.path());
    command
        .args(["--listen", &format!("127.0.0.1:{port}"), "--plugin-path"])
        .arg(&plugins)
        .env("USER", "nobody-of-this-host");
    let mut child = command
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let mut stream = loop {
        if let Some(stream) = connect_to(port) {
            break stream;
        }
        assert!(
            std::time::Instant::now() < deadline && child.try_wait().unwrap().is_none(),
            "the gateway listens"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    let body = r#"{"name":"nobody-of-this-host","secret":"not-the-password"}"#;
    write!(
        stream,
        "POST /v1/auth/login HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    let _ = child.kill();
    let output = child.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(
        answer.starts_with("HTTP/1.1 401"),
        "the host's accounts are asked: {answer} {said}"
    );
    assert!(
        said.contains("sign-in is the host's own accounts"),
        "the start says how people sign in: {said}"
    );
}

/// A gateway whose only way in is a provider that refuses the value its record holds (one an
/// earlier build took) serves, and says which and why; a value the provider takes, written on the
/// host, opens it again.
#[cfg(unix)]
#[test]
fn a_gateway_whose_only_sign_in_provider_refuses_its_stored_value_serves_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let plugins = dir.path().join("libraries");
    std::fs::create_dir_all(&plugins).unwrap();
    for fragment in ["coqui_access_system_plugin", "coqui_access_proxy_plugin"] {
        let library = built_library(fragment).expect("a dev-dependency built beside this test");
        std::fs::copy(&library, plugins.join(library.file_name().unwrap())).unwrap();
    }
    let port = free_port();
    let config = keyed_gateway(dir.path(), port, KEYS);
    make_keys(&config);
    let start = |trusted: &str| {
        std::fs::write(
            dir.path().join("unex.toml"),
            format!(
                "assistant = false\ndirectory = \"coqui_access_system\"\n[[authenticators]]\n\
                 provider = \"coqui_access_proxy\"\n[authenticators.config]\n\
                 trusted = [\"{trusted}\"]\nuser_header = \"x-remote-user\"\n"
            ),
        )
        .unwrap();
        let mut command = gateway();
        command
            .arg("--config")
            .arg(&config)
            .arg("--plugin-path")
            .arg(&plugins);
        listens_on(&mut command, port)
    };
    let left_out = "unex.authenticators[0] (coqui_access_proxy) is left out";
    let (listening, said) = start("0.0.0.0/0");
    assert!(listening, "{said}");
    assert!(
        said.contains(left_out) && said.contains("0.0.0.0/0"),
        "{said}"
    );
    let (listening, said) = start("127.0.0.1");
    assert!(listening, "{said}");
    assert!(!said.contains(left_out), "{said}");
}

/// A host whose PAM has no account rules for the accounts provider still gets a gateway: it
/// serves, and says that the provider is left out and what to do.
#[cfg(unix)]
#[test]
fn a_gateway_on_a_host_with_no_pam_service_for_its_accounts_serves_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let plugins = dir.path().join("libraries");
    std::fs::create_dir_all(&plugins).unwrap();
    let library = built_library("coqui_access_system_plugin")
        .expect("a dev-dependency built beside this test");
    std::fs::copy(&library, plugins.join(library.file_name().unwrap())).unwrap();
    let port = free_port();
    let config = keyed_gateway(dir.path(), port, KEYS);
    make_keys(&config);
    std::fs::write(
        dir.path().join("unex.toml"),
        "assistant = false\ndirectory = \"coqui_access_system\"\n[directory_config]\n\
         pam_service = \"ai6-test-no-such-service\"\n[[authenticators]]\n\
         provider = \"coqui_access_system\"\n[authenticators.config]\n\
         pam_service = \"ai6-test-no-such-service\"\n",
    )
    .unwrap();
    let mut command = gateway();
    command
        .arg("--config")
        .arg(&config)
        .arg("--plugin-path")
        .arg(&plugins);
    let (listening, said) = listens_on(&mut command, port);
    assert!(listening, "{said}");
    for place in ["unex.authenticators[0]", "unex.directory"] {
        let left_out = format!("{place} (coqui_access_system) is left out");
        assert!(said.contains(&left_out), "{said}");
    }
    assert!(
        said.contains("ai6-test-no-such-service") && said.contains("account_check"),
        "the service and the setting are named: {said}"
    );
}

/// As the Station's: a second gateway that shares the first one's state folder is told so, two
/// gateways of one Registry are not, and an address in use is named with its setting.
#[test]
fn a_second_gateway_is_told_whose_state_folder_it_has_and_which_address_is_taken() {
    let root = tempfile::tempdir().unwrap();
    let state = root.path().join("state");
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = held.local_addr().unwrap().port();
    let install = |name: &str, registry: &str| {
        let dir = root.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("token"), "t".repeat(48)).unwrap();
        std::fs::write(dir.join("unex.toml"), "assistant = false\n").unwrap();
        let config = dir.join("ai6.cfg");
        std::fs::write(
            &config,
            format!(
                "[unex]\nlisten = \"127.0.0.1:{port}\"\npublic_origin = \"https://localhost\"\n\
                 state_dir = {state:?}\nstation_token = {{ provider = \"file\", key = \"token\" }}\n\
                 {KEYS}{registry}"
            ),
        )
        .unwrap();
        make_keys(&config);
        config
    };
    let start = |config: &std::path::Path| {
        let output = gateway()
            .arg("--config")
            .arg(config)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        String::from_utf8(output.stderr).unwrap()
    };
    let first = install("first", "");
    let said = start(&first);
    assert!(!said.contains("was made for"), "{said}");
    assert!(
        said.contains(&format!("cannot listen on 127.0.0.1:{port} ([unex] listen")),
        "{said}"
    );
    let second = install("second", "");
    let said = start(&second);
    assert!(said.contains("was made for the bootstrap file"), "{said}");
    assert!(said.contains(&first.display().to_string()), "{said}");
    assert!(said.contains("[unex] state_dir"), "{said}");
    let said = start(&second);
    assert!(!said.contains("was made for"), "told once: {said}");

    let shared = root.path().join("registry");
    let registry = format!("[registry]\nlocation = {shared:?}\n");
    start(&install("third", &registry));
    let said = start(&install("fourth", &registry));
    assert!(!said.contains("was made for"), "{said}");
}
