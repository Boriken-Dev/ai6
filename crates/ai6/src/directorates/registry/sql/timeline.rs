//! The activity timeline in a table of records: a read asks for the events it wants by their
//! Operation, their place and what they name.
//!
//! Times are kept to the nanosecond: a client holds its place in a timeline as the time of an event,
//! to the last digit.

use std::collections::BTreeMap;
use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Filter, Order, Query, Table};
use guatiao::Timestamp;

use super::db::{Row, Tx, Value};
use super::moves::{Family, GiveBack};
use super::rows::{exact, place, seconds, unread};
use super::{SqlRegistry, to_json};
use crate::directorates::registry::limits::TimelineLimits;
use crate::directorates::registry::store::invalid_data;
use crate::directorates::registry::timeline::{
    EventField, EventQuery, Most, TimelineDetailKey, TimelineEvent, TimelineStore,
};

/// A [`TimelineEvent`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct EventRow {
    id: String,
    at: Timestamp,
    kind: String,
    action: String,
    operation: String,
    station: Option<String>,
    mission: Option<String>,
    run: Option<String>,
    actor: Option<String>,
    detail: BTreeMap<String, String>,
}

pub(super) static TABLE: LazyLock<Table<EventRow>> = LazyLock::new(|| {
    Table::new::<EventRow>(FAMILY.records)
        .key(&["id"])
        .index(&["at", "id"])
        .index(&["operation", "at", "id"])
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_timeline",
    kept: "ai6_kept_timeline",
    key: &["id"],
    columns: &["event"],
    records: "ai6_rec_timeline",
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
            kept: ("ai6_kept_timeline", &["id"], "event"),
            same: |text, row| {
                old_event(text)
                    .and_then(|event| EventRow::of(&event))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| {
                let event = TimelineEvent::from(row.clone());
                tx.execute(
                    "INSERT INTO ai6_kept_timeline (id, operation, at_micros, event, revision) \
                     VALUES ($1, $2, $3, $4, $5) ON CONFLICT (id) \
                     DO UPDATE SET operation = excluded.operation, \
                     at_micros = excluded.at_micros, event = excluded.event, \
                     revision = excluded.revision",
                    &[
                        event.id.as_str().into(),
                        event.operation.as_str().into(),
                        i64::try_from(event.micros()).unwrap_or(i64::MAX).into(),
                        to_json(&event)?.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run(tx)
    },
};

fn old_event(text: &str) -> io::Result<TimelineEvent> {
    serde_json::from_str(text).map_err(|error| unread("a timeline event", &error))
}

fn old_row(row: &Row) -> io::Result<EventRow> {
    let event = old_event(&row.text(1)?)?;
    if event.id != row.text(0)? {
        return Err(invalid_data("the event has another id than its row"));
    }
    EventRow::of(&event)
}

impl EventRow {
    fn of(event: &TimelineEvent) -> io::Result<Self> {
        Ok(Self {
            id: event.id.clone(),
            at: exact(event.at)?,
            kind: event.kind.clone(),
            action: event.action.clone(),
            operation: event.operation.clone(),
            station: event.station.clone(),
            mission: event.mission.clone(),
            run: event.run.clone(),
            actor: event.actor.clone(),
            detail: event
                .detail
                .iter()
                .map(|(key, value)| (key.as_str().to_owned(), value.clone()))
                .collect(),
        })
    }
}

impl From<EventRow> for TimelineEvent {
    fn from(row: EventRow) -> Self {
        Self {
            id: row.id,
            at: seconds(row.at),
            kind: row.kind,
            action: row.action,
            operation: row.operation,
            station: row.station,
            mission: row.mission,
            run: row.run,
            actor: row.actor,
            detail: row
                .detail
                .into_iter()
                .map(|(key, value)| (TimelineDetailKey::from_name(key), value))
                .collect(),
        }
    }
}

/// The order the events happened in.
fn oldest() -> Order {
    Order::asc("at").then_asc("id")
}

fn asked(query: &EventQuery) -> Filter {
    let mut filter = Filter::eq("operation", query.operation.as_str());
    for (field, value) in &query.fields {
        let column = match field {
            EventField::Kind => "kind",
            EventField::Action => "action",
            EventField::Station => "station",
            EventField::Mission => "mission",
            EventField::Run => "run",
            EventField::Actor => "actor",
        };
        filter = filter.and(Filter::eq(column, value.as_str()));
    }
    let of = |(at, id): &(f64, String)| -> [Value; 2] { [place(*at).into(), id.as_str().into()] };
    if let Some(from) = &query.after {
        filter = filter.and(Filter::past(&oldest(), &of(from)));
    }
    if let Some(to) = &query.before {
        filter = filter.and(Filter::past(&oldest().reversed(), &of(to)));
    }
    filter
}

impl SqlRegistry {
    /// Records `event`, and drops the oldest past the bound with their copies in the table the move
    /// kept. The caller holds the table.
    pub(super) fn insert_event(
        &self,
        tx: &mut Tx<'_>,
        event: &TimelineEvent,
        limits: &TimelineLimits,
    ) -> io::Result<()> {
        let row = EventRow::of(event)?;
        let records = tx.records()?;
        records.insert(&TABLE, &row)?;
        let Some(most) = limits.records.get() else {
            return Ok(());
        };
        let past = Query::table(&TABLE).order(oldest().reversed()).offset(most);
        let gone = records.take(&TABLE, &Filter::in_query("id", past), &oldest(), usize::MAX)?;
        if self.db.keeps(FAMILY.kept) {
            for gone in &gone {
                tx.execute(
                    "DELETE FROM ai6_kept_timeline WHERE id = $1",
                    &[gone.row.id.as_str().into()],
                )?;
            }
        }
        Ok(())
    }

    /// As [`insert_event`](Self::insert_event) for an event that goes with another record, which
    /// stands either way: one out of bounds is not recorded.
    pub(super) fn note_event(&self, tx: &mut Tx<'_>, event: &TimelineEvent) -> io::Result<()> {
        let limits = self.current_limits();
        if event.is_within(&limits.timeline) {
            self.insert_event(tx, event, &limits.timeline)?;
        }
        Ok(())
    }
}

impl TimelineStore for SqlRegistry {
    fn record_event(&self, event: &TimelineEvent) -> io::Result<()> {
        let limits = self.current_limits();
        event.to_record(&limits.timeline)?;
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE])?;
            self.insert_event(tx, event, &limits.timeline)
        })
    }

    fn find_events(&self, query: &EventQuery) -> io::Result<Vec<TimelineEvent>> {
        let (order, most) = match query.most {
            Some(Most::Newest(most)) => (oldest().reversed(), most),
            Some(Most::Oldest(most)) => (oldest(), most),
            None => (oldest(), usize::MAX),
        };
        let rows = self.read_lone(|tx| -> io::Result<_> {
            Ok(tx.records()?.find(&TABLE, &asked(query), &order, most)?)
        })?;
        let limits = self.current_limits();
        let mut events: Vec<TimelineEvent> = rows
            .into_iter()
            .map(|stored| stored.row.into())
            .filter(|event: &TimelineEvent| event.is_within(&limits.timeline))
            .collect();
        if matches!(query.most, Some(Most::Newest(_))) {
            events.reverse();
        }
        Ok(events)
    }
}
