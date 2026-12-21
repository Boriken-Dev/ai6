//! A Run's secret tools: `secret_request`, `secret_use` and `secret_show`, from
//! `coqui-acp-secrets`.
//!
//! The tools exist for a Run whose Station opened a [`SecretDesk`] (a `field` or `00` Run). The
//! routes are built from the crate's own definitions; each call looks the Run's session up when
//! it is made, so a new claim's session serves it, and runs inside `spawn_blocking` because it
//! blocks until the person answers. The Agent only ever holds a handle.

use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRoute;
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::model::{CallToolResult, ContentBlock, Tool};

use super::CableTools;
use crate::station::server::secret_prompts::{OpenError, RunSecretsConfig, SecretRuns};

/// What a Run's Agent is told when it calls a secret tool that has no session.
pub(in crate::station::server) const NO_SESSION: &str =
    "{\"error\":\"this Run has no secret session open\"}";

/// What a Run's secret session is opened with, given the Run's ID.
type ConfigFor = dyn Fn(&str) -> Result<RunSecretsConfig, String> + Send + Sync;

/// A Run's way to its secret tools.
#[derive(Clone)]
pub(in crate::station::server) struct SecretDesk {
    runs: Arc<SecretRuns>,
    config: Arc<ConfigFor>,
    tools: Arc<Vec<Tool>>,
}

impl SecretDesk {
    /// A desk whose Runs open sessions by `config` (given the Run's ID), listing `tools`.
    pub(in crate::station::server) fn new(
        runs: Arc<SecretRuns>,
        config: impl Fn(&str) -> Result<RunSecretsConfig, String> + Send + Sync + 'static,
        definitions: Vec<coqui_acp_secrets::ToolDefinition>,
    ) -> Self {
        let tools = definitions
            .into_iter()
            .filter_map(|definition| {
                let schema = definition.input_schema.as_object()?.clone();
                Some(Tool::new(
                    definition.name,
                    definition.description,
                    Arc::new(schema),
                ))
            })
            .collect();
        Self {
            runs,
            config: Arc::new(config),
            tools: Arc::new(tools),
        }
    }

    /// Opens the session of the Run `run_id`.
    ///
    /// # Errors
    ///
    /// Why the Run has no secret tools.
    pub(in crate::station::server) fn attach(&self, run_id: &str) -> Result<(), OpenError> {
        let config = (self.config)(run_id).map_err(OpenError::Station)?;
        self.runs.attach(config)
    }

    /// Ends the session of the Run `run_id`.
    pub(in crate::station::server) fn detach(&self, run_id: &str) {
        self.runs.detach(run_id);
    }

    /// One route for each tool of the crate.
    pub(super) fn routes(&self) -> Vec<ToolRoute<CableTools>> {
        self.tools
            .iter()
            .cloned()
            .map(|tool| {
                let runs = Arc::clone(&self.runs);
                let name = tool.name.to_string();
                ToolRoute::new_dyn(tool, move |context: ToolCallContext<'_, CableTools>| {
                    let runs = Arc::clone(&runs);
                    let name = name.clone();
                    Box::pin(async move {
                        let run = context
                            .service
                            .principal()
                            .ok()
                            .and_then(|principal| principal.run_id().map(str::to_owned));
                        let given = context.arguments.unwrap_or_default();
                        // typed-boundary: free-form the MCP call's own arguments, which coqui-acp-secrets reads against its tool's schema
                        let arguments = serde_json::Value::Object(given);
                        let called = tokio::task::spawn_blocking(move || {
                            let tools = runs.session(&run?)?;
                            Some(tools.call(&name, &arguments))
                        })
                        .await
                        .ok()
                        .flatten();
                        let result = match called {
                            Some(result) if result.is_error => {
                                CallToolResult::error(vec![ContentBlock::text(result.text)])
                            }
                            Some(result) => {
                                CallToolResult::success(vec![ContentBlock::text(result.text)])
                            }
                            None => CallToolResult::error(vec![ContentBlock::text(NO_SESSION)]),
                        };
                        Ok(result.into())
                    })
                })
            })
            .collect()
    }
}
