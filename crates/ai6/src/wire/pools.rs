//! What the pool board shows beside an account and what a person sends about its login.

use guatiao::{FromValue, Schema, ToValue};
use serde::{Deserialize, Serialize};

/// The body of an add-Station request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
pub struct AddStation {
    /// The Station to seal the login to.
    pub station: String,
}

/// One Run using an account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToValue, FromValue, Schema)]
pub struct BoardClaim {
    /// The Station running it.
    pub station_id: String,
    /// Its Mission.
    pub mission_id: String,
    /// Since when, as Unix seconds.
    pub since: f64,
}

/// A change to a login waiting for a Station that holds it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToValue, FromValue, Schema)]
pub struct BoardLoginRequest {
    /// `add_station`, `remove_station` or `sign_out_and_forget`.
    pub action: String,
    /// The Station it is about, for the first two.
    pub station: Option<String>,
    /// Who asked.
    pub by: String,
    /// When, as Unix seconds.
    pub at: f64,
}

/// The body of a rename-a-pool request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
pub struct RenamePool {
    /// The pool's new name.
    pub to: String,
}

/// The body of a rename-or-move-an-account request: each name left out stays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
pub struct RenameAccount {
    /// The pool to move it to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
    /// Its new name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}
