//! Mission reviews in SQL: one row per Mission and gate, written only over the revision it read.

use std::io;

use super::{SqlRegistry, to_json};
use crate::bounds::Limit;
use crate::directorates::m::review::ReviewGate;
use crate::directorates::registry::newer::{self, Kind};
use crate::directorates::registry::reviews::{MissionReview, MissionReviewStore};
use crate::directorates::registry::store::invalid_data;

fn review_in(mission_id: &str, text: &str) -> io::Result<MissionReview> {
    newer::read(Kind::MissionReview, mission_id, text.as_bytes())
        .map_err(|error| invalid_data(format!("invalid Mission review: {error}")))
}

impl MissionReviewStore for SqlRegistry {
    fn mission_review(
        &self,
        mission_id: &str,
        gate: ReviewGate,
    ) -> io::Result<Option<MissionReview>> {
        self.read_lone(|tx| {
            tx.query_opt(
                "SELECT record FROM ai6_mission_reviews WHERE mission_id = $1 AND gate = $2",
                &[mission_id.into(), ai6_diptel::word_of(&gate).into()],
            )?
            .map(|row| review_in(mission_id, &row.text(0)?))
            .transpose()
        })
    }

    fn mission_reviews(&self, mission_id: &str) -> io::Result<Vec<MissionReview>> {
        self.read_lone(|tx| {
            tx.query(
                "SELECT record FROM ai6_mission_reviews WHERE mission_id = $1 ORDER BY gate",
                &[mission_id.into()],
            )?
            .into_iter()
            .map(|row| review_in(mission_id, &row.text(0)?))
            .collect()
        })
    }

    fn put_mission_review(&self, review: &MissionReview) -> io::Result<Option<MissionReview>> {
        self.write(|tx, revision| {
            let text = tx
                .query_opt(
                    "SELECT record FROM ai6_mission_reviews WHERE mission_id = $1 AND gate = $2",
                    &[
                        review.mission_id.as_str().into(),
                        ai6_diptel::word_of(&review.gate).into(),
                    ],
                )?
                .map(|row| row.text(0))
                .transpose()?;
            let stored = text
                .as_ref()
                .map(|text| review_in(&review.mission_id, text))
                .transpose()?;
            if stored.map_or(0, |stored| stored.revision) != review.revision {
                return Ok(None);
            }
            let mut written = review.clone();
            written.revision += 1;
            let text = newer::over_row(
                Kind::MissionReview,
                &written.mission_id,
                text,
                to_json(&written)?,
                Limit::UNBOUNDED,
            );
            tx.execute(
                "INSERT INTO ai6_mission_reviews (mission_id, gate, record, revision) \
                 VALUES ($1, $2, $3, $4) ON CONFLICT (mission_id, gate) DO UPDATE SET \
                 record = excluded.record, revision = excluded.revision",
                &[
                    written.mission_id.as_str().into(),
                    ai6_diptel::word_of(&written.gate).into(),
                    text.into(),
                    revision.into(),
                ],
            )?;
            Ok(Some(written))
        })
    }
}
