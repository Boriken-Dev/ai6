//! A charge's notice or flag is one Report per subject.
//!
//! `notify_person` and `raise_flag` take an optional `subject`: the key of what the notice is
//! about. Left out it is derived from the kind, the scope and the condition the notice names, or,
//! with no condition, from the words of its title with the digits taken out, so "backlog reached
//! 98" and "backlog reached 99" are one subject. While a Report of the subject is open in the
//! scope, a new call updates it (its title and text now, how many times it was reported and when
//! last) instead of filing another; once it is assessed or closed, the next call files a new one.
//!
//! A notice that names no condition takes them from the turn it was filed in: the events that woke
//! the charge name the conditions AI6 tracks (a Station gone dark, a charge lapsed or failing, a
//! Source poll frozen), and the notice is tied to each of them it names. It closes itself when the
//! last of them has cleared, and shows which still stand. A notice that names none of them, or
//! only what the turn was not woken by, stays tied to nothing.

#[cfg(any(feature = "cables-mcp", test))]
use super::super::{DaemonState, unix_now};
#[cfg(any(feature = "cables-mcp", test))]
use crate::bounds::Limit;
#[cfg(any(feature = "cables-mcp", test))]
use crate::directorates::m::reports::ReportFiling;
#[cfg(any(feature = "cables-mcp", test))]
use crate::directorates::registry::reports::{
    Report, ReportCondition, ReportFiler, ReportFilter, ReportScope, ReportState,
};

/// The kind of a Report that proposes a charge to a person, who applies or refuses it.
pub(in crate::station::server) const PROPOSAL_KIND: &str = "charge-proposal";

/// The kind of a Report that says an approval a person signed was not enacted.
pub(in crate::station::server) const NOT_ENACTED_KIND: &str = "approval-not-enacted";

/// The kind of the Report M files for a dark Station it healed or tried to; M closes it itself
/// when the Station checks in.
pub(in crate::station::server) const HEAL_KIND: &str = "station-dark";

/// The kinds of Report a charge files that it does not settle by looking again: a person decides
/// them, or the Station closes them. Its timer does not wake it for them.
pub(in crate::station::server) const SETTLED_ELSEWHERE: [&str; 3] =
    [PROPOSAL_KIND, NOT_ENACTED_KIND, HEAL_KIND];

/// What a charge says in a notice or a flag, beside the Report's own words.
#[cfg(any(feature = "cables-mcp", test))]
#[derive(Debug, Default)]
pub(in crate::station::server) struct Notice {
    /// The Report's words and markings.
    pub(in crate::station::server) filing: ReportFiling,
    /// What it is about; derived when left out.
    pub(in crate::station::server) subject: Option<String>,
    /// The condition AI6 tracks that it is about, which closes it when it clears.
    pub(in crate::station::server) condition: Option<ReportCondition>,
}

#[cfg(any(feature = "cables-mcp", test))]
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
#[cfg(any(feature = "cables-mcp", test))]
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
    /// The conditions it is tied to, which close it when the last has cleared.
    pub(in crate::station::server) conditions: Vec<String>,
    /// Those of them that still stand.
    pub(in crate::station::server) standing: Vec<String>,
}

#[cfg(any(feature = "cables-mcp", test))]
impl Placed {
    fn of(report: Report, updated: bool, subject: String) -> Self {
        Self {
            conditions: report.conditions().map(ToString::to_string).collect(),
            standing: report
                .standing_conditions()
                .into_iter()
                .map(ToString::to_string)
                .collect(),
            id: report.id,
            scope: report.scope.to_string(),
            updated,
            occurrences: report.occurrences,
            subject,
        }
    }
}

/// The key of a notice's subject: its kind, its scope and the conditions it names (in order, so
/// the same several are one subject whatever order they were named in), or its title's words
/// without digits when it names none. A long list is kept as its count and a digest, so the key
/// stays within a name's bounds.
#[cfg(any(feature = "cables-mcp", test))]
pub(in crate::station::server) fn subject_of(
    kind: &str,
    scope: &ReportScope,
    conditions: &[ReportCondition],
    title: &str,
    room: Limit,
) -> String {
    match conditions {
        [only] => format!("{kind}|{scope}|{only}"),
        [_, _, ..] => {
            let mut named: Vec<String> = conditions.iter().map(ToString::to_string).collect();
            named.sort();
            named.dedup();
            let joined = named.join("+");
            if room.allows(kind.len() + scope.to_string().len() + joined.len() + 2) {
                format!("{kind}|{scope}|{joined}")
            } else {
                let digest = joined
                    .bytes()
                    .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
                    });
                format!("{kind}|{scope}|{} conditions {digest:016x}", named.len())
            }
        }
        [] => {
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

/// The conditions of `woken_by` that `words` (a notice's subject, title and text) are about: each
/// whose Station, charge or Source is named there, once each, in the order the turn was woken
/// by them. With none named, none: the notice stays tied to nothing rather than to a guess.
#[cfg(any(feature = "cables-mcp", test))]
pub(in crate::station::server) fn about(
    woken_by: &[ReportCondition],
    words: &[&str],
) -> Vec<ReportCondition> {
    let mut named: Vec<ReportCondition> = Vec::new();
    for condition in woken_by {
        let entity = entity_of(condition);
        if words.iter().any(|text| names(text, entity)) && !named.contains(condition) {
            named.push(condition.clone());
        }
    }
    named
}

/// The Station, charge or Source a condition is about.
#[cfg(any(feature = "cables-mcp", test))]
fn entity_of(condition: &ReportCondition) -> &str {
    match condition {
        ReportCondition::StationDark { station }
        | ReportCondition::StationHealth { station, .. } => station,
        ReportCondition::ChargeLapsed { scope } | ReportCondition::ChargeFailed { scope } => scope,
        ReportCondition::SourcePollFrozen { source } => source,
    }
}

/// Whether `text` names `entity` as a whole word, case aside: a Station `a` is not in "away".
pub(super) fn names(text: &str, entity: &str) -> bool {
    if entity.is_empty() {
        return false;
    }
    let (text, entity) = (text.to_lowercase(), entity.to_lowercase());
    let joins = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    text.match_indices(&entity).any(|(at, found)| {
        let before = text[..at].chars().next_back();
        let after = text[at + found.len()..].chars().next();
        !before.is_some_and(joins) && !after.is_some_and(joins)
    })
}

/// The open Report a notice of `kind` and `subject`, naming `conditions`, updates: the charge's
/// own of that subject; failing that, one of the same kind whose conditions had cleared and have
/// come back, which is the same trouble again and not a new Report.
#[cfg(any(feature = "cables-mcp", test))]
fn held_report<'a>(
    open: &'a [Report],
    kind: &str,
    subject: &str,
    conditions: &[ReportCondition],
) -> Option<&'a Report> {
    let by_a_charge = |report: &Report| matches!(report.filer, ReportFiler::Charge { .. });
    open.iter()
        .find(|report| report.subject.as_deref() == Some(subject) && by_a_charge(report))
        .or_else(|| {
            open.iter().find(|report| {
                by_a_charge(report)
                    && report.kind == kind
                    && !conditions.is_empty()
                    && conditions
                        .iter()
                        .all(|tied| report.cleared.iter().any(|done| done.condition == *tied))
            })
        })
}

/// What a notice that names `conditions` does to the tie of the Report it updates: a condition
/// named again stands again, and one the Report already covers is not narrowed to what this
/// notice names. A notice that names none leaves the tie as it is.
#[cfg(any(feature = "cables-mcp", test))]
fn retie(report: &mut Report, conditions: &[ReportCondition]) {
    if conditions.is_empty() {
        return;
    }
    let covered = conditions
        .iter()
        .all(|named| report.conditions().any(|tied| tied == named));
    if !covered {
        report.tie_to(conditions);
    }
    report
        .cleared
        .retain(|done| !conditions.contains(&done.condition));
}

/// Files `notice` in `scope` as the charge `by` kept by `agent`, or updates the open Report of its
/// subject there. `audit` writes the audit record of the act, named for what it is about to do
/// (`filed` or `updated`) and the Report's ID; no record, no act. Blocks on the Registry.
#[cfg(any(feature = "cables-mcp", test))]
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
    let conditions: Vec<ReportCondition> = match condition {
        Some(named) => vec![named],
        None => match &filer {
            ReportFiler::Charge { scope: who, .. } => {
                state.charges.get(who).map_or_else(Vec::new, |live| {
                    about(
                        &live.woken_by(),
                        &[
                            subject.as_deref().unwrap_or_default(),
                            filing.title.as_str(),
                            filing.text.as_str(),
                        ],
                    )
                })
            }
            _ => Vec::new(),
        },
    };
    let subject = subject.unwrap_or_else(|| {
        subject_of(
            &kind,
            &scope,
            &conditions,
            &filing.title,
            state.intake.limits().reports.name_bytes,
        )
    });
    let open = state
        .intake
        .reports(
            &ReportFilter::all()
                .in_scope(scope.clone())
                .in_state(ReportState::Open),
        )
        .map_err(|error| format!("the open Reports were not read: {error}"))?;
    let held = held_report(&open, &kind, &subject, &conditions).cloned();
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
            retie(report, &conditions);
            Ok(())
        };
        let changed = state
            .intake
            .change_report(&held.id, &mut change)
            .map_err(|error| format!("the notice was not updated: {error}"))?;
        return Ok(Placed::of(changed, true, subject));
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
    report.tie_to(&conditions);
    audit("filed", &report.id)?;
    state
        .intake
        .file_report(&report)
        .map_err(|error| format!("the notice was not filed: {error}"))?;
    Ok(Placed::of(report, false, subject))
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
            &[],
            "Unassessed report backlog reached 98",
            Limit::UNBOUNDED,
        );
        let b = subject_of(
            "charge-notice",
            &scope,
            &[],
            "Unassessed report backlog reached 104",
            Limit::UNBOUNDED,
        );
        assert_eq!(a, b);
        let other = subject_of(
            "charge-notice",
            &scope,
            &[],
            "Disk is falling on worker",
            Limit::UNBOUNDED,
        );
        assert_ne!(a, other);
    }

    #[test]
    fn a_condition_is_the_subject_whatever_the_words() {
        let scope = ReportScope::M;
        let condition: ReportCondition = "station-dark:worker".parse().unwrap();
        let tied = std::slice::from_ref(&condition);
        let a = subject_of("flag", &scope, tied, "Worker is dark", Limit::UNBOUNDED);
        let b = subject_of(
            "flag",
            &scope,
            tied,
            "Still no word from worker",
            Limit::UNBOUNDED,
        );
        assert_eq!(a, b);
    }

    fn event(detail: super::super::Detail) -> super::super::ChargeEvent {
        super::super::ChargeEvent::new("health", false, detail)
    }

    fn stuck(condition: &'static str, scope: &str) -> super::super::Detail {
        let stuck = super::super::area::Stuck {
            condition,
            since: 1.0,
            why: "it stopped".to_owned(),
            key: format!("stuck:{condition}:{scope}"),
            view: None,
            charge: Some(scope.to_owned()),
        };
        super::super::Detail::Stuck(super::super::area::stuck_detail(&stuck, 2.0))
    }

    #[test]
    fn the_events_of_a_wake_name_each_tracked_condition_they_carry_once() {
        use super::super::Detail;
        use super::super::detail::Health;
        let dark = || {
            event(Detail::Health(Health::StationDark {
                station: "worker".to_owned(),
                last_check_in: 1.0,
            }))
        };
        let frozen = event(Detail::Health(Health::SourcePollFrozen {
            source: "G/tracker".to_owned(),
            since: 1.0,
            why: "no answer".to_owned(),
            tool: "none",
        }));
        let lapsed = event(stuck("charge-lapsed", "station:worker"));
        let failing = event(stuck("charge-failing", "operation:G"));
        let other = event(stuck("charge-unclaimed", "station:late"));
        let named = super::super::woken_by(&[dark(), dark(), frozen, lapsed, failing, other]);
        let said: Vec<String> = named.iter().map(ToString::to_string).collect();
        assert_eq!(
            said,
            [
                "station-dark:worker",
                "source-poll-frozen:G/tracker",
                "charge-lapsed:station:worker",
                "charge-failed:operation:G"
            ]
        );
    }

    #[test]
    fn a_notice_takes_each_condition_it_is_about_and_nothing_when_it_names_none() {
        let table: [(&str, &[&str], &[&str]); 9] = [
            (
                "station-dark:worker",
                &["Worker is dark", "no check-in"],
                &["station-dark:worker"],
            ),
            (
                "charge-lapsed:station:worker",
                &["The charge", "station:worker lost its lease"],
                &["charge-lapsed:station:worker"],
            ),
            (
                "charge-failed:operation:G",
                &["Charge operation:G keeps failing", ""],
                &["charge-failed:operation:G"],
            ),
            (
                "source-poll-frozen:G/tracker",
                &["Poll", "The poll of G/tracker froze"],
                &["source-poll-frozen:G/tracker"],
            ),
            (
                "station-health:worker:memory",
                &["Memory is low on worker", ""],
                &["station-health:worker:memory"],
            ),
            // A Station that is not the one named, even when it begins with it.
            ("station-dark:a", &["Station away is dark", ""], &[]),
            // Not about any of them.
            (
                "station-dark:worker",
                &["Disk fell on the build host", ""],
                &[],
            ),
            // Two of them named: the notice is about both.
            (
                "station-dark:worker",
                &["worker and edge are dark", ""],
                &["station-dark:worker", "station-dark:edge"],
            ),
            ("station-dark:worker", &["", ""], &[]),
        ];
        for (cause, words, expected) in table {
            let mut woken_by: Vec<ReportCondition> = vec![cause.parse().unwrap()];
            if words[0].contains("edge") {
                woken_by.push("station-dark:edge".parse().unwrap());
            }
            let found: Vec<String> = about(&woken_by, words)
                .iter()
                .map(ToString::to_string)
                .collect();
            assert_eq!(found, expected, "{cause} {words:?}");
        }
        // Two woke it: the one the notice names is its condition, both when it names both, and
        // with neither named it has none.
        let both: Vec<ReportCondition> = ["station-dark:worker", "station-dark:edge"]
            .map(|text| text.parse().unwrap())
            .to_vec();
        assert_eq!(about(&both, &["Worker is dark", ""]), vec![both[0].clone()]);
        assert_eq!(about(&both, &["Edge and worker are dark", ""]), both);
        assert!(about(&both, &["Two Stations went dark at once", ""]).is_empty());
        // A notice with no wake behind it names nothing.
        assert!(about(&[], &["Worker is dark"]).is_empty());
    }

    #[test]
    fn several_conditions_are_one_subject_in_any_order_and_a_long_list_keeps_its_bounds() {
        let scope = ReportScope::M;
        let tied = |texts: &[&str]| -> Vec<ReportCondition> {
            texts.iter().map(|text| text.parse().unwrap()).collect()
        };
        let one = subject_of(
            "flag",
            &scope,
            &tied(&["station-dark:a", "station-dark:b"]),
            "Two are dark",
            Limit::at(256),
        );
        let swapped = subject_of(
            "flag",
            &scope,
            &tied(&["station-dark:b", "station-dark:a"]),
            "They went dark",
            Limit::at(256),
        );
        assert_eq!(one, swapped);
        assert_eq!(one, "flag|m|station-dark:a+station-dark:b");
        let alone = subject_of(
            "flag",
            &scope,
            &tied(&["station-dark:a"]),
            "A is dark",
            Limit::at(256),
        );
        assert_ne!(one, alone);
        let long = subject_of(
            "flag",
            &scope,
            &tied(&["station-dark:a", "station-dark:b"]),
            "Two are dark",
            Limit::at(20),
        );
        assert!(long.starts_with("flag|m|2 conditions "), "{long}");
    }

    fn tied_report(id: &str, subject: &str, tied: &[&str], cleared: &[&str]) -> Report {
        let mut report = Report::new(
            id,
            ReportScope::M,
            "charge-notice",
            crate::directorates::registry::logbook::Severity::Warning,
            "Two are dark",
            "Neither checks in.",
            ReportFiler::Charge {
                agent: "chief".to_owned(),
                scope: "m".to_owned(),
                run: "m".to_owned(),
            },
            1.0,
        );
        report.subject = Some(subject.to_owned());
        let tied: Vec<ReportCondition> = tied.iter().map(|text| text.parse().unwrap()).collect();
        report.tie_to(&tied);
        for text in cleared {
            let condition: ReportCondition = text.parse().unwrap();
            report.cleared.push(
                crate::directorates::registry::reports::ClearedCondition::new(
                    condition,
                    2.0,
                    "checked in",
                ),
            );
        }
        report
    }

    #[test]
    fn the_same_several_conditions_again_update_the_open_report_and_so_does_one_that_came_back() {
        let both = ["station-dark:a", "station-dark:b"].map(|text| text.parse().unwrap());
        let subject = subject_of(
            "charge-notice",
            &ReportScope::M,
            &both,
            "t",
            Limit::UNBOUNDED,
        );
        let open = [
            tied_report("other", "other", &["station-dark:z"], &[]),
            tied_report("held", &subject, &["station-dark:a", "station-dark:b"], &[]),
        ];
        let found = held_report(&open, "charge-notice", &subject, &both).map(|r| r.id.as_str());
        assert_eq!(found, Some("held"));

        // `a` cleared, then went dark again and a notice names only `a`: still the held Report.
        let open = [tied_report(
            "held",
            &subject,
            &["station-dark:a", "station-dark:b"],
            &["station-dark:a"],
        )];
        let a = ["station-dark:a".parse().unwrap()];
        let alone = subject_of("charge-notice", &ReportScope::M, &a, "t", Limit::UNBOUNDED);
        assert_ne!(alone, subject);
        let found = held_report(&open, "charge-notice", &alone, &a).map(|r| r.id.as_str());
        assert_eq!(found, Some("held"));
        // One that has not cleared names a different trouble: a Report of its own.
        let b = ["station-dark:b".parse().unwrap()];
        let other = subject_of("charge-notice", &ReportScope::M, &b, "t", Limit::UNBOUNDED);
        assert!(held_report(&open, "charge-notice", &other, &b).is_none());
        // Nor is another kind's.
        assert!(held_report(&open, "flag", &alone, &a).is_none());

        // Naming `a` again stands it again and leaves the tie to both; naming none changes nothing.
        let mut report = open[0].clone();
        retie(&mut report, &a);
        assert!(report.cleared.is_empty());
        assert_eq!(report.conditions().count(), 2);
        retie(&mut report, &[]);
        assert_eq!(report.conditions().count(), 2);
        // A set it does not cover replaces the tie.
        retie(&mut report, &["station-dark:c".parse().unwrap()]);
        assert_eq!(
            report
                .conditions()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["station-dark:c"]
        );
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
