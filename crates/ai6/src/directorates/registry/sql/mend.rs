//! A brief row that does not read, shown by the columns that do and settled in one transaction.
//!
//! A row's columns are plain values, so most of a brief reads when its payload does not: its key,
//! state, title, Operation, Agent, handle and claim count are asked for one by one, with no
//! decoding of the rest.

use std::io;

use coqui_db::records::{Filter, Order, Query};

use super::SqlRegistry;
use super::audit;
use super::brief_rows::{BriefRow, Plain, TABLE, is_unread};
use super::briefs::hold_briefs_and;
use super::db::{Tx, Value};
use crate::directorates::registry::brief_state::BriefState;
use crate::directorates::registry::mend::{
    BriefGlance, BriefMendStore, KeptColumn, KeptRecord, KeptValue, Settled, settle_audit,
    settled_outcome,
};

/// Briefs read together while looking for the ones that do not read.
const PAGE: u64 = 200;

/// The plain columns [`plain_of`] asks for, in its order.
const PLAIN: &str = "state, brief_title, brief_body, brief_id, brief_mission_id, brief_handle, \
                     brief_name, brief_source, brief_operation, brief_agent, brief_role, \
                     brief_priority, brief_url, brief_created, claims, lease_station";

/// The state of a brief, what its plain columns hold and the Station that holds its lease.
type Found = (Option<String>, Plain, Option<String>);

/// What the plain columns of the brief `key` hold, with its state and the Station that holds it.
fn plain_of(tx: &mut Tx<'_>, key: &str) -> io::Result<Option<Found>> {
    let sql = format!("SELECT {PLAIN} FROM ai6_rec_briefs WHERE key = $1");
    let Some(row) = tx.query_opt(&sql, &[key.into()])? else {
        return Ok(None);
    };
    let plain = Plain {
        title: row.opt_text(1).ok().flatten(),
        body: row.opt_text(2).ok().flatten(),
        id: row.opt_text(3).ok().flatten(),
        mission_id: row.opt_text(4).ok().flatten(),
        handle: row.opt_text(5).ok().flatten(),
        name: row.opt_text(6).ok().flatten(),
        source: row.opt_text(7).ok().flatten(),
        operation: row.opt_text(8).ok().flatten(),
        agent: row.opt_text(9).ok().flatten(),
        role: row.opt_text(10).ok().flatten(),
        priority: row.opt_int(11).ok().flatten(),
        url: row.opt_text(12).ok().flatten(),
        created: row.opt_text(13).ok().flatten(),
        claims: row.opt_int(14).ok().flatten(),
    };
    Ok(Some((
        row.opt_text(0).ok().flatten(),
        plain,
        row.opt_text(15).ok().flatten(),
    )))
}

/// Every column of the brief `key`, as the database holds it.
fn kept_of(tx: &mut Tx<'_>, key: &str) -> io::Result<KeptRecord> {
    let postgres = tx.is_postgres()?;
    let names = if postgres {
        "SELECT column_name FROM information_schema.columns \
         WHERE table_schema = current_schema() AND table_name = 'ai6_rec_briefs' \
         ORDER BY ordinal_position"
    } else {
        "SELECT name FROM pragma_table_info('ai6_rec_briefs') ORDER BY cid"
    };
    let names: Vec<String> = tx
        .query(names, &[])?
        .iter()
        .map(|row| row.text(0))
        .collect::<io::Result<_>>()?;
    let selected: Vec<String> = names
        .iter()
        .map(|name| {
            if postgres {
                format!("\"{name}\"::text")
            } else {
                format!("\"{name}\"")
            }
        })
        .collect();
    let sql = format!(
        "SELECT {} FROM ai6_rec_briefs WHERE key = $1",
        selected.join(", ")
    );
    let row = tx
        .query_opt(&sql, &[key.into()])?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "the brief is gone"))?;
    let mut columns = Vec::with_capacity(names.len());
    for (index, name) in names.into_iter().enumerate() {
        let value = match row.value(index)? {
            Value::Null => KeptValue::Null,
            Value::Int(number) => KeptValue::Int(number),
            Value::Real(number) => KeptValue::Real(number),
            Value::Text(text) => KeptValue::Text(text),
            Value::Bytes(bytes) => KeptValue::Bytes(data_encoding::HEXLOWER.encode(&bytes)),
        };
        columns.push(KeptColumn { name, value });
    }
    Ok(KeptRecord {
        table: "ai6_rec_briefs".to_owned(),
        key: key.to_owned(),
        columns,
    })
}

/// Why the row `key` does not read, or `None` when it does.
fn why_unread(tx: &mut Tx<'_>, key: &str) -> io::Result<Option<String>> {
    match tx.records()?.get(&TABLE, &[key.into()]) {
        Ok(_) => Ok(None),
        Err(error) if is_unread(&error) => Ok(Some(error.to_string())),
        Err(error) => Err(error.into()),
    }
}

impl BriefMendStore for SqlRegistry {
    fn unreadable_briefs(&self, limit: usize) -> io::Result<Vec<String>> {
        self.read(|tx| {
            let mut found = Vec::new();
            let mut after = Filter::all();
            while found.len() < limit {
                let page = Query::table(&TABLE)
                    .columns(&["key"])
                    .filter(after.clone())
                    .order(Order::by_key())
                    .limit(PAGE);
                let keys: Vec<(String,)> = tx.records()?.select(&page)?;
                let Some((last,)) = keys.last().cloned() else {
                    return Ok(found);
                };
                if why_page(tx, &keys)? {
                    for (key,) in &keys {
                        if why_unread(tx, key)?.is_some() {
                            found.push(key.clone());
                        }
                    }
                }
                after = Filter::gt("key", last);
            }
            found.truncate(limit);
            Ok(found)
        })
    }

    // A key is looked up as it is stored, so a row whose key itself is broken is reached too.
    fn glance_at_brief(&self, key: &str) -> io::Result<Option<BriefGlance>> {
        self.read(|tx| {
            // An earlier schema is refused as one, not said to hold no such brief.
            tx.records()?;
            let Some((state, plain, claimed_by)) = plain_of(tx, key)? else {
                return Ok(None);
            };
            let reason = why_unread(tx, key)?;
            Ok(Some(BriefGlance {
                key: key.to_owned(),
                state,
                title: plain.title,
                operation: plain.operation,
                agent: plain.agent,
                source: plain.source,
                created: plain.created,
                claims: plain.claims,
                claimed_by,
                reads: reason.is_none(),
                reason,
            }))
        })
    }

    fn settle_unreadable_brief(
        &self,
        key: &str,
        by: &str,
        reason: &str,
        at: f64,
        keep: &mut dyn FnMut(&KeptRecord) -> io::Result<()>,
    ) -> io::Result<Settled> {
        self.write(|tx, changed| {
            hold_briefs_and(tx, &[&*audit::TABLE])?;
            let Some((state, plain, _)) = plain_of(tx, key)? else {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("no brief is stored under {key}"),
                ));
            };
            if why_unread(tx, key)?.is_none() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("brief {key} reads: there is nothing to settle"),
                ));
            }
            // Handed over before anything changes: a failure here ends the transaction.
            let kept = kept_of(tx, key)?;
            keep(&kept)?;
            let now = if state.as_deref() == Some("done") {
                BriefState::Done
            } else {
                BriefState::Failed
            };
            let operation = plain.operation.clone();
            let mission = plain.mission_id.clone();
            let outcome =
                settled_outcome(key, mission.as_deref(), by, reason, now == BriefState::Done);
            let row = BriefRow::settled(key, now, plain, outcome, changed)?;
            let records = tx.records()?;
            records.put(&TABLE, &row)?;
            let entry = settle_audit(key, operation.as_deref(), by, at);
            entry.validate()?;
            records.insert(&audit::TABLE, &audit::AuditRow::of(&entry)?)?;
            if why_unread(tx, key)?.is_some() {
                return Err(io::Error::other(
                    "the record still does not read after it was settled",
                ));
            }
            Ok(Settled {
                key: key.to_owned(),
                was: state,
                now: now.as_str().to_owned(),
            })
        })
    }
}

/// Whether the page of `keys` does not read whole.
fn why_page(tx: &mut Tx<'_>, keys: &[(String,)]) -> io::Result<bool> {
    let Some(((first,), (last,))) = keys.first().zip(keys.last()) else {
        return Ok(false);
    };
    let range = Filter::ge("key", first.as_str()).and(Filter::le("key", last.as_str()));
    let query = Query::table(&TABLE).filter(range).order(Order::by_key());
    match tx.records()?.rows(&TABLE, &query) {
        Ok(_) => Ok(false),
        Err(error) if is_unread(&error) => Ok(true),
        Err(error) => Err(error.into()),
    }
}
