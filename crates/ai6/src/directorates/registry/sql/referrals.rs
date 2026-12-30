//! What charges said of the questions they referred, in a table of records: one row for each green
//! ink request, a column for each field. A new family with no earlier table, so nothing moves: an
//! older database gets the empty table when this build opens it.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::Table;
use guatiao::Timestamp;

use super::SqlRegistry;
use super::audit;
use super::rows::{exact, seconds};
use crate::directorates::registry::referrals::{
    Opening, Referral, ReferralStore, Rejection, parked,
};
use crate::directorates::registry::store::{AuditRecord, invalid_data, validate_registry_key};

/// A [`Referral`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct ReferralRow {
    request: String,
    operation: String,
    report: String,
    referred_by: String,
    recommended: Option<String>,
    reason: Option<String>,
    on_expiry: String,
    parks_because: Option<String>,
    parked_at: Option<Timestamp>,
    parked_because: Option<String>,
    /// The request a person rejected before, and who, when and why; all empty with none.
    rejected_request: Option<String>,
    rejected_by: Option<String>,
    rejected_at: Option<Timestamp>,
    rejected_note: Option<String>,
}

/// An [`Opening`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct OpeningRow {
    report: String,
    opened_by: String,
    opened_at: Timestamp,
}

pub(super) static OPENING_TABLE: LazyLock<Table<OpeningRow>> =
    LazyLock::new(|| Table::new::<OpeningRow>("ai6_rec_report_openings").key(&["report"]));

pub(super) const TABLE_NAME: &str = "ai6_rec_referrals";

pub(super) static TABLE: LazyLock<Table<ReferralRow>> =
    LazyLock::new(|| Table::new::<ReferralRow>(TABLE_NAME).key(&["request"]));

impl ReferralRow {
    fn of(referral: Referral) -> io::Result<Self> {
        let rejected = referral.rejected;
        Ok(Self {
            rejected_request: rejected.as_ref().map(|each| each.request.clone()),
            rejected_by: rejected.as_ref().map(|each| each.by.clone()),
            rejected_at: rejected.as_ref().map(|each| exact(each.at)).transpose()?,
            rejected_note: rejected.and_then(|each| each.note),
            request: referral.request,
            operation: referral.operation,
            report: referral.report,
            referred_by: referral.by,
            recommended: referral.recommended.map(|each| each.as_str().to_owned()),
            reason: referral.reason,
            on_expiry: ai6_diptel::word_of(&referral.on_expiry),
            parks_because: referral.parks_because,
            parked_at: referral.parked_at.map(exact).transpose()?,
            parked_because: referral.parked_because,
        })
    }

    fn referral(self) -> io::Result<Referral> {
        let rejected = match (self.rejected_request, self.rejected_by, self.rejected_at) {
            (Some(request), Some(by), Some(at)) => Some(Rejection {
                request,
                by,
                at: seconds(at),
                note: self.rejected_note,
            }),
            _ => None,
        };
        Ok(Referral {
            rejected,
            on_expiry: ai6_diptel::from_word(&self.on_expiry)
                .ok_or_else(|| invalid_data(format!("{:?} is no expiry", self.on_expiry)))?,
            recommended: self
                .recommended
                .map(|word| word.parse().map_err(invalid_data))
                .transpose()?,
            request: self.request,
            operation: self.operation,
            report: self.report,
            by: self.referred_by,
            reason: self.reason,
            parks_because: self.parks_because,
            parked_at: self.parked_at.map(seconds),
            parked_because: self.parked_because,
        })
    }
}

impl ReferralStore for SqlRegistry {
    fn keep_referral(&self, referral: &Referral) -> io::Result<()> {
        referral.validate(&self.current_limits().approvals)?;
        let row = ReferralRow::of(referral.clone())?;
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE])?;
            tx.records()?.put(&TABLE, &row)?;
            Ok(())
        })
    }

    fn referral(&self, operation: &str, request: &str) -> io::Result<Option<Referral>> {
        validate_registry_key(request)?;
        if !self.db.has(TABLE_NAME) {
            return Ok(None);
        }
        self.read(|tx| -> io::Result<_> {
            tx.records()?
                .get(&TABLE, &[request.into()])?
                .filter(|found| found.row.operation == operation)
                .map(|found| found.row.referral())
                .transpose()
        })
    }

    fn park_referral(
        &self,
        operation: &str,
        request: &str,
        expired_at: f64,
        at: f64,
        why: &str,
        said: Option<&AuditRecord>,
    ) -> io::Result<bool> {
        validate_registry_key(request)?;
        let said = said.map(|said| self.audit_row(said)).transpose()?;
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE, &*audit::TABLE])?;
            let kept = tx
                .records()?
                .get(&TABLE, &[request.into()])?
                .filter(|found| found.row.operation == operation)
                .map(|found| found.row.referral())
                .transpose()?;
            let Some(parked) = kept.and_then(|kept| parked(kept, expired_at, at, why)) else {
                return Ok(false);
            };
            if let Some(said) = &said {
                audit::say(tx, said)?;
            }
            tx.records()?.put(&TABLE, &ReferralRow::of(parked)?)?;
            Ok(true)
        })
    }

    fn keep_opening(&self, opening: &Opening) -> io::Result<()> {
        opening.validate()?;
        let row = OpeningRow {
            report: opening.report.clone(),
            opened_by: opening.by.clone(),
            opened_at: exact(opening.at)?,
        };
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*OPENING_TABLE])?;
            tx.records()?.put(&OPENING_TABLE, &row)?;
            Ok(())
        })
    }

    fn opening(&self, report: &str) -> io::Result<Option<Opening>> {
        validate_registry_key(report)?;
        if !self.db.has(TABLE_NAME) {
            return Ok(None);
        }
        self.read(|tx| -> io::Result<_> {
            let found = tx.records()?.get(&OPENING_TABLE, &[report.into()])?;
            Ok(found.map(|found| Opening {
                report: found.row.report,
                by: found.row.opened_by,
                at: seconds(found.row.opened_at),
            }))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::moves_tests::{columns, has_table, make_earlier, make_version_3, raw};
    use super::super::tests::on_each_database;
    use super::super::{SqlOptions, SqlRegistry};
    use super::TABLE_NAME as TABLE;
    use crate::directorates::registry::approvals::OnExpiry;
    use crate::directorates::registry::referrals::{
        Recommended, Referral, ReferralStore, Referring,
    };

    fn referral() -> Referral {
        let approve = Some(Recommended::Approve);
        let referring = Referring::new(approve, Some("why"), None, OnExpiry::Park).unwrap();
        Referral::new("q-1", "G", "r-1", "charge:operation:G", &referring)
    }

    #[test]
    fn a_referral_has_a_column_for_each_field_and_no_text_of_a_record() {
        on_each_database(|location| {
            let registry = SqlRegistry::open(location).unwrap();
            registry.keep_referral(&referral()).unwrap();
            let held = columns(&raw(location), TABLE);
            for column in [
                "on_expiry",
                "operation",
                "parked_at",
                "parked_because",
                "parks_because",
                "reason",
                "recommended",
                "referred_by",
                "rejected_at",
                "rejected_by",
                "rejected_note",
                "rejected_request",
                "report",
                "request",
            ] {
                assert!(held.iter().any(|name| name == column), "{column}: {held:?}");
            }
            assert!(
                !held.iter().any(|name| name == "record" || name == "data"),
                "{held:?}"
            );
        });
    }

    #[test]
    fn an_older_database_gets_the_empty_table_and_a_reader_does_without() {
        for older in [make_earlier, make_version_3] {
            on_each_database(|location| {
                older(location);
                assert!(!has_table(&raw(location), TABLE));
                let registry = SqlRegistry::open(location).unwrap();
                assert_eq!(registry.referral("G", "q-1").unwrap(), None);
                registry.keep_referral(&referral()).unwrap();
                assert!(registry.referral("G", "q-1").unwrap().is_some());
            });
        }
        on_each_database(|location| {
            SqlRegistry::open(location).unwrap();
            raw(location)
                .write(|tx| {
                    tx.batch(&format!("DROP TABLE {TABLE}"))?;
                    tx.batch("DROP TABLE ai6_rec_report_openings")?;
                    tx.batch("DELETE FROM coqui_db_schema WHERE name = 'ai6_records_referrals'")?;
                    tx.batch("DELETE FROM coqui_db_revisions WHERE owner = 'ai6_records_referrals'")
                })
                .unwrap();
            let reading = SqlOptions::default().into_builder().migrate(false).build();
            let registry = reading.open_sql_registry(location).unwrap();
            assert_eq!(registry.referral("G", "q-1").unwrap(), None);
            assert!(!has_table(&raw(location), TABLE), "a reader makes nothing");
        });
    }
}
