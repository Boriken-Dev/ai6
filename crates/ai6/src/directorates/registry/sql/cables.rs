//! Cables in tables of records: one row for a Cable, one beside it for each recipient, so an inbox
//! is what an index says is waiting for an Agent and not a read of every live Cable.
//!
//! Times are kept to the nanosecond: a Cable is delivered until one of them.

use std::collections::HashMap;
use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Filter, Order, Query, Table};
use guatiao::Timestamp;

use super::db::{Row, Tx};
use super::moves::{Family, forget_gone};
use super::rows::{bounded, end, exact, place, seconds, unread};
use super::runs::AT_ONCE;
use super::{SqlRegistry, timeline, to_json};
use crate::directorates::registry::cables::{
    Cable, CableDraft, CableRecipient, CableScope, CableState, CableTarget, say_removed,
    stored_limits,
};
use crate::directorates::registry::limits::CableLimits;
use crate::directorates::registry::store::{
    CableStore, cable_error, cable_sent_event, check_quota_buckets, invalid_data, quota_allows,
    quota_balances, unix_time, validate_cable_id,
};

/// A [`Cable`] as the database keeps it, without its recipients.
#[derive(Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct CableRow {
    id: String,
    created_at: Timestamp,
    expires_at: Timestamp,
    sender_agent: String,
    idempotency_key: String,
    sender_operation: String,
    sender_theater: Option<String>,
    sender_station: String,
    target_scope: CableScope,
    target_name: Option<String>,
    mission_id: Option<String>,
    run_id: Option<String>,
    conversation_id: Option<String>,
    reply_to: Option<String>,
    on_behalf_of: Option<String>,
    peer: Option<String>,
    affinity: Option<String>,
    body: String,
}

/// A [`CableRecipient`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct RecipientRow {
    cable: String,
    /// Its place among the Cable's recipients.
    place: i64,
    agent: String,
    run_id: Option<String>,
    state: CableState,
    taken_by: Option<String>,
}

/// What a quota bucket held when it was last taken from.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct QuotaRow {
    /// The digest of the bucket's name.
    key: String,
    tokens: f64,
    updated: Timestamp,
}

pub(super) static TABLE: LazyLock<Table<CableRow>> = LazyLock::new(|| {
    Table::new::<CableRow>(FAMILY.records)
        .key(&["id"])
        .unique(
            "ai6_rec_cables_request",
            &["sender_agent", "idempotency_key"],
        )
        .index(&["sender_agent", "created_at", "id"])
        .index(&["expires_at"])
});

pub(super) static RECIPIENTS: LazyLock<Table<RecipientRow>> = LazyLock::new(|| {
    Table::new::<RecipientRow>("ai6_rec_cable_recipients")
        .key(&["cable", "place"])
        .index(&["agent", "state", "cable"])
        .index(&["state", "cable"])
});

pub(super) static QUOTA_TABLE: LazyLock<Table<QuotaRow>> =
    LazyLock::new(|| Table::new::<QuotaRow>(QUOTAS.records).key(&["key"]));

pub(super) const FAMILY: Family = Family {
    old: "ai6_cables",
    kept: "ai6_kept_cables",
    key: &["id"],
    columns: &["cable"],
    records: "ai6_rec_cables",
    table: || &*TABLE,
    beside: &[("ai6_rec_cable_recipients", || &*RECIPIENTS)],
    check: |row| old_cable(row).and_then(|cable| rows_of(&cable)).map(|_| ()),
    take_in: |tx, row| insert(tx, &old_cable(row)?),
    give_back,
};

pub(super) const QUOTAS: Family = Family {
    old: "ai6_cable_quotas",
    kept: "ai6_kept_cable_quotas",
    key: &["key"],
    columns: &["tokens", "updated"],
    records: "ai6_rec_cable_quotas",
    table: || &*QUOTA_TABLE,
    beside: &[],
    check: |row| row.text(0).map(|_| ()),
    take_in: |tx, row| {
        let (tokens, updated) = (row.real(1)?, exact(row.real(2)?));
        // A bucket of no number, or of no time, is a full one, which has no row.
        let (true, Ok(updated)) = (tokens.is_finite(), updated) else {
            return Ok(0);
        };
        let key = row.text(0)?;
        let row = QuotaRow {
            key,
            tokens,
            updated,
        };
        tx.records()?.insert(&QUOTA_TABLE, &row)?;
        Ok(1)
    },
    give_back: |tx, revision| {
        forget_gone(tx, &QUOTAS)?;
        let held = tx
            .records()?
            .rows(&QUOTA_TABLE, &Query::table(&QUOTA_TABLE))?;
        for QuotaRow {
            key,
            tokens,
            updated,
        } in held.into_iter().map(|stored| stored.row)
        {
            tx.execute(
                "INSERT INTO ai6_kept_cable_quotas (key, tokens, updated, revision) \
                 VALUES ($1, $2, $3, $4) ON CONFLICT (key) DO UPDATE SET \
                 tokens = excluded.tokens, updated = excluded.updated, \
                 revision = excluded.revision",
                &[
                    key.into(),
                    tokens.into(),
                    seconds(updated).into(),
                    revision.into(),
                ],
            )?;
        }
        Ok(())
    },
};

/// Cables read at a time on the way back.
const PAGE: usize = 64;

/// Most Cable IDs one statement names: a statement carries a bound number of values, the least of
/// them SQLite's 32,766. With more Cables kept replied to than this, nothing is removed until
/// fewer are.
const MOST_NAMED: usize = 10_000;

fn old_text(text: &str) -> io::Result<Cable> {
    serde_json::from_str(text).map_err(|error| unread("a Cable", &error))
}

fn old_cable(row: &Row) -> io::Result<Cable> {
    let cable = old_text(&row.text(1)?)?;
    if cable.id() != row.text(0)? {
        return Err(invalid_data("the Cable has another id than its row"));
    }
    Ok(cable)
}

/// Writes each Cable the kept table lacks or holds otherwise.
fn give_back(tx: &mut Tx<'_>, revision: i64) -> io::Result<()> {
    forget_gone(tx, &FAMILY)?;
    let mut after = Filter::all();
    loop {
        let page = cables_in(tx, &after, &Order::by_key(), PAGE)?;
        let Some(last) = page.last() else {
            return Ok(());
        };
        after = Filter::gt("id", last.id());
        for cable in &page {
            let kept = tx
                .query_opt(
                    "SELECT cable FROM ai6_kept_cables WHERE id = $1",
                    &[cable.id().into()],
                )?
                .map(|row| old_text(&row.text(0)?).and_then(|kept| rows_of(&kept)))
                .transpose()?;
            if kept.as_ref() == Some(&rows_of(cable)?) {
                continue;
            }
            tx.execute(
                "INSERT INTO ai6_kept_cables \
                 (id, sender_agent, idempotency_key, created_at, expires_at, cable, revision) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7) \
                 ON CONFLICT (id) DO UPDATE SET cable = excluded.cable, \
                 revision = excluded.revision",
                &[
                    cable.id().into(),
                    cable.sender_agent().into(),
                    cable.idempotency_key().into(),
                    cable.created_at().into(),
                    cable.expires_at().into(),
                    to_json(cable)?.into(),
                    revision.into(),
                ],
            )?;
        }
    }
}

/// The rows of `cable`.
fn rows_of(cable: &Cable) -> io::Result<(CableRow, Vec<RecipientRow>)> {
    let row = CableRow {
        id: cable.id().to_owned(),
        created_at: exact(cable.created_at())?,
        expires_at: end(cable.expires_at())?,
        sender_agent: cable.sender_agent().to_owned(),
        idempotency_key: cable.idempotency_key().to_owned(),
        sender_operation: cable.sender_operation().to_owned(),
        sender_theater: cable.sender_theater().map(str::to_owned),
        sender_station: cable.sender_station().to_owned(),
        target_scope: cable.target().scope(),
        target_name: cable.target().name().map(str::to_owned),
        mission_id: cable.mission_id().map(str::to_owned),
        run_id: cable.run_id().map(str::to_owned),
        conversation_id: cable.conversation_id().map(str::to_owned),
        reply_to: cable.reply_to().map(str::to_owned),
        on_behalf_of: cable.on_behalf_of().map(str::to_owned),
        peer: cable.peer().map(str::to_owned),
        affinity: cable.affinity().map(str::to_owned),
        body: cable.body().to_owned(),
    };
    let recipients = (0..)
        .zip(cable.recipients())
        .map(|(place, recipient)| RecipientRow {
            cable: cable.id().to_owned(),
            place,
            agent: recipient.agent().to_owned(),
            run_id: recipient.run_id().map(str::to_owned),
            state: recipient.state(),
            taken_by: recipient.taken_by().map(str::to_owned),
        })
        .collect();
    Ok((row, recipients))
}

fn cable_of(row: CableRow, recipients: Vec<RecipientRow>) -> io::Result<Cable> {
    let recipients = recipients
        .into_iter()
        .map(|row| {
            CableRecipient::try_new(row.agent, row.run_id, row.state)?.with_taken_by(row.taken_by)
        })
        .collect::<Result<_, _>>()
        .map_err(cable_error)?;
    let target = CableTarget::try_new(row.target_scope, row.target_name).map_err(cable_error)?;
    let draft = CableDraft {
        sender_agent: row.sender_agent,
        sender_operation: row.sender_operation,
        sender_theater: row.sender_theater,
        sender_station: row.sender_station,
        target,
        body: row.body,
        recipients,
        idempotency_key: row.idempotency_key,
        mission_id: row.mission_id,
        run_id: row.run_id,
        conversation_id: row.conversation_id,
        reply_to: row.reply_to,
        on_behalf_of: row.on_behalf_of,
        peer: row.peer,
        affinity: row.affinity,
        id: row.id,
        created_at: seconds(row.created_at),
        expires_at: seconds(row.expires_at),
    };
    Cable::try_new(draft, &stored_limits()).map_err(cable_error)
}

/// Inserts the rows of `cable` and answers how many.
fn insert(tx: &mut Tx<'_>, cable: &Cable) -> io::Result<u64> {
    let (row, recipients) = rows_of(cable)?;
    let records = tx.records()?;
    records.insert(&TABLE, &row)?;
    for recipient in &recipients {
        records.insert(&RECIPIENTS, recipient)?;
    }
    Ok(1 + recipients.len() as u64)
}

/// At most `most` of the Cables `filter` names, in `order`, each with its recipients.
fn cables_in(
    tx: &mut Tx<'_>,
    filter: &Filter,
    order: &Order,
    most: usize,
) -> io::Result<Vec<Cable>> {
    let records = tx.records()?;
    let found = records.find(&TABLE, filter, order, most)?;
    let mut recipients: HashMap<String, Vec<RecipientRow>> = HashMap::new();
    for ids in found.chunks(AT_ONCE) {
        let of = Filter::in_list("cable", ids.iter().map(|stored| stored.row.id.as_str()));
        for stored in records.find(&RECIPIENTS, &of, &Order::by_key(), usize::MAX)? {
            recipients
                .entry(stored.row.cable.clone())
                .or_default()
                .push(stored.row);
        }
    }
    found
        .into_iter()
        .map(|stored| {
            let recipients = recipients.remove(&stored.row.id).unwrap_or_default();
            cable_of(stored.row, recipients)
        })
        .collect()
}

/// The one Cable `filter` names, refused past the bound in force.
fn cable_in(tx: &mut Tx<'_>, filter: &Filter, limits: &CableLimits) -> io::Result<Option<Cable>> {
    let found = cables_in(tx, filter, &Order::by_key(), 1)?.pop();
    if let Some(cable) = &found
        && !bounded(cable, limits.record_bytes)?
    {
        return Err(invalid_data("Cable record exceeds the size limit"));
    }
    Ok(found)
}

fn check_now(now: Option<f64>, what: &str) -> io::Result<f64> {
    let now = now.map_or_else(unix_time, Ok)?;
    if !now.is_finite() {
        return Err(invalid_data(format!("{what} time must be finite")));
    }
    Ok(now)
}

fn request(sender_agent: &str, idempotency_key: &str) -> Filter {
    Filter::eq("sender_agent", sender_agent).and(Filter::eq("idempotency_key", idempotency_key))
}

/// The Cables with a recipient `filter` names.
fn having_recipient(filter: Filter) -> Filter {
    Filter::in_query(
        "id",
        Query::table(&RECIPIENTS).columns(&["cable"]).filter(filter),
    )
}

fn in_state(states: &[CableState]) -> Filter {
    Filter::in_list("state", states.iter().map(ai6_diptel::word_of))
}

impl SqlRegistry {
    /// At most `limit` of the Cables `filter` names that have not expired at `now`, oldest first,
    /// but for one past the bound in force, which is left out.
    fn live_cables(&self, filter: Filter, limit: usize, now: f64) -> io::Result<Vec<Cable>> {
        let limits = self.current_limits();
        let live = filter.and(Filter::gt("expires_at", place(now)));
        let oldest = Order::asc("created_at").then_asc("id");
        let mut cables = Vec::new();
        for cable in self.read(|tx| cables_in(tx, &live, &oldest, limit))? {
            if bounded(&cable, limits.cables.record_bytes)? {
                cables.push(cable);
            }
        }
        Ok(cables)
    }

    fn page_allows(&self, limit: usize) -> bool {
        limit > 0 && self.current_limits().cables.page.allows(limit)
    }

    /// Removes the Cables that expired before `before`, and their recipients, but for those a
    /// Cable that did not expire before it replies to; the caller holds the tables. Both
    /// statements name the same Cables, for nothing else writes between them.
    fn remove_expired_cables(&self, tx: &mut Tx<'_>, before: Timestamp) -> io::Result<u64> {
        // What the Cables that stay reply to. The store compares a column that may be empty only
        // against a list, so those few are read first.
        let replies = Query::table(&TABLE)
            .columns(&["reply_to"])
            .filter(Filter::not_null("reply_to").and(Filter::ge("expires_at", before)));
        let records = tx.records()?;
        let replied_to: Vec<(Option<String>,)> = records.select(&replies)?;
        let replied_to: Vec<String> = replied_to.into_iter().filter_map(|(id,)| id).collect();
        if replied_to.len() > MOST_NAMED {
            // Too many to name in one statement; the next Cable sent asks again.
            return Ok(0);
        }
        let mut gone = Filter::lt("expires_at", before);
        if !replied_to.is_empty() {
            gone = gone.and(Filter::in_list("id", replied_to.iter().map(String::as_str)).not());
        }
        let recipients = Query::table(&TABLE).columns(&["id"]).filter(gone.clone());
        records.delete_where(&RECIPIENTS, &Filter::in_query("cable", recipients))?;
        let removed = records.delete_where(&TABLE, &gone)?;
        if removed > 0 && self.db.keeps(FAMILY.kept) {
            forget_gone(tx, &FAMILY)?;
        }
        Ok(removed)
    }
}

impl CableStore for SqlRegistry {
    fn submit_cable(&self, cable: &Cable) -> io::Result<Cable> {
        let limits = self.current_limits();
        if !bounded(cable, limits.cables.record_bytes)? {
            return Err(invalid_data("Cable record exceeds the size limit"));
        }
        let mut removed = 0;
        let stored = self.db.write_records(|tx| {
            removed = 0;
            tx.records()?
                .hold(&[&*TABLE, &*RECIPIENTS, &*timeline::TABLE])?;
            let sent = request(cable.sender_agent(), cable.idempotency_key());
            if let Some(existing) = cable_in(tx, &sent, &limits.cables)? {
                if existing.same_request(cable) {
                    return Ok(existing);
                }
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Cable idempotency key was reused for different content",
                ));
            }
            if tx.records()?.get(&TABLE, &[cable.id().into()])?.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("Cable {} already exists", cable.id()),
                ));
            }
            insert(tx, cable)?;
            if let Some(keep) = limits.cables.keep_expired.get() {
                let before = place(cable.created_at() - keep.as_secs_f64());
                removed = self.remove_expired_cables(tx, before)?;
            }
            self.note_event(tx, &cable_sent_event(cable))?;
            Ok(cable.clone())
        })?;
        say_removed(removed, &limits.cables);
        Ok(stored)
    }

    fn find_cable(&self, sender_agent: &str, idempotency_key: &str) -> io::Result<Option<Cable>> {
        let limits = self.current_limits();
        let sent = request(sender_agent, idempotency_key);
        self.read(|tx| cable_in(tx, &sent, &limits.cables))
    }

    fn get_cable(&self, cable_id: &str) -> io::Result<Option<Cable>> {
        validate_cable_id(cable_id)?;
        let limits = self.current_limits();
        self.read(|tx| cable_in(tx, &Filter::eq("id", cable_id), &limits.cables))
    }

    fn cable_inbox(
        &self,
        agent: &str,
        run_id: Option<&str>,
        limit: usize,
        now: Option<f64>,
    ) -> io::Result<Vec<Cable>> {
        if agent.trim().is_empty() || !self.page_allows(limit) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "agent must be non-empty and limit must be between 1 and 1000",
            ));
        }
        let now = check_now(now, "Cable inbox")?;
        let mut for_run = Filter::is_null("run_id");
        if let Some(run) = run_id {
            for_run = for_run.or(Filter::eq("run_id", run));
        }
        let waiting = Filter::eq("agent", agent)
            .and(in_state(&[CableState::Queued, CableState::Delivered]))
            .and(for_run);
        self.live_cables(having_recipient(waiting), limit, now)
    }

    fn cables_from(
        &self,
        sender_agent: &str,
        limit: usize,
        now: Option<f64>,
    ) -> io::Result<Vec<Cable>> {
        if sender_agent.trim().is_empty() || !self.page_allows(limit) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "sender must be non-empty and limit within [registry.limits.cables] page",
            ));
        }
        let now = check_now(now, "Cables from a sender")?;
        self.live_cables(Filter::eq("sender_agent", sender_agent), limit, now)
    }

    fn held_cables(&self, limit: usize, now: Option<f64>) -> io::Result<Vec<Cable>> {
        if !self.page_allows(limit) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "held Cable limit is outside [registry.limits.cables] page",
            ));
        }
        let now = check_now(now, "held Cable")?;
        self.live_cables(having_recipient(in_state(&[CableState::Held])), limit, now)
    }

    fn update_cable_delivery(
        &self,
        cable_id: &str,
        agent: &str,
        run_id: Option<&str>,
        state: CableState,
        taken_by: Option<&str>,
        now: Option<f64>,
    ) -> io::Result<Option<Cable>> {
        validate_cable_id(cable_id)?;
        let limits = self.current_limits();
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*RECIPIENTS])?;
            let Some(cable) = cable_in(tx, &Filter::eq("id", cable_id), &limits.cables)? else {
                return Ok(None);
            };
            let now = check_now(now, "Cable delivery")?;
            let next_state = if cable.expires_at() <= now && state != CableState::Expired {
                CableState::Expired
            } else {
                state
            };
            let Some(updated) = cable
                .updated_recipient_taken(agent, run_id, next_state, taken_by)
                .map_err(cable_error)?
            else {
                return Ok(None);
            };
            if !bounded(&updated, limits.cables.record_bytes)? {
                return Err(invalid_data("Cable record exceeds the size limit"));
            }
            let ((_, before), (_, after)) = (rows_of(&cable)?, rows_of(&updated)?);
            let records = tx.records()?;
            for row in after.iter().filter(|row| !before.contains(row)) {
                records.put(&RECIPIENTS, row)?;
            }
            Ok(Some(updated))
        })
    }

    fn take_quotas(&self, buckets: &[(&str, f64, u32)], now: f64) -> io::Result<bool> {
        check_quota_buckets(buckets, now)?;
        let updated = exact(now)?;
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*QUOTA_TABLE])?;
            let balances = quota_balances(buckets, now, |key| {
                let held = records.get(&QUOTA_TABLE, &[key.into()])?;
                Ok(held.map(|held| (held.row.tokens, seconds(held.row.updated))))
            })?;
            let allowed = quota_allows(&balances);
            for balance in &balances {
                match balance.remaining(allowed) {
                    Some(tokens) => {
                        let row = QuotaRow {
                            key: balance.key.clone(),
                            tokens,
                            updated,
                        };
                        records.put(&QUOTA_TABLE, &row)?;
                    }
                    None => {
                        records.delete(&QUOTA_TABLE, &[balance.key.as_str().into()])?;
                    }
                }
            }
            Ok(allowed)
        })
    }
}
