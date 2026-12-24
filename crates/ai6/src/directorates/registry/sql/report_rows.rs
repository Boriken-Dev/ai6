//! The rows of the Reports' tables of records, and how the rows of the builds before move into them
//! and back. [`reports`](super::reports) and [`knowledge`](super::knowledge) read and write them.
//!
//! Times are kept to the nanosecond: a Report says when a person was told, and those who were told
//! compare it with the time they hold.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Table, TextSearch, Words};
use guatiao::Timestamp;

use super::db::{Row, Tx, Value};
use super::moves::{Family, GiveBack, forget_gone};
use super::rows::{count, end, exact, kept, seconds, unread};
use super::runs::listed;
use super::to_json;
use crate::directorates::registry::assessments::{Confidence, Judgement, Likelihood};
use crate::directorates::registry::logbook::Severity;
use crate::directorates::registry::reports::{
    ClearedCondition, Reliability, Report, ReportAssessment, ReportClearance, ReportCondition,
    ReportFiler, ReportLink, ReportLinkKind, ReportProposes, ReportResolution, ReportScope,
    ReportSource, ReportState, Tearline,
};
use crate::directorates::registry::sources::SourceItem;
use crate::directorates::registry::store::invalid_data;

/// A [`Report`] as the database keeps it, as it is or as an earlier revision was.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct ReportRow {
    pub(super) id: String,
    revision: i64,
    scope: String,
    kind: String,
    severity: Severity,
    title: String,
    text: String,
    summary: Option<String>,
    topics: Vec<String>,
    filer: FilerRow,
    /// Who filed it as its source is rated, which its filer says.
    source_key: String,
    #[map(with = listed)]
    links: Vec<ReportLink>,
    sub_source: Option<String>,
    from: Option<Timestamp>,
    credibility: Option<u8>,
    classification: Option<String>,
    handling: Option<String>,
    compartments: Vec<String>,
    tearline: Option<TearlineRow>,
    priority: Option<String>,
    deadline: Option<Timestamp>,
    item: Option<SourceItem>,
    state: ReportState,
    assessment: Option<AssessmentRow>,
    resolution: Option<ResolutionRow>,
    created: Timestamp,
    updated: Timestamp,
    updated_by: Option<String>,
    exposures: Vec<String>,
    proposes: Option<ProposesRow>,
    untold: Option<Timestamp>,
    untold_reason: Option<String>,
    subject: Option<String>,
    occurrences: u32,
    last_reported: Option<Timestamp>,
    condition: Option<String>,
    also: Vec<String>,
    #[map(with = listed)]
    cleared: Vec<ClearedCondition>,
    /// What it takes of its scope's room ([`Report::size`]).
    size: i64,
    /// Its distinct words, which a search looks at; empty for an earlier revision, which none does.
    words: String,
}

/// A [`ReportFiler`]: its kind, and what that kind names.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct FilerRow {
    kind: FilerKind,
    source: Option<String>,
    item: Option<String>,
    agent: Option<String>,
    run: Option<String>,
    mission: Option<String>,
    scope: Option<String>,
    person: Option<String>,
    origin: Option<String>,
    probe: Option<String>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema,
)]
#[map(rename_all = "snake_case")]
enum FilerKind {
    Source,
    Agent,
    Charge,
    Person,
    Assistant,
    Outside,
    Probe,
    Review,
    Watchdog,
    BuiltIn,
}

/// A [`Tearline`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct TearlineRow {
    text: String,
    classification: Option<String>,
    compartments: Vec<String>,
}

/// A [`ReportAssessment`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct AssessmentRow {
    verdict: String,
    by: String,
    at: Timestamp,
    comment: Option<String>,
    judgement: Option<JudgementRow>,
    waits_for: Option<String>,
    until: Option<Timestamp>,
    role: Option<String>,
    agent: Option<String>,
    loadouts: Option<Vec<String>>,
}

/// A [`Judgement`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct JudgementRow {
    likelihood: Likelihood,
    confidence: Confidence,
}

/// A [`ReportResolution`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct ResolutionRow {
    by: String,
    at: Timestamp,
    note: Option<String>,
    outcome: Option<String>,
}

/// A [`ReportProposes`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct ProposesRow {
    target: String,
    revision: i64,
    forget: bool,
}

/// What a Report links to, each once, by which Reports are found.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct LinkRow {
    pub(super) report_id: String,
    pub(super) kind: ReportLinkKind,
    pub(super) target: String,
}

/// A [`ReportSource`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct SourceRow {
    key: String,
    reliability: Reliability,
    rated: Timestamp,
    counted: u32,
    confirmed: u32,
}

/// A [`ReportClearance`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct ClearanceRow {
    subject: String,
    classification: String,
    by: String,
    at: Timestamp,
}

fn flat(table: Table<ReportRow>) -> Table<ReportRow> {
    table
        .flatten("filer")
        .flatten("tearline")
        .flatten("item")
        .flatten("assessment")
        .flatten("assessment_judgement")
        .flatten("resolution")
        .flatten("proposes")
}

pub(super) static TABLE: LazyLock<Table<ReportRow>> = LazyLock::new(|| {
    flat(Table::new::<ReportRow>(FAMILY.records).key(&["id"]))
        .index(&["scope", "created"])
        // Holds what a scope's room is worked out from, so the Reports are not.
        .index(&["scope", "kind", "state", "size"])
        .index(&["state", "updated"])
        .text_index("words", TextSearch::Words)
});

pub(super) static VERSION_TABLE: LazyLock<Table<ReportRow>> =
    LazyLock::new(|| flat(Table::new::<ReportRow>(VERSIONS.records).key(&["id", "revision"])));

pub(super) static LINK_TABLE: LazyLock<Table<LinkRow>> = LazyLock::new(|| {
    Table::new::<LinkRow>(LINKS.records)
        .key(&["report_id", "kind", "target"])
        .index(&["kind", "target", "report_id"])
});

pub(super) static SOURCE_TABLE: LazyLock<Table<SourceRow>> =
    LazyLock::new(|| Table::new::<SourceRow>(SOURCES.records).key(&["key"]));

pub(super) static CLEARANCE_TABLE: LazyLock<Table<ClearanceRow>> =
    LazyLock::new(|| Table::new::<ClearanceRow>(CLEARANCES.records).key(&["subject"]));

/// Reports read at a time on the way back.
const PAGE: u64 = 64;

pub(super) const FAMILY: Family = Family {
    old: "ai6_reports",
    kept: "ai6_kept_reports",
    key: &["id"],
    columns: &["words", "record"],
    records: "ai6_rec_reports",
    table: || &*TABLE,
    beside: &[],
    check: |row| old_row(row).map(|_| ()),
    take_in: |tx, row| {
        let row = old_row(row)?;
        tx.records()?.insert(&TABLE, &row)?;
        Ok(1)
    },
    give_back: |tx, revision| {
        GiveBack {
            table: &TABLE,
            kept: ("ai6_kept_reports", &["id"], "record"),
            same: |text, row| {
                old_report(text)
                    .and_then(|report| ReportRow::of(&report, row.words.clone()))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| give_back_report(tx, row, revision),
        }
        .run_by(tx, PAGE)?;
        fill_old_search(tx)
    },
};

pub(super) const VERSIONS: Family = Family {
    old: "ai6_report_versions",
    kept: "ai6_kept_report_versions",
    key: &["id", "report_revision"],
    columns: &["record"],
    records: "ai6_rec_report_versions",
    table: || &*VERSION_TABLE,
    beside: &[],
    check: |row| old_version(row).map(|_| ()),
    take_in: |tx, row| {
        let row = old_version(row)?;
        tx.records()?.insert(&VERSION_TABLE, &row)?;
        Ok(1)
    },
    give_back: give_back_versions,
};

pub(super) const LINKS: Family = Family {
    old: "ai6_report_links",
    kept: "ai6_kept_report_links",
    key: &["report_id", "kind", "target"],
    columns: &[],
    records: "ai6_rec_report_links",
    table: || &*LINK_TABLE,
    beside: &[],
    check: |row| old_link(row).map(|_| ()),
    take_in: |tx, row| {
        let row = old_link(row)?;
        tx.records()?.insert(&LINK_TABLE, &row)?;
        Ok(1)
    },
    give_back: |tx, _| {
        forget_gone(tx, &LINKS)?;
        // SQLite takes the ON of an upsert after a bare SELECT for a join's.
        tx.execute(
            "INSERT INTO ai6_kept_report_links (report_id, kind, target) \
             SELECT report_id, kind, target FROM ai6_rec_report_links WHERE true \
             ON CONFLICT (report_id, kind, target) DO NOTHING",
            &[],
        )?;
        Ok(())
    },
};

pub(super) const SOURCES: Family = Family {
    old: "ai6_report_sources",
    kept: "ai6_kept_report_sources",
    key: &["source_key"],
    columns: &["record"],
    records: "ai6_rec_report_sources",
    table: || &*SOURCE_TABLE,
    beside: &[],
    check: |row| old_source(row).map(|_| ()),
    take_in: |tx, row| {
        let row = old_source(row)?;
        tx.records()?.insert(&SOURCE_TABLE, &row)?;
        Ok(1)
    },
    give_back: |tx, revision| {
        GiveBack {
            table: &SOURCE_TABLE,
            kept: ("ai6_kept_report_sources", &["source_key"], "record"),
            same: |text, row| {
                old_source_text(text)
                    .and_then(|source| SourceRow::of(&source))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| {
                let source = ReportSource::from(row.clone());
                tx.execute(
                    "INSERT INTO ai6_kept_report_sources \
                     (source_key, reliability, record, revision) VALUES ($1, $2, $3, $4) \
                     ON CONFLICT (source_key) DO UPDATE SET reliability = excluded.reliability, \
                     record = excluded.record, revision = excluded.revision",
                    &[
                        source.key.as_str().into(),
                        ai6_diptel::word_of(&source.reliability).into(),
                        to_json(&source)?.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run(tx)
    },
};

pub(super) const CLEARANCES: Family = Family {
    old: "ai6_report_clearances",
    kept: "ai6_kept_report_clearances",
    key: &["subject"],
    columns: &["record"],
    records: "ai6_rec_report_clearances",
    table: || &*CLEARANCE_TABLE,
    beside: &[],
    check: |row| old_clearance(row).map(|_| ()),
    take_in: |tx, row| {
        let row = old_clearance(row)?;
        tx.records()?.insert(&CLEARANCE_TABLE, &row)?;
        Ok(1)
    },
    give_back: |tx, revision| {
        GiveBack {
            table: &CLEARANCE_TABLE,
            kept: ("ai6_kept_report_clearances", &["subject"], "record"),
            same: |text, row| {
                old_clearance_text(text)
                    .and_then(|clearance| ClearanceRow::of(&clearance))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| {
                let clearance = ReportClearance::from(row.clone());
                tx.execute(
                    "INSERT INTO ai6_kept_report_clearances (subject, record, revision) \
                     VALUES ($1, $2, $3) ON CONFLICT (subject) \
                     DO UPDATE SET record = excluded.record, revision = excluded.revision",
                    &[
                        clearance.subject.as_str().into(),
                        to_json(&clearance)?.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run(tx)
    },
};

fn give_back_report(tx: &mut Tx<'_>, row: &ReportRow, revision: i64) -> io::Result<()> {
    let words = row.words.clone();
    let report = Report::try_from(row.clone())?;
    tx.execute(
        "INSERT INTO ai6_kept_reports \
         (id, scope, state, kind, run_id, source_key, priority, deadline, credibility, created, \
         updated, record, revision, words) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14) \
         ON CONFLICT (id) DO UPDATE SET scope = excluded.scope, state = excluded.state, \
         kind = excluded.kind, run_id = excluded.run_id, source_key = excluded.source_key, \
         priority = excluded.priority, deadline = excluded.deadline, \
         credibility = excluded.credibility, created = excluded.created, \
         updated = excluded.updated, record = excluded.record, revision = excluded.revision, \
         words = excluded.words",
        &[
            report.id.as_str().into(),
            report.scope.to_string().into(),
            ai6_diptel::word_of(&report.state).into(),
            report.kind.as_str().into(),
            report.filer.run().unwrap_or_default().into(),
            report.filer.source_key().into(),
            report.priority.as_deref().unwrap_or_default().into(),
            report.deadline.map_or(Value::Null, Value::from),
            report
                .credibility
                .map_or(Value::Null, |credibility| i64::from(credibility).into()),
            report.created.into(),
            report.updated.into(),
            to_json(&report)?.into(),
            revision.into(),
            words.into(),
        ],
    )
    .map(|_| ())
}

fn give_back_versions(tx: &mut Tx<'_>, revision: i64) -> io::Result<()> {
    // A revision never changes, so one the kept table has is as it was.
    tx.execute(
        "DELETE FROM ai6_kept_report_versions WHERE NOT EXISTS \
         (SELECT 1 FROM ai6_rec_report_versions r WHERE r.id = ai6_kept_report_versions.id \
         AND r.revision = ai6_kept_report_versions.report_revision)",
        &[],
    )?;
    let lacking = tx.query(
        "SELECT r.id, r.revision FROM ai6_rec_report_versions r WHERE NOT EXISTS \
         (SELECT 1 FROM ai6_kept_report_versions k WHERE k.id = r.id \
         AND k.report_revision = r.revision)",
        &[],
    )?;
    for key in lacking {
        let key = [key.value(0)?, key.value(1)?];
        let Some(found) = tx.records()?.get(&VERSION_TABLE, &key)? else {
            continue;
        };
        let record = to_json(&Report::try_from(found.row)?)?;
        let [id, of] = key;
        tx.execute(
            "INSERT INTO ai6_kept_report_versions (id, report_revision, record, revision) \
             VALUES ($1, $2, $3, $4)",
            &[id, of, record.into(), revision.into()],
        )?;
    }
    Ok(())
}

/// Drops the words the builds before kept apart for SQLite's text index, which are what Reports
/// said; the table of records has an index of its own.
pub(super) fn drop_old_search(tx: &mut Tx<'_>) -> io::Result<()> {
    tx.execute("DROP TABLE IF EXISTS ai6_reports_search", &[])?;
    Ok(())
}

/// Makes the table [`drop_old_search`] dropped again, with the words of each Report. PostgreSQL
/// keeps them in the Reports' own table.
fn fill_old_search(tx: &mut Tx<'_>) -> io::Result<()> {
    if tx.is_postgres()? {
        return Ok(());
    }
    drop_old_search(tx)?;
    tx.execute(
        "CREATE VIRTUAL TABLE ai6_reports_search USING fts5 (id UNINDEXED, words)",
        &[],
    )?;
    tx.execute(
        "INSERT INTO ai6_reports_search (id, words) SELECT id, words FROM ai6_rec_reports",
        &[],
    )?;
    Ok(())
}

fn old_report(text: &str) -> io::Result<Report> {
    serde_json::from_str(text).map_err(|error| unread("a Report", &error))
}

fn old_row(row: &Row) -> io::Result<ReportRow> {
    let report = old_report(&row.text(2)?)?;
    if report.id != row.text(0)? {
        return Err(invalid_data("the Report has another id than its row"));
    }
    // The words the build that wrote it took, within its own bound.
    ReportRow::of(&report, row.text(1)?)
}

fn old_version(row: &Row) -> io::Result<ReportRow> {
    let report = old_report(&row.text(2)?)?;
    if report.id != row.text(0)? || kept(report.revision) != row.int(1)? {
        return Err(invalid_data(
            "the revision is of another Report or number than its row",
        ));
    }
    ReportRow::of(&report, String::new())
}

fn old_link(row: &Row) -> io::Result<LinkRow> {
    Ok(LinkRow {
        report_id: row.text(0)?,
        kind: ai6_diptel::from_word(&row.text(1)?)
            .ok_or_else(|| invalid_data("its kind is of no link"))?,
        target: row.text(2)?,
    })
}

fn old_source_text(text: &str) -> io::Result<ReportSource> {
    serde_json::from_str(text).map_err(|error| unread("a rated source", &error))
}

fn old_source(row: &Row) -> io::Result<SourceRow> {
    let source = old_source_text(&row.text(1)?)?;
    if source.key != row.text(0)? {
        return Err(invalid_data("the source has another key than its row"));
    }
    SourceRow::of(&source)
}

fn old_clearance_text(text: &str) -> io::Result<ReportClearance> {
    serde_json::from_str(text).map_err(|error| unread("a clearance", &error))
}

fn old_clearance(row: &Row) -> io::Result<ClearanceRow> {
    let clearance = old_clearance_text(&row.text(1)?)?;
    if clearance.subject != row.text(0)? {
        return Err(invalid_data(
            "the clearance has another subject than its row",
        ));
    }
    ClearanceRow::of(&clearance)
}

/// A limit or a time that may be left out.
fn at(at: Option<f64>) -> io::Result<Option<Timestamp>> {
    at.map(end).transpose()
}

impl FilerRow {
    fn of(filer: &ReportFiler) -> Self {
        let mut row = Self {
            kind: FilerKind::BuiltIn,
            source: None,
            item: None,
            agent: None,
            run: None,
            mission: None,
            scope: None,
            person: None,
            origin: None,
            probe: None,
        };
        let some = |text: &String| Some(text.clone());
        match filer {
            ReportFiler::Source { source, item } => {
                row.kind = FilerKind::Source;
                (row.source, row.item) = (some(source), some(item));
            }
            ReportFiler::Agent {
                agent,
                run,
                mission,
            } => {
                row.kind = FilerKind::Agent;
                (row.agent, row.run, row.mission) = (some(agent), some(run), some(mission));
            }
            ReportFiler::Charge { agent, scope, run } => {
                row.kind = FilerKind::Charge;
                (row.agent, row.scope, row.run) = (some(agent), some(scope), some(run));
            }
            ReportFiler::Person { person } => {
                row.kind = FilerKind::Person;
                row.person = some(person);
            }
            ReportFiler::Assistant { person } => {
                row.kind = FilerKind::Assistant;
                row.person = some(person);
            }
            ReportFiler::Outside { person, origin } => {
                row.kind = FilerKind::Outside;
                (row.person, row.origin) = (some(person), some(origin));
            }
            ReportFiler::Probe { probe } => {
                row.kind = FilerKind::Probe;
                row.probe = some(probe);
            }
            ReportFiler::Review { mission } => {
                row.kind = FilerKind::Review;
                row.mission = some(mission);
            }
            ReportFiler::Watchdog => row.kind = FilerKind::Watchdog,
            ReportFiler::BuiltIn => {}
        }
        row
    }

    /// The filer; fails for a row that lacks what its kind names.
    fn filer(self) -> io::Result<ReportFiler> {
        let named = |text: Option<String>| {
            text.ok_or_else(|| invalid_data("invalid report: its filer names too little"))
        };
        Ok(match self.kind {
            FilerKind::Source => ReportFiler::Source {
                source: named(self.source)?,
                item: named(self.item)?,
            },
            FilerKind::Agent => ReportFiler::Agent {
                agent: named(self.agent)?,
                run: named(self.run)?,
                mission: named(self.mission)?,
            },
            FilerKind::Charge => ReportFiler::Charge {
                agent: named(self.agent)?,
                scope: named(self.scope)?,
                run: named(self.run)?,
            },
            FilerKind::Person => ReportFiler::Person {
                person: named(self.person)?,
            },
            FilerKind::Assistant => ReportFiler::Assistant {
                person: named(self.person)?,
            },
            FilerKind::Outside => ReportFiler::Outside {
                person: named(self.person)?,
                origin: named(self.origin)?,
            },
            FilerKind::Probe => ReportFiler::Probe {
                probe: named(self.probe)?,
            },
            FilerKind::Review => ReportFiler::Review {
                mission: named(self.mission)?,
            },
            FilerKind::Watchdog => ReportFiler::Watchdog,
            FilerKind::BuiltIn => ReportFiler::BuiltIn,
        })
    }
}

impl AssessmentRow {
    fn of(assessment: ReportAssessment) -> io::Result<Self> {
        Ok(Self {
            verdict: assessment.verdict,
            by: assessment.by,
            at: exact(assessment.at)?,
            comment: assessment.comment,
            judgement: assessment.judgement.map(|judgement| JudgementRow {
                likelihood: judgement.likelihood,
                confidence: judgement.confidence,
            }),
            waits_for: assessment.waits_for,
            until: at(assessment.until)?,
            role: assessment.role,
            agent: assessment.agent,
            loadouts: assessment.loadouts,
        })
    }
}

impl From<AssessmentRow> for ReportAssessment {
    fn from(row: AssessmentRow) -> Self {
        Self {
            verdict: row.verdict,
            by: row.by,
            at: seconds(row.at),
            comment: row.comment,
            judgement: row
                .judgement
                .map(|judgement| Judgement::new(judgement.likelihood, judgement.confidence)),
            waits_for: row.waits_for,
            until: row.until.map(seconds),
            role: row.role,
            agent: row.agent,
            loadouts: row.loadouts,
        }
    }
}

impl ReportRow {
    /// The row of `report`, whose `words` an index is to read.
    pub(super) fn of(report: &Report, words: String) -> io::Result<Self> {
        let report = report.clone();
        let resolution = report.resolution.map(|resolution| {
            Ok::<_, io::Error>(ResolutionRow {
                by: resolution.by,
                at: exact(resolution.at)?,
                note: resolution.note,
                outcome: resolution.outcome,
            })
        });
        Ok(Self {
            source_key: report.filer.source_key(),
            size: kept(
                (report.title.len()
                    + report.summary.as_deref().map_or(0, str::len)
                    + report.text.len()) as u64,
            ),
            words: Words::split(&words).collect::<Vec<_>>().join(" "),
            id: report.id,
            revision: kept(report.revision),
            scope: report.scope.to_string(),
            kind: report.kind,
            severity: report.severity,
            title: report.title,
            text: report.text,
            summary: report.summary,
            topics: report.topics,
            filer: FilerRow::of(&report.filer),
            links: report.links,
            sub_source: report.sub_source,
            from: at(report.from)?,
            credibility: report.credibility,
            classification: report.classification,
            handling: report.handling,
            compartments: report.compartments,
            tearline: report.tearline.map(|tearline| TearlineRow {
                text: tearline.text,
                classification: tearline.classification,
                compartments: tearline.compartments,
            }),
            priority: report.priority,
            deadline: at(report.deadline)?,
            item: report.item,
            state: report.state,
            assessment: report.assessment.map(AssessmentRow::of).transpose()?,
            resolution: resolution.transpose()?,
            created: exact(report.created)?,
            updated: exact(report.updated)?,
            updated_by: report.updated_by,
            exposures: report.exposures,
            proposes: report.proposes.map(|proposes| ProposesRow {
                target: proposes.target,
                revision: kept(proposes.revision),
                forget: proposes.forget,
            }),
            untold: at(report.untold)?,
            untold_reason: report.untold_reason,
            subject: report.subject,
            occurrences: report.occurrences,
            last_reported: at(report.last_reported)?,
            condition: report.condition.map(|condition| condition.to_string()),
            also: report.also.iter().map(ToString::to_string).collect(),
            cleared: report.cleared,
        })
    }
}

impl TryFrom<ReportRow> for Report {
    type Error = io::Error;

    /// Fails for a row that holds what no Report can.
    fn try_from(row: ReportRow) -> io::Result<Self> {
        let condition = |text: String| {
            text.parse::<ReportCondition>()
                .map_err(|_| invalid_data("invalid report: a condition it is tied to"))
        };
        let scope: ReportScope = row
            .scope
            .parse()
            .map_err(|_| invalid_data("invalid report: its scope"))?;
        let proposes = row.proposes.map(|proposes| {
            Ok::<_, io::Error>(ReportProposes {
                target: proposes.target,
                revision: count(proposes.revision)?,
                forget: proposes.forget,
            })
        });
        Ok(Self {
            id: row.id,
            scope,
            kind: row.kind,
            severity: row.severity,
            title: row.title,
            text: row.text,
            summary: row.summary,
            topics: row.topics,
            filer: row.filer.filer()?,
            links: row.links,
            sub_source: row.sub_source,
            from: row.from.map(seconds),
            credibility: row.credibility,
            classification: row.classification,
            handling: row.handling,
            compartments: row.compartments,
            tearline: row.tearline.map(|tearline| Tearline {
                text: tearline.text,
                classification: tearline.classification,
                compartments: tearline.compartments,
            }),
            priority: row.priority,
            deadline: row.deadline.map(seconds),
            item: row.item,
            state: row.state,
            assessment: row.assessment.map(ReportAssessment::from),
            resolution: row.resolution.map(|resolution| ReportResolution {
                by: resolution.by,
                at: seconds(resolution.at),
                note: resolution.note,
                outcome: resolution.outcome,
            }),
            created: seconds(row.created),
            updated: seconds(row.updated),
            revision: count(row.revision)?,
            updated_by: row.updated_by,
            exposures: row.exposures,
            proposes: proposes.transpose()?,
            untold: row.untold.map(seconds),
            untold_reason: row.untold_reason,
            subject: row.subject,
            occurrences: row.occurrences,
            last_reported: row.last_reported.map(seconds),
            condition: row.condition.map(condition).transpose()?,
            also: row
                .also
                .into_iter()
                .map(condition)
                .collect::<io::Result<_>>()?,
            cleared: row.cleared,
        })
    }
}

impl SourceRow {
    pub(super) fn of(source: &ReportSource) -> io::Result<Self> {
        Ok(Self {
            key: source.key.clone(),
            reliability: source.reliability,
            rated: exact(source.rated)?,
            counted: source.counted,
            confirmed: source.confirmed,
        })
    }
}

impl From<SourceRow> for ReportSource {
    fn from(row: SourceRow) -> Self {
        Self {
            key: row.key,
            reliability: row.reliability,
            rated: seconds(row.rated),
            counted: row.counted,
            confirmed: row.confirmed,
        }
    }
}

impl ClearanceRow {
    pub(super) fn of(clearance: &ReportClearance) -> io::Result<Self> {
        Ok(Self {
            subject: clearance.subject.clone(),
            classification: clearance.classification.clone(),
            by: clearance.by.clone(),
            at: exact(clearance.at)?,
        })
    }
}

impl From<ClearanceRow> for ReportClearance {
    fn from(row: ClearanceRow) -> Self {
        Self {
            subject: row.subject,
            classification: row.classification,
            by: row.by,
            at: seconds(row.at),
        }
    }
}
