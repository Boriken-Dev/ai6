//! Named leases in the lease table, the one Headquarters is elected in.

use std::io;
use std::time::Duration;

use super::SqlRegistry;
use super::db::Lease;
use crate::directorates::registry::leases::{LeaseStore, NamedLease, check_lease};

fn named(lease: &Lease) -> NamedLease {
    NamedLease {
        name: lease.name().to_owned(),
        holder: lease.holder().to_owned(),
        expires: lease.expires(),
        term: lease.term(),
    }
}

/// `text` as a `LIKE` pattern that matches itself and what follows it.
fn starting_with(text: &str) -> String {
    let mut pattern = String::with_capacity(text.len() + 1);
    for character in text.chars() {
        if matches!(character, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern.push('%');
    pattern
}

impl LeaseStore for SqlRegistry {
    fn lease_acquire(
        &self,
        name: &str,
        holder: &str,
        ttl: Duration,
        replaceable: &dyn Fn(&str) -> bool,
    ) -> io::Result<Option<NamedLease>> {
        check_lease(name, holder, ttl)?;
        self.write(|tx, _| {
            if let Some(lease) = tx.acquire_lease(name, holder, ttl)? {
                return Ok(Some(named(&lease)));
            }
            let Some(held) = tx.current_lease(name)? else {
                return Ok(None);
            };
            if !replaceable(held.holder()) {
                return Ok(None);
            }
            tx.release_lease(name, held.holder())?;
            Ok(tx
                .acquire_lease(name, holder, ttl)?
                .map(|lease| named(&lease)))
        })
    }

    fn lease_release(&self, name: &str, holder: &str) -> io::Result<bool> {
        check_lease(name, holder, Duration::from_secs(1))?;
        self.write(|tx, _| tx.release_lease(name, holder))
    }

    fn lease_current(&self, name: &str) -> io::Result<Option<NamedLease>> {
        self.read(|tx| Ok(tx.current_lease(name)?.map(|lease| named(&lease))))
    }

    fn lease_sweep(&self, prefix: &str) -> io::Result<u64> {
        self.write(|tx, _| {
            let now = tx.now()?;
            tx.execute(
                "DELETE FROM ai6_leases WHERE name LIKE $1 ESCAPE '\\' AND expires < $2",
                &[starting_with(prefix).into(), now.into()],
            )
        })
    }
}
