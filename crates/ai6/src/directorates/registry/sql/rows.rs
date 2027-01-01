//! What the rows of record tables share: instants, and the size of a record.

use std::io;

use guatiao::Timestamp;
use serde::Serialize;

use crate::bounds::Limit;
use crate::directorates::registry::store::invalid_data;

/// `at`, in Unix seconds, as the instant a record table keeps: to the nearest microsecond, a tie
/// going to the even one.
pub(super) fn instant(at: f64) -> io::Result<Timestamp> {
    rounded(at, 1_000_000)
}

/// `at`, in Unix seconds, as an instant to the nanosecond, which gives the same double back
/// ([`seconds`]) for a time of this century. For a column that is a limit of a permission, where a
/// microsecond more or less changes an answer, or that is compared with a time kept elsewhere.
pub(super) fn exact(at: f64) -> io::Result<Timestamp> {
    rounded(at, 1_000_000_000)
}

/// The last second of the years kept.
const LAST: i64 = 253_402_300_799;

/// The end of something, as [`exact`]: one past the years kept is the last second of them, since
/// neither comes.
pub(super) fn end(at: f64) -> io::Result<Timestamp> {
    #[expect(clippy::cast_precision_loss, reason = "exact: 38 bits")]
    let last = LAST as f64;
    if at.is_finite() && at > last {
        return never();
    }
    exact(at)
}

/// The end of something that has none: the last second of the years kept.
pub(super) fn never() -> io::Result<Timestamp> {
    Timestamp::from_unix(LAST, 0)
        .map_err(|_| invalid_data("a time is outside the years 0000 to 9999"))
}

/// The end a row keeps, in Unix seconds, or `None` for [`never`].
pub(super) fn end_of(kept: Timestamp) -> Option<f64> {
    never()
        .is_ok_and(|never| kept != never)
        .then(|| seconds(kept))
}

/// `at` to the nearest of `parts` of a second, a divisor of 1e9, a tie going to the even one.
fn rounded(at: f64, parts: u32) -> io::Result<Timestamp> {
    let refused = || invalid_data("a time is outside the years 0000 to 9999");
    // Exact in a double, as is the part below the second.
    let seconds = at.floor();
    if !seconds.is_finite() || seconds.abs() >= 1e12 {
        return Err(refused());
    }
    let part = ((at - seconds) * f64::from(parts)).round_ties_even();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole number of seconds below 1e12, and 0 to `parts` parts"
    )]
    let (seconds, part) = (seconds as i64, part as u32);
    let carried = part / parts;
    Timestamp::from_unix(
        seconds + i64::from(carried),
        (part - carried * parts) * (1_000_000_000 / parts),
    )
    .map_err(|_| refused())
}

/// `at`, in Unix seconds, as the instant to compare kept ones with. A double that is a kept
/// instant's own is that instant; any other is taken to the nanosecond, so that a time which came
/// from elsewhere keeps its side of the instants beside it instead of being rounded onto one.
pub(super) fn moment(at: f64) -> io::Result<Timestamp> {
    let near = instant(at)?;
    if seconds(near).total_cmp(&at).is_eq() {
        return Ok(near);
    }
    let whole = at.floor();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "`instant` took it: whole seconds below 1e12, and less than 1e9 nanoseconds"
    )]
    let (whole, nanos) = (whole as i64, ((at - whole) * 1e9) as u32);
    Timestamp::from_unix(whole, nanos.min(999_999_999))
        .map_err(|_| invalid_data("a time is outside the years 0000 to 9999"))
}

/// A time in whole Unix seconds as an instant.
pub(super) fn unix(at: i64) -> io::Result<Timestamp> {
    Timestamp::from_unix(at, 0)
        .map_err(|_| invalid_data("a time is outside the years 0000 to 9999"))
}

/// The place of `at` among instants kept as [`exact`]: one outside the years kept stands at the end
/// of them it is past.
pub(super) fn place(at: f64) -> Timestamp {
    let first = Timestamp::from_unix(-62_167_219_200, 0);
    let last = Timestamp::from_unix(253_402_300_799, 999_999_999);
    exact(at).unwrap_or_else(|_| {
        if at < 0.0 { first } else { last }.expect("both ends are of the years kept")
    })
}

/// An instant a record table keeps, in Unix seconds.
pub(super) fn seconds(at: Timestamp) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "seconds of the years 0 to 9999")]
    let whole = at.seconds() as f64;
    whole + f64::from(at.nanoseconds()) / 1e9
}

/// A count as the database keeps it: one past what it can is the most it can.
pub(super) fn kept(count: u64) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// A count the database keeps.
pub(super) fn count(kept: i64) -> io::Result<u64> {
    u64::try_from(kept).map_err(|_| invalid_data("a count is below zero"))
}

/// Why a stored text is no record: where it stops reading, and nothing of what it says, which may
/// be a secret.
pub(super) fn unread(what: &str, error: &serde_json::Error) -> io::Error {
    invalid_data(format!(
        "it does not read as {what} (column {})",
        error.column()
    ))
}

/// Whether `value` is within `limit` bytes of JSON, the form the file Registry writes and the
/// limit counts. Counted as it is written: nothing is kept of it.
pub(super) fn bounded(value: &impl Serialize, limit: Limit) -> io::Result<bool> {
    struct Count(usize);
    impl io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    serde_json::to_writer(&mut count, value).map_err(io::Error::other)?;
    Ok(limit.allows(count.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_instant_is_kept_to_the_nearest_microsecond_and_reads_back_as_itself() {
        for (at, seconds_, nanos) in [
            (0.0, 0, 0),
            (100.5, 100, 500_000_000),
            (1_766_000_000.123_456, 1_766_000_000, 123_456_000),
            (1_766_000_000.999_999_9, 1_766_000_001, 0),
            (-1.5, -2, 500_000_000),
            (1_766_000_000.007_812_5, 1_766_000_000, 7_812_000),
        ] {
            let kept = instant(at).unwrap();
            assert_eq!(
                (kept.seconds(), kept.nanoseconds()),
                (seconds_, nanos),
                "{at}"
            );
            // What is read back is kept as the same instant, however often it goes around.
            assert_eq!(instant(seconds(kept)).unwrap(), kept, "{at}");
        }
        for micros in (0..1_000_000).step_by(977) {
            let kept = Timestamp::from_unix(1_766_000_123, micros * 1_000).unwrap();
            assert_eq!(instant(seconds(kept)).unwrap(), kept);
        }
        for bad in [f64::NAN, f64::INFINITY, 1e13, -1e13, 253_402_300_800.0] {
            assert_eq!(instant(bad).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn an_exact_instant_reads_back_as_the_double_it_was() {
        let mut at = 1_766_000_000.123_456_7_f64;
        for _ in 0..5_000 {
            assert_eq!(seconds(exact(at).unwrap()).to_bits(), at.to_bits(), "{at}");
            // The next double, a quarter of a microsecond on, is another instant.
            assert!(exact(at.next_up()).unwrap() > exact(at).unwrap());
            at = at.next_up() + 0.000_61;
        }
        for at in [0.0, 1_000.1, 1_800_000_000.0, 4_102_444_799.999_999_5] {
            assert_eq!(seconds(exact(at).unwrap()).to_bits(), at.to_bits(), "{at}");
        }
        assert!(exact(f64::NAN).is_err());
    }

    #[test]
    fn an_end_past_the_years_kept_is_the_last_second_of_them() {
        let last = end(1e12).unwrap();
        assert_eq!(end(1.8e19).unwrap(), last);
        assert_eq!(end(seconds(last)).unwrap(), last);
        assert_eq!(
            end(1_766_000_000.5).unwrap(),
            exact(1_766_000_000.5).unwrap()
        );
        assert!(end(f64::INFINITY).is_err() && end(f64::NAN).is_err());
    }

    #[test]
    fn a_time_from_elsewhere_keeps_its_side_of_a_kept_instant() {
        let kept = instant(1_766_000_000.123_457).unwrap();
        // The double a reader was given of a kept instant is that instant.
        assert_eq!(moment(seconds(kept)).unwrap(), kept);
        // One 0.3 microseconds before it is before it, though it rounds onto it.
        let before = 1_766_000_000.123_456_7;
        assert_eq!(instant(before).unwrap(), kept);
        assert!(moment(before).unwrap() < kept);
        assert!(moment(1_766_000_000.123_457_4).unwrap() > kept);
    }

    #[test]
    fn a_record_is_counted_as_the_json_the_file_registry_writes() {
        let value = serde_json::json!({"a": "é", "b": [1, 2]});
        let length = serde_json::to_vec(&value).unwrap().len();
        assert!(bounded(&value, Limit::at(length as u64)).unwrap());
        assert!(!bounded(&value, Limit::at(length as u64 - 1)).unwrap());
    }
}
