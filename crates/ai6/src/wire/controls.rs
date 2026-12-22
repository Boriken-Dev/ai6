//! Operator control requests and their status as served by Universal Exports.

use serde::{Deserialize, Serialize};

/// One operator control and what became of it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ControlStatus {
    /// Identity of this control, also the key of its status route.
    pub control_id: String,
    /// The Operation the requester was authorized for.
    pub operation_id: String,
    /// The Mission the control acts on.
    pub mission_id: String,
    /// The Run expected to be the Mission's current one, when known.
    pub run_id: Option<String>,
    /// `cancel`, `retry`, `resume`, `interrupt` or `retake`.
    pub action: String,
    /// The Agent a retry is given to, when one was named.
    pub agent: Option<String>,
    /// The Station asked to act.
    pub station_id: String,
    /// `queued`, `delivered` (the Station took it), `applied`, `rejected`, `expired_undelivered`
    /// (no Station took it in time) or `expired_unanswered` (a Station took it and never
    /// answered).
    pub status: String,
    /// The Mission's state the Station reported afterwards.
    pub state: Option<String>,
    /// Why the Station rejected the control, in AI6's own words.
    pub reason: Option<String>,
    /// The person who asked.
    #[serde(default)]
    pub requested_by: String,
    /// When the control was asked for, as Unix seconds.
    #[serde(default)]
    pub requested_at: f64,
    /// When the control was applied, rejected or expired, as Unix seconds.
    pub finished_at: Option<f64>,
    /// When the Station took the control, as Unix seconds; `None` while it is queued, and after
    /// a restart handed it back to the queue.
    #[serde(default)]
    pub delivered_at: Option<f64>,
    /// When the Station reported the control applied, as Unix seconds; `None` for one that
    /// was rejected, expired or is still open.
    #[serde(default)]
    pub applied_at: Option<f64>,
    /// When it expires if no Station has acted by then: `requested_at` plus `[controls] ttl`.
    #[serde(default)]
    pub expires_at: f64,
    /// When the Station asked to act last checked in, as Unix seconds; `None` for a settled
    /// control or a Station the Registry has no check-in for.
    pub station_seen: Option<f64>,
    /// How many controls queued before this one wait for the same Station; 0 once delivered.
    #[serde(default)]
    pub queued_ahead: usize,
    /// The stored records a cancel was routed past because they could not be read, each named
    /// by its family and key and where it fails; never the values. They stay stored unchanged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passed_over: Vec<PassedOver>,
}

/// A stored record a request went on without because it could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassedOver {
    /// What kind of record: `Run record`, `lease`, `Station record` or `Headquarters record`.
    pub family: String,
    /// The record's key, when the read names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Where decoding failed (a line and column, the field a shape fault names, or the kind of
    /// failure), never a value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
}

impl PassedOver {
    /// What a read that failed says of the record it failed on: `family`, the key the read names
    /// (when it does) and where decoding stopped; never a value.
    pub fn of(family: &str, error: &std::io::Error) -> Self {
        if let Some(named) = error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<Self>())
        {
            return named.clone();
        }
        let position = error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<serde_json::Error>())
            .map(|error| format!("line {} column {}", error.line(), error.column()));
        Self {
            family: family.to_owned(),
            key: None,
            position,
        }
    }

    /// The same, with `key` when the read named none.
    #[must_use]
    pub fn keyed(mut self, key: &str) -> Self {
        self.key.get_or_insert_with(|| key.to_owned());
        self
    }
}

impl std::fmt::Display for PassedOver {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.family)?;
        if let Some(key) = &self.key {
            write!(formatter, " {key:?}")?;
        }
        if let Some(position) = &self.position {
            write!(formatter, " ({position})")?;
        }
        Ok(())
    }
}

impl std::error::Error for PassedOver {}

impl ControlStatus {
    /// Whether the Station still has to act.
    pub fn is_open(&self) -> bool {
        matches!(self.status.as_str(), "queued" | "delivered")
    }

    /// Whether the control expired, taken by a Station or not.
    pub fn is_expired(&self) -> bool {
        matches!(
            self.status.as_str(),
            EXPIRED_UNDELIVERED | EXPIRED_UNANSWERED
        )
    }
}

/// The status of a control no Station took before `[controls] ttl` ran out.
pub const EXPIRED_UNDELIVERED: &str = "expired_undelivered";

/// The status of a control a Station took and never answered before `[controls] ttl` ran out.
pub const EXPIRED_UNANSWERED: &str = "expired_unanswered";

/// The body of `POST /v1/user/operations/{operation_id}/missions/{mission_id}/actions`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlRequest {
    /// The operator action the Station is asked to take.
    pub action: String,
    /// The Agent offered a retry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The person's message on resume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The Run an interrupt expects to act on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// The Station to ask, whether or not it holds the Mission's claim: for the entries of its
    /// own queue (`drop`, `reload`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station: Option<String>,
    /// A key with which to retry the same request.
    pub idempotency_key: String,
}

/// The query of `POST /v1/user/operations/{operation_id}/missions/{mission_id}/probe`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeRequest {
    /// The Run to probe (its UID or handle); refused, naming the Run that holds verification,
    /// when that is another. Without it the Mission's latest Run, or the one that holds
    /// verification when the latest was lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
}

/// What `POST /v1/user/operations/{operation_id}/missions/{mission_id}/probe` answers: the
/// request for probes as recorded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeRequested {
    /// The Operation.
    pub operation_id: String,
    /// The Mission's UID.
    pub mission_id: String,
    /// The run whose deliverables will be probed.
    pub number: u32,
    /// AI6's Run ID of that run.
    pub run_id: String,
    /// When it was asked for, as Unix seconds.
    pub requested_at: f64,
}

/// What a control is answered when the Run it was for is no longer its Mission's current one:
/// the Station and the gateway both say it, so a client can match on it.
pub const ENDED_RUN: &str = "the Run it was for has ended";
