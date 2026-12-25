//! The words AI6 no longer uses of a setting, which judge it where a policy the person chose does, as a check on
//! text a person reads.
//!
//! A test that shows a message, a log line or a command's output holds none of them calls
//! [`found_in`]. The words are spelled in pieces so that the search of the repository for them
//! (`tools/retired_words.sh`) finds nothing here, and the guard stays in place when the last
//! sentence that used them is gone.

/// The stems: one match covers the verb, its forms and the comparatives.
fn stems() -> [String; 4] {
    [
        ["we", "ak"].concat(),
        ["loo", "sen"].concat(),
        ["loo", "ser"].concat(),
        ["loo", "sest"].concat(),
    ]
}

/// The first retired word `text` holds, in any case.
pub(crate) fn found_in(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    stems()
        .into_iter()
        .find(|stem| lower.contains(stem.as_str()))
}

#[test]
fn text_without_the_words_passes_and_text_with_one_is_named() {
    assert_eq!(found_in("the value differs from its default"), None);
    let [verb, _, comparative, _] = stems();
    assert_eq!(
        found_in(&format!("a Reported {}ening", verb.to_uppercase())),
        Some(verb)
    );
    assert_eq!(found_in(&comparative), Some(comparative));
}
