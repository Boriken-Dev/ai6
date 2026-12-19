//! Which of the app server's errors end a Run as a limit of its account.
//!
//! `coqui_acp_codex::limit_of_message` reads every `codexErrorInfo` variant that states an
//! allowance used up, and also the transient ones (overloaded, capacity unavailable) and
//! `unauthorized`. What each of those is to the Station is decided here: a setting
//! ([`LimitKind`], `limit_kinds`) names the allowance kinds that limit the account, a refused
//! login is the account's need of a sign-in, and a server that cannot take the request fails the turn.

use ai6::guatiao::{FromValue, Schema, ToValue};
use ai6::{LimitHit, LimitKind as Reported};
use serde::Deserialize;
use serde::de::IgnoredAny;
use std::collections::BTreeMap;
// typed-boundary: free-form the app server's message, as coqui_acp_codex reads it
use serde_json::Value;

/// A kind of allowance whose exhaustion limits the account.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::ai6::guatiao, rename_all = "snake_case")]
pub enum LimitKind {
    /// A plan's window or quota used up (`usageLimitExceeded`).
    #[schema(label = "Usage quota: a five-hour, weekly or monthly allowance used up")]
    UsageQuota,
    /// Too many requests in a short time (`rateLimitExceeded`, or any HTTP 429).
    #[schema(label = "Rate limit: too many requests in a short time")]
    RateLimit,
    /// A prepaid balance or spend limit used up (the spend limits, the session budget).
    #[schema(label = "Credit: a balance or spend limit used up")]
    Credit,
    /// The conversation does not fit the model's context window.
    #[schema(label = "Context window: the conversation does not fit")]
    ContextWindow,
}

impl LimitKind {
    /// The kinds the handler reads as limits unless `limit_kinds` says otherwise.
    pub const DEFAULT: [Self; 4] = [
        Self::UsageQuota,
        Self::RateLimit,
        Self::Credit,
        Self::ContextWindow,
    ];

    /// The name the setting spells it with.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::UsageQuota => "usage_quota",
            Self::RateLimit => "rate_limit",
            Self::Credit => "credit",
            Self::ContextWindow => "context_window",
        }
    }

    fn of(reported: &Reported) -> Option<Self> {
        match reported {
            Reported::UsageQuota => Some(Self::UsageQuota),
            Reported::RateLimit => Some(Self::RateLimit),
            Reported::Credit => Some(Self::Credit),
            Reported::ContextWindow => Some(Self::ContextWindow),
            _ => None,
        }
    }
}

/// The default of `limit_kinds`.
#[must_use]
pub fn default_kinds() -> Vec<LimitKind> {
    LimitKind::DEFAULT.to_vec()
}

/// What an app-server notification says of the Run's account.
#[derive(Debug, Default)]
pub struct Reading {
    /// The limit the account is at, or its need of a sign-in
    /// ([`ai6::needs_sign_in`]).
    pub limit: Option<LimitHit>,
    /// The words that end the turn as failed, when the server could not take the request.
    pub failure: Option<String>,
}

/// What an app-server notification says of an error, in Codex's own shape: an `error`,
/// `turn/failed` or failed `turn/completed` notification, or an error with a `codexErrorInfo`.
#[derive(Deserialize)]
struct Notice {
    method: Option<String>,
    params: Option<NoticeParams>,
    #[serde(rename = "codexErrorInfo")]
    info: Option<ErrorInfo>,
}

#[derive(Deserialize)]
struct NoticeParams {
    error: Option<CodexError>,
    turn: Option<Turn>,
}

#[derive(Deserialize)]
struct Turn {
    status: Option<String>,
    error: Option<CodexError>,
}

#[derive(Deserialize)]
struct CodexError {
    #[serde(rename = "codexErrorInfo")]
    info: Option<ErrorInfo>,
}

/// `codexErrorInfo`: a unit variant's name, or an object keyed by its variant.
#[derive(Deserialize)]
#[serde(untagged)]
enum ErrorInfo {
    Name(String),
    Variant(BTreeMap<String, IgnoredAny>),
}

/// Whether Codex says it retries the request itself (`params.willRetry`).
#[derive(Deserialize)]
struct Retry {
    params: Option<RetryParams>,
}

#[derive(Deserialize)]
struct RetryParams {
    #[serde(rename = "willRetry")]
    will_retry: Option<bool>,
}

impl Notice {
    /// The `codexErrorInfo` of the notification's error, or of the message itself.
    fn info(self) -> Option<ErrorInfo> {
        let error = self
            .params
            .and_then(|params| match self.method.as_deref()? {
                "error" => params.error,
                "turn/failed" => params.error.or(params.turn.and_then(|turn| turn.error)),
                "turn/completed" => params
                    .turn
                    .filter(|turn| turn.status.as_deref() == Some("failed"))
                    .and_then(|turn| turn.error),
                _ => None,
            });
        match error {
            Some(error) => error.info,
            None => self.info,
        }
    }
}

impl ErrorInfo {
    /// The variant, its case and underscores removed.
    fn variant(self) -> Option<String> {
        let name = match self {
            Self::Name(name) => name,
            Self::Variant(variants) => variants.into_keys().next()?,
        };
        Some(name.to_lowercase().replace('_', ""))
    }
}

/// Reads `message`, with `exhausted` the window the account last reported used up, against
/// `kinds`: an allowance of a listed kind is the account's limit, a refused login is its need of a
/// sign-in, an overloaded or capacity-short server fails the turn with its words once Codex no
/// longer retries it, and any other error is none of these (the turn goes on as the harness
/// reports it).
#[must_use]
// typed-boundary: free-form the app server's message, as coqui_acp_codex reads it
pub fn read(message: &Value, exhausted: Option<&LimitHit>, kinds: &[LimitKind]) -> Reading {
    let Some(hit) = coqui_acp_codex::limit_of_message(message, exhausted) else {
        return Reading::default();
    };
    let reported = hit.kind.as_ref();
    if let Some(kind) = reported.and_then(LimitKind::of) {
        return Reading {
            limit: kinds.contains(&kind).then_some(hit),
            failure: None,
        };
    }
    if !matches!(reported, Some(Reported::Unclassified)) {
        return Reading {
            limit: Some(hit),
            failure: None,
        };
    }
    let named = Notice::deserialize(message)
        .ok()
        .and_then(Notice::info)
        .and_then(ErrorInfo::variant);
    if named.as_deref() == Some("unauthorized") {
        return Reading {
            limit: Some(ai6::sign_in_needed_hit(hit.observed_at, hit.text)),
            failure: None,
        };
    }
    // An `error` Codex says it will retry is left to Codex: only the overload it gives up on
    // (`willRetry` false, or the failed turn) ends the turn.
    let retried = Retry::deserialize(message)
        .ok()
        .and_then(|retry| retry.params?.will_retry);
    if retried == Some(true) {
        return Reading::default();
    }
    Reading {
        limit: None,
        failure: Some(
            hit.text
                .unwrap_or_else(|| "the Codex server could not take the request".to_owned()),
        ),
    }
}
