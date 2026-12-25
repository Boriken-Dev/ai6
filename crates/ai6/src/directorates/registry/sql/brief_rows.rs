//! The briefs in tables of records: one row a Mission, its lease in the same row, and the
//! transcripts apart, which nobody lists and which can be megabytes.
//!
//! Times are kept to the nanosecond: a Station that recovers a lease or takes it over names the one
//! it read by its end, and gets the same double back. `changed` is the clock's number of the
//! brief's last change, a renewal of its lease not among them: every row a move brings has one
//! revision, and a listing is of the newest first.

use std::collections::BTreeMap;
use std::io;
use std::sync::LazyLock;

use coqui_db::ErrorKind;
use coqui_db::records::{Filter, Order, Query, Table};
use guatiao::{Bytes, Timestamp};
use guatiao_serde::Serde;

use super::db::{Row, Tx, Value};
use super::moves::{Family, forget_gone};
use super::rows::{end, exact, seconds, unread};
use super::to_json;
use crate::directorates::m::review::{PanelTarget, ReviewChoice};
use crate::directorates::m::vetting::{FindingKind, ReviewTarget, Vetting};
use crate::directorates::m::web::BriefWeb;
use crate::directorates::registry::bona_fides::{self, Provenance};
use crate::directorates::registry::brief_data::{
    BriefData, FollowUp, LeaseMeta, Opaque, OperatorRetakes, SleeperOrigin, SourceOrigin,
};
use crate::directorates::registry::outcome::MissionOutcome;
use crate::directorates::registry::store::{Brief, FiledBrief, Lease, invalid_data};
use crate::directorates::registry::trials::Trial;
use crate::directorates::registry::vetting::{Clearance, HeldBrief};

/// Where a brief is.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema,
)]
#[map(rename_all = "snake_case")]
pub(super) enum BriefState {
    New,
    Held,
    Claimed,
    Done,
    Failed,
}

impl BriefState {
    const ALL: [Self; 5] = [
        Self::New,
        Self::Held,
        Self::Claimed,
        Self::Done,
        Self::Failed,
    ];

    pub(super) const fn word(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Held => "held",
            Self::Claimed => "claimed",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    /// Whether the brief's Mission has ended.
    pub(super) const fn is_over(self) -> bool {
        matches!(self, Self::Done | Self::Failed)
    }

    fn of(word: &str) -> io::Result<Self> {
        Self::ALL
            .into_iter()
            .find(|state| state.word() == word)
            .ok_or_else(|| invalid_data("its state is none of new, held, claimed, done and failed"))
    }
}

/// The rows of briefs in `state`.
pub(super) fn is(state: BriefState) -> Filter {
    Filter::eq("state", state.word())
}

/// A [`Brief`] as the database keeps it, without its provenance.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct AskRow {
    title: String,
    body: String,
    id: String,
    mission_id: Option<String>,
    pub(super) handle: Option<String>,
    name: Option<String>,
    source: String,
    operation: Option<String>,
    agent: Option<String>,
    role: Option<String>,
    tags: Vec<String>,
    stations: Vec<String>,
    web: Option<Serde<BriefWeb>>,
    priority: i64,
    url: Option<String>,
    data: DataRow,
    created: String,
    version: u32,
}

/// A [`BriefData`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct DataRow {
    trial: Option<Serde<Trial>>,
    asked_at: Option<i64>,
    assigned_loadouts: Option<Vec<String>>,
    compartment: Option<String>,
    deliverables: Option<Vec<String>>,
    exposure: Option<Vec<String>>,
    follow_up: Option<FollowUp>,
    from_operation: Option<String>,
    loadouts: Option<Vec<String>>,
    panel: Option<Serde<PanelTarget>>,
    operator_retakes: Option<Serde<OperatorRetakes>>,
    retakes: Option<u64>,
    review: Option<Serde<ReviewChoice>>,
    sleeper: Option<Serde<SleeperOrigin>>,
    source: Option<SourceOrigin>,
    vetting_review: Option<Serde<ReviewTarget>>,
    /// What AI6 keeps for whoever wrote it and never reads.
    extras: Option<Serde<BTreeMap<String, Opaque>>>,
}

/// The lease of a claimed brief. `expires` and `number` are always there with it; a column that may
/// be empty is one a statement can empty when the lease ends. `role_said` tells a claim that said
/// there is no role from one that said nothing of it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct LeaseRow {
    station: String,
    expires: Option<Timestamp>,
    /// The claim this is, counted from the brief's first.
    number: Option<u32>,
    adopt: Option<String>,
    agent: Option<String>,
    mission_id: Option<String>,
    operation: Option<String>,
    role: Option<String>,
    role_said: Option<bool>,
}

/// What a [`HeldBrief`] adds to its brief.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct HeldRow {
    operation: String,
    vetting: Serde<Vetting>,
    at: Timestamp,
    eligible_at: Option<Timestamp>,
}

/// A [`Clearance`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct ClearanceRow {
    kinds: Vec<FindingKind>,
    digest: String,
    by: String,
    at: Timestamp,
}

/// A brief as the database keeps it, in whatever state it is.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct BriefRow {
    pub(super) key: String,
    pub(super) state: BriefState,
    pub(super) brief: AskRow,
    pub(super) provenance: Option<Provenance>,
    /// Whether the brief ended since it came with that provenance: a brief queued again by hand
    /// under this key doesn't take it up.
    pub(super) provenance_spent: bool,
    /// How many times it was claimed.
    pub(super) claims: i64,
    pub(super) lease: Option<LeaseRow>,
    pub(super) cancel_requested_at: Option<Timestamp>,
    pub(super) held: Option<HeldRow>,
    pub(super) clearance: Option<ClearanceRow>,
    pub(super) outcome: Option<Serde<MissionOutcome>>,
    /// Whether nobody is owed a report of how it ended.
    pub(super) reported: bool,
    pub(super) report_attempts: i64,
    pub(super) changed: i64,
}

/// The transcript filed with the outcome of the brief `key`.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct TranscriptRow {
    pub(super) key: String,
    pub(super) transcript: Bytes,
}

/// The columns of a lease, in the order [`lease_of`] reads them.
const LEASE_COLUMNS: [&str; 10] = [
    "key",
    "lease_station",
    "lease_expires",
    "lease_number",
    "lease_adopt",
    "lease_agent",
    "lease_mission_id",
    "lease_operation",
    "lease_role",
    "lease_role_said",
];

type LeaseCells = (
    String,
    String,
    Timestamp,
    i64,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    bool,
);

/// Splits a brief under `column` into columns of its own.
pub(super) fn with_brief<T>(table: Table<T>, column: &str) -> Table<T> {
    let data = format!("{column}_data");
    table
        .flatten(column)
        .flatten(&data)
        .flatten(&format!("{data}_source"))
        .flatten(&format!("{data}_follow_up"))
}

pub(super) static TABLE: LazyLock<Table<BriefRow>> = LazyLock::new(|| {
    with_brief(
        Table::new::<BriefRow>(FAMILY.records).key(&["key"]),
        "brief",
    )
    .flatten("provenance")
    .flatten("lease")
    .flatten("held")
    .flatten("clearance")
    .index(&["state", "changed", "key"])
    .index(&["changed", "key"])
    .index(&["brief_operation", "brief_created", "key"])
    // In the order a Station tells the Sources, so what owes no report is not sorted.
    .index(&["reported", "key"])
    // Holds what a claim counts, so no brief is read.
    .index_where(
        &["lease_operation", "lease_mission_id", "lease_station"],
        &is_leased(),
    )
    .index_where(
        &["held_operation", "held_at"],
        &Filter::not_null("held_operation"),
    )
});

pub(super) static TRANSCRIPTS: LazyLock<Table<TranscriptRow>> =
    LazyLock::new(|| Table::new::<TranscriptRow>("ai6_rec_brief_transcripts").key(&["key"]));

/// The briefs with a lease, live or lapsed: each is claimed.
pub(super) fn is_leased() -> Filter {
    Filter::not_null("lease_station")
}

/// The briefs whose Source has not been told how they ended.
pub(super) fn owes_a_report() -> Filter {
    is(BriefState::Done)
        .or(is(BriefState::Failed))
        .and(Filter::eq("reported", false))
}

pub(super) const FAMILY: Family = Family {
    old: "ai6_briefs",
    kept: "ai6_kept_briefs",
    key: &["key"],
    columns: OLD_COLUMNS,
    records: "ai6_rec_briefs",
    table: || &*TABLE,
    beside: &[("ai6_rec_brief_transcripts", || &*TRANSCRIPTS)],
    check: |row| old_row(row).map(|_| ()),
    take_in: |tx, row| {
        let brief = old_row(row)?;
        let mut records = 1;
        if let Value::Bytes(transcript) = row.value(OLD_TRANSCRIPT)? {
            let kept = TranscriptRow {
                key: brief.key.clone(),
                transcript: Bytes(transcript),
            };
            tx.records()?.insert(&TRANSCRIPTS, &kept)?;
            records += 1;
        }
        tx.records()?.insert(&TABLE, &brief)?;
        Ok(records)
    },
    give_back,
};

/// The leases, which had a table of their own.
pub(super) const LEASES: Family = Family {
    old: "ai6_brief_leases",
    kept: "ai6_kept_brief_leases",
    key: &["key"],
    columns: &["station", "expires", "number", "meta"],
    records: "ai6_rec_briefs",
    table: || &*TABLE,
    beside: &[],
    check: |row| old_lease(row).map(|_| ()),
    take_in: |tx, row| {
        let (key, lease) = old_lease(row)?;
        // One left on a brief that is gone, or that nobody has, held nothing.
        let claimed = Filter::eq("key", key.as_str()).and(is(BriefState::Claimed));
        set_lease(tx, &claimed, &lease, &[])
    },
    give_back: give_leases_back,
};

/// The columns of an old brief's row after its key, as [`old_row`] reads them.
const OLD_COLUMNS: &[&str] = &[
    "state",
    "brief",
    "claims",
    "outcome",
    "report_attempts",
    "reported",
    "provenance",
    "finished_provenance",
    "held",
    "clearance",
    "cancel_requested_at",
    "revision",
    "transcript",
];

/// Where the transcript is among an old row's key and columns.
const OLD_TRANSCRIPT: usize = 13;

/// A brief's row of the build before, without its lease and its transcript.
fn old_row(row: &Row) -> io::Result<BriefRow> {
    let key = row.text(0)?;
    let state = BriefState::of(&row.text(1)?)?;
    let mut brief: Brief =
        serde_json::from_str(&row.text(2)?).map_err(|error| unread("a brief", &error))?;
    brief.provenance = None;
    if brief.key() != key {
        return Err(invalid_data("the brief has another key than its row"));
    }
    let outcome = row
        .opt_text(4)?
        .map(|text| {
            serde_json::from_str::<MissionOutcome>(&text)
                .map(Serde::new)
                .map_err(|error| unread("an outcome", &error))
        })
        .transpose()?;
    let provenance = |column| -> io::Result<Option<Provenance>> {
        row.opt_text(column)?
            .map(|text| serde_json::from_str(&text).map_err(|error| unread("provenance", &error)))
            .transpose()
    };
    let (provenance, provenance_spent) = match (provenance(7)?, provenance(8)?) {
        (Some(_), Some(_)) => {
            return Err(invalid_data(
                "the brief has both a live provenance and a spent one",
            ));
        }
        (Some(live), None) => (Some(live), false),
        (None, Some(spent)) => (Some(spent), true),
        (None, None) => (None, state.is_over()),
    };
    // What a hold left on a brief that is held no more is read by nobody.
    let held = match row.opt_text(9)?.filter(|_| state == BriefState::Held) {
        Some(text) => {
            let held: HeldBrief =
                serde_json::from_str(&text).map_err(|error| unread("a held brief", &error))?;
            if held.brief != brief {
                return Err(invalid_data(
                    "the brief that is held is another than the one in its row",
                ));
            }
            Some(HeldRow::of(&held)?)
        }
        None => None,
    };
    let clearance = row
        .opt_text(10)?
        .map(|text| {
            serde_json::from_str(&text)
                .map_err(|error| unread("a clearance", &error))
                .and_then(|clearance| ClearanceRow::of(&clearance))
        })
        .transpose()?;
    let cancel_requested_at = match row.value(11)? {
        Value::Null => None,
        _ => Some(end(row.real(11)?)?),
    };
    Ok(BriefRow {
        key,
        state,
        brief: AskRow::of(&brief),
        provenance,
        provenance_spent,
        claims: row.int(3)?,
        lease: None,
        cancel_requested_at,
        held,
        clearance,
        outcome,
        reported: row.int(6)? != 0,
        report_attempts: row.int(5)?,
        changed: row.int(12)?,
    })
}

fn old_lease(row: &Row) -> io::Result<(String, LeaseRow)> {
    let station = row.text(1)?;
    if station.trim().is_empty() {
        return Err(invalid_data("the lease names no Station"));
    }
    let meta: LeaseMeta =
        serde_json::from_str(&row.text(4)?).map_err(|error| unread("a lease", &error))?;
    let number =
        u32::try_from(row.int(3)?).map_err(|_| invalid_data("the lease's number is no count"))?;
    Ok((
        row.text(0)?,
        LeaseRow::new(station, end(row.real(2)?)?, number, meta),
    ))
}

/// How many briefs a way back holds at a time: each can be as long as a brief may be.
const GIVEN_BACK: u64 = 100;

/// Each page of the briefs `filter` answers, in the order of their keys.
fn each_page(
    tx: &mut Tx<'_>,
    filter: &Filter,
    mut each: impl FnMut(&mut Tx<'_>, Vec<BriefRow>) -> io::Result<()>,
) -> io::Result<()> {
    let mut after: Option<String> = None;
    loop {
        let mut asked = filter.clone();
        if let Some(after) = &after {
            asked = asked.and(Filter::gt("key", after.as_str()));
        }
        let query = Query::table(&TABLE)
            .filter(asked)
            .order(Order::by_key())
            .limit(GIVEN_BACK);
        let page: Vec<BriefRow> = tx
            .records()?
            .rows(&TABLE, &query)?
            .into_iter()
            .map(|stored| stored.row)
            .collect();
        let Some(last) = page.last() else {
            return Ok(());
        };
        after = Some(last.key.clone());
        each(tx, page)?;
    }
}

/// The rows of the kept table `family` for the keys of `page`, by key.
fn kept_rows<T>(
    tx: &mut Tx<'_>,
    family: &Family,
    page: &[BriefRow],
    read: fn(&Row) -> io::Result<T>,
) -> io::Result<BTreeMap<String, Option<T>>> {
    let marks: Vec<String> = (1..=page.len()).map(|n| format!("${n}")).collect();
    let keys: Vec<Value> = page.iter().map(|row| row.key.as_str().into()).collect();
    let sql = format!(
        "SELECT key, {} FROM {} WHERE key IN ({})",
        family.columns.join(", "),
        family.kept,
        marks.join(", ")
    );
    tx.query(&sql, &keys)?
        .iter()
        .map(|row| Ok((row.text(0)?, read(row).ok())))
        .collect()
}

fn give_back(tx: &mut Tx<'_>, _: i64) -> io::Result<()> {
    forget_gone(tx, &FAMILY)?;
    each_page(tx, &Filter::all(), |tx, page| {
        let mut kept = kept_rows(tx, &FAMILY, &page, old_row)?;
        for mut row in page {
            row.lease = None;
            if kept.remove(&row.key).flatten().as_ref() != Some(&row) {
                write_old(tx, &row)?;
            }
        }
        Ok(())
    })?;
    // Compared and copied by the database, which hands no transcript out.
    for sql in [
        "UPDATE ai6_kept_briefs SET transcript = NULL WHERE transcript IS NOT NULL \
         AND NOT EXISTS (SELECT 1 FROM ai6_rec_brief_transcripts t WHERE t.key = ai6_kept_briefs.key)",
        "UPDATE ai6_kept_briefs SET transcript = (SELECT t.transcript \
         FROM ai6_rec_brief_transcripts t WHERE t.key = ai6_kept_briefs.key) \
         WHERE EXISTS (SELECT 1 FROM ai6_rec_brief_transcripts t WHERE t.key = ai6_kept_briefs.key \
         AND (ai6_kept_briefs.transcript IS NULL OR t.transcript <> ai6_kept_briefs.transcript))",
    ] {
        tx.execute(sql, &[])?;
    }
    Ok(())
}

/// Writes `row` as the build before keeps a brief, over the row of its key or as a new one.
fn write_old(tx: &mut Tx<'_>, row: &BriefRow) -> io::Result<()> {
    let text = |value: Option<io::Result<String>>| value.transpose();
    let provenance = text(row.provenance.as_ref().map(to_json))?;
    let (live, spent) = if row.provenance_spent {
        (None, provenance)
    } else {
        (provenance, None)
    };
    let params: [Value; 13] = [
        row.key.as_str().into(),
        row.state.word().into(),
        to_json(&row.record())?.into(),
        row.claims.into(),
        text(row.outcome.as_ref().map(|outcome| to_json(&outcome.0)))?.into(),
        row.report_attempts.into(),
        row.reported.into(),
        live.into(),
        spent.into(),
        text(row.held_brief().as_ref().map(to_json))?.into(),
        text(row.clearance().as_ref().map(to_json))?.into(),
        row.cancel_requested_at.map(seconds).into(),
        row.changed.into(),
    ];
    tx.execute(
        "INSERT INTO ai6_kept_briefs (key, state, brief, claims, outcome, report_attempts, \
         reported, provenance, finished_provenance, held, clearance, cancel_requested_at, revision) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) \
         ON CONFLICT (key) DO UPDATE SET state = excluded.state, brief = excluded.brief, \
         claims = excluded.claims, outcome = excluded.outcome, \
         report_attempts = excluded.report_attempts, reported = excluded.reported, \
         provenance = excluded.provenance, finished_provenance = excluded.finished_provenance, \
         held = excluded.held, clearance = excluded.clearance, \
         cancel_requested_at = excluded.cancel_requested_at, revision = excluded.revision",
        &params,
    )?;
    Ok(())
}

fn give_leases_back(tx: &mut Tx<'_>, _: i64) -> io::Result<()> {
    tx.execute(
        "DELETE FROM ai6_kept_brief_leases WHERE NOT EXISTS (SELECT 1 FROM ai6_rec_briefs b \
         WHERE b.key = ai6_kept_brief_leases.key AND b.lease_station IS NOT NULL)",
        &[],
    )?;
    each_page(tx, &is_leased(), |tx, page| {
        let mut kept = kept_rows(tx, &LEASES, &page, |row| Ok(old_lease(row)?.1))?;
        for row in page {
            let Some(lease) = &row.lease else { continue };
            if kept.remove(&row.key).flatten().as_ref() == Some(lease) {
                continue;
            }
            let given = lease.lease(&row.key)?;
            tx.execute(
                "INSERT INTO ai6_kept_brief_leases (key, station, expires, number, meta, revision) \
                 VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (key) DO UPDATE SET \
                 station = excluded.station, expires = excluded.expires, \
                 number = excluded.number, meta = excluded.meta, revision = excluded.revision",
                &[
                    row.key.as_str().into(),
                    given.station.as_str().into(),
                    given.expires.into(),
                    given.number.into(),
                    to_json(&given.meta)?.into(),
                    row.changed.into(),
                ],
            )?;
        }
        Ok(())
    })
}

impl AskRow {
    pub(super) fn of(brief: &Brief) -> Self {
        let brief = brief.clone();
        Self {
            title: brief.title,
            body: brief.body,
            id: brief.id,
            mission_id: brief.mission_id,
            handle: brief.handle,
            name: brief.name,
            source: brief.source,
            operation: brief.operation,
            agent: brief.agent,
            role: brief.role,
            tags: brief.tags,
            stations: brief.stations,
            web: brief.web.map(Serde::new),
            priority: brief.priority,
            url: brief.url,
            data: DataRow::from(brief.data),
            created: brief.created,
            version: brief.version,
        }
    }

    pub(super) fn brief(self) -> Brief {
        Brief {
            title: self.title,
            body: self.body,
            id: self.id,
            mission_id: self.mission_id,
            handle: self.handle,
            name: self.name,
            source: self.source,
            operation: self.operation,
            agent: self.agent,
            role: self.role,
            tags: self.tags,
            stations: self.stations,
            web: self.web.map(Serde::into_inner),
            priority: self.priority,
            url: self.url,
            data: self.data.into(),
            created: self.created,
            version: self.version,
            provenance: None,
        }
    }
}

impl From<BriefData> for DataRow {
    fn from(data: BriefData) -> Self {
        Self {
            trial: data.trial.map(Serde::new),
            asked_at: data.asked_at,
            assigned_loadouts: data.assigned_loadouts,
            compartment: data.compartment,
            deliverables: data.deliverables,
            exposure: data.exposure,
            follow_up: data.follow_up,
            from_operation: data.from_operation,
            loadouts: data.loadouts,
            panel: data.panel.map(Serde::new),
            operator_retakes: data.operator_retakes.map(Serde::new),
            retakes: data.retakes,
            review: data.review.map(Serde::new),
            sleeper: data.sleeper.map(Serde::new),
            source: data.source,
            vetting_review: data.vetting_review.map(Serde::new),
            extras: (!data.extras.is_empty()).then(|| Serde::new(data.extras)),
        }
    }
}

impl From<DataRow> for BriefData {
    fn from(row: DataRow) -> Self {
        Self {
            trial: row.trial.map(Serde::into_inner),
            asked_at: row.asked_at,
            assigned_loadouts: row.assigned_loadouts,
            compartment: row.compartment,
            deliverables: row.deliverables,
            exposure: row.exposure,
            follow_up: row.follow_up,
            from_operation: row.from_operation,
            loadouts: row.loadouts,
            panel: row.panel.map(Serde::into_inner),
            operator_retakes: row.operator_retakes.map(Serde::into_inner),
            retakes: row.retakes,
            review: row.review.map(Serde::into_inner),
            sleeper: row.sleeper.map(Serde::into_inner),
            source: row.source,
            vetting_review: row.vetting_review.map(Serde::into_inner),
            extras: row.extras.map(Serde::into_inner).unwrap_or_default(),
        }
    }
}

impl LeaseRow {
    pub(super) fn new(station: String, expires: Timestamp, number: u32, meta: LeaseMeta) -> Self {
        Self {
            station,
            expires: Some(expires),
            number: Some(number),
            adopt: meta.adopt,
            agent: meta.agent,
            mission_id: meta.mission_id,
            operation: meta.operation,
            role_said: Some(meta.role.is_some()),
            role: meta.role.flatten(),
        }
    }

    /// The lease on the brief `key`.
    pub(super) fn lease(&self, key: &str) -> io::Result<Lease> {
        let (Some(expires), Some(number)) = (self.expires, self.number) else {
            return Err(invalid_data("invalid Registry lease"));
        };
        Ok(Lease {
            key: key.to_owned(),
            station: self.station.clone(),
            expires: seconds(expires),
            number,
            meta: LeaseMeta {
                adopt: self.adopt.clone(),
                agent: self.agent.clone(),
                mission_id: self.mission_id.clone(),
                operation: self.operation.clone(),
                role: (self.role_said == Some(true)).then(|| self.role.clone()),
            },
        })
    }
}

/// Gives the briefs `filter` answers `lease`, with `more` columns set in the same statement, and
/// answers how many there were.
pub(super) fn set_lease(
    tx: &mut Tx<'_>,
    filter: &Filter,
    lease: &LeaseRow,
    more: &[(&str, coqui_db::records::Expr)],
) -> io::Result<u64> {
    use coqui_db::records::Expr;
    let text = |value: &Option<String>| value.as_deref().map_or_else(Expr::null, Expr::value);
    let mut set = vec![
        ("lease_station", Expr::value(lease.station.as_str())),
        (
            "lease_expires",
            lease.expires.map_or_else(Expr::null, Expr::value),
        ),
        (
            "lease_number",
            lease.number.map_or_else(Expr::null, Expr::value),
        ),
        ("lease_adopt", text(&lease.adopt)),
        ("lease_agent", text(&lease.agent)),
        ("lease_mission_id", text(&lease.mission_id)),
        ("lease_operation", text(&lease.operation)),
        ("lease_role", text(&lease.role)),
        (
            "lease_role_said",
            lease.role_said.map_or_else(Expr::null, Expr::value),
        ),
    ];
    set.extend(more.iter().cloned());
    Ok(tx.records()?.update_where(&TABLE, filter, &set)?)
}

/// What leaves a brief without a lease.
pub(super) fn no_lease() -> Vec<(&'static str, coqui_db::records::Expr)> {
    LEASE_COLUMNS[1..]
        .iter()
        .map(|column| (*column, coqui_db::records::Expr::null()))
        .collect()
}

/// The leases on the briefs `filter` answers, in the order of their keys.
pub(super) fn leases(tx: &mut Tx<'_>, filter: Filter) -> io::Result<Vec<Lease>> {
    let query = Query::table(&TABLE)
        .columns(&LEASE_COLUMNS)
        .filter(filter.and(is_leased()))
        .order(Order::asc("key"));
    let found: Vec<LeaseCells> = tx.records()?.select(&query)?;
    found.into_iter().map(lease_of).collect()
}

/// The leases that have lapsed on the database's clock, which `now` is the expression of, in the
/// order of their keys: one statement, where the records' own clock is a statement more.
pub(super) fn lapsed_leases(tx: &mut Tx<'_>, now: &str) -> io::Result<Vec<Lease>> {
    let sql = format!(
        "SELECT key, lease_station, lease_expires, lease_expires_nsec, lease_number, lease_adopt, \
         lease_agent, lease_mission_id, lease_operation, lease_role, \
         CAST(lease_role_said AS INTEGER) FROM ai6_rec_briefs \
         WHERE state = 'claimed' AND lease_station IS NOT NULL \
         AND CAST(lease_expires AS DOUBLE PRECISION) \
         + CAST(lease_expires_nsec AS DOUBLE PRECISION) / 1e9 < {now} ORDER BY key"
    );
    tx.query(&sql, &[])?
        .iter()
        .map(|row| {
            let nanos = u32::try_from(row.int(3)?).unwrap_or_default();
            let expires = Timestamp::from_unix(row.int(2)?, nanos)
                .map_err(|_| invalid_data("invalid Registry lease"))?;
            lease_of((
                row.text(0)?,
                row.text(1)?,
                expires,
                row.int(4)?,
                row.opt_text(5)?,
                row.opt_text(6)?,
                row.opt_text(7)?,
                row.opt_text(8)?,
                row.opt_text(9)?,
                row.int(10)? != 0,
            ))
        })
        .collect()
}

fn lease_of(cells: LeaseCells) -> io::Result<Lease> {
    let (key, station, expires, number, adopt, agent, mission_id, operation, role, role_said) =
        cells;
    if station.trim().is_empty() {
        return Err(invalid_data("invalid Registry lease"));
    }
    let number =
        u32::try_from(number).map_err(|_| invalid_data("invalid Registry attempt count"))?;
    Ok(Lease {
        key,
        station,
        expires: seconds(expires),
        number,
        meta: LeaseMeta {
            adopt,
            agent,
            mission_id,
            operation,
            role: role_said.then_some(role),
        },
    })
}

impl HeldRow {
    pub(super) fn of(held: &HeldBrief) -> io::Result<Self> {
        Ok(Self {
            operation: held.operation.clone(),
            vetting: held.vetting.clone().into(),
            at: exact(held.held_at)?,
            eligible_at: held.eligible_at.map(end).transpose()?,
        })
    }
}

impl ClearanceRow {
    pub(super) fn of(clearance: &Clearance) -> io::Result<Self> {
        Ok(Self {
            kinds: clearance.kinds.iter().copied().collect(),
            digest: clearance.digest.clone(),
            by: clearance.by.clone(),
            at: exact(clearance.at)?,
        })
    }
}

impl BriefRow {
    /// A brief that enters the queue.
    pub(super) fn queued(record: &Brief, provenance: Option<Provenance>, changed: i64) -> Self {
        Self {
            key: record.key(),
            state: BriefState::New,
            brief: AskRow::of(record),
            provenance,
            provenance_spent: false,
            claims: 0,
            lease: None,
            cancel_requested_at: None,
            held: None,
            clearance: None,
            outcome: None,
            reported: false,
            report_attempts: 0,
            changed,
        }
    }

    /// Whether `station` has the lease, live or lapsed.
    pub(super) fn is_held_by(&self, station: &str) -> bool {
        self.lease
            .as_ref()
            .is_some_and(|lease| lease.station == station)
    }

    /// Whether the outcome filed is one `so` says.
    pub(super) fn ended_so(&self, so: fn(&MissionOutcome) -> bool) -> bool {
        self.outcome.as_ref().is_some_and(|outcome| so(&outcome.0))
    }

    /// The brief as it is stored, which says nothing of where it came from.
    pub(super) fn record(&self) -> Brief {
        self.brief.clone().brief()
    }

    /// The brief with the provenance it came with, unless that is spent.
    pub(super) fn brief(&self) -> Brief {
        self.with_provenance(!self.provenance_spent)
    }

    /// As [`brief`](Self::brief), with a spent provenance too.
    pub(super) fn brief_as_it_came(&self) -> Brief {
        self.with_provenance(true)
    }

    /// The brief as a reader of the Registry gets it: a done or failed one with the provenance
    /// it came with, as the file Registry answers it, and any other as [`brief`](Self::brief).
    pub(super) fn as_filed(&self) -> Brief {
        if matches!(self.state, BriefState::Done | BriefState::Failed) {
            self.brief_as_it_came()
        } else {
            self.brief()
        }
    }

    fn with_provenance(&self, with: bool) -> Brief {
        let mut brief = self.record();
        bona_fides::unseal(&mut brief, self.provenance.clone().filter(|_| with));
        brief
    }

    /// `brief`, which this row is of, as a reader of the Registry gets it.
    pub(super) fn filed(&self, brief: Brief) -> io::Result<FiledBrief> {
        brief.validate()?;
        Ok(FiledBrief {
            brief,
            state: self.state.word().to_owned(),
            runs: u32::try_from(self.claims).unwrap_or(u32::MAX),
            outcome: self.outcome.clone().map(Serde::into_inner),
        })
    }

    pub(super) fn held_brief(&self) -> Option<HeldBrief> {
        self.held.as_ref().map(|held| HeldBrief {
            operation: held.operation.clone(),
            brief: self.record(),
            vetting: held.vetting.0.clone(),
            held_at: seconds(held.at),
            eligible_at: held.eligible_at.map(seconds),
        })
    }

    pub(super) fn clearance(&self) -> Option<Clearance> {
        self.clearance.as_ref().map(|clearance| Clearance {
            kinds: clearance.kinds.iter().copied().collect(),
            digest: clearance.digest.clone(),
            by: clearance.by.clone(),
            at: seconds(clearance.at),
        })
    }
}

impl super::SqlRegistry {
    /// Removes the brief `key` with its lease and its transcript, and their copies in the tables the
    /// move kept; answers how many briefs that was. The caller holds both tables.
    pub(super) fn remove_brief(&self, tx: &mut Tx<'_>, key: &str) -> io::Result<u64> {
        for family in [&FAMILY, &LEASES] {
            if self.db.keeps(family.kept) {
                tx.execute(
                    &format!("DELETE FROM {} WHERE key = $1", family.kept),
                    &[key.into()],
                )?;
            }
        }
        tx.records()?.delete(&TRANSCRIPTS, &[key.into()])?;
        Ok(tx.records()?.delete(&TABLE, &[key.into()])?.into())
    }
}

/// The brief `key`, in whatever state it is.
pub(super) fn brief_in(tx: &mut Tx<'_>, key: &str) -> io::Result<Option<BriefRow>> {
    Ok(tx
        .records()?
        .get(&TABLE, &[key.into()])?
        .map(|stored| stored.row))
}

/// Whether `error` says a row did not read, as against the database failing.
pub(super) fn is_unread(error: &coqui_db::Error) -> bool {
    error.kind() == ErrorKind::InvalidData && error.row_key().is_some()
}

/// The briefs `query` answers, in its order; `None` when one does not read.
pub(super) fn found(tx: &mut Tx<'_>, query: &Query) -> io::Result<Option<Vec<BriefRow>>> {
    match tx.records()?.rows(&TABLE, query) {
        Ok(rows) => Ok(Some(rows.into_iter().map(|stored| stored.row).collect())),
        Err(error) if is_unread(&error) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// The briefs `query` answers that read, in its order, one by one.
pub(super) fn one_by_one(tx: &mut Tx<'_>, query: &Query) -> io::Result<Vec<BriefRow>> {
    let keys: Vec<(String,)> = tx.records()?.select(query)?;
    let mut rows = Vec::with_capacity(keys.len());
    for (key,) in keys {
        match tx.records()?.get(&TABLE, &[key.into()]) {
            Ok(found) => rows.extend(found.map(|stored| stored.row)),
            Err(error) if is_unread(&error) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(rows)
}

/// What a stored brief still says in its plain columns, each as stored or absent.
#[derive(Debug, Default)]
pub(super) struct Plain {
    pub(super) title: Option<String>,
    pub(super) body: Option<String>,
    pub(super) id: Option<String>,
    pub(super) mission_id: Option<String>,
    pub(super) handle: Option<String>,
    pub(super) name: Option<String>,
    pub(super) source: Option<String>,
    pub(super) operation: Option<String>,
    pub(super) agent: Option<String>,
    pub(super) role: Option<String>,
    pub(super) priority: Option<i64>,
    pub(super) url: Option<String>,
    pub(super) created: Option<String>,
    pub(super) claims: Option<i64>,
}

impl BriefRow {
    /// The brief `key` as a settle files it: what read of it in `plain`, in `state`, with
    /// `outcome`, holding no lease, no hold and no clearance, and owing nobody a report.
    pub(super) fn settled(
        key: &str,
        state: BriefState,
        plain: Plain,
        outcome: MissionOutcome,
        changed: i64,
    ) -> io::Result<Self> {
        let made = |plain: &Plain, named: bool| BriefRow {
            key: key.to_owned(),
            state,
            brief: AskRow {
                title: plain
                    .title
                    .clone()
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| "(a record that did not read)".to_owned()),
                body: plain.body.clone().unwrap_or_default(),
                id: plain
                    .id
                    .clone()
                    .filter(|id| !id.is_empty())
                    .unwrap_or_else(|| key.to_owned()),
                mission_id: plain.mission_id.clone(),
                handle: plain.handle.clone().filter(|_| named),
                name: plain.name.clone(),
                source: plain
                    .source
                    .clone()
                    .filter(|source| !source.is_empty())
                    .unwrap_or_else(|| "unknown".to_owned()),
                operation: plain.operation.clone(),
                agent: plain.agent.clone(),
                role: plain.role.clone(),
                tags: Vec::new(),
                stations: Vec::new(),
                web: None,
                priority: plain.priority.unwrap_or_default(),
                url: plain.url.clone(),
                data: DataRow::from(BriefData::default()),
                created: plain.created.clone().unwrap_or_default(),
                version: 1,
            },
            provenance: None,
            provenance_spent: false,
            claims: plain.claims.unwrap_or_default(),
            lease: None,
            cancel_requested_at: None,
            held: None,
            clearance: None,
            outcome: Some(Serde::new(outcome.clone())),
            reported: true,
            report_attempts: 0,
            changed,
        };
        // A handle that no longer reads as one is left out; the Mission keeps its key.
        let row = made(&plain, true);
        if row.brief.clone().brief().validate().is_ok() {
            return Ok(row);
        }
        let row = made(&plain, false);
        row.brief.clone().brief().validate()?;
        Ok(row)
    }
}
