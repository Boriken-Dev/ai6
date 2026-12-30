//! Controls in SQL: one row per control, holding its record as JSON.

use std::io;

use super::SqlRegistry;
use crate::directorates::registry::controls::{
    ControlChange, ControlEdit, ControlRecord, ControlStore, is_open_status, oldest_first,
    parse_control,
};
use crate::directorates::registry::newer::{self, Kind};
use crate::directorates::registry::store::validate_registry_key;

impl SqlRegistry {
    fn controls_where(&self, filter: &str, params: &[&str]) -> io::Result<Vec<ControlRecord>> {
        let rows = self.read_lone(|tx| {
            let values: Vec<_> = params.iter().map(|param| (*param).into()).collect();
            tx.query(
                &format!("SELECT record, control_id FROM ai6_controls WHERE {filter}"),
                &values,
            )
        })?;
        let mut controls = Vec::with_capacity(rows.len());
        for row in rows {
            let read = parse_control(row.text(0)?.as_bytes());
            controls.extend(newer::listed_as(Kind::Control, &row.text(1)?, read));
        }
        oldest_first(&mut controls);
        Ok(controls)
    }
}

impl ControlStore for SqlRegistry {
    fn update_control(
        &self,
        id: &str,
        edit: &mut ControlEdit<'_>,
    ) -> io::Result<Option<(ControlRecord, u64)>> {
        validate_registry_key(id)?;
        let held_by = |rows: Vec<super::db::Row>| -> io::Result<Option<(ControlRecord, u64)>> {
            Ok(rows
                .first()
                .map(|row| {
                    Ok::<_, io::Error>((
                        parse_control(row.text(0)?.as_bytes()).ok(),
                        u64::try_from(row.int(1)?).unwrap_or(0),
                    ))
                })
                .transpose()?
                .and_then(|(record, revision)| record.map(|record| (record, revision))))
        };
        // A change that leaves the record as it is writes nothing and moves no clock: it is decided
        // on a read, and only a change to make is made under a write that reads again.
        let looked = held_by(self.read_one(
            "SELECT record, revision FROM ai6_controls WHERE control_id = $1",
            &[id.into()],
        )?)?;
        if matches!(
            edit(looked.as_ref().map(|(record, _)| record))?,
            ControlChange::Keep
        ) {
            return Ok(looked);
        }
        self.write(|tx, revision| {
            let held = held_by(
                tx.query_opt(
                    "SELECT record, revision FROM ai6_controls WHERE control_id = $1",
                    &[id.into()],
                )?
                .into_iter()
                .collect(),
            )?;
            match edit(held.as_ref().map(|(record, _)| record))? {
                ControlChange::Keep => Ok(held),
                ControlChange::Put(record) => {
                    if record.control_id != id {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "a control is written under its own id",
                        ));
                    }
                    record.validate()?;
                    let text = serde_json::to_string(&record).map_err(io::Error::other)?;
                    put(tx, &record, text, revision)?;
                    Ok(Some((*record, u64::try_from(revision).unwrap_or(0))))
                }
            }
        })
    }

    fn controls_since(&self, since: u64, limit: usize) -> io::Result<Vec<(ControlRecord, u64)>> {
        let from = i64::try_from(since)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a revision out of range"))?;
        let rows = self.read_one(
            "SELECT record, revision, control_id FROM ai6_controls WHERE revision > $1 \
             ORDER BY revision LIMIT $2",
            &[from.into(), limit.into()],
        )?;
        let mut moved = Vec::with_capacity(rows.len());
        for row in rows {
            let read = parse_control(row.text(0)?.as_bytes());
            if let Some(control) = newer::listed_as(Kind::Control, &row.text(2)?, read) {
                moved.push((control, u64::try_from(row.int(1)?).unwrap_or(0)));
            }
        }
        Ok(moved)
    }

    fn put_control(&self, control: &ControlRecord) -> io::Result<()> {
        control.validate()?;
        let text = serde_json::to_string(control).map_err(io::Error::other)?;
        self.write(|tx, revision| put(tx, control, text, revision))
    }

    fn open_controls(&self, station: &str) -> io::Result<Vec<ControlRecord>> {
        self.controls_where(
            "station = $1 AND status IN ('queued', 'delivered')",
            &[station],
        )
    }

    fn all_open_controls(&self) -> io::Result<Vec<ControlRecord>> {
        self.controls_where("status IN ('queued', 'delivered')", &[])
    }

    fn control(&self, id: &str) -> io::Result<Option<ControlRecord>> {
        validate_registry_key(id)?;
        let row = self.read_lone(|tx| {
            tx.query_opt(
                "SELECT record FROM ai6_controls WHERE control_id = $1",
                &[id.into()],
            )
        })?;
        row.map(|row| parse_control(row.text(0)?.as_bytes()))
            .transpose()
    }

    fn forget_controls(&self, finished_before: f64) -> io::Result<usize> {
        self.write(|tx, _| {
            let rows = tx.query("SELECT record FROM ai6_controls", &[])?;
            let mut forgotten = 0;
            for row in rows {
                let Ok(control) = parse_control(row.text(0)?.as_bytes()) else {
                    continue;
                };
                if !is_open_status(&control.status)
                    && control.finished_at.is_some_and(|at| at < finished_before)
                {
                    tx.execute(
                        "DELETE FROM ai6_controls WHERE control_id = $1",
                        &[control.control_id.as_str().into()],
                    )?;
                    forgotten += 1;
                }
            }
            Ok(forgotten)
        })
    }
}

/// Writes `control` as `text` at `revision`, replacing the row of the same id.
fn put(
    tx: &mut super::db::Tx<'_>,
    control: &ControlRecord,
    text: String,
    revision: i64,
) -> io::Result<()> {
    tx.execute(
        "INSERT INTO ai6_controls (control_id, station, status, record, revision) \
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT (control_id) \
         DO UPDATE SET station = excluded.station, status = excluded.status, \
         record = excluded.record, revision = excluded.revision",
        &[
            control.control_id.as_str().into(),
            control.station.as_str().into(),
            control.status.as_str().into(),
            text.into(),
            revision.into(),
        ],
    )?;
    Ok(())
}
