//! Every agent handler of this repository answers for itself what the trait's built-in body answers with a promise.
//!
//! `AgentHandler` has bodies for the methods an older provider does not have. Most of them refuse, which costs a
//! handler that forgets one a feature; the two named here say that a harness is held to something, and a handler that
//! forgot one would promise what nobody checked. What each answers is tested beside it.

use std::path::Path;

const PROMISES: [&str; 2] = ["clearance_refusal", "assistant_tool_limit"];

#[test]
fn every_handler_answers_what_the_built_in_body_would_promise_for_it() {
    let agents = Path::new(env!("CARGO_MANIFEST_DIR")).join("../providers/agents");
    let mut handlers = Vec::new();
    let mut silent = Vec::new();
    for entry in std::fs::read_dir(&agents).unwrap() {
        let source = entry.unwrap().path().join("src/lib.rs");
        let Ok(text) = std::fs::read_to_string(&source) else {
            continue;
        };
        let Some((_, body)) = text.split_once("impl AgentHandler for ") else {
            continue;
        };
        let body = body.split("\n}\n").next().unwrap();
        handlers.push(source.display().to_string());
        for name in PROMISES {
            if !body.contains(&format!("fn {name}(")) {
                silent.push(format!("{} does not answer {name}", source.display()));
            }
        }
    }
    assert!(handlers.len() >= 4, "{handlers:?}");
    assert!(silent.is_empty(), "{}", silent.join("\n"));
}
