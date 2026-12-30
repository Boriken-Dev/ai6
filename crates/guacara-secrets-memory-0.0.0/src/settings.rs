//! The memory provider's settings: what an instance starts with.

use guacara_api::SettingUse;
use guacara_api::guatiao::{FromValue, Schema, Secret, ToValue};

/// One field of an item an instance starts with.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq, Default)]
#[map(default, deny_unknown_fields, crate = ::guacara_api::guatiao)]
pub struct SeedField {
    /// Its name within the item (`password`, `username`).
    #[schema(title = "Name", identity)]
    pub name: String,
    /// Its value.
    #[schema(title = "Value")]
    pub value: Secret<String>,
    /// What it holds (`password`, `url`, `totp`, `text`); empty is chosen from the name.
    #[schema(title = "Kind")]
    pub kind: String,
    /// Whether the value is no secret: a listing says so and never holds the value either way. A field is secret
    /// unless it says so.
    #[schema(
        title = "Not a secret",
        description = "The value may be seen in a list. Off for a password or a key."
    )]
    pub public: bool,
}

/// One item an instance starts with.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq, Default)]
#[map(default, deny_unknown_fields, crate = ::guacara_api::guatiao)]
pub struct SeedItem {
    /// What every request names it by.
    #[schema(title = "Id", identity)]
    pub id: String,
    /// Its name for people.
    #[schema(title = "Title")]
    pub title: Option<String>,
    /// What it is (`login`, `token`, `note`); empty means `login`.
    #[schema(title = "Kind")]
    pub kind: String,
    /// The hosts or addresses it is for.
    #[schema(title = "Hosts")]
    pub hosts: Vec<String>,
    /// Its fields.
    #[schema(title = "Fields")]
    pub fields: Vec<SeedField>,
    /// Whether it can be checked out and checked in.
    #[schema(title = "Can be checked out")]
    pub lendable: bool,
    /// The folders it sits in, each written as people write a path (`Work/Servers`, `\/` for a slash inside a
    /// name); none is the top.
    #[schema(title = "Folders")]
    pub places: Vec<String>,
}

/// What an instance of the memory provider is built from. Every setting has a default: an instance with none is
/// open, empty and keeps what it is given.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(default, deny_unknown_fields, crate = ::guacara_api::guatiao)]
pub struct MemorySettings {
    /// What unlocks this vault. When set, the vault starts locked and this opens it; when absent it is never locked.
    #[schema(
        title = "Password",
        description = "Where the password that opens this vault is kept, in another vault. Leave it empty for a vault that is never locked."
    )]
    pub password: Option<Secret<String>>,
    /// The items it starts with.
    #[schema(
        title = "Items",
        annotate("x-guacara-use", SettingUse::DEMONSTRATION_ITEMS)
    )]
    pub items: Vec<SeedItem>,
    /// How many seconds a check out lasts at most.
    #[schema(title = "Longest check out", format = "seconds")]
    pub lend_seconds: u64,
    /// Whether a check out is exclusive: while one is held, another caller waits and the item shows its status. When
    /// false, every check out is a lease of its own, many at once, and the item shows no status.
    #[schema(
        title = "One check out at a time",
        description = "While an item is checked out, nobody else can check it out."
    )]
    pub exclusive_leases: bool,
}

impl Default for MemorySettings {
    fn default() -> Self {
        Self {
            password: None,
            items: Vec::new(),
            lend_seconds: 3600,
            exclusive_leases: true,
        }
    }
}
