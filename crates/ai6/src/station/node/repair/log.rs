// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reading a service's log: which of its lines an asker gets, whatever keeps the log.

use serde::{Deserialize, Serialize};

use super::{RepairError, ServiceControl};
use crate::bounds::Limit;
use crate::station::limits::NodeLimits;
use crate::wire::station_host::{LOG_LINES, LogRead, LogUnit};

/// What `logs` read.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogsReport {
    /// The unit whose log it is.
    pub unit: String,
    /// How many lines were asked for.
    pub lines: usize,
    /// The lines.
    pub text: String,
    /// It ended before all that was asked was read: at `[node] log_search` lines looked through, or
    /// at half of `[node] host_output` bytes, the oldest lines left out.
    pub truncated: bool,
}

/// The lines a service manager answered with.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogText {
    /// The lines, the oldest first.
    pub text: String,
    /// The search ended before the log did.
    pub truncated: bool,
}

impl LogText {
    /// `text`, all of what was asked for.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            truncated: false,
        }
    }
}

/// How many lines `read` asks for.
pub(super) fn count(read: &LogRead) -> usize {
    usize::try_from(read.lines.unwrap_or(LOG_LINES)).unwrap_or(usize::MAX)
}

/// Reads through `control` the log of the unit `read` names, as `limits` name and bound it.
pub(crate) fn read(
    control: &dyn ServiceControl,
    limits: &NodeLimits,
    read: &LogRead,
) -> Result<LogsReport, RepairError> {
    let unit = match read.unit.unwrap_or_default() {
        LogUnit::Station => limits.station_unit_name(),
        LogUnit::Node => limits.node_unit_name(),
    };
    let found = control.logs(unit, read).map_err(RepairError::failed)?;
    // Half: the text travels in JSON, whose escapes need room in the same output.
    let most = limits.host_output.or_max() / 2;
    let kept = end_of(&found.text, most);
    Ok(LogsReport {
        unit: unit.to_owned(),
        lines: count(read),
        truncated: found.truncated || kept.len() < found.text.len(),
        text: kept.to_owned(),
    })
}

/// The whole lines at the end of `text` that fit `most` bytes; the end of the last line when it
/// alone is longer.
fn end_of(text: &str, most: usize) -> &str {
    if text.len() <= most {
        return text;
    }
    let mut from = text.len() - most;
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let kept = &text[from..];
    match kept.trim_end_matches('\n').find('\n') {
        Some(line) => &kept[line + 1..],
        None => kept,
    }
}

/// Picks what `read` asks for out of a log read from its end: at most its count of lines, those that
/// hold its text, those not older than `after` by `written`, looking through `search` lines at most
/// for a text. A line that says no time belongs to the one before it that does.
pub(super) fn pick(
    newest_first: impl Iterator<Item = String>,
    read: &LogRead,
    search: Limit,
    (after, written): (Option<f64>, impl Fn(&str) -> Option<f64>),
) -> LogText {
    let want = count(read);
    let text = read.contains.as_deref().map(str::to_lowercase);
    let search = text.as_ref().and(search.get());
    let mut kept: Vec<String> = Vec::new();
    // The lines kept up to the last one that said its time.
    let mut dated = 0;
    let mut truncated = false;
    for (seen, line) in (0_u64..).zip(newest_first) {
        if kept.len() >= want && dated == kept.len() {
            break;
        }
        if search.is_some_and(|most| seen >= most) {
            truncated = true;
            break;
        }
        let at = after.and_then(|after| written(&line).map(|at| at >= after));
        if at == Some(false) {
            kept.truncate(dated);
            break;
        }
        if text
            .as_ref()
            .is_none_or(|text| line.to_lowercase().contains(text))
        {
            kept.push(line);
        }
        if at.is_some() || after.is_none() {
            dated = kept.len();
        }
    }
    kept.truncate(want);
    kept.reverse();
    LogText {
        text: kept.join("\n"),
        truncated,
    }
}

/// When a line of a log file was written, as Unix seconds: the RFC 3339 time it begins with, behind
/// the colour a terminal's writer puts there.
#[cfg(any(windows, test))]
pub(super) fn stamp(line: &str) -> Option<f64> {
    let line = line
        .strip_prefix('\u{1b}')
        .and_then(|rest| rest.split_once('m'))
        .map_or(line, |(_, rest)| rest);
    let word = line.split([' ', '\u{1b}']).next()?;
    let at = time::OffsetDateTime::parse(word, &time::format_description::well_known::Rfc3339);
    Some(at.ok()?.unix_timestamp_nanos() as f64 / 1e9)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log() -> Vec<String> {
        [
            "2026-12-31T00:00:00Z  INFO ai6: started",
            "2026-12-31T00:01:00Z  WARN ai6: Source G/github failed: 401 Bad credentials",
            "\u{1b}[2m2026-12-31T00:02:00Z\u{1b}[0m ERROR ai6: a fault",
            "    at the second line of it",
            "2026-12-31T00:03:00Z  INFO ai6: polled",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    fn picked(read: &LogRead, search: Limit, after: Option<&str>) -> LogText {
        let after = after.map(|after| stamp(after).unwrap());
        pick(log().into_iter().rev(), read, search, (after, stamp))
    }

    #[test]
    fn a_log_is_read_from_its_end_by_count_by_time_and_by_text() {
        let last = picked(&LogRead::last(2), Limit::UNBOUNDED, None);
        assert_eq!(last.text, log()[3..].join("\n"));
        assert!(!last.truncated);

        // A line without a time goes with the one it belongs to, kept or left out.
        let recent = picked(
            &LogRead::default(),
            Limit::UNBOUNDED,
            Some("2026-12-31T00:02:00Z"),
        );
        assert_eq!(recent.text, log()[2..].join("\n"));
        let newest = picked(
            &LogRead::default(),
            Limit::UNBOUNDED,
            Some("2026-12-31T00:02:30Z"),
        );
        assert_eq!(newest.text, log()[4]);

        let named = LogRead::default().contains(Some("bad CREDENTIALS".to_owned()));
        let found = picked(&named, Limit::UNBOUNDED, None);
        assert_eq!(found.text, log()[1]);
    }

    #[test]
    fn a_search_that_ends_before_the_log_says_so() {
        let named = LogRead::default().contains(Some("credentials".to_owned()));
        let found = picked(&named, Limit::at(3), None);
        assert_eq!((found.text.as_str(), found.truncated), ("", true));
        // The bound is on a search, not on lines asked for.
        let last = picked(&LogRead::last(4), Limit::at(1), None);
        assert_eq!(last.text.lines().count(), 4);
        assert!(!last.truncated);
    }

    #[test]
    fn a_text_too_long_keeps_its_last_whole_lines() {
        assert_eq!(end_of("one\ntwo\nthree\n", 100), "one\ntwo\nthree\n");
        assert_eq!(end_of("one\ntwo\nthree\n", 11), "two\nthree\n");
        assert_eq!(end_of("one\ntwo\nthree\n", 8), "three\n");
        assert_eq!(end_of("a long line", 4), "line");
    }
}
