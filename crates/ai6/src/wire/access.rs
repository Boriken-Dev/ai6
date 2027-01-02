//! Operator access policy requests and replies.

use guatiao::{FromValue, Schema, ToValue};
use serde::{Deserialize, Serialize};

use crate::{AccountInfo, PinMatch, RoleDef, RuleDef};

/// What an accepted change came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema)]
pub struct Changed {
    /// The revision after the change.
    pub revision: String,
}

/// The whole ordered rule list.
#[derive(Debug, Clone, Serialize, Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
pub struct RulesBody {
    /// The bindings in their evaluation order.
    pub rules: Vec<RuleBody>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
/// A binding written by the operator.
pub struct RuleBody {
    /// The subject holding the role.
    pub subject: String,
    /// The resource scope where the role is held.
    pub scope: String,
    /// The role name.
    pub role: String,
    #[serde(default = "yes")]
    #[map(default = yes())]
    /// Whether the binding also reaches children of the scope.
    pub propagate: bool,
}

const fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
/// A replacement for the global delegation cap.
pub struct DelegableBody {
    /// `null` puts the cap back to the default.
    pub actions: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
/// A replacement for the stored chief list.
pub struct ChiefBody {
    /// The subjects that hold chief authority.
    pub chief: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema)]
/// The policy's decision for an access check.
pub struct Checked {
    /// Whether the policy allowed the requested action.
    pub allowed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Which policy supplied the rule.
    pub tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The position of the rule that applied.
    pub rule_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The role name.
    pub role: Option<String>,
}
#[derive(Serialize, Deserialize, ToValue, FromValue, Schema)]
/// One policy role and whether it may be edited.
pub struct RoleView {
    /// The role's name.
    pub name: String,
    /// `chief`, `controller`, `operator` and `auditor`: the names an Operation may not reuse.
    pub built_in: bool,
    /// Whether the role can be edited or deleted (`chief` cannot).
    pub editable: bool,
    #[serde(flatten)]
    #[map(flatten)]
    /// The role.
    pub role: RoleDef,
}

#[derive(Serialize, Deserialize, ToValue, FromValue, Schema)]
/// The effective cap on delegation.
pub struct DelegableView {
    /// The actions it grants.
    pub actions: Vec<String>,
    /// Whether this is the default cap rather than a stored one.
    pub default: bool,
    /// What the cap allows that the default withholds.
    pub weakenings: Vec<String>,
}

#[derive(Serialize, Deserialize, ToValue, FromValue, Schema)]
/// The subjects who hold chief authority.
pub struct ChiefView {
    /// The currently stored chief list.
    pub stored: Vec<String>,
    /// From `ai6.cfg`: always chief, never changed here.
    pub host: Vec<String>,
}

#[derive(Serialize, Deserialize, ToValue, FromValue, Schema)]
/// The global access policy as it is currently held.
pub struct AccessView {
    /// The record's revision.
    pub revision: String,
    /// Whether the current policy can be edited here.
    pub writable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The external authority, when one manages the policy.
    pub managed_by: Option<String>,
    /// The policy's defined roles.
    pub roles: Vec<RoleView>,
    /// The rules, in their evaluation order.
    pub rules: Vec<RuleDef>,
    /// The effective global delegation cap.
    pub delegable: DelegableView,
    /// The current chief authority.
    pub chief: ChiefView,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The reason when the policy is invalid.
    pub invalid: Option<String>,
}

#[derive(Serialize, Deserialize, ToValue, FromValue, Schema)]
/// A rule that reaches this Operation.
pub struct Binding {
    /// The subject holding the role.
    pub subject: String,
    /// The role.
    pub role: String,
    /// `global`, `operation` (this Operation's own record) or `ancestor`.
    pub tier: String,
    /// The scope the rule is written at: `*`, or an Operation the person may read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

#[derive(Serialize, Deserialize, ToValue, FromValue, Schema)]
/// A role another Operation defines.
pub struct Inherited {
    /// The role.
    pub role: String,
    /// The Operation defining the role.
    pub from: String,
    /// The actions it grants.
    pub actions: Vec<String>,
}

#[derive(Serialize, Deserialize, ToValue, FromValue, Schema)]
/// An Operation's own access policy and the bindings that reach it.
pub struct OperationView {
    /// The Operation concerned.
    pub operation_id: String,
    /// The record's revision.
    pub revision: String,
    /// Whether the current policy can be edited here.
    pub writable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The external authority, when one manages the policy.
    pub managed_by: Option<String>,
    /// The policy's defined roles.
    pub roles: Vec<RoleView>,
    /// The rules, in their evaluation order.
    pub rules: Vec<RuleDef>,
    /// Roles defined by readable ancestors.
    pub inherited: Vec<Inherited>,
    /// Stored items that cannot be resolved.
    pub orphaned: Vec<OrphanView>,
    /// The rules that reach the Operation.
    pub bindings: Vec<Binding>,
    /// What an Operation's roles may hold, from the global cap.
    pub delegable: Vec<String>,
}

#[derive(Serialize, Deserialize, ToValue, FromValue, Schema)]
/// A stored access item that no longer resolves.
pub struct OrphanView {
    /// The item that cannot be resolved.
    pub item: String,
    /// Why it cannot be resolved.
    pub reason: String,
}

/// An account as the routes show it: never with what proves it.
#[derive(Serialize, Deserialize, ToValue, FromValue, Schema)]
pub struct AccountView {
    /// The account provider's stable ID.
    pub id: String,
    /// The account's sign-in name.
    pub name: String,
    /// The groups it belongs to.
    pub groups: Vec<String>,
    /// Whether it is disabled.
    pub disabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// When the account was made, if reported.
    pub made_unix: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// When it expires, when there is an expiry.
    pub expires_unix: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Why nobody can sign in to it, for an account whose record the provider cannot use; `name` is then the key the
    /// record is kept under.
    pub unreadable: Option<String>,
}

impl From<AccountInfo> for AccountView {
    fn from(info: AccountInfo) -> Self {
        let unreadable = info.is_unreadable().then(|| {
            info.unreadable_reason
                .clone()
                .unwrap_or_else(|| "its record cannot be read".to_owned())
        });
        Self {
            unreadable,
            id: info.id,
            name: info.name,
            groups: info.groups,
            disabled: info.disabled.unwrap_or(false),
            made_unix: info.made_unix,
            expires_unix: info.expires_unix,
        }
    }
}

#[cfg(test)]
mod account_view_tests {
    use super::{AccountInfo, AccountView};

    #[test]
    fn an_account_that_cannot_be_used_says_why_and_no_other_does() {
        let view = |info: AccountInfo| serde_json::to_value(AccountView::from(info)).unwrap();
        let usable = view(AccountInfo {
            name: "ann".to_owned(),
            ..AccountInfo::default()
        });
        assert!(usable.get("unreadable").is_none(), "{usable}");
        let damaged = view(AccountInfo {
            unreadable_reason: Some("the password hash is damaged".to_owned()),
            ..AccountInfo::unreadable_at("bob")
        });
        assert_eq!(damaged["name"], "bob");
        assert_eq!(damaged["unreadable"], "the password hash is damaged");
        let sealed = view(AccountInfo::unreadable_at("eve"));
        assert_eq!(sealed["unreadable"], "its record cannot be read");
    }
}

/// What a change of an account came to. `secret` is the password made for it, shown once.
#[derive(Serialize, Deserialize, ToValue, FromValue, Schema)]
pub struct AccountChanged {
    /// The account after the change.
    pub account: AccountView,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The new password, once, when the request made one.
    pub secret: Option<String>,
}

/// What an administrator's unlock of an account came to.
#[derive(Serialize, Deserialize, ToValue, FromValue, Schema)]
pub struct AccountUnlocked {
    /// The account that was unlocked.
    pub account: String,
}

/// The change a `PUT` asks for; an absent key is left as it is.
#[derive(Default, Serialize, Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
pub struct AccountBody {
    /// The groups it belongs to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<String>>,
    /// Whether it is disabled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    /// When it expires, when there is an expiry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_unix: Option<i64>,
}

/// What an account holds, as the routes show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema)]
pub struct PinsView {
    /// The fingerprints held.
    pub pins: Vec<String>,
    /// The certificate fields that can name this account.
    pub matches: Vec<PinMatch>,
    /// The allowed number of pins.
    pub max_pins: usize,
}

/// A change to an account's pins and explicit map; an absent list changes nothing.
#[derive(Serialize, Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
pub struct PinsBody {
    #[serde(default)]
    #[map(default)]
    /// Fingerprints to add.
    pub add: Vec<String>,
    #[serde(default)]
    #[map(default)]
    /// Fingerprints to remove.
    pub remove: Vec<String>,
    #[serde(default)]
    #[map(default)]
    /// Certificate fields to add.
    pub match_add: Vec<PinMatch>,
    #[serde(default)]
    #[map(default)]
    /// Certificate fields to remove.
    pub match_remove: Vec<PinMatch>,
}

/// The saved sign-in policy and whether it is in force.
#[derive(Serialize, Deserialize)]
pub struct SignInPolicyView {
    /// What a write names in `If-Match`.
    pub revision: String,
    /// Whether it can be changed here.
    pub writable: bool,
    /// The policy record, including its provider-selected settings.
    #[serde(default, deserialize_with = "settings_value")]
    pub policy: Option<crate::guatiao_serde::SerdeValue>,
    /// Whether the stored policy is in force.
    pub in_force: bool,
    /// Whether no sign-in is offered.
    pub offers_nothing: bool,
    /// What kept an invalid policy from applying.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invalid: Option<String>,
    /// A note when no sign-in is offered and API keys are unavailable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A replacement sign-in policy.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignInPolicyBody {
    /// The policy provider. If absent, the gateway uses its rules provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// The settings for that provider.
    #[serde(
        default,
        deserialize_with = "settings_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub config: Option<crate::guatiao_serde::SerdeValue>,
}

/// The result of a sign-in policy change.
#[derive(Serialize, Deserialize, ToValue, FromValue, Schema)]
pub struct SignInPolicyChanged {
    /// The new revision.
    pub revision: String,
    /// Whether the policy now in force offers no sign-in.
    pub offers_nothing: bool,
    /// A note when no sign-in is offered and API keys are unavailable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

fn settings_value<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<crate::guatiao_serde::SerdeValue>, D::Error> {
    use crate::guatiao::{Alloc, value::types::Tag};
    use crate::guatiao_serde::{Presentation, ValueSeed};
    use serde::de::DeserializeSeed;

    let value =
        ValueSeed::with(Alloc::rust(), Presentation::default()).deserialize(deserializer)?;
    Ok((value.tag() != Ok(Tag::GUATIAO_NULL)).then(|| value.into()))
}

fn settings_object<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<crate::guatiao_serde::SerdeValue>, D::Error> {
    use crate::guatiao::{Map, TryAsRef};
    let value = settings_value(deserializer)?;
    if let Some(value) = &value
        && TryAsRef::<Map>::try_as_ref(&**value).is_none()
    {
        return Err(serde::de::Error::custom("expected a settings object"));
    }
    Ok(value)
}
