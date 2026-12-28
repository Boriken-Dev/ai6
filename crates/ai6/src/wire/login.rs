//! Signing in to Universal Exports and a person's second factor.

use serde::{Deserialize, Serialize};

/// A step of a sign-in: the name and password, or a later step of one under way.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginRequest {
    /// The account name; a later step of a sign-in under way leaves it out.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The password, or the code of a later step.
    #[serde(default)]
    pub secret: String,
    /// The pending sign-in a next step belongs to, as `202` gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<String>,
    /// The method a next step is presented as: `totp`, `recovery_code`, `proxy`, `password` or
    /// `passkey`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// The challenge a passkey answer is for, as `POST /v1/auth/passkey/challenge` gave it; the
    /// answer itself goes in `secret`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenge: Option<String>,
    /// How long the token is to last, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_seconds: Option<u64>,
    /// `false` asks a browser's sign-in not to get a session cookie.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_cookie: Option<bool>,
}

/// The body of `POST /v1/auth/negotiate`, `{}` at least; the ticket travels in the `Authorization`
/// header.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NegotiateRequest {
    /// The pending sign-in this is the next step of, as `202` gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<String>,
    /// How long the token is to last, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_seconds: Option<u64>,
    /// `false` asks a browser's sign-in not to get a session cookie.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_cookie: Option<bool>,
}

/// What a `201` sign-in answers: the token and its times.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IssuedAccessToken {
    /// The token's record.
    pub token_id: String,
    /// The bearer credential.
    pub token: String,
    /// When it expires, as Unix seconds.
    pub expires_at: f64,
    /// Seconds it has left, so a client schedules by this rather than by its own clock.
    pub expires_in: f64,
    /// When renewing stops.
    pub ends_at: Option<f64>,
    /// When the sign-in goes idle without another renewal; `None` with no idle limit.
    pub idle_ends_at: Option<f64>,
}

/// What a `202` sign-in answers: the sign-in waits for another step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignInStep {
    /// The pending sign-in, to give with the next step.
    pub pending: String,
    /// The methods the next step may be presented as.
    #[serde(default)]
    pub methods: Vec<String>,
    /// Seconds the pending sign-in lasts.
    #[serde(default)]
    pub expires_in: f64,
}

/// What `GET /v1/user/factors` says of the signed-in person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactorState {
    /// Whether a one-time code provider is configured.
    pub configured: bool,
    /// Whether the person has a confirmed one-time code factor.
    pub enrolled: bool,
    /// Whether an enrolment waits for its first code.
    pub enrolling: bool,
    /// Whether the sign-in policy lets this sign-in set up a factor.
    pub may_enrol: bool,
}

/// What beginning an enrolment answers; shown once and kept nowhere as itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactorBegun {
    /// The `otpauth://` link, to show as a QR code.
    pub uri: String,
    /// The recovery codes.
    pub recovery_codes: Vec<String>,
}

/// A one-time code, for the app being confirmed or the sign-in under way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FactorCode {
    /// The code.
    pub code: String,
    /// The pending sign-in it belongs to, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<String>,
}

/// What confirming a one-time code answers: the factor is now enrolled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FactorConfirmed {
    /// Always `true`: a refused code answers an error instead.
    pub enrolled: bool,
}

/// What `POST /v1/auth/passkey/challenge` may carry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasskeyChallengeRequest {
    /// The pending sign-in the passkey is the next step of; none asks for a first factor, which
    /// any passkey of the gateway answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<String>,
}

/// What a passkey challenge answers: the key to return with the answer, and the options for
/// `navigator.credentials.get`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PasskeyChallenge {
    /// The key to give back as `challenge` with the signed answer.
    pub challenge: String,
    /// The WebAuthn options as JSON text, for `navigator.credentials.get` and passed on unread.
    pub options: String,
    /// Seconds the challenge lasts.
    pub expires_in: f64,
}

/// What beginning a registration answers: the options for `navigator.credentials.create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyBegun {
    /// The WebAuthn options as JSON text, passed on unread.
    pub options: String,
}

/// What `POST /v1/user/passkeys/finish` carries: the browser's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasskeyFinish {
    /// What `navigator.credentials.create` answered, as JSON text.
    pub answer: String,
    /// What the person calls this passkey.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// What `PATCH /v1/user/passkeys/{id}` carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasskeyLabel {
    /// What the person calls this passkey.
    pub label: String,
}

/// One passkey of the signed-in person, without anything that proves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyView {
    /// The passkey's ID.
    pub id: String,
    /// What the person calls it.
    pub label: Option<String>,
    /// When it was registered, Unix seconds.
    pub made_unix: Option<i64>,
    /// When it last signed in, Unix seconds.
    pub used_unix: Option<i64>,
    /// Whether it signs nobody in now.
    pub disabled: bool,
    /// Whether the platform syncs it between devices, when known.
    pub synced: Option<bool>,
    /// Whether this sign-in was opened with it, or with a passkey nothing names, which may be this
    /// one: removing it ends this sign-in too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub opened_this_sign_in: bool,
}

/// What `GET /v1/user/passkeys` says of the signed-in person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyList {
    /// Whether the gateway offers passkeys.
    pub configured: bool,
    /// The person's passkeys.
    pub passkeys: Vec<PasskeyView>,
    /// Whether the sign-in policy lets this sign-in register one.
    pub may_register: bool,
    /// What removing a passkey ended; present only in the answer to a removal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<PasskeyEnded>,
}

/// The sign-ins a removed passkey ended, on every gateway, as `DELETE /v1/user/passkeys/{id}`
/// says. API keys and sign-ins that used no passkey stay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyEnded {
    /// Sign-ins that the passkey opened.
    pub opened: usize,
    /// Sign-ins that used a passkey of which nothing says which (made before it was kept), ended
    /// because they may be this one.
    pub unknown: usize,
    /// Whether the sign-in that asked was among them: it is over now.
    pub this_sign_in: bool,
}
