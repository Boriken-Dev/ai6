//! Sleeper authorizations in a table of records: one row per Operation and Sleeper, with what
//! Headquarters last reckoned of its windows and a request to run it that waits.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::Table;
use guatiao::Timestamp;

use super::db::{Row, Tx, Value};
use super::mission_book::{COUNTERS, IDS, deleted_entry, give_in};
use super::moves::{Family, GiveBack};
use super::rows::{unix, unread};
use super::{SqlRegistry, timeline, to_json};
use crate::TimelineDetailKey;
use crate::directorates::registry::mission_ids::{MissionEntry, MissionHandle};
use crate::directorates::registry::sleepers::{
    Fire, FireRequest, RenewedMission, Sleeper, SleeperAuthorization, SleeperEvent, SleeperMark,
    SleeperStore, fire_event_round, fire_manual_round, fire_round, renewed_event,
};
use crate::directorates::registry::store::{invalid_data, unix_time};
use crate::directorates::registry::timeline::TimelineEvent;

/// A [`SleeperAuthorization`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct SleeperRow {
    operation: String,
    name: String,
    fingerprint: String,
    authorized_by: String,
    at: Timestamp,
    mark: Option<MarkRow>,
    disabled: bool,
    fire_request: Option<FireRequestRow>,
}

/// A [`SleeperMark`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct MarkRow {
    since: Timestamp,
    window: Timestamp,
    settled: bool,
    why: Option<String>,
}

/// A [`FireRequest`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct FireRequestRow {
    label: String,
    by: String,
    at: Timestamp,
    supersede: bool,
}

pub(super) static TABLE: LazyLock<Table<SleeperRow>> = LazyLock::new(|| {
    Table::new::<SleeperRow>(FAMILY.records)
        .key(&["operation", "name"])
        .flatten("mark")
        .flatten("fire_request")
        .native_timestamp("at")
        .native_timestamp("mark_since")
        .native_timestamp("mark_window")
        .native_timestamp("fire_request_at")
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_sleeper_authorizations",
    kept: "ai6_kept_sleeper_authorizations",
    key: &["operation", "name"],
    columns: &["record"],
    records: "ai6_rec_sleeper_authorizations",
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
            kept: (
                "ai6_kept_sleeper_authorizations",
                &["operation", "name"],
                "record",
            ),
            same: |text, row| {
                old_approval(text)
                    .and_then(|approval| SleeperRow::of(&row.operation, &row.name, &approval))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| {
                let approval = SleeperAuthorization::from(row.clone());
                tx.execute(
                    "INSERT INTO ai6_kept_sleeper_authorizations \
                     (operation, name, record, revision) VALUES ($1, $2, $3, $4) \
                     ON CONFLICT (operation, name) DO UPDATE SET record = excluded.record, \
                     revision = excluded.revision",
                    &[
                        row.operation.as_str().into(),
                        row.name.as_str().into(),
                        to_json(&approval)?.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run(tx)
    },
};

fn old_approval(text: &str) -> io::Result<SleeperAuthorization> {
    serde_json::from_str(text).map_err(|error| unread("a Sleeper authorization", &error))
}

fn old_row(row: &Row) -> io::Result<SleeperRow> {
    SleeperRow::of(&row.text(0)?, &row.text(1)?, &old_approval(&row.text(2)?)?)
}

impl SleeperRow {
    fn of(operation: &str, name: &str, approval: &SleeperAuthorization) -> io::Result<Self> {
        let mark = approval.mark.as_ref().map(|mark| {
            Ok::<_, io::Error>(MarkRow {
                since: unix(mark.since)?,
                window: unix(mark.window)?,
                settled: mark.settled,
                why: mark.why.clone(),
            })
        });
        let request = approval.fire_request.as_ref().map(|request| {
            Ok::<_, io::Error>(FireRequestRow {
                label: request.label.clone(),
                by: request.by.clone(),
                at: unix(request.at)?,
                supersede: request.supersede,
            })
        });
        Ok(Self {
            operation: operation.to_owned(),
            name: name.to_owned(),
            fingerprint: approval.fingerprint.clone(),
            authorized_by: approval.authorized_by.clone(),
            at: unix(approval.at)?,
            mark: mark.transpose()?,
            disabled: approval.disabled,
            fire_request: request.transpose()?,
        })
    }
}

impl From<SleeperRow> for SleeperAuthorization {
    fn from(row: SleeperRow) -> Self {
        Self {
            fingerprint: row.fingerprint,
            authorized_by: row.authorized_by,
            at: row.at.seconds(),
            mark: row.mark.map(|mark| SleeperMark {
                since: mark.since.seconds(),
                window: mark.window.seconds(),
                settled: mark.settled,
                why: mark.why,
            }),
            disabled: row.disabled,
            fire_request: row.fire_request.map(|request| FireRequest {
                label: request.label,
                by: request.by,
                at: request.at.seconds(),
                supersede: request.supersede,
            }),
        }
    }
}

fn key(operation: &str, name: &str) -> [Value; 2] {
    [operation.into(), name.into()]
}

fn approval_in(
    tx: &mut Tx<'_>,
    operation: &str,
    name: &str,
) -> io::Result<Option<SleeperAuthorization>> {
    let found = tx.records()?.get(&TABLE, &key(operation, name))?;
    Ok(found.map(|stored| stored.row.into()))
}

impl SqlRegistry {
    /// Changes the approval of `name`, with `event` beside it; `false` when it has none.
    fn change_sleeper(
        &self,
        operation: &str,
        name: &str,
        event: Option<&TimelineEvent>,
        change: impl FnOnce(&mut SleeperAuthorization),
    ) -> io::Result<bool> {
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE, &*timeline::TABLE])?;
            let Some(mut approval) = approval_in(tx, operation, name)? else {
                return Ok(false);
            };
            change(&mut approval);
            let row = SleeperRow::of(operation, name, &approval)?;
            tx.records()?.put(&TABLE, &row)?;
            if let Some(event) = event {
                self.note_event(tx, event)?;
            }
            Ok(true)
        })
    }
}

impl SleeperStore for SqlRegistry {
    fn authorize_sleeper(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        authorized_by: &str,
        at: i64,
    ) -> io::Result<()> {
        sleeper.validate().map_err(invalid_data)?;
        sleeper
            .check_size(&self.current_limits().sleepers)
            .map_err(invalid_data)?;
        let event = TimelineEvent::new("sleeper", "authorized", operation, at as f64)
            .actor(authorized_by)
            .detail(TimelineDetailKey::Sleeper, name);
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE, &*timeline::TABLE])?;
            let replaced = approval_in(tx, operation, name)?;
            let approval = SleeperAuthorization {
                fingerprint: sleeper.fingerprint(),
                authorized_by: authorized_by.to_owned(),
                at,
                disabled: replaced.as_ref().is_some_and(|approval| approval.disabled),
                mark: replaced.and_then(|approval| approval.mark),
                fire_request: None,
            };
            let row = SleeperRow::of(operation, name, &approval)?;
            tx.records()?.put(&TABLE, &row)?;
            self.note_event(tx, &event)
        })
    }

    fn sleeper_authorization(
        &self,
        operation: &str,
        name: &str,
    ) -> io::Result<Option<SleeperAuthorization>> {
        self.read_lone(|tx| approval_in(tx, operation, name))
    }

    fn revoke_sleeper(&self, operation: &str, name: &str) -> io::Result<bool> {
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*TABLE, &*timeline::TABLE])?;
            let removed = records.delete(&TABLE, &key(operation, name))?;
            if removed && let Ok(at) = unix_time() {
                let event = TimelineEvent::new("sleeper", "revoked", operation, at)
                    .detail(TimelineDetailKey::Sleeper, name);
                self.note_event(tx, &event)?;
            }
            Ok(removed)
        })
    }

    fn set_sleeper_disabled(
        &self,
        operation: &str,
        name: &str,
        disabled: bool,
        by: &str,
        at: i64,
    ) -> io::Result<bool> {
        let kind = if disabled { "disabled" } else { "enabled" };
        let event = TimelineEvent::new("sleeper", kind, operation, at as f64)
            .actor(by)
            .detail(TimelineDetailKey::Sleeper, name);
        self.change_sleeper(operation, name, Some(&event), |approval| {
            approval.disabled = disabled;
        })
    }

    fn mark_sleeper(&self, operation: &str, name: &str, mark: &SleeperMark) -> io::Result<bool> {
        self.change_sleeper(operation, name, None, |approval| {
            approval.mark = Some(mark.clone());
        })
    }

    fn fire_sleeper(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        window: i64,
        received_by: &str,
    ) -> io::Result<Fire> {
        fire_round(self, (operation, name, sleeper), window, received_by)
    }

    fn fire_sleeper_event(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        event: &SleeperEvent,
        received_by: &str,
    ) -> io::Result<Fire> {
        fire_event_round(self, (operation, name, sleeper), event, received_by)
    }

    fn fire_sleeper_manual(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        window: (&str, &str),
        received_by: &str,
    ) -> io::Result<Fire> {
        fire_manual_round(self, (operation, name, sleeper), window, received_by)
    }

    fn set_sleeper_fire_request(
        &self,
        operation: &str,
        name: &str,
        request: Option<&FireRequest>,
    ) -> io::Result<bool> {
        self.change_sleeper(operation, name, None, |approval| {
            approval.fire_request = request.cloned();
        })
    }

    fn deleted_standing_mission(
        &self,
        operation: &str,
        name: &str,
    ) -> io::Result<Option<MissionHandle>> {
        let entry = MissionEntry::standing(operation, name);
        self.read(|tx| deleted_entry(tx, &entry))
    }

    fn renew_standing_mission(
        &self,
        operation: &str,
        name: &str,
        by: &str,
        at: i64,
    ) -> io::Result<Option<RenewedMission>> {
        let entry = MissionEntry::standing(operation, name);
        self.write(|tx, _| {
            tx.records()?
                .hold(&[&*IDS, &*COUNTERS, &*timeline::TABLE])?;
            let Some(deleted) = deleted_entry(tx, &entry)? else {
                return Ok(None);
            };
            let renewed = RenewedMission {
                deleted,
                successor: give_in(tx, &entry, &self.current_limits().briefs)?,
            };
            self.note_event(tx, &renewed_event((operation, name), &renewed, by, at))?;
            Ok(Some(renewed))
        })
    }
}
