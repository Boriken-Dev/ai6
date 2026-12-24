//! Moneypenny's conversation log in a table of records: a conversation is a range of an index, the
//! size of an entry a column that a read within a budget and a prune add up.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Expr, Filter, Order, Query, Table};
use guatiao::Timestamp;
use guatiao_serde::Serde;

use super::db::Row;
use super::moves::{Family, GiveBack, forget_gone};
use super::rows::{count, instant, kept, moment, seconds, unread};
use super::{SqlRegistry, row_limit, to_json};
use crate::bounds::Limit;
use crate::directorates::m::roster::RouteRef;
use crate::directorates::registry::accounts::AccountRef;
use crate::directorates::registry::assistant_log::{
    AssistantConversation, AssistantLogEntry, AssistantLogEvent, AssistantLogStore, AssistantTurn,
};
use crate::directorates::registry::store::invalid_data;
use crate::wire::OpaqueJson;

/// An [`AssistantLogEntry`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct EntryRow {
    id: String,
    conversation: String,
    person: String,
    at: Timestamp,
    /// The size of the entry in the form the file Registry writes, which every bound counts.
    bytes: i64,
    kind: String,
    text: String,
    /// The payload of the event, which holds what tools and harnesses said.
    data: Option<Serde<OpaqueJson>>,
    turn: Option<TurnRow>,
    cut_from: Option<i64>,
    spent_tokens: Option<i64>,
    spent_micro_usd: Option<i64>,
}

/// An [`AssistantTurn`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct TurnRow {
    /// Always true: a turn may name nothing.
    noted: bool,
    station: Option<String>,
    run: Option<String>,
    agent: Option<String>,
    route: Option<Serde<RouteRef, RouteRef>>,
    account: Option<AccountRef>,
    model: Option<String>,
    tokens: Option<i64>,
    cost_micro_usd: Option<i64>,
}

pub(super) static TABLE: LazyLock<Table<EntryRow>> = LazyLock::new(|| {
    Table::new::<EntryRow>(FAMILY.records)
        .key(&["id"])
        .flatten("turn")
        .flatten("turn_route")
        .flatten("turn_account")
        .native_timestamp("at")
        .index(&["conversation", "at", "id"])
        .index(&["at", "id", "bytes"])
        // Holds what the list of conversations reads, so the entries are not.
        .index(&["person", "conversation", "at", "bytes"])
});

/// Entries read at a time on the way back, each up to the largest an entry may be.
const PAGE: u64 = 16;

pub(super) const FAMILY: Family = Family {
    old: "ai6_assistant_log",
    kept: "ai6_kept_assistant_log",
    key: &["id"],
    columns: &["conversation", "person", "bytes", "entry"],
    records: "ai6_rec_assistant_log",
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
            kept: ("ai6_kept_assistant_log", &["id"], "entry"),
            same: |text, row| {
                old_entry(text)
                    .and_then(|entry| EntryRow::of(&entry, row.bytes))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| {
                let bytes = row.bytes;
                let entry = AssistantLogEntry::try_from(row.clone())?;
                tx.execute(
                    "INSERT INTO ai6_kept_assistant_log \
                     (id, conversation, person, at_micros, bytes, entry, revision) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (id) DO UPDATE SET \
                     conversation = excluded.conversation, person = excluded.person, \
                     at_micros = excluded.at_micros, bytes = excluded.bytes, \
                     entry = excluded.entry, revision = excluded.revision",
                    &[
                        entry.id.as_str().into(),
                        entry.conversation.as_str().into(),
                        entry.person.as_str().into(),
                        kept(entry.micros()).into(),
                        bytes.into(),
                        to_json(&entry)?.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run_by(tx, PAGE)
    },
};

fn old_entry(text: &str) -> io::Result<AssistantLogEntry> {
    let entry: AssistantLogEntry =
        serde_json::from_str(text).map_err(|error| unread("an entry of a conversation", &error))?;
    entry
        .validate()
        .map_err(|error| invalid_data(error.to_string()))?;
    Ok(entry)
}

fn old_row(row: &Row) -> io::Result<EntryRow> {
    let entry = old_entry(&row.text(4)?)?;
    if entry.id != row.text(0)?
        || entry.conversation != row.text(1)?
        || entry.person != row.text(2)?
    {
        return Err(invalid_data(
            "the entry has another id, conversation or person than its row",
        ));
    }
    EntryRow::of(&entry, row.int(3)?)
}

impl EntryRow {
    /// `entry` as kept, `bytes` long in the form the file Registry writes.
    fn of(entry: &AssistantLogEntry, bytes: i64) -> io::Result<Self> {
        let data = entry.event.payload().map(OpaqueJson::capture).transpose();
        Ok(Self {
            id: entry.id.clone(),
            conversation: entry.conversation.clone(),
            person: entry.person.clone(),
            at: instant(entry.at)?,
            bytes,
            kind: entry.kind().to_owned(),
            text: entry.text.clone(),
            data: data.map_err(io::Error::other)?.map(Serde::new),
            turn: entry.turn.as_ref().map(|turn| TurnRow {
                noted: true,
                station: turn.station.clone(),
                run: turn.run.clone(),
                agent: turn.agent.clone(),
                route: turn.route.clone().map(Serde::new),
                account: turn.account.clone(),
                model: turn.model.clone(),
                tokens: turn.tokens.map(kept),
                cost_micro_usd: turn.cost_micro_usd.map(kept),
            }),
            cut_from: entry.cut_from.map(kept),
            spent_tokens: entry.spent_tokens.map(kept),
            spent_micro_usd: entry.spent_micro_usd.map(kept),
        })
    }
}

impl TryFrom<EntryRow> for AssistantLogEntry {
    type Error = io::Error;

    fn try_from(row: EntryRow) -> io::Result<Self> {
        let turn = row.turn.map(|turn| {
            Ok::<_, io::Error>(AssistantTurn {
                station: turn.station,
                run: turn.run,
                agent: turn.agent,
                route: turn.route.map(Serde::into_inner),
                account: turn.account,
                model: turn.model,
                tokens: turn.tokens.map(count).transpose()?,
                cost_micro_usd: turn.cost_micro_usd.map(count).transpose()?,
            })
        });
        Ok(Self {
            id: row.id,
            conversation: row.conversation,
            person: row.person,
            at: seconds(row.at),
            event: AssistantLogEvent::from_wire(row.kind, row.data.map(Serde::into_inner)),
            text: row.text,
            turn: turn.transpose()?,
            cut_from: row.cut_from.map(count).transpose()?,
            spent_tokens: row.spent_tokens.map(count).transpose()?,
            spent_micro_usd: row.spent_micro_usd.map(count).transpose()?,
        })
    }
}

/// The order a conversation went in.
fn oldest() -> Order {
    Order::asc("at").then_asc("id")
}

/// The size of an entry and of every newer one, among the rows a query reads.
fn with_newer() -> Expr {
    Expr::running_sum("bytes", &oldest().reversed())
}

impl SqlRegistry {
    /// The entries `filter` names, oldest first, but for one past the bound in force, which is left
    /// out as an unreadable one is.
    fn find_entries(&self, filter: &Filter) -> io::Result<Vec<AssistantLogEntry>> {
        let rows = self.read_lone(|tx| -> io::Result<_> {
            Ok(tx.records()?.find(&TABLE, filter, &oldest(), usize::MAX)?)
        })?;
        let limits = self.current_limits();
        Ok(rows
            .into_iter()
            .filter(|stored| {
                let bytes = usize::try_from(stored.row.bytes).unwrap_or(usize::MAX);
                limits.assistant_log.entry_bytes.allows(bytes)
            })
            .filter_map(|stored| AssistantLogEntry::try_from(stored.row).ok())
            .collect())
    }
}

impl AssistantLogStore for SqlRegistry {
    fn log_assistant_entry(&self, entry: &AssistantLogEntry) -> io::Result<()> {
        let limits = self.current_limits();
        let (entry, text) = entry.kept(&limits.assistant_log)?;
        let row = EntryRow::of(&entry, kept(text.len() as u64))?;
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*TABLE])?;
            records.insert(&TABLE, &row)?;
            Ok(())
        })
    }

    fn assistant_log(&self, conversation: &str) -> io::Result<Vec<AssistantLogEntry>> {
        self.find_entries(&Filter::eq("conversation", conversation))
    }

    fn assistant_log_tail(
        &self,
        conversation: &str,
        bytes: Limit,
    ) -> io::Result<Vec<AssistantLogEntry>> {
        let of_conversation = Filter::eq("conversation", conversation);
        if bytes.get().is_none() {
            return self.find_entries(&of_conversation);
        }
        let newer = with_newer().sub(Expr::column("bytes"));
        let within = Query::table(&TABLE)
            .select([Expr::column("id")])
            .filter(of_conversation)
            .having(newer.lt(Expr::value(row_limit(bytes))));
        self.find_entries(&Filter::in_query("id", within))
    }

    fn assistant_conversations(
        &self,
        person: Option<&str>,
    ) -> io::Result<Vec<AssistantConversation>> {
        let last = Expr::max(Expr::column("at")).named("last_at");
        let mut asked = Query::table(&TABLE)
            .select([
                Expr::column("conversation"),
                Expr::min(Expr::column("person")).named("of_person"),
                Expr::min(Expr::column("at")).named("first_at"),
                last,
                Expr::count().named("entries"),
                Expr::sum(Expr::column("bytes")).named("size"),
            ])
            .group_by(&["conversation"])
            .order(Order::desc("last_at").then_asc("conversation"));
        if let Some(person) = person {
            asked = asked.filter(Filter::eq("person", person));
        }
        let rows: Vec<(String, String, Timestamp, Timestamp, i64, i64)> =
            self.read_lone(|tx| -> io::Result<_> { Ok(tx.records()?.select(&asked)?) })?;
        rows.into_iter()
            .map(|(conversation, person, first, last, entries, bytes)| {
                Ok(AssistantConversation {
                    conversation,
                    person,
                    first_at: seconds(first),
                    last_at: seconds(last),
                    entries: count(entries)?,
                    bytes: count(bytes)?,
                })
            })
            .collect()
    }

    fn prune_assistant_log(&self, before: Option<f64>, bytes: Limit) -> io::Result<u64> {
        let before = before.map(|before| moment(before.max(0.0))).transpose()?;
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*TABLE])?;
            let mut removed = 0;
            if let Some(before) = before {
                removed += records.delete_where(&TABLE, &Filter::lt("at", before))?;
            }
            if bytes.get().is_some() {
                let past = Query::table(&TABLE)
                    .select([Expr::column("id")])
                    .having(with_newer().gt(Expr::value(row_limit(bytes))));
                removed += records.delete_where(&TABLE, &Filter::in_query("id", past))?;
            }
            if removed > 0 && self.db.keeps(FAMILY.kept) {
                forget_gone(tx, &FAMILY)?;
            }
            Ok(removed)
        })
    }
}
