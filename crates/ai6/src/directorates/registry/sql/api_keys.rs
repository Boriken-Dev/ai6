//! Personal API keys in a table of records: one row per key, never its secret.
//!
//! A key is a permission until one of its times, so they are kept to the nanosecond.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Expr, Filter, Order, Table};
use guatiao::Timestamp;

use super::db::{Row, Tx};
use super::moves::{Family, GiveBack};
use super::rows::{bounded, end, exact, seconds, unread};
use super::{SqlRegistry, to_json};
use crate::directorates::registry::api_keys::{ApiKeyRecord, ApiKeyStore, touches};
use crate::directorates::registry::limits::ApiKeyLimits;
use crate::directorates::registry::store::{invalid_data, validate_registry_key};

/// An [`ApiKeyRecord`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct KeyRow {
    id: String,
    account: String,
    owner: String,
    owner_name: String,
    name: String,
    scopes: Vec<String>,
    created_at: Timestamp,
    expires_at: Option<Timestamp>,
    last_used_at: Option<Timestamp>,
}

pub(super) static TABLE: LazyLock<Table<KeyRow>> = LazyLock::new(|| {
    Table::new::<KeyRow>(FAMILY.records)
        .key(&["id"])
        .index(&["owner", "created_at"])
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_api_keys",
    kept: "ai6_kept_api_keys",
    key: &["id"],
    columns: &["owner", "record"],
    records: "ai6_rec_api_keys",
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
            kept: ("ai6_kept_api_keys", &["id"], "record"),
            same: |text, row| {
                old_key(text)
                    .and_then(|key| KeyRow::of(&key))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| {
                let key = ApiKeyRecord::from(row.clone());
                tx.execute(
                    "INSERT INTO ai6_kept_api_keys (id, owner, record, revision) \
                     VALUES ($1, $2, $3, $4) ON CONFLICT (id) DO UPDATE SET \
                     owner = excluded.owner, record = excluded.record, \
                     revision = excluded.revision",
                    &[
                        key.id.as_str().into(),
                        key.owner.as_str().into(),
                        to_json(&key)?.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run(tx)
    },
};

fn old_key(text: &str) -> io::Result<ApiKeyRecord> {
    serde_json::from_str(text).map_err(|error| unread("an API key", &error))
}

fn old_row(row: &Row) -> io::Result<KeyRow> {
    let key = old_key(&row.text(2)?)?;
    if key.id != row.text(0)? || key.owner != row.text(1)? {
        return Err(invalid_data("the key has another id or owner than its row"));
    }
    KeyRow::of(&key)
}

impl KeyRow {
    fn of(key: &ApiKeyRecord) -> io::Result<Self> {
        Ok(Self {
            id: key.id.clone(),
            account: key.account.clone(),
            owner: key.owner.clone(),
            owner_name: key.owner_name.clone(),
            name: key.name.clone(),
            scopes: key.scopes.clone(),
            created_at: exact(key.created_at)?,
            expires_at: key.expires_at.map(end).transpose()?,
            last_used_at: key.last_used_at.map(exact).transpose()?,
        })
    }
}

impl From<KeyRow> for ApiKeyRecord {
    fn from(row: KeyRow) -> Self {
        Self {
            id: row.id,
            account: row.account,
            owner: row.owner,
            owner_name: row.owner_name,
            name: row.name,
            scopes: row.scopes,
            created_at: seconds(row.created_at),
            expires_at: row.expires_at.map(seconds),
            last_used_at: row.last_used_at.map(seconds),
            newer: false,
        }
    }
}

fn within(key: &ApiKeyRecord, limits: &ApiKeyLimits) -> io::Result<()> {
    if !bounded(key, limits.record_bytes)? {
        return Err(invalid_data("the API key exceeds the size limit"));
    }
    Ok(())
}

/// The key `row` is, checked against the size limit and its bounds.
fn checked(row: KeyRow, limits: &ApiKeyLimits) -> io::Result<ApiKeyRecord> {
    let key = ApiKeyRecord::from(row);
    within(&key, limits)?;
    key.validate(limits)
        .map_err(|error| invalid_data(error.to_string()))?;
    Ok(key)
}

fn key_in(tx: &mut Tx<'_>, id: &str, limits: &ApiKeyLimits) -> io::Result<Option<ApiKeyRecord>> {
    tx.records()?
        .get(&TABLE, &[id.into()])?
        .map(|stored| checked(stored.row, limits))
        .transpose()
}

impl ApiKeyStore for SqlRegistry {
    fn put_api_key(&self, key: &ApiKeyRecord) -> io::Result<()> {
        let limits = self.current_limits();
        key.validate(&limits.api_keys)?;
        within(key, &limits.api_keys)?;
        let row = KeyRow::of(key)?;
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*TABLE])?;
            if records.get(&TABLE, &[key.id.as_str().into()])?.is_none() {
                let count = records.count(&TABLE, &Filter::all())?;
                if !limits.api_keys.keys.allows(count + 1) {
                    return Err(invalid_data("too many API keys"));
                }
            }
            records.put(&TABLE, &row)?;
            Ok(())
        })
    }

    fn api_key(&self, id: &str) -> io::Result<Option<ApiKeyRecord>> {
        validate_registry_key(id)?;
        let limits = self.current_limits();
        self.read_lone(|tx| key_in(tx, id, &limits.api_keys))
    }

    fn api_keys(&self, owner: Option<&str>) -> io::Result<Vec<ApiKeyRecord>> {
        let limits = self.current_limits();
        let asked = owner.map_or_else(Filter::all, |owner| Filter::eq("owner", owner));
        let oldest = Order::asc("created_at").then_asc("id");
        let rows = self.read_lone(|tx| -> io::Result<_> {
            Ok(tx.records()?.find(&TABLE, &asked, &oldest, usize::MAX)?)
        })?;
        Ok(rows
            .into_iter()
            .filter_map(|stored| checked(stored.row, &limits.api_keys).ok())
            .collect())
    }

    fn remove_api_key(&self, id: &str) -> io::Result<Option<ApiKeyRecord>> {
        validate_registry_key(id)?;
        let limits = self.current_limits();
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE])?;
            let key = key_in(tx, id, &limits.api_keys)?;
            if key.is_some() {
                tx.records()?.delete(&TABLE, &[id.into()])?;
            }
            Ok(key)
        })
    }

    fn touch_api_key(&self, id: &str, at: f64, within: f64) -> io::Result<bool> {
        validate_registry_key(id)?;
        let limits = self.current_limits();
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE])?;
            let Some(mut key) = key_in(tx, id, &limits.api_keys)? else {
                return Ok(false);
            };
            if !touches(&key, at, within) {
                return Ok(false);
            }
            key.last_used_at = Some(at);
            self::within(&key, &limits.api_keys)?;
            let used = [("last_used_at", Expr::value(exact(at)?))];
            tx.records()?
                .update_where(&TABLE, &Filter::eq("id", id), &used)?;
            Ok(true)
        })
    }
}
