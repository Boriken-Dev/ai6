//! What a loadout hands a Run's harness: its MCP servers and its sandbox profile.

use super::{Loadout, LoadoutCatalog, QError, QErrorKind};
use crate::directorates::section_00::loadout::{LoadoutMcp, LoadoutSandbox, RunLoadout};

impl LoadoutCatalog {
    /// The part of `loadout` a harness applies: its MCP servers in the order declared, its sandbox
    /// profile and the parts it accepts as unenforced. Static declarations only: no environment
    /// value, secret reference, Mission or provider ID.
    ///
    /// # Errors
    ///
    /// A loadout from another catalog, or a server or profile it names that is not defined.
    pub fn run_loadout(&self, loadout: &Loadout) -> Result<RunLoadout, QError> {
        let mcp_servers = self
            .servers_for(loadout)?
            .into_iter()
            .map(|server| LoadoutMcp {
                name: server.name().to_owned(),
                command: server.command().to_vec(),
                deny: server.deny().to_vec(),
                optional: server.optional(),
            })
            .collect();
        let sandbox = match loadout.sandbox_name() {
            None => None,
            Some(name) => {
                let profile = self.sandbox_for(loadout).ok_or_else(|| {
                    QError::new(QErrorKind::Schema, None).because(format!(
                        "loadout {:?}: sandbox {name:?} is not defined",
                        loadout.id()
                    ))
                })?;
                Some(LoadoutSandbox {
                    name: profile.name().to_owned(),
                    read_write: profile.read_write().to_vec(),
                    read_only: profile.read_only().to_vec(),
                    network: profile.network().to_vec(),
                })
            }
        };
        Ok(RunLoadout {
            mcp_servers,
            sandbox,
            accepted: loadout.accepted().to_vec(),
        })
    }

    /// The revision of `loadout`: a digest of everything a Run handed it is given, so a Run's
    /// record says which version of an entry it ran with. It covers the entry's ID, its MCP
    /// servers, sandbox profile, accepted parts, overlays, secret names (never values) and
    /// environment, so a change to any of them, or to a server or profile it names, gives
    /// another revision.
    ///
    /// # Errors
    ///
    /// As [`run_loadout`](Self::run_loadout).
    pub fn revision(&self, loadout: &Loadout) -> Result<String, QError> {
        use sha2::{Digest, Sha256};
        let run = self.run_loadout(loadout)?;
        let operations: std::collections::BTreeMap<
            &str,
            &std::collections::BTreeMap<String, String>,
        > = loadout
            .operation_env
            .iter()
            .map(|(operation, env)| (operation.as_str(), env.values()))
            .collect();
        let text = serde_json::to_vec(&(
            loadout.id(),
            &run,
            loadout.overlay_names(),
            loadout.secret_names(),
            loadout.env().values(),
            operations,
        ))
        .map_err(|error| {
            QError::new(QErrorKind::Schema, None)
                .because(format!("loadout {:?}: {error}", loadout.id()))
        })?;
        Ok(Sha256::digest(&text)
            .iter()
            .take(8)
            .map(|byte| format!("{byte:02x}"))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use crate::directorates::q::LoadoutCatalog;

    #[test]
    fn a_run_gets_exactly_the_loadouts_servers_and_profile_and_no_secret() {
        let catalog = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            r#"
[loadout.007]
mcp = ["filesystem"]
sandbox = "tight"
secrets = ["github-token"]
accept = ["mcp_deny_unenforced"]

[mcp.filesystem]
command = ["mcp-filesystem", "$WORKTREE"]
deny = ["delete"]

[mcp.unused]
command = ["mcp-unused", "--flag"]

[sandbox.tight]
read_write = ["$WORKTREE"]
read_only = ["$WORKTREE/.git"]
network = ["example.org"]
"#,
        )
        .unwrap();
        let issued = catalog.run_loadout(catalog.entry("007").unwrap()).unwrap();
        assert_eq!(issued.mcp_servers.len(), 1);
        assert_eq!(issued.mcp_servers[0].name, "filesystem");
        assert_eq!(
            issued.mcp_servers[0].command,
            ["mcp-filesystem", "$WORKTREE"]
        );
        assert_eq!(issued.mcp_servers[0].deny, ["delete"]);
        let sandbox = issued.sandbox.as_ref().unwrap();
        assert_eq!(
            (
                sandbox.read_write.as_slice(),
                sandbox.read_only.as_slice(),
                sandbox.network.as_slice()
            ),
            (
                ["$WORKTREE".to_owned()].as_slice(),
                ["$WORKTREE/.git".to_owned()].as_slice(),
                ["example.org".to_owned()].as_slice()
            )
        );
        assert_eq!(issued.accepted, ["mcp_deny_unenforced"]);
        let text = format!("{issued:?}");
        assert!(
            !text.contains("github-token") && !text.contains("mcp-unused"),
            "{text}"
        );
    }

    #[test]
    fn a_loadout_from_another_catalog_is_refused() {
        let catalog =
            LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, "[loadout.007]")
                .unwrap();
        let other = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[loadout.007]\nsecrets=['x']",
        )
        .unwrap();
        assert!(catalog.run_loadout(other.entry("007").unwrap()).is_err());
    }

    #[test]
    fn a_loadout_with_nothing_to_hand_over_is_empty() {
        let catalog = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[loadout.007]\nenv = { A = 'b' }",
        )
        .unwrap();
        assert!(
            catalog
                .run_loadout(catalog.entry("007").unwrap())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn the_accept_list_takes_only_what_a_handler_can_leave_unenforced() {
        let refused = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[loadout.007]\naccept = ['everything']",
        )
        .unwrap_err();
        assert!(refused.to_string().contains("everything"), "{refused}");
        assert!(
            LoadoutCatalog::from_text(
                crate::bootstrap::format::Format::Toml,
                "[loadout.007]\naccept = ['mcp_deny_unenforced', 'sandbox_write_unenforced', \
                 'sandbox_network_unenforced']"
            )
            .is_ok()
        );
    }

    #[test]
    fn a_server_is_required_unless_the_catalog_marks_it_optional() {
        let catalog = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            r#"
[loadout.007]
mcp = ["files", "notes"]

[mcp.files]
command = ["mcp-files"]

[mcp.notes]
command = ["mcp-notes"]
optional = true
"#,
        )
        .unwrap();
        let issued = catalog.run_loadout(catalog.entry("007").unwrap()).unwrap();
        assert_eq!(
            issued
                .mcp_servers
                .iter()
                .map(|server| (server.name.as_str(), server.optional))
                .collect::<Vec<_>>(),
            [("files", false), ("notes", true)]
        );
    }
}
