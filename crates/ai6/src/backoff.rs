//! The wait between tries that grows after each failure and starts again after a success.

use std::time::Duration;

/// A wait that starts at `first`, is multiplied by `factor` after each failure in a row, and stops
/// growing at `longest`. The callers keep their own typed settings and pass the values here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Backoff {
    first: Duration,
    factor: f64,
    longest: Duration,
    failures: u32,
}

impl Backoff {
    /// A backoff that doubles: `first`, twice that, and so on up to `longest`.
    pub const fn doubling(first: Duration, longest: Duration) -> Self {
        Self::new(first, 2.0, longest)
    }

    /// A backoff growing by `factor`, which is finite and not negative.
    pub const fn new(first: Duration, factor: f64, longest: Duration) -> Self {
        Self {
            first,
            factor,
            longest,
            failures: 0,
        }
    }

    /// The wait after `failures` failures in a row: `first` for the first, then each wait is
    /// `factor` times the one before, never past `longest`.
    pub fn wait_after(&self, failures: u32) -> Duration {
        if self.first.is_zero() {
            return Duration::ZERO;
        }
        let steps = i32::try_from(failures.saturating_sub(1)).unwrap_or(i32::MAX);
        let grown = self.first.as_secs_f64() * self.factor.powi(steps);
        Duration::try_from_secs_f64(grown)
            .unwrap_or(Duration::MAX)
            .min(self.longest)
    }

    /// Counts a failure and returns the wait before the next try.
    pub fn next_wait(&mut self) -> Duration {
        self.failures = self.failures.saturating_add(1);
        self.wait_after(self.failures)
    }

    /// Starts again from `first`, as after a success.
    pub fn reset(&mut self) {
        self.failures = 0;
    }

    /// Follows new bounds from the next wait on, keeping the failures counted.
    pub fn retune(&mut self, first: Duration, longest: Duration) {
        self.first = first;
        self.longest = longest;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(waits: &[Duration]) -> Vec<u64> {
        waits.iter().map(Duration::as_secs).collect()
    }

    #[test]
    fn the_waits_double_to_the_longest_and_start_again_after_a_success() {
        let mut backoff = Backoff::doubling(Duration::from_secs(1), Duration::from_secs(10));
        let waits: Vec<_> = (0..6).map(|_| backoff.next_wait()).collect();
        assert_eq!(secs(&waits), [1, 2, 4, 8, 10, 10]);
        backoff.reset();
        assert_eq!(backoff.next_wait(), Duration::from_secs(1));
        assert_eq!(backoff.next_wait(), Duration::from_secs(2));
    }

    #[test]
    fn a_wait_is_known_from_the_count_of_failures_alone() {
        let backoff = Backoff::doubling(Duration::from_secs(5), Duration::from_secs(60));
        assert_eq!(backoff.wait_after(1), Duration::from_secs(5));
        assert_eq!(backoff.wait_after(3), Duration::from_secs(20));
        assert_eq!(backoff.wait_after(u32::MAX), Duration::from_secs(60));
    }

    #[test]
    fn a_factor_other_than_two_grows_by_that_factor() {
        let backoff = Backoff::new(Duration::from_secs(2), 1.5, Duration::from_secs(100));
        assert_eq!(backoff.wait_after(3), Duration::from_secs_f64(4.5));
        let flat = Backoff::new(Duration::from_secs(2), 1.0, Duration::from_secs(100));
        assert_eq!(flat.wait_after(9), Duration::from_secs(2));
        let none = Backoff::new(Duration::ZERO, 1.5, Duration::from_secs(10));
        assert_eq!(none.wait_after(4), Duration::ZERO);
    }

    #[test]
    fn new_bounds_apply_from_the_next_wait_and_keep_the_failures_counted() {
        let mut backoff = Backoff::doubling(Duration::from_secs(1), Duration::from_secs(60));
        backoff.next_wait();
        backoff.next_wait();
        backoff.retune(Duration::from_secs(1), Duration::from_secs(3));
        assert_eq!(backoff.next_wait(), Duration::from_secs(3));
    }
}
