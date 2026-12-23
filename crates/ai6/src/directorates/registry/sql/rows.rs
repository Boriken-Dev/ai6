//! What the rows of record tables share: instants, and the size of a record.

use std::io;

use guatiao::Timestamp;
use serde::Serialize;

use crate::bounds::Limit;
use crate::directorates::registry::store::invalid_data;

/// `at`, in Unix seconds, as the instant a record table keeps: to the nearest microsecond, a tie
/// going to the even one.
pub(super) fn instant(at: f64) -> io::Result<Timestamp> {
    let refused = || invalid_data("a time is outside the years 0000 to 9999");
    // Exact in a double, as is the part below the second.
    let seconds = at.floor();
    if !seconds.is_finite() || seconds.abs() >= 1e12 {
        return Err(refused());
    }
    let micros = ((at - seconds) * 1e6).round_ties_even();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole number of seconds below 1e12, and 0 to 1,000,000 microseconds"
    )]
    let (seconds, micros) = (seconds as i64, micros as u32);
    let carried = micros / 1_000_000;
    Timestamp::from_unix(
        seconds + i64::from(carried),
        (micros - carried * 1_000_000) * 1_000,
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

/// An instant a record table keeps, in Unix seconds.
pub(super) fn seconds(at: Timestamp) -> f64 {
    #[expect(clippy::cast_precision_loss, reason = "seconds of the years 0 to 9999")]
    let whole = at.seconds() as f64;
    whole + f64::from(at.nanoseconds()) / 1e9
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
