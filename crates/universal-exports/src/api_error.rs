//! The error every endpoint answers with.

use super::*;

pub(super) struct ApiError {
    pub(super) status: StatusCode,
    pub(super) message: std::borrow::Cow<'static, str>,
    pub(super) retry_after_seconds: Option<u64>,
    /// The word of `coqui_access_signin::Refusal` a sign-in refusal carries beside its status
    /// and text.
    pub(super) reason: Option<Refusal>,
}

impl ApiError {
    /// A 400 that says what was wrong with the request.
    pub(super) fn invalid(message: String) -> Self {
        Self::refused(StatusCode::BAD_REQUEST, message)
    }

    /// A refusal with `status` that says why.
    pub(super) fn refused(status: StatusCode, message: String) -> Self {
        Self {
            status,
            message: std::borrow::Cow::Owned(message),
            retry_after_seconds: None,
            reason: None,
        }
    }

    pub(super) fn payload_too_large() -> Self {
        Self {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            message: std::borrow::Cow::Borrowed("request body is too large"),
            retry_after_seconds: None,
            reason: None,
        }
    }

    pub(super) fn not_found() -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: std::borrow::Cow::Borrowed("resource is not available"),
            retry_after_seconds: None,
            reason: None,
        }
    }

    pub(super) fn bad_request() -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: std::borrow::Cow::Borrowed("request is invalid"),
            retry_after_seconds: None,
            reason: None,
        }
    }

    pub(super) fn unauthorized() -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            message: std::borrow::Cow::Borrowed("authentication is required"),
            retry_after_seconds: None,
            reason: None,
        }
    }

    pub(super) fn forbidden() -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            message: std::borrow::Cow::Borrowed("request is not authorized"),
            retry_after_seconds: None,
            reason: None,
        }
    }

    pub(super) fn internal() -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: std::borrow::Cow::Borrowed("gateway operation failed"),
            retry_after_seconds: None,
            reason: None,
        }
    }

    pub(super) fn unavailable() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            message: std::borrow::Cow::Borrowed("user access providers are unavailable"),
            retry_after_seconds: None,
            reason: None,
        }
    }

    /// The gateway has no room to check a password just now: not a refusal of the person, so no
    /// try is counted. Answered as unavailable, with a short time to try again.
    pub(super) fn busy(wait: Duration) -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            message: std::borrow::Cow::Borrowed(
                "the gateway is busy checking passwords; try again",
            ),
            retry_after_seconds: Some(wait.as_secs().max(1)),
            reason: Some(Refusal::Unavailable),
        }
    }

    pub(super) fn too_many_attempts(wait: Duration) -> Self {
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            message: std::borrow::Cow::Borrowed("too many login attempts; try again later"),
            retry_after_seconds: Some(wait.as_secs().max(1)),
            reason: None,
        }
    }

    /// The waiting sign-in a request names is gone: it never was, its time or its tries are up,
    /// or its person has left. Answered as an unauthorized request, with the word that says so.
    pub(super) fn ended() -> Self {
        Self::unauthorized().reasoned(Refusal::Ended)
    }

    /// This refusal with `reason` as the word beside its status and text.
    pub(super) fn reasoned(mut self, reason: Refusal) -> Self {
        self.reason = Some(reason);
        self
    }

    /// This refusal of a sign-in with the word its status says, where none was given: `failed`
    /// for an unauthorized request, whatever was wrong with it, so that a wrong password, a wrong
    /// code, an unknown name and somebody else's credential read alike.
    pub(super) fn in_sign_in(mut self) -> Self {
        if self.reason.is_none() {
            self.reason = match self.status {
                StatusCode::UNAUTHORIZED => Some(Refusal::Failed),
                StatusCode::TOO_MANY_REQUESTS => Some(Refusal::TooManyAttempts),
                StatusCode::SERVICE_UNAVAILABLE => Some(Refusal::Unavailable),
                _ => None,
            };
        }
        self
    }
}

impl From<GatewayError> for ApiError {
    fn from(error: GatewayError) -> Self {
        let status = match error {
            GatewayError::Unauthorized | GatewayError::InvalidCredential => {
                StatusCode::UNAUTHORIZED
            }
            GatewayError::Forbidden => StatusCode::FORBIDDEN,
            GatewayError::NotFound => StatusCode::NOT_FOUND,
            GatewayError::Conflict | GatewayError::Backpressure | GatewayError::NoStation => {
                StatusCode::CONFLICT
            }
            GatewayError::StationAway | GatewayError::RelayUnavailable => {
                StatusCode::SERVICE_UNAVAILABLE
            }
            GatewayError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            GatewayError::InvalidFrame | GatewayError::InvalidConfiguration => {
                StatusCode::BAD_REQUEST
            }
        };
        // What was refused, in the words the error has: a person reads it in the bell.
        let message = match error {
            GatewayError::NotFound => std::borrow::Cow::Borrowed(
                "not found: no Station lists the Operation, or the Mission, Run or Station is not registered",
            ),
            other => std::borrow::Cow::Owned(other.to_string()),
        };
        Self {
            status,
            message,
            retry_after_seconds: None,
            reason: None,
        }
    }
}

/// A refusal of a sign-in as its page reads it: the text, and the word of what happened.
#[derive(Serialize)]
struct RefusedSignIn<'a> {
    error: &'a str,
    reason: &'static str,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut response = match self.reason {
            Some(reason) => (
                self.status,
                Json(RefusedSignIn {
                    error: &self.message,
                    reason: reason.as_str(),
                }),
            )
                .into_response(),
            None => (self.status, self.message).into_response(),
        };
        if let Some(seconds) = self.retry_after_seconds {
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from(seconds));
        }
        response
    }
}
