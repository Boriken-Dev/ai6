//! A moment inside a sentence that crosses the wire: the number, marked so whoever shows the
//! sentence can say it in the reader's own time.

/// What follows the number.
const MARK: &str = " (Unix seconds)";

/// `at` as a sentence for a person carries it: `1790000000 (Unix seconds)`.
///
/// Only the reader's machine knows the reader's zone and how long is left, so whoever shows the
/// sentence rewrites it with [`with_times`].
#[must_use]
pub fn moment(at: f64) -> String {
    format!("{at:.0}{MARK}")
}

/// `text` with each [`moment`] in it as `show` words it.
///
/// ```
/// use ai6::wire::times::{moment, with_times};
///
/// let reason = format!("its limit resets at {}, not before", moment(60.0));
/// assert_eq!(
///     with_times(&reason, |at| format!("minute {}", at / 60.0)),
///     "its limit resets at minute 1, not before"
/// );
/// ```
#[must_use]
pub fn with_times(text: &str, show: impl Fn(f64) -> String) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(end) = rest.find(MARK) {
        let before = &rest[..end];
        let digits = before.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        match before[digits..].parse::<u32>() {
            Ok(at) => {
                shown.push_str(&before[..digits]);
                shown.push_str(&show(f64::from(at)));
            }
            Err(_) => shown.push_str(&rest[..end + MARK.len()]),
        }
        rest = &rest[end + MARK.len()..];
    }
    shown.push_str(rest);
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_moment_is_rewritten_and_nothing_else() {
        let show = |at: f64| format!("<{at}>");
        assert_eq!(moment(1_790_000_000.4), "1790000000 (Unix seconds)");
        let text = format!("é{} then {}.", moment(5.0), moment(7.0));
        assert_eq!(with_times(&text, show), "é<5> then <7>.");
        for kept in [
            "",
            "exit 137, 4000 tokens",
            "oldest first (Unix seconds)",
            "99999999999999 (Unix seconds)",
        ] {
            assert_eq!(with_times(kept, show), kept);
        }
    }
}
