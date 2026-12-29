//! The lifetime an access token was asked for, in a table of records beside the tokens': one row
//! for each token whose sign-in named one, which its renewals keep. A table of its own, and no
//! column of the tokens', so that an earlier build still opens the database and renews as it did.

use std::io;
use std::sync::LazyLock;
use std::time::Duration;

use coqui_db::records::Table;

use super::SqlRegistry;
use super::db::Tx;

/// The lifetime of the token `token_id`, in seconds.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct LifetimeRow {
    token_id: String,
    seconds: u64,
}

pub(super) const TABLE_NAME: &str = "ai6_rec_token_lifetimes";

pub(super) static TABLE: LazyLock<Table<LifetimeRow>> =
    LazyLock::new(|| Table::new::<LifetimeRow>(TABLE_NAME).key(&["token_id"]));

/// Keeps `asked` for the new token `token_id`. The caller holds the table.
pub(super) fn keep(tx: &mut Tx<'_>, token_id: &str, asked: Duration) -> io::Result<()> {
    let row = LifetimeRow {
        token_id: token_id.to_owned(),
        seconds: asked.as_secs(),
    };
    tx.records()?.put(&TABLE, &row)?;
    Ok(())
}

impl SqlRegistry {
    /// The lifetime the token `token_id` was asked for; `None` for one that named none.
    pub(super) fn lifetime_of(&self, token_id: &str) -> io::Result<Option<Duration>> {
        if !self.db.has(TABLE_NAME) {
            return Ok(None);
        }
        let found = self.read_lone(|tx| -> io::Result<_> {
            Ok(tx.records()?.get(&TABLE, &[token_id.into()])?)
        })?;
        Ok(found.map(|stored| Duration::from_secs(stored.row.seconds)))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::moves_tests::{forget, has_table, int, make_version_4, raw};
    use super::super::tests::on_each_database;
    use super::super::{SqlOptions, SqlRegistry};
    use super::TABLE_NAME as TABLE;
    use crate::AccessTokenRecord;
    use crate::directorates::registry::store::{AccessTokenStore, unix_time};

    const ASKED: Duration = Duration::from_secs(60);

    /// The token `n`, asked for [`ASKED`] when `asked` says so.
    fn token(n: u32, asked: bool) -> AccessTokenRecord {
        let now = unix_time().unwrap();
        let token = AccessTokenRecord::try_builder(
            format!("{n:08x}-0000-4000-8000-000000000000"),
            format!("{n:064x}"),
            "p-1",
            now - 1.0,
            now + 600.0,
            None,
        )
        .unwrap();
        if asked { token.asked_ttl(ASKED) } else { token }.build()
    }

    /// A database as an earlier build of this schema left it, without the table.
    fn make_without_table(location: &str) {
        raw(location)
            .write(|tx| {
                tx.batch(&format!("DROP TABLE {TABLE}"))?;
                forget(tx, "ai6_records_lifetimes")
            })
            .unwrap();
    }

    #[test]
    fn a_database_of_an_earlier_build_gets_the_table_and_its_tokens_go_on() {
        on_each_database(|location| {
            let earlier = token(1, false);
            SqlRegistry::open(location)
                .unwrap()
                .store_access_token(&earlier)
                .unwrap();
            make_without_table(location);
            // A handle that only reads makes nothing, and knows of no lifetime.
            let reading = SqlOptions::default().into_builder().migrate(false).build();
            let reader = reading.open_sql_registry(location).unwrap();
            assert_eq!(reader.asked_ttl(earlier.token_id()).unwrap(), None);
            assert!(!has_table(&raw(location), TABLE));

            let registry = SqlRegistry::open(location).unwrap();
            assert_eq!(
                int(&raw(location), "SELECT max(version) FROM ai6_schema"),
                super::super::db::SCHEMA_VERSION,
                "an earlier build still opens it"
            );
            assert_eq!(registry.asked_ttl(earlier.token_id()).unwrap(), None);
            let now = unix_time().unwrap();
            assert!(
                registry
                    .extend_access_token(earlier.token_id(), now + 900.0)
                    .unwrap()
                    .is_some()
            );
            let later = token(2, true);
            registry.store_access_token(&later).unwrap();
            assert_eq!(registry.asked_ttl(later.token_id()).unwrap(), Some(ASKED));
        });
    }

    #[test]
    fn a_lifetime_stays_over_the_move_and_the_way_back() {
        on_each_database(|location| {
            let first = token(1, true);
            SqlRegistry::open(location)
                .unwrap()
                .store_access_token(&first)
                .unwrap();
            make_version_4(location);
            let registry = SqlRegistry::open(location).unwrap();
            assert_eq!(registry.asked_ttl(first.token_id()).unwrap(), Some(ASKED));
            let second = token(2, true);
            registry.store_access_token(&second).unwrap();
            drop(registry);
            // What an earlier build reads of a token names no lifetime, which it would refuse.
            SqlOptions::default().move_back(location).unwrap();
            let kept = "SELECT count(*) FROM ai6_access_tokens WHERE record LIKE '%ttl%'";
            assert_eq!(int(&raw(location), kept), 0);
            let registry = SqlRegistry::open(location).unwrap();
            assert_eq!(registry.asked_ttl(second.token_id()).unwrap(), Some(ASKED));
            assert!(
                registry
                    .find_access_token(second.digest())
                    .unwrap()
                    .is_some()
            );
        });
    }
}
