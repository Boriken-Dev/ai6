//! The overlay and MCP server records a loadout issues, and what each Station holds of the
//! overlays, as Universal Exports lists them.

use guatiao::{FromValue, Schema, ToValue};
use serde::{Deserialize, Serialize};

use crate::OverlayReport;
use crate::directorates::medical::exposure::Restriction;
use crate::directorates::q::{Loadout, LoadoutCatalog, QError};

/// An MCP grant, with the tools it excludes. The program and its environment are not needed
/// to inspect a grant.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema, Serialize, Deserialize)]
pub struct McpGrant {
    /// Configured server name.
    pub name: String,
    /// Tools excluded by its configuration.
    pub deny: Vec<String>,
}

/// A secret reference and the scope in which it may be leased.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema, Serialize, Deserialize)]
pub struct SecretReference {
    /// Catalog name.
    pub name: String,
    /// Operations and their descendants; empty means every Operation.
    pub operations: Vec<String>,
    /// Requires a live approval.
    pub green_ink: bool,
    /// Approval kinds, or every kind when empty.
    pub kinds: Vec<String>,
    /// Approval target patterns, or every target when empty.
    pub targets: Vec<String>,
}

/// The equipment a loadout grants, without any credential material.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, ToValue, FromValue, Schema, Serialize, Deserialize,
)]
pub struct LoadoutEquipment {
    /// MCP servers and their exclusions.
    pub mcp: Vec<McpGrant>,
    /// Sandbox profile.
    pub sandbox: Option<String>,
    /// Overlays, in composition order.
    pub overlays: Vec<String>,
    /// Secret references and scopes.
    pub secrets: Vec<SecretReference>,
}

impl LoadoutEquipment {
    /// Describe the declared equipment without resolving or leasing any secret.
    ///
    /// # Errors
    /// A referenced MCP server is missing.
    pub fn describe(catalog: &LoadoutCatalog, loadout: &Loadout) -> Result<Self, QError> {
        Ok(Self {
            mcp: catalog
                .servers_for(loadout)?
                .into_iter()
                .map(|server| McpGrant {
                    name: server.name().to_owned(),
                    deny: server.deny().to_vec(),
                })
                .collect(),
            sandbox: loadout.sandbox_name().map(str::to_owned),
            overlays: loadout.overlay_names().to_vec(),
            secrets: loadout
                .secret_names()
                .iter()
                .map(|name| {
                    let secret = catalog.secret(name);
                    SecretReference {
                        name: name.clone(),
                        operations: secret.operations().to_vec(),
                        green_ink: secret.green_ink(),
                        kinds: secret.kinds().to_vec(),
                        targets: secret.targets().to_vec(),
                    }
                })
                .collect(),
        })
    }
}

/// A catalog entry at the scope where it is stored.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema, Serialize, Deserialize)]
pub struct LoadoutEntry {
    /// Purpose-named catalog ID.
    pub id: String,
    /// Station scope, or global when absent.
    pub station: Option<String>,
    /// Configuration revision for the record editor.
    pub revision: String,
    /// What the entry carries.
    pub equipment: LoadoutEquipment,
}

/// A loadout whoever may create a Mission in an Operation may name there.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema, Serialize, Deserialize)]
pub struct OpenLoadout {
    /// Purpose-named catalog ID.
    pub id: String,
    /// What it is for, when its record says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// The loadouts open to an Operation: what to choose from, and nothing of what they hold.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema, Serialize, Deserialize)]
pub struct OpenLoadouts {
    /// The Operation.
    pub operation_id: String,
    /// The loadouts, by ID.
    pub loadouts: Vec<OpenLoadout>,
}

/// A use of one or more catalog entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ToValue, FromValue, Schema, Serialize, Deserialize)]
#[map(rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum LoadoutUseKind {
    /// A charge's chosen equipment.
    Charge,
    /// An open Mission's equipment.
    Mission,
    /// Equipment a role accepts.
    Role,
    /// Moneypenny's conversation equipment.
    Assistant,
}

/// What the effective clearance and exposure policy allow for an assignment. The preview
/// inspects grants without launching a harness or leasing secrets.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema, Serialize, Deserialize)]
pub struct LoadoutPreview {
    /// Station catalog used, or global when absent.
    pub station: Option<String>,
    /// Effective clearance at the Operation.
    pub clearance: String,
    /// Exposure already present or specified for the preview.
    pub exposed: bool,
    /// Restrictions the Operation applies to exposed work.
    pub restrictions: Vec<Restriction>,
    /// Equipment remaining after clearance and exposure.
    pub equipment: LoadoutEquipment,
}

/// Where the catalog entries are chosen or accepted.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema, Serialize, Deserialize)]
pub struct LoadoutUse {
    /// Kind of record using the entries.
    pub kind: LoadoutUseKind,
    /// Charge scope, Mission ID, role ID or assistant settings key.
    pub id: String,
    /// Display name of the work, when different from its ID.
    pub label: String,
    /// Operation of the work, if any.
    pub operation: Option<String>,
    /// Station of the work, when pinned.
    pub station: Option<String>,
    /// The persona assigned to the work, if any.
    pub agent: Option<String>,
    /// Catalog entries chosen or accepted, in order.
    pub loadouts: Vec<String>,
    /// Effective equipment for assigned work, when it can be computed.
    pub preview: Option<LoadoutPreview>,
    /// Why an assignment cannot be previewed.
    pub preview_error: Option<String>,
}

/// The catalog and its visible uses.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, ToValue, FromValue, Schema, Serialize, Deserialize,
)]
pub struct LoadoutsListing {
    /// Catalog entries.
    pub loadouts: Vec<LoadoutEntry>,
    /// Work and policy that name entries.
    pub uses: Vec<LoadoutUse>,
}

/// A read-only preview of equipment for a proposed assignment.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema, Serialize, Deserialize)]
#[map(deny_unknown_fields)]
#[serde(deny_unknown_fields)]
pub struct LoadoutPreviewAsk {
    /// Agent chosen for the work.
    pub agent: String,
    /// Operation of the Mission.
    pub operation: String,
    /// Catalog entries chosen, in order.
    #[map(default)]
    #[serde(default)]
    pub loadouts: Vec<String>,
    /// Station whose catalog applies, or the global catalog when absent.
    pub station: Option<String>,
    /// Whether the proposed work already carries exposure.
    #[map(default)]
    #[serde(default)]
    pub exposed: bool,
}

/// `GET /v1/user/roster/{kind}`: the records of one kind, each with its definition as `D`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RosterListing<D> {
    /// The records, by key.
    pub records: Vec<RosterListed<D>>,
}

/// One record of a [`RosterListing`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RosterListed<D> {
    /// The record's key.
    pub key: String,
    /// The keys of the record's table.
    pub definition: D,
}

/// The keys of an `[overlay.<name>]` table. A key the record does not set is absent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OverlayDefinition {
    /// Where the overlay is fetched from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// A directory on the Station.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The digest the overlay must have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    /// The digest at which its hooks may run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hooks: Option<String>,
    /// The `[secret.<name>]` names its source is fetched with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secrets: Option<Vec<String>>,
    /// Whether what it issues stays off routes whose source may train on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private: Option<bool>,
}

/// The keys of an `[mcp.<name>]` table.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct McpDefinition {
    /// The program and its arguments.
    #[serde(default)]
    pub command: Vec<String>,
    /// Tools of the server a Run may not call.
    #[serde(default)]
    pub deny: Vec<String>,
}

/// What one Station reported of its overlay store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StationOverlays {
    /// The Station.
    pub station: String,
    /// Its overlays.
    pub overlays: Vec<OverlayReport>,
}

/// `GET /v1/user/overlays`: what each Station reported at its last check-in; a Station that
/// reports none is not listed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OverlaysHeld {
    /// The Stations, by name.
    pub stations: Vec<StationOverlays>,
}

/// The body of `POST /v1/user/mcp/{name}/tools`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct McpToolsAsk {
    /// The one Station to ask; any Station that can takes it otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub station_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_overlay_definition_keeps_what_the_record_sets() {
        let definition: OverlayDefinition = serde_json::from_str(
            r#"{"source":"git+https://example.invalid/t.git","pin":"sha256:ab","private":false}"#,
        )
        .unwrap();
        assert_eq!(definition.pin.as_deref(), Some("sha256:ab"));
        assert_eq!(definition.private, Some(false));
        assert_eq!(definition.path, None);
        assert_eq!(
            serde_json::to_string(&definition).unwrap(),
            r#"{"source":"git+https://example.invalid/t.git","pin":"sha256:ab","private":false}"#
        );
    }

    #[test]
    fn a_tools_request_names_a_station_or_nothing() {
        assert_eq!(
            serde_json::to_string(&McpToolsAsk::default()).unwrap(),
            "{}"
        );
        assert_eq!(
            serde_json::to_string(&McpToolsAsk {
                station_id: Some("hq".to_owned())
            })
            .unwrap(),
            r#"{"station_id":"hq"}"#
        );
        assert!(serde_json::from_str::<McpToolsAsk>(r#"{"station":"hq"}"#).is_err());
    }
}
