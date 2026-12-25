//! The words that judge a setting, where the policy a person chose does that, only go down.
//!
//! `tools/retired_words_allow.txt` names, per file, how many lines may still hold one of them;
//! `sh tools/retired_words.sh --counts` counts what the files hold. A file that holds more than its
//! line fails the test, and so does a file that holds fewer: the branch that removed words lowers
//! the line in the same commit, so the list can only shrink and nothing creeps back. The two
//! searches (the verb and its forms, the bare word) are the script's.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

type Counts = BTreeMap<String, usize>;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `path count` lines, comments (`#`) and blank lines left out.
fn parse(text: &str) -> Counts {
    let mut counts = Counts::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (path, count) = line
            .rsplit_once(' ')
            .unwrap_or_else(|| panic!("`{line}` is not `path count`"));
        let count = count
            .parse()
            .unwrap_or_else(|_| panic!("`{line}`: the count is not a number"));
        assert!(
            counts.insert(path.to_string(), count).is_none(),
            "{path} is listed twice"
        );
    }
    counts
}

/// One sentence per file whose count is not its allowance.
fn differences(found: &Counts, allowed: &Counts) -> Vec<String> {
    let mut out = Vec::new();
    for (path, &have) in found {
        match allowed.get(path) {
            None => out.push(format!(
                "{path} holds {have} line(s) of the retired words and is not in the list: reword them"
            )),
            Some(&may) if have > may => out.push(format!(
                "{path} holds {have} line(s) of the retired words, the list allows {may}: reword the new ones"
            )),
            Some(&may) if have < may => out.push(format!(
                "{path} holds {have} line(s) of the retired words, the list allows {may}: lower its line to {have}"
            )),
            Some(_) => {}
        }
    }
    for (path, &may) in allowed {
        if !found.contains_key(path) {
            out.push(format!(
                "{path} holds none of the retired words, the list allows {may}: delete its line"
            ));
        }
    }
    out
}

#[test]
fn retired_words_do_not_grow() {
    let root = root();
    let output = match Command::new("sh")
        .arg(root.join("tools/retired_words.sh"))
        .arg("--counts")
        .output()
    {
        Ok(output) => output,
        Err(error) => {
            eprintln!("skipped: `sh` does not start here ({error})");
            return;
        }
    };
    assert!(
        output.status.success(),
        "tools/retired_words.sh failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let found = parse(&String::from_utf8_lossy(&output.stdout));
    let allowed = parse(
        &std::fs::read_to_string(root.join("tools/retired_words_allow.txt"))
            .expect("tools/retired_words_allow.txt"),
    );
    let differences = differences(&found, &allowed);
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn a_file_over_its_allowance_or_under_it_is_reported() {
    let allowed = parse("# a list\na.rs 2\nb.rs 1\nc.rs 3\n\nd.rs 1\n");
    let found = parse("a.rs 3\nb.rs 1\nc.rs 1\ne.rs 1\n");
    let said = differences(&found, &allowed);
    assert_eq!(
        said,
        [
            "a.rs holds 3 line(s) of the retired words, the list allows 2: reword the new ones",
            "c.rs holds 1 line(s) of the retired words, the list allows 3: lower its line to 1",
            "e.rs holds 1 line(s) of the retired words and is not in the list: reword them",
            "d.rs holds none of the retired words, the list allows 1: delete its line",
        ]
    );
    assert!(differences(&allowed, &allowed).is_empty());
}
