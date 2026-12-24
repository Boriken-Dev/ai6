//! Each Run's context in a table of records. A context can be many megabytes and holds what a
//! person and an Agent said, so no more than one is held at a time but by a read that answers more.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Filter, Order, Query, Table};
use guatiao::Timestamp;

use super::db::{Row, Tx};
use super::moves::{Family, forget_gone};
use super::rows::{count, instant, kept, seconds, unread};
use super::{SqlRegistry, to_json};
use crate::directorates::registry::contexts::{
    ContextOwner, ContextSource, RunContext, RunContextStore,
};
use crate::directorates::registry::store::invalid_data;

/// A [`RunContext`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct ContextRow {
    run: String,
    /// The Operation and the Mission of a Mission's Run; empty for a conversation's.
    operation: Option<String>,
    mission: Option<String>,
    conversation: Option<String>,
    station: String,
    handler: String,
    format: String,
    source: ContextSource,
    filed_at: Timestamp,
    cut_from: Option<i64>,
    content: String,
}

pub(super) static TABLE: LazyLock<Table<ContextRow>> = LazyLock::new(|| {
    Table::new::<ContextRow>(FAMILY.records)
        .key(&["run"])
        .native_timestamp("filed_at")
        .index(&["conversation", "filed_at", "run"])
        .index(&["filed_at", "run"])
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_run_contexts",
    kept: "ai6_kept_run_contexts",
    key: &["run"],
    columns: &["record", "content"],
    records: "ai6_rec_run_contexts",
    table: || &*TABLE,
    beside: &[],
    check: |row| old_row(row).map(|_| ()),
    take_in: |tx, row| {
        let row = old_row(row)?;
        tx.records()?.insert(&TABLE, &row)?;
        Ok(1)
    },
    give_back,
};

fn old_row(row: &Row) -> io::Result<ContextRow> {
    let mut context = old_header(&row.text(1)?)?;
    if context.run != row.text(0)? {
        return Err(invalid_data("the context has another Run than its row"));
    }
    context.content = row.text(2)?;
    ContextRow::of(context)
}

/// A context without its content, which its row has beside it.
fn old_header(text: &str) -> io::Result<RunContext> {
    serde_json::from_str(text).map_err(|error| unread("a Run's context", &error))
}

/// Brings the kept table up to date, a context at a time. Contents are compared and copied by the
/// database, which hands none of them out.
fn give_back(tx: &mut Tx<'_>, revision: i64) -> io::Result<()> {
    forget_gone(tx, &FAMILY)?;
    let runs: Vec<(String,)> = tx
        .records()?
        .select(&Query::table(&TABLE).columns(&["run"]))?;
    for (run,) in runs {
        let Some(context) = context_in(tx, &run)? else {
            continue;
        };
        let context = RunContext {
            content: String::new(),
            ..context
        };
        let held = tx.query_opt(
            "SELECT k.record FROM ai6_kept_run_contexts k \
             JOIN ai6_rec_run_contexts r ON r.run = k.run AND r.content = k.content \
             WHERE k.run = $1",
            &[run.as_str().into()],
        )?;
        let same = match held {
            Some(held) => {
                ContextRow::of(old_header(&held.text(0)?)?)? == ContextRow::of(context.clone())?
            }
            None => false,
        };
        if same {
            continue;
        }
        tx.execute(
            "INSERT INTO ai6_kept_run_contexts \
             (run, conversation, operation, filed_micros, record, content, revision) \
             SELECT r.run, $2, $3, $4, $5, r.content, $6 FROM ai6_rec_run_contexts r \
             WHERE r.run = $1 \
             ON CONFLICT (run) DO UPDATE SET conversation = excluded.conversation, \
             operation = excluded.operation, filed_micros = excluded.filed_micros, \
             record = excluded.record, content = excluded.content, revision = excluded.revision",
            &[
                run.as_str().into(),
                context.conversation().unwrap_or_default().into(),
                context.operation().unwrap_or_default().into(),
                context.micros().into(),
                to_json(&context)?.into(),
                revision.into(),
            ],
        )?;
    }
    Ok(())
}

impl ContextRow {
    fn of(context: RunContext) -> io::Result<Self> {
        let (operation, mission, conversation) = match context.owner {
            ContextOwner::Mission { operation, mission } => (Some(operation), Some(mission), None),
            ContextOwner::Conversation { conversation } => (None, None, Some(conversation)),
        };
        Ok(Self {
            run: context.run,
            operation,
            mission,
            conversation,
            station: context.station,
            handler: context.handler,
            format: context.format,
            source: context.source,
            filed_at: instant(context.filed_at)?,
            cut_from: context.cut_from.map(kept),
            content: context.content,
        })
    }
}

impl TryFrom<ContextRow> for RunContext {
    type Error = io::Error;

    fn try_from(row: ContextRow) -> io::Result<Self> {
        let owner = match (row.conversation, row.operation, row.mission) {
            (Some(conversation), None, None) => ContextOwner::Conversation { conversation },
            (None, Some(operation), Some(mission)) => ContextOwner::Mission { operation, mission },
            _ => return Err(invalid_data("a Run's context has no one owner")),
        };
        Ok(Self {
            run: row.run,
            owner,
            station: row.station,
            handler: row.handler,
            format: row.format,
            source: row.source,
            filed_at: seconds(row.filed_at),
            cut_from: row.cut_from.map(count).transpose()?,
            content: row.content,
        })
    }
}

fn context_in(tx: &mut Tx<'_>, run: &str) -> io::Result<Option<RunContext>> {
    tx.records()?
        .get(&TABLE, &[run.into()])?
        .map(|stored| stored.row.try_into())
        .transpose()
}

impl SqlRegistry {
    /// Removes the context of the Run `run` with its copy in the table the move kept, and answers
    /// how many there were. The caller holds the table.
    pub(super) fn remove_context(&self, tx: &mut Tx<'_>, run: &str) -> io::Result<u64> {
        if self.db.keeps(FAMILY.kept) {
            tx.execute(
                "DELETE FROM ai6_kept_run_contexts WHERE run = $1",
                &[run.into()],
            )?;
        }
        Ok(tx.records()?.delete(&TABLE, &[run.into()])?.into())
    }
}

impl RunContextStore for SqlRegistry {
    fn file_run_context(&self, context: &RunContext) -> io::Result<()> {
        context.validate()?;
        let limits = self.current_limits();
        let row = ContextRow::of(context.clone().cut_to(limits.contexts.context_bytes))?;
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*TABLE])?;
            records.put(&TABLE, &row)?;
            let Some(most) = limits.contexts.records.get() else {
                return Ok(());
            };
            let past: Vec<(String,)> = records.select(
                &Query::table(&TABLE)
                    .order(Order::desc("filed_at").then_desc("run"))
                    .offset(most),
            )?;
            for (run,) in past {
                self.remove_context(tx, &run)?;
            }
            Ok(())
        })
    }

    fn run_context(&self, run: &str) -> io::Result<Option<RunContext>> {
        self.read_lone(|tx| context_in(tx, run))
    }

    fn conversation_contexts(&self, conversation: &str) -> io::Result<Vec<RunContext>> {
        let rows = self.read_lone(|tx| -> io::Result<_> {
            Ok(tx.records()?.find(
                &TABLE,
                &Filter::eq("conversation", conversation),
                &Order::asc("filed_at").then_asc("run"),
                usize::MAX,
            )?)
        })?;
        rows.into_iter()
            .map(|stored| stored.row.try_into())
            .collect()
    }
}
