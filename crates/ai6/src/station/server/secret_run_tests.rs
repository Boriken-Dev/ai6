//! A Run's secret tools against a stand-in harness (the test calls the tools the way an Agent's
//! harness would) and a stand-in device (the test answers a prompt the way a person's device does:
//! it checks the Station's key, seals the value to the request's key and signs the answer).

use std::collections::BTreeMap;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use coqui_acp::secret::{
    DEFAULT_LIFETIME, IdentityId, Method, Prover, RequestParams, RequestReply, Sealed, Verifier,
};
use coqui_acp_secrets::{Approval, Decision, Event, Settings};
use serde_json::{Value, json};

use super::secret_prompt_tests::{RUN, Rig, both, quick, real_now, rig, url};
use super::secret_prompts::{
    OpenError, RunSecrets, RunSecretsConfig, SecretRuns, UseApprover, event_row,
};
use crate::directorates::q::sealing::prompts::{self, Answer, Holder};
use crate::directorates::q::sealing::{PromptKey, prompt_answer_message};
use crate::station::limits::SecretPromptLimits;
use crate::wire::secret_prompts::{AcpMessage, Capability};

/// Made-up, with characters every encoding treats differently.
const VALUE: &str = "Tr0ub4dor&3 /x+y=?\u{e9}\"q-stand-in";

/// Every form of a value an accident could print.
fn forms(value: &str) -> Vec<(&'static str, String)> {
    use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
    let json = serde_json::to_string(value).unwrap();
    let hex: String = data_encoding::HEXLOWER.encode(value.as_bytes());
    vec![
        ("raw", value.to_owned()),
        ("base64", STANDARD.encode(value)),
        ("base64 unpadded", STANDARD_NO_PAD.encode(value)),
        ("base64url", URL_SAFE.encode(value)),
        ("base64url unpadded", URL_SAFE_NO_PAD.encode(value)),
        ("hex", hex.clone()),
        ("HEX", hex.to_uppercase()),
        ("json", json[1..json.len() - 1].to_owned()),
    ]
}

/// The forms of `value` found in `text`.
fn leaks(text: &str, value: &str) -> Vec<&'static str> {
    forms(value)
        .into_iter()
        .filter(|(_, form)| text.contains(form.as_str()))
        .map(|(name, _)| name)
        .collect()
}

/// Everything under `dir`, as text, so a record of the Registry is searched byte for byte.
fn files_under(dir: &Path, into: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_under(&path, into);
        } else if let Ok(bytes) = std::fs::read(&path) {
            into.push(String::from_utf8_lossy(&bytes).into_owned());
        }
    }
}

#[test]
fn the_scan_sees_every_form_it_looks_for_and_a_plain_echo_fails_it() {
    // A scan that passes is believed only because it is seen to fail on a planted value.
    for (name, form) in forms(VALUE) {
        let planted = format!("a tool result that echoes {form} back");
        assert!(leaks(&planted, VALUE).contains(&name), "missed {name}");
    }
    assert!(leaks("nothing here", VALUE).is_empty());
}

/// Decides each use as it was told to, and keeps what it was asked.
#[derive(Default)]
struct Scripted {
    decisions: Mutex<VecDeque<Decision>>,
    asked: Mutex<Vec<(String, String)>>,
    waiting: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}

impl UseApprover for Scripted {
    fn decide(&self, approval: &Approval) -> Result<Decision, String> {
        self.asked
            .lock()
            .unwrap()
            .push(super::secret_prompts::describe(
                approval,
                crate::Limit::at(256),
            ));
        let held = self.waiting.lock().unwrap().take();
        if let Some(held) = held {
            let _ = held.recv_timeout(Duration::from_secs(20));
        }
        Ok(self
            .decisions
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Decision::Deny))
    }
}

struct Harness {
    rig: Rig,
    runs: Arc<SecretRuns>,
    approver: Arc<Scripted>,
    audit: Arc<Mutex<Vec<(String, String)>>>,
    station: Arc<PromptKey>,
    working: tempfile::TempDir,
}

fn harness(limits: SecretPromptLimits) -> Harness {
    let rig = rig(limits);
    let working = tempfile::tempdir().unwrap();
    Harness {
        rig,
        runs: Arc::new(SecretRuns::default()),
        approver: Arc::new(Scripted::default()),
        audit: Arc::default(),
        station: Arc::new(PromptKey::generate()),
        working,
    }
}

impl Harness {
    fn config(&self, limits: SecretPromptLimits) -> RunSecretsConfig {
        let relay = self.rig.relay.clone();
        let audit = Arc::clone(&self.audit);
        RunSecretsConfig {
            run_id: RUN.to_owned(),
            roots: vec![self.working.path().to_path_buf()],
            relay: Box::new(move || Ok(relay.clone())),
            key: Arc::clone(&self.station),
            approver: self.approver.clone(),
            limits,
            settings: Settings::default(),
            audit: Arc::new(move |action, target| {
                audit.lock().unwrap().push((action.to_owned(), target));
            }),
        }
    }

    fn attach(&self) {
        self.runs.attach(self.config(quick())).unwrap();
    }

    /// The device of the claimant answers the one request waiting, sealing `secrets`.
    fn answer(&self, device: &PromptKey, plain: &str, secrets: &[(&str, &str)]) -> String {
        let request = self.rig.waiting();
        let prompt = prompts::read_prompt(self.rig.registry.as_ref(), RUN, &request)
            .unwrap()
            .unwrap();
        let params = RequestParams::from_value(
            &serde_json::from_str::<Value>(prompt.message.as_str()).unwrap(),
        )
        .unwrap();
        let key = Arc::new(device_key_copy(device));
        let signer = Arc::clone(&key);
        let prover = Prover::signing(key.public_key().spki().to_vec(), move |message| {
            signer
                .sign(message)
                .map_err(|_| coqui_acp::secret::Error::Key("the device key cannot sign"))
        })
        .unwrap();
        let station = IdentityId::of(self.station.public_key().spki());
        let verifier = Verifier::builder(prover.id())
            .trust_spki(self.station.public_key().spki())
            .build();
        let now = real_now() as u64;
        let collector = verifier
            .collector(
                &station,
                Method::Request,
                &params.context,
                &params.recipient,
                now,
            )
            .unwrap();
        let sealed: BTreeMap<String, Sealed> = secrets
            .iter()
            .map(|(name, value)| ((*name).to_owned(), collector.seal(name, value).unwrap()))
            .collect();
        let auth = collector
            .authenticate(&prover, plain, &sealed, now, DEFAULT_LIFETIME)
            .unwrap();
        let reply = RequestReply::Accept {
            plain: plain.to_owned(),
            sealed,
            auth,
        };
        let text = reply.to_value().to_string();
        let signature = device
            .sign(&prompt_answer_message(
                RUN,
                &request,
                prompt.generation,
                &text,
            ))
            .unwrap();
        prompts::store_answer(
            self.rig.registry.as_ref(),
            RUN,
            &request,
            &Answer {
                answer: AcpMessage::from_text(text.clone()).unwrap(),
                generation: prompt.generation,
                signature: url(&signature),
                answered: self.rig.now(),
            },
            ("operator-007", self.rig.now()),
            &|_| false,
        )
        .unwrap();
        text
    }

    /// Every text this test produced that a secret could leak into: the Registry's files, the
    /// audit rows, and the wire text of an answer.
    fn corpus(&self, results: &[String], wire: &[String]) -> Vec<String> {
        let mut texts = Vec::new();
        files_under(self.rig._directory.path(), &mut texts);
        texts.extend(
            self.audit
                .lock()
                .unwrap()
                .iter()
                .map(|(action, target)| format!("{action} {target}")),
        );
        texts.extend(results.iter().cloned());
        texts.extend(wire.iter().cloned());
        texts.extend(
            self.approver
                .asked
                .lock()
                .unwrap()
                .iter()
                .map(|(target, text)| format!("{target}\n{text}")),
        );
        texts
    }
}

/// `PromptKey` is not `Clone`: the device signs with its own text form.
fn device_key_copy(device: &PromptKey) -> PromptKey {
    PromptKey::from_text(&device.to_text()).unwrap()
}

fn request_args() -> Value {
    json!({
        "message": "The deploy password, please.",
        "schema": {
            "type": "object",
            "properties": {
                "user": {"type": "string"},
                "password": {"type": "string", "writeOnly": true}
            },
            "required": ["user", "password"]
        }
    })
}

/// Calls the tool in a thread, as a harness does, and answers it as the device.
fn request_and_answer(h: &Harness, device: &PromptKey) -> (Value, String) {
    let tools = h.runs.session(RUN).expect("a session is open");
    let args = request_args();
    let call = std::thread::spawn(move || tools.call("secret_request", &args));
    let wire = h.answer(device, r#"{"user":"deploy"}"#, &[("password", VALUE)]);
    let result = call.join().unwrap();
    assert!(!result.is_error, "{}", result.text);
    (serde_json::from_str(&result.text).unwrap(), wire)
}

#[test]
fn secret_request_returns_handles_and_the_value_is_in_no_record() {
    let h = harness(quick());
    let device = PromptKey::generate();
    h.rig.claim("operator-007", &device, both());
    h.attach();
    let (reply, wire) = request_and_answer(&h, &device);
    assert_eq!(reply["status"], "accepted");
    assert_eq!(reply["plain"]["user"], "deploy");
    let handle = reply["handles"]["password"].as_str().unwrap();
    assert!(handle.starts_with("secret_"));
    assert!(reply["handles"].get("user").is_none());
    // Nothing the Station, the Registry or the audit trail holds names the value, in any form.
    let found: Vec<_> = h
        .corpus(&[reply.to_string()], std::slice::from_ref(&wire))
        .iter()
        .flat_map(|text| leaks(text, VALUE))
        .collect();
    assert!(found.is_empty(), "the value leaked as {found:?}");
    // What crossed the pipe is ciphertext.
    assert!(wire.contains("\"values\""), "{wire}");
    assert!(
        h.audit
            .lock()
            .unwrap()
            .iter()
            .any(|(action, target)| action == "secret.stored" && target.contains(handle)),
        "the handle is audited"
    );
}

#[test]
fn a_tool_result_that_echoes_the_value_fails_the_search() {
    let h = harness(quick());
    let device = PromptKey::generate();
    h.rig.claim("operator-007", &device, both());
    h.attach();
    let (reply, wire) = request_and_answer(&h, &device);
    let echoed = format!("{reply} and the agent printed {VALUE}");
    let found: Vec<_> = h
        .corpus(&[echoed], &[wire])
        .iter()
        .flat_map(|text| leaks(text, VALUE))
        .collect();
    assert!(found.contains(&"raw"), "the search missed an echoed value");
}

#[test]
fn an_unclaimed_run_answers_no_one_present_and_writes_wanted() {
    let h = harness(quick());
    h.attach();
    let tools = h.runs.session(RUN).unwrap();
    let result = tools.call("secret_request", &request_args());
    assert!(!result.is_error, "{}", result.text);
    let reply: Value = serde_json::from_str(&result.text).unwrap();
    assert_eq!(reply["status"], "no_one_present");
    assert!(
        prompts::read_wanted(h.rig.registry.as_ref(), RUN, h.rig.now())
            .unwrap()
            .is_some(),
        "the Run is listed for a person to claim"
    );
    assert!(
        prompts::list_prompts(h.rig.registry.as_ref(), RUN, h.rig.now())
            .unwrap()
            .is_empty(),
        "nothing was put to anyone"
    );
}

#[cfg(unix)]
fn echo_command(variable: &str, text: &str) -> Value {
    json!({"handle": null, "env": {"name": variable, "command": ["sh", "-c", text]}})
}

#[cfg(unix)]
fn use_args(handle: &str, variable: &str, text: &str) -> Value {
    let mut args = echo_command(variable, text);
    args["handle"] = json!(handle);
    args
}

#[cfg(unix)]
#[test]
fn secret_use_waits_for_the_person_and_a_refused_use_does_nothing() {
    let h = harness(quick());
    let device = PromptKey::generate();
    h.rig.claim("operator-007", &device, both());
    h.attach();
    let (reply, _) = request_and_answer(&h, &device);
    let handle = reply["handles"]["password"].as_str().unwrap().to_owned();
    let marker = h.working.path().join("ran");
    let text = format!("touch {}", marker.display());
    // Held while the person decides: the call has not returned and nothing ran.
    let (release, held) = std::sync::mpsc::channel();
    *h.approver.waiting.lock().unwrap() = Some(held);
    h.approver
        .decisions
        .lock()
        .unwrap()
        .push_back(Decision::Deny);
    let tools = h.runs.session(RUN).unwrap();
    let args = use_args(&handle, "PW", &text);
    let call = std::thread::spawn(move || tools.call("secret_use", &args));
    std::thread::sleep(Duration::from_millis(300));
    assert!(!call.is_finished(), "the use waits on the person");
    assert!(!marker.exists());
    release.send(()).unwrap();
    let refused = call.join().unwrap();
    assert!(refused.is_error, "{}", refused.text);
    assert!(!marker.exists(), "a refused use runs nothing");
    // The person was shown the whole command and the program it starts.
    let asked = h.approver.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].1.contains("touch"), "{}", asked[0].1);
    assert!(asked[0].1.contains("$PW"), "{}", asked[0].1);
    assert!(asked[0].0.len() <= 256, "the step target is bounded");
}

#[cfg(unix)]
#[test]
fn allowing_for_the_run_lets_the_same_command_run_again_and_a_different_one_asks() {
    let h = harness(quick());
    let device = PromptKey::generate();
    h.rig.claim("operator-007", &device, both());
    h.attach();
    let (reply, _) = request_and_answer(&h, &device);
    let handle = reply["handles"]["password"].as_str().unwrap().to_owned();
    h.approver
        .decisions
        .lock()
        .unwrap()
        .extend([Decision::Session, Decision::Deny]);
    let tools = h.runs.session(RUN).unwrap();
    let same = use_args(&handle, "PW", "true");
    assert!(!tools.call("secret_use", &same).is_error);
    assert!(!tools.call("secret_use", &same).is_error);
    assert_eq!(h.approver.asked.lock().unwrap().len(), 1, "asked once");
    let other = use_args(&handle, "PW", "true && true");
    assert!(tools.call("secret_use", &other).is_error);
    assert_eq!(
        h.approver.asked.lock().unwrap().len(),
        2,
        "a different one asks"
    );
}

#[cfg(unix)]
#[test]
fn a_command_that_echoes_the_value_returns_the_handle() {
    let h = harness(quick());
    let device = PromptKey::generate();
    h.rig.claim("operator-007", &device, both());
    h.attach();
    let (reply, _) = request_and_answer(&h, &device);
    let handle = reply["handles"]["password"].as_str().unwrap().to_owned();
    h.approver
        .decisions
        .lock()
        .unwrap()
        .push_back(Decision::Once);
    let tools = h.runs.session(RUN).unwrap();
    let result = tools.call(
        "secret_use",
        &use_args(&handle, "PW", "printf '%s' \"$PW\""),
    );
    assert!(!result.is_error, "{}", result.text);
    assert!(leaks(&result.text, VALUE).is_empty(), "{}", result.text);
    assert!(
        result.text.contains(&handle),
        "the handle stands for it: {}",
        result.text
    );
}

#[test]
fn secret_show_reaches_only_a_claimant_holding_reveal() {
    let h = harness(quick());
    let device = PromptKey::generate();
    h.rig.claim(
        "operator-007",
        &device,
        Capability {
            request: true,
            show: false,
        },
    );
    h.attach();
    let tools = h.runs.session(RUN).unwrap();
    let names: Vec<String> = tools
        .definitions()
        .iter()
        .map(|t| t.name.to_owned())
        .collect();
    assert!(
        names.iter().any(|name| name == "secret_request"),
        "{names:?}"
    );
    assert!(!names.iter().any(|name| name == "secret_show"), "{names:?}");
    let shown = tools.call(
        "secret_show",
        &json!({"message": "m", "schema": {"type": "object", "properties": {"k": {"type": "string", "writeOnly": true}}}, "secrets": {"k": {"env": "HOME"}}}),
    );
    assert!(shown.is_error, "{}", shown.text);
    // A claimant who holds it is offered the tool.
    h.rig.claim("operator-009", &PromptKey::generate(), both());
    let tools = h.runs.session(RUN).unwrap();
    assert!(
        tools
            .definitions()
            .iter()
            .any(|tool| tool.name == "secret_show")
    );
}

#[test]
fn a_takeover_drops_the_old_claims_handles() {
    let h = harness(quick());
    let (first, second) = (PromptKey::generate(), PromptKey::generate());
    h.rig.claim("operator-007", &first, both());
    h.attach();
    let (reply, _) = request_and_answer(&h, &first);
    let handle = reply["handles"]["password"].as_str().unwrap().to_owned();
    let old = h.runs.session(RUN).unwrap();
    let other = Holder {
        person: "operator-008".to_owned(),
        chain: h.rig.chain("operator-008", &second, 600.0),
        capability: both(),
        since: h.rig.now(),
        seen: h.rig.now(),
    };
    prompts::take_claim(
        h.rig.registry.as_ref(),
        RUN,
        &other,
        true,
        &|_| Ok(true),
        h.rig.now(),
    )
    .unwrap();
    h.approver
        .decisions
        .lock()
        .unwrap()
        .push_back(Decision::Once);
    let fresh = h.runs.session(RUN).unwrap();
    assert_ne!(
        fresh.session_id(),
        old.session_id(),
        "a new claim, a new session"
    );
    assert_eq!(fresh.handle_count(), 0, "the new claim holds nothing");
    // The old claim's handle opens nothing, in the old session or the new one.
    for tools in [&old, &fresh] {
        let result = tools.call(
            "secret_use",
            &json!({"handle": handle, "env": {"name": "PW", "command": ["true"]}}),
        );
        assert!(result.is_error, "{}", result.text);
    }
}

#[test]
fn the_runs_end_drops_every_handle() {
    let h = harness(quick());
    let device = PromptKey::generate();
    h.rig.claim("operator-007", &device, both());
    h.attach();
    let (reply, _) = request_and_answer(&h, &device);
    let handle = reply["handles"]["password"].as_str().unwrap().to_owned();
    let held = h.runs.session(RUN).unwrap();
    assert_eq!(held.handle_count(), 1);
    h.runs.detach(RUN);
    assert!(h.runs.session(RUN).is_none(), "the Run has no session");
    assert_eq!(held.handle_count(), 0, "the secrets were cleared");
    let result = held.call(
        "secret_use",
        &json!({"handle": handle, "env": {"name": "PW", "command": ["true"]}}),
    );
    assert!(result.is_error, "{}", result.text);
    assert!(
        h.audit
            .lock()
            .unwrap()
            .iter()
            .any(|(action, _)| action == "secret.ended"),
        "the end is audited"
    );
    assert_eq!(h.runs.len(), 0);
}

#[test]
fn a_longest_wait_not_below_the_answer_lifetime_is_refused() {
    let h = harness(quick());
    let mut limits = quick();
    limits.longest_wait = crate::bounds::Seconds(Settings::default().answer_lifetime);
    assert!(matches!(
        h.runs.attach(h.config(limits)),
        Err(OpenError::LongestWait { .. })
    ));
    assert_eq!(h.runs.len(), 0);
}

#[test]
fn the_crates_non_default_settings_are_named_for_the_check_in() {
    let mut settings = Settings::default();
    assert!(super::secret_prompts::non_defaults(&settings).is_empty());
    settings.max_handles = 64;
    let named = super::secret_prompts::non_defaults(&settings);
    assert_eq!(named.len(), 1, "{named:?}");
    let line = named[0].line();
    assert!(line.contains("secret_prompts.max_handles"), "{line}");
    assert!(line.contains("64") && line.contains("32"), "{line}");
    assert_eq!(crate::retired_words::found_in(&line), None, "{line}");
}

#[test]
fn a_non_default_secret_setting_is_in_the_check_ins_settings_report() {
    use super::StationConfig;
    use super::settings_report::runtime_notices;
    let root = tempfile::tempdir().unwrap();
    let mut state = super::tests::test_state(root.path(), "", "");
    let quiet = state.config.wire_settings(runtime_notices(&state));
    assert!(
        !quiet
            .notices
            .iter()
            .any(|notice| notice.path.starts_with("secret_prompts.")),
        "the crate's defaults report nothing: {:?}",
        quiet.notices
    );
    let mut raised = Settings::default();
    raised.max_handles = 64;
    state.station = StationConfig::builder()
        .terminal("mock-terminal")
        .secret_settings(raised)
        .build();
    let wire = state.config.wire_settings(runtime_notices(&state));
    let named: Vec<_> = wire
        .notices
        .iter()
        .filter(|notice| notice.path.starts_with("secret_prompts."))
        .map(|notice| notice.line())
        .collect();
    assert_eq!(named.len(), 1, "{:?}", wire.notices);
    assert!(
        named[0].contains("max_handles") && named[0].contains("64"),
        "{named:?}"
    );
}

#[test]
fn a_run_that_ended_opens_no_session_again() {
    // A caller holding the Run's secrets after its end must not bring a session back.
    let h = harness(quick());
    let device = PromptKey::generate();
    h.rig.claim("operator-007", &device, both());
    let run = RunSecrets::open(h.config(quick())).unwrap();
    assert!(run.tools().is_some());
    run.end();
    assert!(
        run.tools().is_none(),
        "an ended Run has no session to renew"
    );
    assert!(
        h.audit
            .lock()
            .unwrap()
            .iter()
            .any(|(action, _)| action == "secret.ended"),
        "the end is audited"
    );
}

#[cfg(unix)]
#[test]
fn a_use_waiting_on_the_person_blocks_no_other_reader_of_the_runs_state() {
    let h = harness(quick());
    let device = PromptKey::generate();
    h.rig.claim("operator-007", &device, both());
    h.attach();
    let (reply, _) = request_and_answer(&h, &device);
    let handle = reply["handles"]["password"].as_str().unwrap().to_owned();
    let (release, held) = std::sync::mpsc::channel();
    *h.approver.waiting.lock().unwrap() = Some(held);
    h.approver
        .decisions
        .lock()
        .unwrap()
        .push_back(Decision::Deny);
    let tools = h.runs.session(RUN).unwrap();
    let args = use_args(&handle, "PW", "true");
    let call = std::thread::spawn(move || tools.call("secret_use", &args));
    // The person is being asked: the use now waits.
    let began = std::time::Instant::now();
    while h.approver.asked.lock().unwrap().is_empty() {
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "the use was never put to the person"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    // Another task reads the Run's state within a short time while the use waits.
    let (read, seen) = std::sync::mpsc::channel();
    let runs = Arc::clone(&h.runs);
    std::thread::spawn(move || {
        let session = runs.session(RUN).is_some();
        let _ = read.send((session, runs.len()));
    });
    let (session, open) = seen
        .recv_timeout(Duration::from_secs(5))
        .expect("a reader of the Run's state waited on a use that waits for the person");
    assert!(session);
    assert_eq!(open, 1);
    // The Run's end does not wait for the person either.
    let (ended, ended_at) = std::sync::mpsc::channel();
    let runs = Arc::clone(&h.runs);
    std::thread::spawn(move || {
        runs.detach(RUN);
        let _ = ended.send(());
    });
    ended_at
        .recv_timeout(Duration::from_secs(5))
        .expect("the Run's end waited on a use that waits for the person");
    assert!(!call.is_finished(), "the use is still waiting");
    release.send(()).unwrap();
    assert!(
        call.join().unwrap().is_error,
        "a use whose Run ended does nothing"
    );
}

#[test]
fn an_event_is_audited_by_name_and_never_with_a_value() {
    let (action, target) = event_row(
        RUN,
        &Event::Stored {
            session_id: "s".to_owned(),
            handle: "secret_ab".to_owned(),
            secret: "password".to_owned(),
        },
    );
    assert_eq!(action, "secret.stored");
    assert_eq!(target, format!("{RUN} secret_ab password"));
}

#[test]
fn a_desk_run_gets_no_secret_tools() {
    use super::secret_prompts::gets_secret_tools;
    assert!(gets_secret_tools("field", false));
    assert!(gets_secret_tools("00", false));
    assert!(!gets_secret_tools("desk", false));
    assert!(!gets_secret_tools("read", false));
    assert!(!gets_secret_tools("field", true), "a Run held to reading");
}
