//! A charge's notice or flag is one Report per subject.
//!
//! `notify_person` and `raise_flag` take an optional `subject`: the key of what the notice is
//! about. Left out it is derived from the kind, the scope and the condition the notice names, or,
//! with no condition, from the words of its title with the digits taken out, so "backlog reached
//! 98" and "backlog reached 99" are one subject. While a Report of the subject is open in the
//! scope, a new call updates it (its title and text now, how many times it was reported and when
//! last) instead of filing another; once it is assessed or closed, the next call files a new one.

use super::super::{DaemonState, unix_now};
use crate::directorates::m::reports::ReportFiling;
use crate::directorates::registry::reports::{
    Report, ReportCondition, ReportFiler, ReportFilter, ReportScope, ReportState,
};

/// What a charge says in a notice or a flag, beside the Report's own words.
#[derive(Debug, Default)]
pub(in crate::station::server) struct Notice {
    /// The Report's words and markings.
    pub(in crate::station::server) filing: ReportFiling,
    /// What it is about; derived when left out.
    pub(in crate::station::server) subject: Option<String>,
    /// The condition AI6 tracks that it is about, which closes it when it clears.
    pub(in crate::station::server) condition: Option<ReportCondition>,
}

impl Notice {
    /// A notice from the tool's arguments: `condition` is parsed, and refused when it is not one.
    pub(in crate::station::server) fn new(
        filing: ReportFiling,
        subject: Option<String>,
        condition: Option<&str>,
    ) -> Result<Self, String> {
        let condition = condition
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::parse)
            .transpose()?;
        let subject = subject
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty());
        Ok(Self {
            filing,
            subject,
            condition,
        })
    }
}

/// What filing a notice did.
#[derive(Debug)]
pub(in crate::station::server) struct Placed {
    /// The Report's ID.
    pub(in crate::station::server) id: String,
    /// Its scope.
    pub(in crate::station::server) scope: String,
    /// Whether an open Report of the subject was updated rather than a new one filed.
    pub(in crate::station::server) updated: bool,
    /// How many times the subject was reported while this Report was open.
    pub(in crate::station::server) occurrences: u32,
    /// The subject it is kept under.
    pub(in crate::station::server) subject: String,
}

/// The key of a notice's subject: its kind, its scope and the condition it names, or its title's
/// words without digits when it names none.
pub(in crate::station::server) fn subject_of(
    kind: &str,
    scope: &ReportScope,
    condition: Option<&ReportCondition>,
    title: &str,
) -> String {
    match condition {
        Some(condition) => format!("{kind}|{scope}|{condition}"),
        None => {
            let words: Vec<String> = title
                .split(|c: char| !c.is_alphanumeric())
                .map(|word| {
                    word.chars()
                        .filter(|c| !c.is_ascii_digit())
                        .collect::<String>()
                        .to_lowercase()
                })
                .filter(|word| !word.is_empty())
                .collect();
            format!("{kind}|{scope}|{}", words.join(" "))
        }
    }
}

/// Files `notice` in `scope` as the charge `by` kept by `agent`, or updates the open Report of its
/// subject there. `audit` writes the audit record of the act, named for what it is about to do
/// (`filed` or `updated`) and the Report's ID; no record, no act. Blocks on the Registry.
pub(in crate::station::server) fn place(
    state: &DaemonState,
    scope: ReportScope,
    filer: ReportFiler,
    notice: Notice,
    audit: &dyn Fn(&str, &str) -> Result<(), String>,
) -> Result<Placed, String> {
    let now = unix_now();
    let Notice {
        filing,
        subject,
        condition,
    } = notice;
    let kind = filing.kind.clone().unwrap_or_else(|| "finding".to_owned());
    let subject =
        subject.unwrap_or_else(|| subject_of(&kind, &scope, condition.as_ref(), &filing.title));
    let held = state
        .intake
        .reports(
            &ReportFilter::all()
                .in_scope(scope.clone())
                .in_state(ReportState::Open),
        )
        .map_err(|error| format!("the open Reports were not read: {error}"))?
        .into_iter()
        .find(|report| {
            report.subject.as_deref() == Some(subject.as_str())
                && matches!(report.filer, ReportFiler::Charge { .. })
        });
    if let Some(held) = held {
        audit("updated", &held.id)?;
        let mut change = |report: &mut Report| {
            if report.state != ReportState::Open {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "the report is no longer open",
                ));
            }
            report.title.clone_from(&filing.title);
            report.text.clone_from(&filing.text);
            if let Some(severity) = filing
                .severity
                .as_deref()
                .and_then(|word| word.parse().ok())
            {
                report.severity = severity;
            }
            report.occurrences = report.occurrences.saturating_add(1);
            report.last_reported = Some(now);
            report.updated = now;
            if condition.is_some() {
                report.condition.clone_from(&condition);
            }
            Ok(())
        };
        let changed = state
            .intake
            .change_report(&held.id, &mut change)
            .map_err(|error| format!("the notice was not updated: {error}"))?;
        return Ok(Placed {
            id: changed.id,
            scope: changed.scope.to_string(),
            updated: true,
            occurrences: changed.occurrences,
            subject,
        });
    }
    let mut report = filing.into_report(
        scope,
        filer,
        [],
        now,
        &state.intake.limits().reports,
        &state
            .config
            .report_settings()
            .unwrap_or_else(|_| state.roster.settings().reports.clone()),
    )?;
    report.subject = Some(subject.clone());
    report.condition = condition;
    audit("filed", &report.id)?;
    state
        .intake
        .file_report(&report)
        .map_err(|error| format!("the notice was not filed: {error}"))?;
    Ok(Placed {
        id: report.id,
        scope: report.scope.to_string(),
        updated: false,
        occurrences: 1,
        subject,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_that_counts_up_is_one_subject() {
        let scope = ReportScope::M;
        let a = subject_of(
            "charge-notice",
            &scope,
            None,
            "Unassessed report backlog reached 98",
        );
        let b = subject_of(
            "charge-notice",
            &scope,
            None,
            "Unassessed report backlog reached 104",
        );
        assert_eq!(a, b);
        let other = subject_of("charge-notice", &scope, None, "Disk is falling on worker");
        assert_ne!(a, other);
    }

    #[test]
    fn a_condition_is_the_subject_whatever_the_words() {
        let scope = ReportScope::M;
        let condition: ReportCondition = "station-dark:worker".parse().unwrap();
        let a = subject_of("flag", &scope, Some(&condition), "Worker is dark");
        let b = subject_of(
            "flag",
            &scope,
            Some(&condition),
            "Still no word from worker",
        );
        assert_eq!(a, b);
    }

    #[test]
    fn a_condition_is_one_of_the_tracked_ones() {
        for text in [
            "station-dark:a",
            "charge-lapsed:operation:G",
            "charge-failed:station:a",
            "source-poll-frozen:G/tracker",
            "station-health:a:memory",
            "station-health:a:degraded:library",
        ] {
            let parsed: ReportCondition = text.parse().unwrap();
            assert_eq!(parsed.to_string(), text);
        }
        for text in [
            "",
            "disk",
            "station-health:a:disk",
            "station-dark:",
            "bogus:x",
        ] {
            assert!(text.parse::<ReportCondition>().is_err(), "{text}");
        }
    }
}
