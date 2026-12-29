//! Access tokens in a table of records, found by their digest or their id, each by an index.
//!
//! A token is a permission until one of its times, so they are kept to the nanosecond and compared
//! as they were given.

use std::io;
use std::sync::LazyLock;
use std::time::Duration;

use coqui_db::records::{Expr, Filter, Order, Query, Table};
use guatiao::Timestamp;

use super::brief_rows::is_unread;
use super::db::{Row, Tx};
use super::moves::{Family, GiveBack};
use super::rows::{bounded, end, exact, seconds, unread};
use super::runs::listed;
use super::{SqlRegistry, lifetimes, to_json};
use crate::AccessTokenRecord;
use crate::bounds::Limit;
use crate::directorates::m::identity::{RunId, SignInFactor};
use crate::directorates::registry::store::{
    AccessTokenStore, PasskeySignIns, extended_token, invalid_data, passkey_sign_ins,
    revoked_token, sign_in_stands, unix_time, validate_access_token_record, validate_token_digest,
    validate_token_id,
};

/// An [`AccessTokenRecord`] as the database keeps it.
#[derive(Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct TokenRow {
    token_id: String,
    digest: String,
    person_id: String,
    issued_at: Timestamp,
    expires_at: Timestamp,
    revoked_at: Option<Timestamp>,
    sign_in: Option<String>,
    session_cookie: bool,
    #[map(with = listed)]
    factors: Vec<SignInFactor>,
    browser_keys: Vec<String>,
    station_run: Option<String>,
}

pub(super) static TABLE: LazyLock<Table<TokenRow>> = LazyLock::new(|| {
    Table::new::<TokenRow>(FAMILY.records)
        .key(&["token_id"])
        .unique("ai6_rec_access_tokens_digest", &["digest"])
        .index(&["person_id"])
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_access_tokens",
    kept: "ai6_kept_access_tokens",
    key: &["token_id"],
    columns: &["digest", "record"],
    records: "ai6_rec_access_tokens",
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
            kept: ("ai6_kept_access_tokens", &["token_id"], "record"),
            same: |text, row| {
                old_token(text)
                    .and_then(|token| TokenRow::of(&token))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| {
                let token = AccessTokenRecord::try_from(row.clone())?;
                tx.execute(
                    "INSERT INTO ai6_kept_access_tokens (token_id, digest, record, revision) \
                     VALUES ($1, $2, $3, $4) ON CONFLICT (token_id) \
                     DO UPDATE SET digest = excluded.digest, record = excluded.record, \
                     revision = excluded.revision",
                    &[
                        token.token_id().into(),
                        token.digest().into(),
                        to_json(&token)?.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run(tx)
    },
};

/// Takes out of every token which passkey opened it, for the builds up to schema 5's: a step that
/// names one does not read there, and the person would be answered an error instead of being asked
/// to sign in again. The caller holds the table.
pub(super) fn forget_passkeys(tx: &mut Tx<'_>) -> io::Result<()> {
    let ids: Vec<(String,)> = tx
        .records()?
        .select(&Query::table(&TABLE).columns(&["token_id"]))?;
    for (token_id,) in ids {
        let row = match tx.records()?.get(&TABLE, &[token_id.as_str().into()]) {
            Ok(Some(stored)) => stored.row,
            Ok(None) => continue,
            Err(error) if is_unread(&error) => continue,
            Err(error) => return Err(error.into()),
        };
        if !row.factors.iter().any(|step| step.credential().is_some()) {
            continue;
        }
        let factors = row
            .factors
            .into_iter()
            .map(SignInFactor::without_credential)
            .collect();
        tx.records()?.put(&TABLE, &TokenRow { factors, ..row })?;
    }
    Ok(())
}

fn old_token(text: &str) -> io::Result<AccessTokenRecord> {
    let token: AccessTokenRecord =
        serde_json::from_str(text).map_err(|error| unread("an access token", &error))?;
    validate_access_token_record(&token)
}

fn old_row(row: &Row) -> io::Result<TokenRow> {
    let token = old_token(&row.text(2)?)?;
    if token.token_id() != row.text(0)? || token.digest() != row.text(1)? {
        return Err(invalid_data(
            "the token has another id or digest than its row",
        ));
    }
    TokenRow::of(&token)
}

impl TokenRow {
    fn of(token: &AccessTokenRecord) -> io::Result<Self> {
        Ok(Self {
            token_id: token.token_id().to_owned(),
            digest: token.digest().to_owned(),
            person_id: token.person_id().to_owned(),
            issued_at: exact(token.issued_at())?,
            expires_at: end(token.expires_at())?,
            revoked_at: token.revoked_at().map(exact).transpose()?,
            sign_in: token.sign_in().map(str::to_owned),
            session_cookie: token.is_session_cookie(),
            factors: token.factors().to_vec(),
            browser_keys: token.browser_keys().to_vec(),
            station_run: token.station_run().map(|run| run.as_str().to_owned()),
        })
    }
}

impl TryFrom<TokenRow> for AccessTokenRecord {
    type Error = io::Error;

    /// Fails for a row that holds what no token can.
    fn try_from(row: TokenRow) -> io::Result<Self> {
        let invalid = |_| invalid_data("invalid access token record");
        let mut token = Self::try_builder(
            row.token_id,
            row.digest,
            row.person_id,
            seconds(row.issued_at),
            seconds(row.expires_at),
            row.revoked_at.map(seconds),
        )
        .map_err(invalid)?
        .factors(row.factors)
        .browser_keys(row.browser_keys);
        if row.session_cookie {
            if row.sign_in.is_some() || row.station_run.is_some() {
                return Err(invalid_data("invalid access token record"));
            }
            return Ok(token.build().into_session_cookie());
        }
        if let Some(run) = row.station_run {
            let run = RunId::try_new(run).map_err(invalid)?;
            token = token.station_run(run).map_err(invalid)?;
        }
        let token = token.build();
        match row.sign_in {
            Some(sign_in) => token.in_sign_in(sign_in).map_err(invalid),
            None => Ok(token),
        }
    }
}

/// The token `row` is, active or not; `None` for one that is invalid or past `limit`, which is no
/// token to anybody who asks.
fn accepted(row: TokenRow, limit: Limit) -> io::Result<Option<AccessTokenRecord>> {
    let Ok(token) = AccessTokenRecord::try_from(row) else {
        return Ok(None);
    };
    Ok(bounded(&token, limit)?.then_some(token))
}

fn token_by_digest(
    tx: &mut Tx<'_>,
    digest: &str,
    limit: Limit,
) -> io::Result<Option<AccessTokenRecord>> {
    let of_digest = Filter::eq("digest", digest);
    let found = tx
        .records()?
        .find(&TABLE, &of_digest, &Order::by_key(), 1)?;
    match found.into_iter().next() {
        Some(stored) => accepted(stored.row, limit),
        None => Ok(None),
    }
}

fn token_by_id(
    tx: &mut Tx<'_>,
    token_id: &str,
    limit: Limit,
) -> io::Result<Option<AccessTokenRecord>> {
    match tx.records()?.get(&TABLE, &[token_id.into()])? {
        Some(stored) => accepted(stored.row, limit),
        None => Ok(None),
    }
}

fn put(tx: &mut Tx<'_>, token: &AccessTokenRecord) -> io::Result<()> {
    let row = TokenRow::of(token)?;
    tx.records()?.put(&TABLE, &row)?;
    Ok(())
}

impl SqlRegistry {
    /// What a write of tokens does: it holds the table before it reads.
    fn write_tokens<T>(
        &self,
        work: impl FnOnce(&mut Tx<'_>, Limit) -> io::Result<T>,
    ) -> io::Result<T> {
        let limit = self.current_limits().tokens.record_bytes;
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE])?;
            work(tx, limit)
        })
    }
}

impl AccessTokenStore for SqlRegistry {
    fn pair_browser_key(
        &self,
        sign_in: &str,
        peer: &str,
        limit: usize,
    ) -> io::Result<Option<crate::BrowserKeyPairing>> {
        validate_token_id(sign_in)?;
        self.write_tokens(|tx, bytes| {
            let Some(mut record) = token_by_id(tx, sign_in, bytes)? else {
                return Ok(None);
            };
            if record.sign_in().is_some() || !record.active_at(unix_time()?) {
                return Ok(None);
            }
            if record.has_browser_key(peer) {
                return Ok(Some(crate::BrowserKeyPairing::default()));
            }
            let paired = record.pair_browser_key(peer, limit)?;
            if !bounded(&record, bytes)? {
                return Err(io::Error::new(
                    io::ErrorKind::StorageFull,
                    "access token record exceeds the size limit",
                ));
            }
            put(tx, &record)?;
            Ok(Some(paired))
        })
    }

    fn revoke_person_logins(&self, person_id: &str, keep: &[String]) -> io::Result<usize> {
        let kept = |column| Filter::in_list(column, keep.iter().map(String::as_str)).not();
        let revoked = Filter::eq("person_id", person_id)
            .and(Filter::is_null("revoked_at"))
            .and(kept("token_id"))
            .and(kept("sign_in"));
        let count = self.write_tokens(|tx, _| {
            let now = Expr::value(exact(unix_time()?)?);
            Ok(tx
                .records()?
                .update_where(&TABLE, &revoked, &[("revoked_at", now)])?)
        })?;
        Ok(usize::try_from(count).unwrap_or(usize::MAX))
    }

    fn revoke_passkey_logins(
        &self,
        person_id: &str,
        credential: &str,
    ) -> io::Result<PasskeySignIns> {
        let standing = Filter::eq("person_id", person_id).and(Filter::is_null("revoked_at"));
        self.write_tokens(|tx, limit| {
            let found = tx
                .records()?
                .find(&TABLE, &standing, &Order::by_key(), usize::MAX)?;
            let now = unix_time()?;
            let records: Vec<_> = found
                .into_iter()
                .filter_map(|stored| accepted(stored.row, limit).transpose())
                .collect::<io::Result<_>>()?;
            let (named, unknown) = passkey_sign_ins(&records, credential, now);
            for record in &records {
                let root = record.sign_in().unwrap_or(record.token_id());
                if named.contains(root) || unknown.contains(root) {
                    put(tx, &revoked_token(record, now)?)?;
                }
            }
            Ok(PasskeySignIns {
                opened: named.len(),
                unknown: unknown.len(),
            })
        })
    }

    fn store_access_token(&self, record: &AccessTokenRecord) -> io::Result<()> {
        let record = validate_access_token_record(record)?;
        if !bounded(&record, self.current_limits().tokens.record_bytes)? {
            return Err(invalid_data("access token record exceeds the size limit"));
        }
        let row = TokenRow::of(&record)?;
        let asked = record.asked_ttl();
        self.db.write_records(|tx| {
            match asked {
                Some(_) => tx.records()?.hold(&[&*TABLE, &*lifetimes::TABLE])?,
                None => tx.records()?.hold(&[&*TABLE])?,
            }
            tx.records()?.insert(&TABLE, &row).map_err(|error| {
                if error.kind() == coqui_db::ErrorKind::Conflict {
                    io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "access token ID or digest already exists",
                    )
                } else {
                    error.into()
                }
            })?;
            match asked {
                Some(asked) => lifetimes::keep(tx, record.token_id(), asked),
                None => Ok(()),
            }
        })
    }

    fn asked_ttl(&self, token_id: &str) -> io::Result<Option<Duration>> {
        validate_token_id(token_id)?;
        self.lifetime_of(token_id)
    }

    fn find_access_token(&self, digest: &str) -> io::Result<Option<AccessTokenRecord>> {
        validate_token_digest(digest)?;
        let limit = self.current_limits().tokens.record_bytes;
        self.read(|tx| {
            let Some(record) = token_by_digest(tx, digest, limit)? else {
                return Ok(None);
            };
            if record.is_session_cookie() || !record.active_at(unix_time()?) {
                return Ok(None);
            }
            let sign_in = match record.sign_in() {
                Some(sign_in) => token_by_id(tx, sign_in, limit)?,
                None => None,
            };
            Ok(sign_in_stands(&record, sign_in.as_ref()).then_some(record))
        })
    }

    fn find_session_cookie(&self, digest: &str) -> io::Result<Option<AccessTokenRecord>> {
        validate_token_digest(digest)?;
        let limit = self.current_limits().tokens.record_bytes;
        let Some(record) = self.read_lone(|tx| token_by_digest(tx, digest, limit))? else {
            return Ok(None);
        };
        Ok((record.is_session_cookie() && record.active_at(unix_time()?)).then_some(record))
    }

    fn login_by_id(&self, token_id: &str) -> io::Result<Option<AccessTokenRecord>> {
        validate_token_id(token_id)?;
        let limit = self.current_limits().tokens.record_bytes;
        self.read(|tx| {
            let Some(record) = token_by_id(tx, token_id, limit)? else {
                return Ok(None);
            };
            if !record.active_at(unix_time()?) {
                return Ok(None);
            }
            let sign_in = match record.sign_in() {
                Some(sign_in) => token_by_id(tx, sign_in, limit)?,
                None => None,
            };
            Ok(sign_in_stands(&record, sign_in.as_ref()).then_some(record))
        })
    }

    fn revoke_access_token(&self, token_id: &str) -> io::Result<bool> {
        validate_token_id(token_id)?;
        self.write_tokens(|tx, limit| {
            let Some(record) = token_by_id(tx, token_id, limit)? else {
                return Ok(false);
            };
            if record.revoked_at().is_some() {
                return Ok(false);
            }
            let now = unix_time()?;
            if let Some(sign_in) = record.sign_in() {
                let cookie = token_by_id(tx, sign_in, limit)?;
                if let Some(cookie) = cookie.filter(|cookie| cookie.revoked_at().is_none()) {
                    put(tx, &revoked_token(&cookie, now)?)?;
                }
            }
            put(tx, &revoked_token(&record, now)?)?;
            Ok(true)
        })
    }

    fn extend_access_token(
        &self,
        token_id: &str,
        expires_at: f64,
    ) -> io::Result<Option<AccessTokenRecord>> {
        validate_token_id(token_id)?;
        self.write_tokens(|tx, limit| {
            let Some(record) = token_by_id(tx, token_id, limit)? else {
                return Ok(None);
            };
            let Some(extended) = extended_token(&record, expires_at, unix_time()?)? else {
                return Ok(None);
            };
            if extended.expires_at() > record.expires_at() {
                put(tx, &extended)?;
            }
            Ok(Some(extended))
        })
    }
}
