//! A request that a Station read an account's usage now, as it waits in the Registry: the gateway
//! reaches no Station, so a person's ask is a record a Station holding the account answers.

use std::io;

use crate::bounds::Limit;
use crate::directorates::registry::accounts::{AccountRef, UsageRequest};
use crate::directorates::registry::backend::RegistryBackend;

/// Who a reading that no person asked for is recorded as made by.
pub const STATION_CHECK: &str = "station";

/// Whether an account whose last reading is `request` is to be read again: none was made, or the
/// last was `every` seconds or more before `now`. A request that waits is a person's, and a
/// Station answers it as one.
pub fn check_due(request: Option<&UsageRequest>, every: f64, now: f64) -> bool {
    request.is_none_or(|request| {
        !request.waits() && request.done_at.unwrap_or(request.at) + every <= now
    })
}

/// Takes the reading of `account` that is due on the timer: of the Stations that ask, one gets
/// `true` and reads it.
///
/// # Errors
///
/// When the Registry cannot be written.
pub fn claim_check(
    registry: &dyn RegistryBackend,
    account: &AccountRef,
    every: f64,
    now: f64,
) -> io::Result<bool> {
    let mut claimed = false;
    registry.change_usage_request(account, &mut |request| {
        claimed = check_due(request.as_ref(), every, now);
        if claimed {
            let mut check = UsageRequest::new(STATION_CHECK, now);
            check.done_at = Some(now);
            *request = Some(check);
        }
    })?;
    Ok(claimed)
}

/// Records how a reading of `account` made at `at` went, unless a person's request waits:
/// [`answer`] records that one.
///
/// # Errors
///
/// When the Registry cannot be written.
pub fn checked(
    registry: &dyn RegistryBackend,
    account: &AccountRef,
    at: f64,
    result: &str,
    chars: Limit,
) -> io::Result<()> {
    let (result, truncated) = shortened(result, chars);
    registry.change_usage_request(account, &mut |request| {
        if !request.as_ref().is_some_and(UsageRequest::waits) {
            let mut check = UsageRequest::new(STATION_CHECK, at);
            check.done_at = Some(at);
            check.result = Some(result.clone());
            check.truncated = truncated;
            *request = Some(check);
        }
    })?;
    Ok(())
}

/// `result` with no control characters and at most `chars` characters, and how many were left out.
fn shortened(result: &str, chars: Limit) -> (String, u64) {
    let flat: Vec<char> = result.chars().filter(|each| !each.is_control()).collect();
    let kept = chars.or_max().min(flat.len());
    let cut = (flat.len() - kept) as u64;
    (flat.into_iter().take(kept).collect(), cut)
}

/// Records that `by` asked for `account`'s usage at `now`. A request no Station has answered is
/// kept as it is, so a burst of asks is one; the request now on record.
///
/// # Errors
///
/// When the Registry cannot be written.
pub fn request(
    registry: &dyn RegistryBackend,
    account: &AccountRef,
    by: &str,
    now: f64,
) -> io::Result<UsageRequest> {
    let held = registry.change_usage_request(account, &mut |request| {
        if !request.as_ref().is_some_and(UsageRequest::waits) {
            *request = Some(UsageRequest::new(by, now));
        }
    })?;
    held.ok_or_else(|| io::Error::other("the request was not recorded"))
}

/// Records that a Station answered the request made at `asked_at`, with `result`, a line that
/// names no credential. A request made again since is left waiting; times match to the millisecond,
/// since the Registry keeps them as JSON numbers. At most `chars` characters of `result` are kept
/// (`[accounts] usage_result_chars`); the request says how many were left out.
///
/// # Errors
///
/// When the Registry cannot be written.
pub fn answer(
    registry: &dyn RegistryBackend,
    account: &AccountRef,
    asked_at: f64,
    done_at: f64,
    result: &str,
    chars: Limit,
) -> io::Result<()> {
    let (result, cut) = shortened(result, chars);
    registry.change_usage_request(account, &mut |request| {
        if let Some(request) = request
            && request.waits()
            && (request.at - asked_at).abs() < 0.001
        {
            request.done_at = Some(done_at);
            request.result = Some(result.clone());
            request.truncated = cut;
        }
    })?;
    Ok(())
}
