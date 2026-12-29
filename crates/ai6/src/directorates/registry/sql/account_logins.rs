//! The login each Station says a pool account leads to, in a table of records beside the
//! accounts': a table of its own, and no part of a stored profile, so that an earlier build still
//! opens the database and reads every account.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Filter, Order, RecordTx, Table};

use crate::directorates::registry::account_logins::NamedLogin;
use crate::directorates::registry::accounts::AccountRef;

/// A [`NamedLogin`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct AccountLoginRow {
    pool: String,
    account: String,
    station: String,
    login: String,
}

pub(super) const TABLE_NAME: &str = "ai6_rec_account_logins";

pub(super) static TABLE: LazyLock<Table<AccountLoginRow>> = LazyLock::new(|| {
    Table::new::<AccountLoginRow>(TABLE_NAME).key(&["pool", "account", "station"])
});

/// The names `which` asks for.
pub(super) fn read(records: &mut RecordTx<'_>, which: &Filter) -> io::Result<Vec<NamedLogin>> {
    let found = records.find(&TABLE, which, &Order::by_key(), usize::MAX)?;
    Ok(found
        .into_iter()
        .map(|stored| NamedLogin {
            account: AccountRef::new(stored.row.pool, stored.row.account),
            station: stored.row.station,
            login: stored.row.login,
        })
        .collect())
}

/// Keeps `login` as what `station` says of `account`; none forgets what it said. The caller holds
/// the table.
pub(super) fn keep(
    records: &mut RecordTx<'_>,
    account: &AccountRef,
    station: &str,
    login: Option<&str>,
) -> io::Result<()> {
    if let Some(login) = login {
        let row = AccountLoginRow {
            pool: account.pool.clone(),
            account: account.account.clone(),
            station: station.to_owned(),
            login: login.to_owned(),
        };
        records.put(&TABLE, &row)?;
        return Ok(());
    }
    let key = [
        account.pool.as_str().into(),
        account.account.as_str().into(),
        station.into(),
    ];
    records.delete(&TABLE, &key)?;
    Ok(())
}
