//! The logins every certified Station may hold, in a table of records beside the accounts': a row for each, and
//! no column of the accounts', so that an earlier build still opens the database and reads every account.

use std::collections::BTreeSet;
use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Filter, Order, RecordTx, Table};

use super::SqlRegistry;
use crate::directorates::registry::accounts::{AccountRef, validate_ref};
use crate::directorates::registry::login_reach::LoginReachStore;

/// An account whose login every certified Station may hold.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct LoginReachRow {
    pool: String,
    account: String,
}

pub(super) const TABLE_NAME: &str = "ai6_rec_login_reach";

pub(super) static TABLE: LazyLock<Table<LoginReachRow>> =
    LazyLock::new(|| Table::new::<LoginReachRow>(TABLE_NAME).key(&["pool", "account"]));

/// The accounts of `pool` whose login every certified Station may hold. The caller holds the table.
pub(super) fn reached(records: &mut RecordTx<'_>, pool: &str) -> io::Result<Vec<AccountRef>> {
    let found = records.find(
        &TABLE,
        &Filter::eq("pool", pool),
        &Order::by_key(),
        usize::MAX,
    )?;
    Ok(found
        .into_iter()
        .map(|stored| AccountRef::new(stored.row.pool, stored.row.account))
        .collect())
}

/// Says of `to` what was said of `from`. The caller holds the table.
pub(super) fn move_reach(
    records: &mut RecordTx<'_>,
    from: &AccountRef,
    to: &AccountRef,
) -> io::Result<()> {
    let key = [from.pool.as_str().into(), from.account.as_str().into()];
    if records.delete(&TABLE, &key)? {
        let row = LoginReachRow {
            pool: to.pool.clone(),
            account: to.account.clone(),
        };
        records.put(&TABLE, &row)?;
    }
    Ok(())
}

impl LoginReachStore for SqlRegistry {
    fn logins_of_every_station(&self) -> io::Result<BTreeSet<AccountRef>> {
        if !self.db.has(TABLE_NAME) {
            return Ok(BTreeSet::new());
        }
        self.read(|tx| -> io::Result<_> {
            let rows = tx
                .records()?
                .find(&TABLE, &Filter::all(), &Order::by_key(), usize::MAX)?;
            Ok(rows
                .into_iter()
                .map(|stored| AccountRef::new(stored.row.pool, stored.row.account))
                .collect())
        })
    }

    fn let_every_station_hold(&self, account: &AccountRef, every: bool) -> io::Result<bool> {
        validate_ref(account)?;
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*TABLE])?;
            let key = [
                account.pool.as_str().into(),
                account.account.as_str().into(),
            ];
            if records.get(&TABLE, &key)?.is_some() == every {
                return Ok(false);
            }
            if every {
                records.put(
                    &TABLE,
                    &LoginReachRow {
                        pool: account.pool.clone(),
                        account: account.account.clone(),
                    },
                )?;
            } else {
                records.delete(&TABLE, &key)?;
            }
            Ok(true)
        })
    }
}
