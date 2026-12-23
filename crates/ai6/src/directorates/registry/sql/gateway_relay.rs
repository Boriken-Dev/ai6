//! Gateway mail and frames in SQL: one row per piece of mail and per frame, each stamped with the
//! revision of the write that made it.

use std::io;

use super::SqlRegistry;
use crate::directorates::registry::factors::validate_factor_key;
use crate::directorates::registry::gateway_relay::{
    BRIEF_FAMILY, FrameAdmit, FrameBatch, FrameRow, GatewayMail, GatewayRelayStore, MailHead,
    RUN_FAMILY, RelayHeads, batch_bounds, check_mail, check_seq, check_stream, exists_error,
    quota_error, revision_of, trim_below, whole_revisions,
};

fn mail_from(row: &super::db::Row) -> io::Result<GatewayMail> {
    Ok(GatewayMail::new(
        row.text(0)?,
        row.text(1)?,
        row.text(2)?,
        row.text(3)?,
        row.real(4)?,
    ))
}

fn append_frames(
    tx: &mut super::db::Tx<'_>,
    revision: i64,
    stream: &str,
    frames: &[(u64, Vec<u8>)],
    keep_rows: u64,
    keep_bytes: u64,
) -> io::Result<usize> {
    let at = tx.now()?;
    for (seq, frame) in frames {
        tx.execute(
            "INSERT INTO ai6_gateway_frames (stream, seq, frame, at, revision) \
                 VALUES ($1, $2, $3, $4, $5) ON CONFLICT (stream, seq) DO UPDATE SET \
                 frame = excluded.frame, at = excluded.at, revision = excluded.revision",
            &[
                stream.into(),
                check_seq(*seq)?.into(),
                frame.as_slice().into(),
                at.into(),
                revision.into(),
            ],
        )?;
    }
    // Only as many rows as the bound could keep, and one more to know it is passed.
    let newest = tx.query(
        "SELECT seq, length(frame) FROM ai6_gateway_frames WHERE stream = $1 \
             ORDER BY seq DESC LIMIT $2",
        &[
            stream.into(),
            keep_rows
                .saturating_add(1)
                .min(i64::MAX as u64 / 2)
                .into_value(),
        ],
    )?;
    let sizes = newest
        .iter()
        .map(|row| {
            Ok((
                u64::try_from(row.int(0)?).unwrap_or(0),
                u64::try_from(row.int(1)?).unwrap_or(0),
            ))
        })
        .collect::<io::Result<Vec<_>>>()?;
    let Some(below) = trim_below(&sizes, keep_rows, keep_bytes) else {
        return Ok(0);
    };
    let dropped = tx.execute(
        "DELETE FROM ai6_gateway_frames WHERE stream = $1 AND seq < $2",
        &[stream.into(), below.into_value()],
    )?;
    Ok(usize::try_from(dropped).unwrap_or(usize::MAX))
}

const MAIL_COLUMNS: &str = "mail_id, addressee, kind, body, expires";

impl GatewayRelayStore for SqlRegistry {
    fn mail_put(&self, mail: &GatewayMail, per_addressee: u64) -> io::Result<u64> {
        check_mail(mail, self.current_limits().mail.body_bytes)?;
        self.write(|tx, revision| {
            if tx
                .query_opt(
                    "SELECT 1 FROM ai6_gateway_mail WHERE mail_id = $1",
                    &[mail.mail_id.as_str().into()],
                )?
                .is_some()
            {
                return Err(exists_error());
            }
            let held = tx
                .query_opt(
                    "SELECT count(*) FROM ai6_gateway_mail WHERE addressee = $1 AND expires > $2",
                    &[
                        mail.addressee.as_str().into(),
                        crate::directorates::registry::gateway_relay::now().into(),
                    ],
                )?
                .map_or(Ok(0), |row| row.int(0))?;
            if u64::try_from(held).unwrap_or(0) >= per_addressee {
                return Err(quota_error());
            }
            tx.execute(
                "INSERT INTO ai6_gateway_mail (mail_id, addressee, kind, body, expires, revision) \
                 VALUES ($1, $2, $3, $4, $5, $6)",
                &[
                    mail.mail_id.as_str().into(),
                    mail.addressee.as_str().into(),
                    mail.kind.as_str().into(),
                    mail.body.as_str().into(),
                    mail.expires.into(),
                    revision.into(),
                ],
            )?;
            Ok(revision_of(revision))
        })
    }

    fn mail_since(&self, since: u64, limit: usize) -> io::Result<Vec<MailHead>> {
        let from = i64::try_from(since).unwrap_or(i64::MAX);
        let rows = self.read_one(
            "SELECT mail_id, addressee, kind, revision FROM ai6_gateway_mail \
             WHERE revision > $1 ORDER BY revision LIMIT $2",
            &[from.into(), limit.into()],
        )?;
        rows.iter()
            .map(|row| {
                Ok(MailHead {
                    mail_id: row.text(0)?,
                    addressee: row.text(1)?,
                    kind: row.text(2)?,
                    revision: revision_of(row.int(3)?),
                })
            })
            .collect()
    }

    fn mail_take_next(&self, addressee: &str, kinds: &[&str]) -> io::Result<Option<GatewayMail>> {
        validate_factor_key(addressee)?;
        if kinds.is_empty() {
            return Ok(None);
        }
        let places = (0..kinds.len())
            .map(|index| format!("${}", index + 2))
            .collect::<Vec<_>>()
            .join(", ");
        let mut params: Vec<super::db::Value> = vec![addressee.into()];
        params.extend(kinds.iter().map(|kind| (*kind).into()));
        // Looking at an empty post is one statement and no write: a taker may look often.
        let waiting = self.read_one(
            &format!(
                "SELECT 1 FROM ai6_gateway_mail WHERE addressee = $1 AND kind IN ({places}) LIMIT 1"
            ),
            &params,
        )?;
        if waiting.is_empty() {
            return Ok(None);
        }
        self.write(|tx, _| {
            let Some(row) = tx.query_opt(
                &format!(
                    "SELECT {MAIL_COLUMNS} FROM ai6_gateway_mail WHERE addressee = $1 \
                     AND kind IN ({places}) ORDER BY revision LIMIT 1"
                ),
                &params,
            )?
            else {
                return Ok(None);
            };
            let mail = mail_from(&row)?;
            let gone = tx.execute(
                "DELETE FROM ai6_gateway_mail WHERE mail_id = $1",
                &[mail.mail_id.as_str().into()],
            )?;
            // Taken once: a delete that took no row means another taker has it.
            Ok((gone > 0).then_some(mail))
        })
    }

    fn mail_take(&self, mail_id: &str) -> io::Result<Option<GatewayMail>> {
        validate_factor_key(mail_id)?;
        let waiting = self.read_one(
            "SELECT 1 FROM ai6_gateway_mail WHERE mail_id = $1",
            &[mail_id.into()],
        )?;
        if waiting.is_empty() {
            return Ok(None);
        }
        self.write(|tx, _| {
            let Some(row) = tx.query_opt(
                &format!("SELECT {MAIL_COLUMNS} FROM ai6_gateway_mail WHERE mail_id = $1"),
                &[mail_id.into()],
            )?
            else {
                return Ok(None);
            };
            let mail = mail_from(&row)?;
            let gone = tx.execute(
                "DELETE FROM ai6_gateway_mail WHERE mail_id = $1",
                &[mail_id.into()],
            )?;
            Ok((gone > 0).then_some(mail))
        })
    }

    fn relay_heads(&self) -> io::Result<RelayHeads> {
        let rows = self.read_one(
            "SELECT (SELECT max(revision) FROM ai6_gateway_mail), \
             (SELECT max(revision) FROM ai6_controls), \
             (SELECT max(revision) FROM ai6_factors WHERE family = $1), \
             (SELECT max(revision) FROM ai6_factors WHERE family = $2)",
            &[RUN_FAMILY.into(), BRIEF_FAMILY.into()],
        )?;
        let head = |row: &super::db::Row, at: usize| -> io::Result<u64> {
            Ok(u64::try_from(row.opt_int(at)?.unwrap_or(0)).unwrap_or(0))
        };
        let Some(row) = rows.first() else {
            return Ok(RelayHeads::default());
        };
        Ok(RelayHeads {
            mail: head(row, 0)?,
            controls: head(row, 1)?,
            runs: head(row, 2)?,
            briefs: head(row, 3)?,
        })
    }

    fn store_now(&self) -> io::Result<f64> {
        let sql = format!("SELECT {}", self.db.dialect().now_expr());
        let now = self
            .read_one(&sql, &[])?
            .first()
            .ok_or_else(|| io::Error::other("the database returned no time"))?
            .real(0)?;
        if now.is_finite() {
            Ok(now)
        } else {
            Err(io::Error::other("the database returned an invalid time"))
        }
    }

    fn mail_sweep(&self, now: f64) -> io::Result<usize> {
        let expired = self.read_one(
            "SELECT 1 FROM ai6_gateway_mail WHERE expires < $1 LIMIT 1",
            &[now.into()],
        )?;
        if expired.is_empty() {
            return Ok(0);
        }
        self.write(|tx, _| {
            let swept = tx.execute(
                "DELETE FROM ai6_gateway_mail WHERE expires < $1",
                &[now.into()],
            )?;
            Ok(usize::try_from(swept).unwrap_or(usize::MAX))
        })
    }

    fn frames_append(
        &self,
        stream: &str,
        frames: &[(u64, Vec<u8>)],
        keep_rows: u64,
        keep_bytes: u64,
    ) -> io::Result<usize> {
        check_stream(stream)?;
        self.write(|tx, revision| {
            append_frames(tx, revision, stream, frames, keep_rows, keep_bytes)
        })
    }

    fn frames_append_if(
        &self,
        stream: &str,
        (family, key): (&str, &str),
        keep_rows: u64,
        keep_bytes: u64,
        admit: &mut FrameAdmit<'_>,
        build: &mut FrameBatch<'_>,
    ) -> io::Result<bool> {
        check_stream(stream)?;
        // Decided on a read, before a write transaction opens: a watch that is missing, lapsed or
        // not the one that may be written to costs one statement, so a Station that retries
        // costs little. It is decided again under the write, on what is then held.
        let looked = self.read_one(
            &format!(
                "SELECT text, {} FROM ai6_factors WHERE family = $1 AND doc_key = $2",
                self.db.dialect().now_expr()
            ),
            &[family.into(), key.into()],
        )?;
        let Some(row) = looked.first() else {
            return Ok(false);
        };
        if !admit(&row.text(0)?, row.real(1)?)? {
            return Ok(false);
        }
        self.write(|tx, revision| {
            let Some(document) = tx.query_opt(
                "SELECT text FROM ai6_factors WHERE family = $1 AND doc_key = $2",
                &[family.into(), key.into()],
            )?
            else {
                return Ok(false);
            };
            let now = tx.now()?;
            let document = document.text(0)?;
            if !admit(&document, now)? {
                return Ok(false);
            }
            let last = tx
                .query_opt(
                    "SELECT seq FROM ai6_gateway_frames WHERE stream = $1 \
                     ORDER BY seq DESC LIMIT 1",
                    &[stream.into()],
                )?
                .map(|row| row.int(0))
                .transpose()?
                .unwrap_or(0);
            let first = u64::try_from(last).unwrap_or(0) + 1;
            let Some(rows) = build(&document, first, now)? else {
                return Ok(false);
            };
            let (keep_rows, keep_bytes) = batch_bounds(&rows, keep_rows, keep_bytes);
            append_frames(tx, revision, stream, &rows, keep_rows, keep_bytes)?;
            Ok(true)
        })
    }

    fn frames_since(
        &self,
        streams: &[&str],
        since: u64,
        limit: usize,
    ) -> io::Result<Vec<FrameRow>> {
        if streams.is_empty() {
            return Ok(Vec::new());
        }
        for stream in streams {
            check_stream(stream)?;
        }
        let places = (0..streams.len())
            .map(|index| format!("${}", index + 3))
            .collect::<Vec<_>>()
            .join(", ");
        let columns = "stream, seq, frame, at, revision";
        let page = format!(
            "SELECT {columns} FROM ai6_gateway_frames WHERE revision > $1 AND stream IN ({places}) \
             ORDER BY revision, seq, stream LIMIT $2"
        );
        let mut params: Vec<super::db::Value> = vec![
            i64::try_from(since).unwrap_or(i64::MAX).into(),
            limit.max(1).into(),
        ];
        params.extend(streams.iter().map(|stream| (*stream).into()));
        let rows = rows_of(&self.read_one(&page, &params)?)?;
        whole_revisions(rows, limit, |revision| {
            // The rest of the write the page stopped inside: its rows alone.
            let places = (0..streams.len())
                .map(|index| format!("${}", index + 2))
                .collect::<Vec<_>>()
                .join(", ");
            let mut params: Vec<super::db::Value> =
                vec![i64::try_from(revision).unwrap_or(i64::MAX).into()];
            params.extend(streams.iter().map(|stream| (*stream).into()));
            rows_of(&self.read_one(
                &format!(
                    "SELECT {columns} FROM ai6_gateway_frames WHERE revision = $1 \
                     AND stream IN ({places}) ORDER BY seq, stream"
                ),
                &params,
            )?)
        })
    }

    fn frames_forget(&self, stream: &str) -> io::Result<usize> {
        check_stream(stream)?;
        self.write(|tx, _| {
            let gone = tx.execute(
                "DELETE FROM ai6_gateway_frames WHERE stream = $1",
                &[stream.into()],
            )?;
            Ok(usize::try_from(gone).unwrap_or(usize::MAX))
        })
    }

    fn frames_sweep(&self, older_than: f64, spare: &str) -> io::Result<usize> {
        // An old row is found on the index of `at`; with none, nothing is written.
        let old = self.read_one(
            "SELECT 1 FROM ai6_gateway_frames WHERE at < $1 LIMIT 1",
            &[older_than.into()],
        )?;
        if old.is_empty() {
            return Ok(0);
        }
        self.write(|tx, _| {
            let gone = tx.execute(
                "DELETE FROM ai6_gateway_frames WHERE stream IN \
                 (SELECT stream FROM ai6_gateway_frames GROUP BY stream HAVING max(at) < $1) \
                 AND stream NOT IN (SELECT doc_key FROM ai6_factors WHERE family = $2)",
                &[older_than.into(), spare.into()],
            )?;
            Ok(usize::try_from(gone).unwrap_or(usize::MAX))
        })
    }
}

fn rows_of(rows: &[super::db::Row]) -> io::Result<Vec<FrameRow>> {
    rows.iter()
        .map(|row| {
            Ok(FrameRow {
                stream: row.text(0)?,
                seq: u64::try_from(row.int(1)?).unwrap_or(0),
                frame: row.bytes(2)?,
                at: row.real(3)?,
                revision: revision_of(row.int(4)?),
            })
        })
        .collect()
}

/// A `u64` as a statement parameter, saturating where the database's integer ends.
trait IntoValue {
    fn into_value(self) -> super::db::Value;
}

impl IntoValue for u64 {
    fn into_value(self) -> super::db::Value {
        super::db::Value::Int(i64::try_from(self).unwrap_or(i64::MAX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A piece of mail whose delete finds no row, as if another gateway had taken it between the
    /// read and the delete: nothing is handed out, and the same mail is not handed out twice.
    fn a_take_whose_delete_finds_no_row_hands_out_nothing(registry: &SqlRegistry, hold: &str) {
        for (id, to) in [("m1", "a"), ("m2", "a")] {
            registry
                .mail_put(&GatewayMail::new(id, to, "note", "body", 1.0e12), 8)
                .unwrap();
        }
        registry
            .write::<_, io::Error>(|tx, _| tx.execute(hold, &[]))
            .unwrap();
        assert_eq!(registry.mail_take("m1").unwrap(), None);
        assert_eq!(registry.mail_take_next("a", &["note"]).unwrap(), None);
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn on_sqlite_a_take_whose_delete_finds_no_row_hands_out_nothing() {
        let store = crate::directorates::registry::suite::SqliteStore::new();
        let registry = SqlRegistry::open(&store.location()).unwrap();
        a_take_whose_delete_finds_no_row_hands_out_nothing(
            &registry,
            "CREATE TRIGGER ai6_test_keep BEFORE DELETE ON ai6_gateway_mail \
             BEGIN SELECT RAISE(IGNORE); END",
        );
    }

    #[cfg(feature = "postgres")]
    #[test]
    fn on_postgres_a_take_whose_delete_finds_no_row_hands_out_nothing() {
        use crate::directorates::registry::suite::PostgresStore;
        let Some(store) = PostgresStore::new() else {
            return;
        };
        let registry = SqlRegistry::open(&store.location()).unwrap();
        a_take_whose_delete_finds_no_row_hands_out_nothing(
            &registry,
            "CREATE RULE ai6_test_keep AS ON DELETE TO ai6_gateway_mail DO INSTEAD NOTHING",
        );
    }
}
