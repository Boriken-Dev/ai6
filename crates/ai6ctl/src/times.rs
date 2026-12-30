//! How a time is written for the person at this terminal: this machine's local time, and how far
//! off it is.

use chrono::{DateTime, Local};

/// `secs` in its two largest units: `40 s`, `5 min 3 s`, `2 h 5 min`, `3 d 4 h`.
fn span(secs: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "whole seconds of a span, which is not negative"
    )]
    let secs = secs as u64;
    let (whole, unit, part, small) = match secs {
        0..60 => return format!("{secs} s"),
        60..3600 => (secs / 60, "min", secs % 60, "s"),
        3600..86400 => (secs / 3600, "h", secs % 3600 / 60, "min"),
        _ => (secs / 86400, "d", secs % 86400 / 3600, "h"),
    };
    if part == 0 {
        format!("{whole} {unit}")
    } else {
        format!("{whole} {unit} {part} {small}")
    }
}

/// `at` (Unix seconds) as `2026-12-30 14:05, in 2 h 5 min` or `…, 5 min ago`.
pub(crate) fn when(now: f64, at: f64) -> String {
    #[expect(clippy::cast_possible_truncation, reason = "whole seconds of a date")]
    let date = DateTime::from_timestamp(at as i64, 0).map_or_else(
        || format!("{at:.0}"),
        |utc| {
            utc.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        },
    );
    if at > now {
        format!("{date}, in {}", span(at - now))
    } else {
        format!("{date}, {} ago", span(now - at))
    }
}

/// `text` with each time the wire wrote as a number said with [`when`].
pub(crate) fn local_times(now: f64, text: &str) -> String {
    ai6::wire::times::with_times(text, |at| when(now, at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;

    #[test]
    fn a_reasons_time_reads_as_local_time_and_how_long_until_then() {
        let now = 1_790_000_000.0;
        let reason = format!(
            "no account with headroom in pools team; the first limit resets at {}",
            ai6::wire::times::moment(now + 7500.0)
        );
        let shown = local_times(now, &reason);
        // The date is this machine's zone's; what is around it is not.
        let date = Local::now()
            .timezone()
            .from_utc_datetime(
                &DateTime::from_timestamp(1_790_007_500, 0)
                    .unwrap()
                    .naive_utc(),
            )
            .format("%Y-%m-%d %H:%M");
        assert_eq!(
            shown,
            format!(
                "no account with headroom in pools team; the first limit resets at {date}, in 2 h 5 min"
            )
        );
        assert!(!shown.contains("1790007500"));
    }

    #[test]
    fn a_span_says_its_two_largest_units() {
        for (secs, said) in [
            (0.0, "0 s"),
            (59.9, "59 s"),
            (60.0, "1 min"),
            (303.0, "5 min 3 s"),
            (7500.0, "2 h 5 min"),
            (273_600.0, "3 d 4 h"),
        ] {
            assert_eq!(span(secs), said);
        }
        assert!(when(100.0, 40.0).ends_with(", 1 min ago"));
    }
}
