//! Run records and their fenced leases in a table of records: one column a field, a struct's
//! fields each their own column, a list one column of guatiao's wire form.
//!
//! A write takes the Registry's clock, since it decides on the brief's lease and on the
//! Headquarters term, then holds the table before it reads the Run it changes.

use std::collections::BTreeMap;
use std::io;
use std::sync::LazyLock;
use std::time::Duration;

use coqui_db::records::{Expr, Filter, Order, Query, RecordTx, Table};
use guatiao::Timestamp;

use super::briefs::lease_in;
use super::db::{Row, Tx};
use super::moves::{Family, GiveBack};
use super::rows::{bounded, instant, moment, seconds};
use super::stations::headquarters_in;
use super::{SqlRegistry, to_json};
use crate::bounds::Limit;
use crate::directorates::m::deliverables::Deliverable;
use crate::directorates::m::mission::MissionState;
use crate::directorates::m::roster::RouteRef;
use crate::directorates::medical::exposure::{Exposure, Restriction};
use crate::directorates::q::safehouse::SafeHouseCheckpoint;
use crate::directorates::registry::accounts::AccountRef;
use crate::directorates::registry::limits::RunLimits;
use crate::directorates::registry::renames::Renaming;
use crate::directorates::registry::runs::{
    BriefGeneration, Evidence, FinalReport, Judging, MissionVerdict, NewRun, OutcomeVerdict,
    RanLoadout, RanOn, RunEnd, RunError, RunInput, RunLaunch, RunQuery, RunRecord, RunResult,
    RunStart, RunStatus, RunStore, RunUpdate, apply_fenced, apply_probe_request,
    apply_recommendation, apply_verdict, check_brief, judged_run, latest, lose, merged_exposure,
    opened, parse_run, same_run, settle_results, take, validate_final_report, validate_new_run,
    validate_run_id, validate_verdict,
};
use crate::directorates::registry::store::{invalid_data, validate_station_id};

/// A list of a type that crosses through serde, as one column.
pub(super) mod listed {
    pub(in super::super) use guatiao_serde::adapt::{from_value, to_value_in};

    pub(in super::super) fn kind(alloc: guatiao::Alloc) -> guatiao::schema::KindBuilder {
        use guatiao::schema::KindBuilder;
        KindBuilder::list_in(alloc, KindBuilder::any_in(alloc))
    }
}

/// A [`RunRecord`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct RunRow {
    id: String,
    mission_id: String,
    handle: Option<String>,
    operation: Option<String>,
    provider_id: Option<String>,
    station: String,
    theater: Option<String>,
    number: u32,
    predecessor: Option<String>,
    status: RunStatus,
    parked_until: Option<Timestamp>,
    lease_expires: Timestamp,
    fence: u64,
    #[map(with = listed)]
    exposure: Vec<Exposure>,
    launch: Option<RunLaunch>,
    recent: Vec<String>,
    checkpoint: Option<SafeHouseCheckpoint>,
    checkpointed_at: Option<Timestamp>,
    lost: Option<String>,
    ended_by: Option<RunEnd>,
    last_activity_at: Option<Timestamp>,
    account: Option<AccountRef>,
    opened_at: Option<Timestamp>,
    closed_at: Option<Timestamp>,
    result: Option<ResultRow>,
    window: Option<String>,
    verdict: Option<VerdictRow>,
    #[map(with = listed)]
    deliverables: Vec<Deliverable>,
    #[map(with = listed)]
    derived: Vec<Deliverable>,
    #[map(with = listed)]
    claimed: Vec<Deliverable>,
    #[map(with = listed)]
    evidence: Vec<Evidence>,
    probe_requested: Option<Timestamp>,
    comments_through: Option<String>,
    compacted_to: Option<u64>,
    recommendation: Option<VerdictRow>,
    #[map(with = listed)]
    starts: Vec<RunStart>,
    ran_on: Option<RanOnRow>,
    restrictions: Option<Vec<Restriction>>,
    #[map(with = listed)]
    loadouts: Vec<RanLoadout>,
    brief: Option<BriefGeneration>,
    input: Option<RunInput>,
}

/// A [`RunResult`]; `state` is the word, which another build may have written.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct ResultRow {
    state: String,
    reason: Option<String>,
    denied_tools: u32,
    changes: Option<u32>,
    since: Option<Timestamp>,
}

/// A [`MissionVerdict`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct VerdictRow {
    verdict: OutcomeVerdict,
    note: Option<String>,
    amendment: Option<String>,
    by: String,
    at: Timestamp,
}

/// A [`RanOn`], its route beside its revision.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct RanOnRow {
    handler: String,
    model: Option<String>,
    pool: Option<String>,
    revision: Option<String>,
}

/// The statuses of a Run that can still be taken or written.
const OPEN: [&str; 2] = ["active", "parked"];

/// The results after which nothing more is reported (`ResultState::ends`).
const ENDS: [MissionState; 4] = [
    MissionState::Done,
    MissionState::Failed,
    MissionState::Abandoned,
    MissionState::Blown,
];

fn is_open() -> Filter {
    Filter::in_list("status", OPEN)
}

fn is_unsettled() -> Filter {
    Filter::in_list("result_state", ENDS.map(MissionState::word)).not()
}

pub(super) static TABLE: LazyLock<Table<RunRow>> = LazyLock::new(|| {
    let mut table = Table::new::<RunRow>(FAMILY.records).key(&["id"]);
    for flat in [
        "launch",
        "checkpoint",
        "ended_by",
        "account",
        "result",
        "verdict",
        "recommendation",
        "ran_on",
        "brief",
    ] {
        table = table.flatten(flat);
    }
    for at in [
        "parked_until",
        "lease_expires",
        "checkpointed_at",
        "last_activity_at",
        "opened_at",
        "closed_at",
        "result_since",
        "verdict_at",
        "probe_requested",
        "recommendation_at",
    ] {
        table = table.native_timestamp(at);
    }
    table
        .index(&["mission_id", "number"])
        .index(&["operation", "closed_at"])
        .index(&["provider_id"])
        .index_where(&["id"], &is_open())
        .index_where(&["mission_id"], &is_unsettled())
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_runs",
    kept: "ai6_kept_runs",
    key: &["run_id"],
    columns: &["record"],
    records: "ai6_rec_runs",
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
            kept: ("ai6_kept_runs", &["run_id"], "record"),
            same: |text, row| {
                old_record(text)
                    .and_then(|record| RunRow::of(&record))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| {
                let record = RunRecord::from(row.clone());
                tx.execute(
                    "INSERT INTO ai6_kept_runs (run_id, mission_id, record, revision) \
                     VALUES ($1, $2, $3, $4) ON CONFLICT (run_id) \
                     DO UPDATE SET mission_id = excluded.mission_id, record = excluded.record, \
                     revision = excluded.revision",
                    &[
                        record.id.as_str().into(),
                        record.mission_id.as_str().into(),
                        to_json(&record)?.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run(tx)
    },
};

/// The record an earlier build kept as text, whatever its length.
fn old_record(text: &str) -> io::Result<RunRecord> {
    let limits = RunLimits {
        record_bytes: Limit::UNBOUNDED,
        ..RunLimits::default()
    };
    parse_run(text.as_bytes(), &limits)
}

fn old_row(row: &Row) -> io::Result<RunRow> {
    let record = old_record(&row.text(1)?)?;
    if record.id != row.text(0)? {
        return Err(invalid_data("the Run has another id than its row"));
    }
    RunRow::of(&record)
}

impl RunRow {
    fn of(record: &RunRecord) -> io::Result<Self> {
        let at = |at: Option<f64>| at.map(instant).transpose();
        let record = record.clone();
        Ok(Self {
            id: record.id,
            mission_id: record.mission_id,
            handle: record.handle,
            operation: record.operation,
            provider_id: record.provider_id,
            station: record.station,
            theater: record.theater,
            number: record.number,
            predecessor: record.predecessor,
            status: record.status,
            parked_until: at(record.parked_until)?,
            lease_expires: instant(record.lease_expires)?,
            fence: record.fence,
            exposure: record.exposure,
            launch: record.launch,
            recent: record.recent,
            checkpoint: record.checkpoint,
            checkpointed_at: at(record.checkpointed_at)?,
            lost: record.lost,
            ended_by: record.ended_by,
            last_activity_at: at(record.last_activity_at)?,
            account: record.account,
            opened_at: at(record.opened_at)?,
            closed_at: at(record.closed_at)?,
            result: record.result.map(ResultRow::of).transpose()?,
            window: record.window,
            verdict: record.verdict.map(VerdictRow::of).transpose()?,
            deliverables: record.deliverables,
            derived: record.derived,
            claimed: record.claimed,
            evidence: record.evidence,
            probe_requested: at(record.probe_requested)?,
            comments_through: record.comments_through,
            compacted_to: record.compacted_to,
            recommendation: record.recommendation.map(VerdictRow::of).transpose()?,
            starts: record.starts,
            ran_on: record.ran_on.map(Into::into),
            restrictions: record.restrictions,
            loadouts: record.loadouts,
            brief: record.brief,
            input: record.input,
        })
    }
}

impl ResultRow {
    fn of(result: RunResult) -> io::Result<Self> {
        let since = result
            .since
            .map(|since| {
                i64::try_from(since)
                    .ok()
                    .and_then(|since| Timestamp::from_unix(since, 0).ok())
                    .ok_or_else(|| invalid_data("a time is outside the years 0000 to 9999"))
            })
            .transpose()?;
        Ok(Self {
            state: result.state.as_str().to_owned(),
            reason: result.reason,
            denied_tools: result.denied_tools,
            changes: result.changes,
            since,
        })
    }
}

impl From<ResultRow> for RunResult {
    fn from(row: ResultRow) -> Self {
        Self {
            state: row.state.into(),
            reason: row.reason,
            denied_tools: row.denied_tools,
            changes: row.changes,
            since: row
                .since
                .and_then(|since| u64::try_from(since.seconds()).ok()),
        }
    }
}

impl From<RanOn> for RanOnRow {
    fn from(ran_on: RanOn) -> Self {
        Self {
            handler: ran_on.route.handler,
            model: ran_on.route.model,
            pool: ran_on.route.pool,
            revision: ran_on.revision,
        }
    }
}

impl From<RanOnRow> for RanOn {
    fn from(row: RanOnRow) -> Self {
        Self::new(
            row.revision,
            RouteRef::new(row.handler, row.model, row.pool),
        )
    }
}

impl VerdictRow {
    fn of(verdict: MissionVerdict) -> io::Result<Self> {
        Ok(Self {
            verdict: verdict.verdict,
            note: verdict.note,
            amendment: verdict.amendment,
            by: verdict.by,
            at: instant(verdict.at)?,
        })
    }
}

impl From<VerdictRow> for MissionVerdict {
    fn from(row: VerdictRow) -> Self {
        Self::new(row.verdict, row.by, seconds(row.at), row.note).amendment(row.amendment)
    }
}

impl From<RunRow> for RunRecord {
    fn from(row: RunRow) -> Self {
        Self {
            id: row.id,
            mission_id: row.mission_id,
            handle: row.handle,
            operation: row.operation,
            provider_id: row.provider_id,
            station: row.station,
            theater: row.theater,
            number: row.number,
            predecessor: row.predecessor,
            status: row.status,
            parked_until: row.parked_until.map(seconds),
            lease_expires: seconds(row.lease_expires),
            fence: row.fence,
            exposure: row.exposure,
            launch: row.launch,
            recent: row.recent,
            checkpoint: row.checkpoint,
            checkpointed_at: row.checkpointed_at.map(seconds),
            lost: row.lost,
            ended_by: row.ended_by,
            last_activity_at: row.last_activity_at.map(seconds),
            account: row.account,
            opened_at: row.opened_at.map(seconds),
            closed_at: row.closed_at.map(seconds),
            result: row.result.map(Into::into),
            window: row.window,
            verdict: row.verdict.map(Into::into),
            deliverables: row.deliverables,
            derived: row.derived,
            claimed: row.claimed,
            evidence: row.evidence,
            probe_requested: row.probe_requested.map(seconds),
            comments_through: row.comments_through,
            compacted_to: row.compacted_to,
            recommendation: row.recommendation.map(Into::into),
            starts: row.starts,
            ran_on: row.ran_on.map(Into::into),
            restrictions: row.restrictions,
            loadouts: row.loadouts,
            brief: row.brief,
            input: row.input,
        }
    }
}

fn term(tx: &mut Tx<'_>) -> io::Result<u64> {
    Ok(headquarters_in(tx)?.map_or(0, |lease| lease.term()))
}

/// Gives the Runs that name what `renaming` moves its new name. The caller holds the table.
pub(super) fn rename_in(records: &mut RecordTx<'_>, renaming: &Renaming) -> io::Result<()> {
    let filters = match renaming {
        Renaming::Account { from, .. } => vec![
            Filter::eq("account_pool", from.pool.as_str())
                .and(Filter::eq("account_account", from.account.as_str())),
        ],
        Renaming::Pool { from, .. } => ["account_pool", "launch_pool", "ran_on_pool"]
            .into_iter()
            .map(|column| Filter::eq(column, from.as_str()))
            .collect(),
    };
    for filter in filters {
        let found = records.find(&TABLE, &filter, &Order::by_key(), usize::MAX)?;
        for stored in found {
            let mut record = RunRecord::from(stored.row.clone());
            if renaming.rename_run(&mut record) {
                let mut row = stored.row;
                row.account = record.account;
                row.launch = record.launch;
                row.ran_on = record.ran_on.map(Into::into);
                records.put(&TABLE, &row)?;
            }
        }
    }
    Ok(())
}

/// Waits for the earlier writers of Runs, before anything a write decides on is read.
pub(super) fn hold(tx: &mut Tx<'_>) -> io::Result<()> {
    Ok(tx.records()?.hold(&[&*TABLE])?)
}

pub(super) fn run_in(tx: &mut Tx<'_>, id: &str) -> io::Result<Option<RunRecord>> {
    let found = tx.records()?.get(&TABLE, &[id.into()])?;
    Ok(found.map(|stored| stored.row.into()))
}

/// Keeps `record` and answers it as it was kept: its times to the microsecond.
fn put_run(tx: &mut Tx<'_>, record: &RunRecord, limits: &RunLimits) -> io::Result<RunRecord> {
    if !bounded(record, limits.record_bytes)? {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Run record exceeds the size limit",
        ));
    }
    let row = RunRow::of(record)?;
    tx.records()?.put(&TABLE, &row)?;
    Ok(row.into())
}

/// The Runs `filter` answers, in the order of their UIDs.
fn find(tx: &mut Tx<'_>, filter: &Filter) -> io::Result<Vec<RunRecord>> {
    let found = tx
        .records()?
        .find(&TABLE, filter, &Order::by_key(), usize::MAX)?;
    Ok(found.into_iter().map(|stored| stored.row.into()).collect())
}

pub(super) fn mission_records(tx: &mut Tx<'_>, mission: &str) -> io::Result<Vec<RunRecord>> {
    find(tx, &Filter::eq("mission_id", mission))
}

impl SqlRegistry {
    /// Removes the Runs of `mission`, with their copies in the table the move kept, and answers
    /// how many Runs there were.
    pub(super) fn remove_mission_runs(&self, tx: &mut Tx<'_>, mission: &str) -> io::Result<u64> {
        if self.db.keeps(FAMILY.kept) {
            tx.execute(
                "DELETE FROM ai6_kept_runs WHERE mission_id = $1",
                &[mission.into()],
            )?;
        }
        Ok(tx
            .records()?
            .delete_where(&TABLE, &Filter::eq("mission_id", mission))?)
    }

    /// As [`remove_mission_runs`](Self::remove_mission_runs), for the one Run `id`.
    pub(super) fn remove_run(&self, tx: &mut Tx<'_>, id: &str) -> io::Result<u64> {
        if self.db.keeps(FAMILY.kept) {
            tx.execute("DELETE FROM ai6_kept_runs WHERE run_id = $1", &[id.into()])?;
        }
        Ok(tx.records()?.delete(&TABLE, &[id.into()])?.into())
    }
}

/// How many Runs there are.
fn count(tx: &mut Tx<'_>) -> io::Result<u64> {
    Ok(tx.records()?.count(&TABLE, &Filter::all())?)
}

/// How many ids one statement names; more are read in several.
pub(super) const AT_ONCE: usize = 500;

/// The conditions on the ids `query` lists, each a part one statement can carry: no condition
/// when it lists none.
fn listed_ids(query: &RunQuery) -> Vec<Filter> {
    let parts = |column: &str, ids: &std::collections::BTreeSet<String>| -> Vec<Filter> {
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        ids.chunks(AT_ONCE)
            .map(|ids| Filter::in_list(column, ids.iter().copied()))
            .collect()
    };
    let mut filters = vec![Filter::all()];
    for (column, ids) in [
        ("mission_id", &query.missions),
        ("provider_id", &query.providers),
    ] {
        let Some(ids) = ids else { continue };
        let parts = parts(column, ids);
        filters = filters
            .iter()
            .flat_map(|filter| parts.iter().map(|part| filter.clone().and(part.clone())))
            .collect();
    }
    filters
}

/// What `query` asks beside the ids it lists, with the Runs `filter` names.
fn asked(query: &RunQuery, mut filter: Filter) -> io::Result<Filter> {
    if let Some(operation) = &query.operation {
        filter = filter.and(Filter::eq("operation", operation.as_str()));
    }
    if let Some(since) = query.since {
        let since = moment(since)?;
        filter = filter.and(
            Filter::ge("closed_at", since)
                .or(Filter::is_null("closed_at").and(Filter::ge("opened_at", since))),
        );
    }
    if query.open {
        filter = filter.and(is_open());
    }
    if query.unsettled {
        filter = filter.and(is_unsettled());
    }
    if query.provided {
        filter = filter.and(Filter::not_null("provider_id"));
    }
    if query.latest {
        let newest = Query::table(&TABLE)
            .filter(filter.clone())
            .select([
                Expr::column("mission_id"),
                Expr::max(Expr::column("number")).named("newest"),
            ])
            .group_by(&["mission_id"]);
        filter = filter.and(Filter::tuple_in_query(&["mission_id", "number"], newest));
    }
    Ok(filter)
}

/// When a change happens: at a given time, or now on the database's clock.
fn when(tx: &mut Tx<'_>, at: Option<f64>) -> io::Result<f64> {
    at.map_or_else(|| tx.now(), Ok)
}

impl SqlRegistry {
    /// Changes one Run record under the Registry clock at `at` (the database's clock when
    /// `None`); `change` may read the Headquarters term in the same transaction.
    fn change_run(
        &self,
        id: &str,
        at: Option<f64>,
        change: impl FnOnce(&mut RunRecord, &mut Tx<'_>, f64) -> Result<(), RunError>,
    ) -> Result<RunRecord, RunError> {
        validate_run_id(id, &self.current_limits().runs)?;
        self.write(|tx, _| {
            hold(tx)?;
            let mut record = run_in(tx, id)?.ok_or(RunError::NotFound)?;
            let now = when(tx, at)?;
            change(&mut record, tx, now)?;
            Ok(put_run(tx, &record, &self.current_limits().runs)?)
        })
    }

    /// The Run a person's word on a Mission is on, read in the transaction that writes it.
    fn judged_in(
        &self,
        tx: &mut Tx<'_>,
        operation: &str,
        mission_id: &str,
        run: Option<&str>,
        judging: Judging,
    ) -> Result<RunRecord, RunError> {
        let records = mission_records(tx, mission_id)?;
        judged_run(records, operation, run, judging, |key| lease_in(tx, key))
    }

    fn open_run_when(
        &self,
        new: NewRun,
        ttl: Duration,
        at: Option<f64>,
    ) -> Result<RunRecord, RunError> {
        validate_new_run(&new, &self.current_limits().runs)?;
        self.write(|tx, _| {
            hold(tx)?;
            if run_in(tx, &new.run_id)?.is_some()
                || mission_records(tx, &new.mission_id)?
                    .iter()
                    .any(|record| same_run(record, &new))
            {
                return Err(RunError::Exists);
            }
            if !self.current_limits().runs.records.allows(count(tx)? + 1) {
                return Err(io::Error::other("too many Run records").into());
            }
            let now = when(tx, at)?;
            if let Some(brief) = &new.brief {
                check_brief(
                    Some(brief),
                    lease_in(tx, &brief.key)?.as_ref(),
                    &new.station,
                )?;
            }
            let record = opened(new, ttl, now, term(tx)?);
            Ok(put_run(tx, &record, &self.current_limits().runs)?)
        })
    }

    fn take_run_when(
        &self,
        id: &str,
        station: &str,
        ttl: Duration,
        at: Option<f64>,
    ) -> Result<RunRecord, RunError> {
        validate_station_id(station)?;
        self.change_run(id, at, |record, tx, now| {
            take(record, station, ttl, now, || term(tx))
        })
    }

    fn write_fenced_when(
        &self,
        id: &str,
        station: &str,
        fence: u64,
        at: Option<f64>,
        renew: Option<Duration>,
        update: RunUpdate,
    ) -> Result<RunRecord, RunError> {
        self.change_run(id, at, |record, tx, now| {
            apply_fenced(
                record,
                station,
                fence,
                now,
                renew,
                update,
                &self.current_limits().runs,
            )?;
            if let Some(brief) = &record.brief {
                check_brief(Some(brief), lease_in(tx, &brief.key)?.as_ref(), station)?;
            }
            Ok(())
        })
    }

    fn lose_run_when(
        &self,
        id: &str,
        reason: &str,
        at: Option<f64>,
    ) -> Result<RunRecord, RunError> {
        self.change_run(id, at, |record, tx, now| {
            lose(
                record,
                reason,
                now,
                || term(tx),
                &self.current_limits().runs,
            )
        })
    }

    #[cfg(test)]
    pub(crate) fn open_run_at(
        &self,
        new: NewRun,
        ttl: Duration,
        now: f64,
    ) -> Result<RunRecord, RunError> {
        self.open_run_when(new, ttl, Some(now))
    }

    #[cfg(test)]
    pub(crate) fn take_run_at(
        &self,
        id: &str,
        station: &str,
        ttl: Duration,
        now: f64,
    ) -> Result<RunRecord, RunError> {
        self.take_run_when(id, station, ttl, Some(now))
    }

    #[cfg(test)]
    pub(crate) fn write_fenced(
        &self,
        id: &str,
        station: &str,
        fence: u64,
        now: f64,
        renew: Option<Duration>,
        update: RunUpdate,
    ) -> Result<RunRecord, RunError> {
        self.write_fenced_when(id, station, fence, Some(now), renew, update)
    }

    #[cfg(test)]
    pub(crate) fn lose_run_at(
        &self,
        id: &str,
        reason: &str,
        now: f64,
    ) -> Result<RunRecord, RunError> {
        self.lose_run_when(id, reason, Some(now))
    }
}

impl RunStore for SqlRegistry {
    fn find_runs(&self, query: &RunQuery) -> io::Result<Vec<RunRecord>> {
        let mut found = Vec::new();
        for ids in listed_ids(query) {
            let filter = asked(query, ids)?;
            found.extend(self.read_lone(|tx| find(tx, &filter))?);
        }
        found.sort_by(|a: &RunRecord, b| a.id.cmp(&b.id));
        Ok(found)
    }

    fn run_counts(&self) -> io::Result<BTreeMap<String, u64>> {
        let query = Query::table(&TABLE)
            .select([Expr::column("mission_id"), Expr::count().named("runs")])
            .group_by(&["mission_id"]);
        let counts: Vec<(String, i64)> =
            self.read_lone(|tx| -> io::Result<_> { Ok(tx.records()?.select(&query)?) })?;
        Ok(counts
            .into_iter()
            .map(|(mission, runs)| (mission, runs.unsigned_abs()))
            .collect())
    }

    fn open_run(&self, new: NewRun, ttl: Duration) -> Result<RunRecord, RunError> {
        self.open_run_when(new, ttl, None)
    }

    fn run(&self, id: &str) -> io::Result<Option<RunRecord>> {
        validate_run_id(id, &self.current_limits().runs)?;
        self.read_lone(|tx| run_in(tx, id))
    }

    fn mission_exposure(&self, mission_id: &str) -> io::Result<Vec<Exposure>> {
        Ok(merged_exposure(self.mission_runs(mission_id)?))
    }

    fn runs(&self) -> io::Result<Vec<RunRecord>> {
        self.read_lone(|tx| find(tx, &Filter::all()))
    }

    fn mission_runs(&self, mission_id: &str) -> io::Result<Vec<RunRecord>> {
        self.read_lone(|tx| mission_records(tx, mission_id))
    }

    fn take_run(&self, id: &str, station: &str, ttl: Duration) -> Result<RunRecord, RunError> {
        self.take_run_when(id, station, ttl, None)
    }

    fn renew_run(
        &self,
        id: &str,
        station: &str,
        fence: u64,
        ttl: Duration,
    ) -> Result<RunRecord, RunError> {
        self.write_fenced_when(id, station, fence, None, Some(ttl), RunUpdate::default())
    }

    fn update_run(
        &self,
        id: &str,
        station: &str,
        fence: u64,
        update: RunUpdate,
    ) -> Result<RunRecord, RunError> {
        self.write_fenced_when(id, station, fence, None, None, update)
    }

    fn lose_run(&self, id: &str, reason: &str) -> Result<RunRecord, RunError> {
        self.lose_run_when(id, reason, None)
    }

    fn settle_results(
        &self,
        mission_id: &str,
        window: Option<&str>,
        latest: &RunResult,
        earlier: &RunResult,
    ) -> io::Result<usize> {
        self.write(|tx, _| {
            hold(tx)?;
            let all = mission_records(tx, mission_id)?;
            let changed = settle_results(all, window, latest, earlier, &self.current_limits().runs);
            for record in &changed {
                put_run(tx, record, &self.current_limits().runs)?;
            }
            Ok::<_, io::Error>(changed.len())
        })
    }

    fn latest_run(&self, mission_id: &str) -> io::Result<Option<RunRecord>> {
        Ok(latest(self.mission_runs(mission_id)?))
    }

    fn record_verdict_on(
        &self,
        operation: &str,
        mission_id: &str,
        run: Option<&str>,
        verdict: &MissionVerdict,
    ) -> Result<RunRecord, RunError> {
        validate_verdict(verdict, &self.current_limits().runs)?;
        self.write(|tx, _| {
            hold(tx)?;
            let mut record = self.judged_in(tx, operation, mission_id, run, Judging::Verdict)?;
            apply_verdict(&mut record, verdict.clone())?;
            Ok(put_run(tx, &record, &self.current_limits().runs)?)
        })
    }

    fn record_recommendation_on(
        &self,
        operation: &str,
        mission_id: &str,
        run: Option<&str>,
        recommendation: &MissionVerdict,
    ) -> Result<RunRecord, RunError> {
        validate_verdict(recommendation, &self.current_limits().runs)?;
        self.write(|tx, _| {
            hold(tx)?;
            let mut record = self.judged_in(tx, operation, mission_id, run, Judging::Verifying)?;
            apply_recommendation(&mut record, recommendation.clone())?;
            Ok(put_run(tx, &record, &self.current_limits().runs)?)
        })
    }

    fn request_probe_on(
        &self,
        operation: &str,
        mission_id: &str,
        run: Option<&str>,
        at: f64,
    ) -> Result<RunRecord, RunError> {
        self.write(|tx, _| {
            hold(tx)?;
            let mut record = self.judged_in(tx, operation, mission_id, run, Judging::Verifying)?;
            apply_probe_request(&mut record, at)?;
            Ok(put_run(tx, &record, &self.current_limits().runs)?)
        })
    }

    fn file_final_report(
        &self,
        report: &FinalReport,
        station: &str,
        fence: u64,
    ) -> Result<(), RunError> {
        validate_final_report(report, &self.current_limits().runs)?;
        self.put_final_report(report, station, fence)
    }

    fn final_report(&self, run_id: &str) -> io::Result<Option<FinalReport>> {
        validate_run_id(run_id, &self.current_limits().runs)?;
        self.find_final_report(run_id)
    }
}
