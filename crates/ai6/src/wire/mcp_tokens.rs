//! The bodies of `POST /v1/user/assistant/mcp-tokens`: the token a page hands an agent it speaks
//! to itself, so the agent reaches Moneypenny's MCP as the person and only as that conversation,
//! and the session token a person makes for an assistant outside AI6 at `/v1/mcp`.

use serde::{Deserialize, Serialize};

/// What a token with no conversation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum McpTokenKind {
    /// A session token for `/v1/mcp`, which needs `assistant.external` and serves no
    /// conversation.
    Session,
}

/// Asks for a token bound to one conversation of the caller's (`conversation`), or for a
/// session token for an assistant outside AI6 (`kind` `session`, no conversation). Naming both,
/// or neither, is refused with 422.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpTokenRequest {
    /// The conversation the token serves. It must be the caller's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    /// Asks for a token that serves no conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<McpTokenKind>,
}

/// An MCP token, shown once: a conversation's, or a session token for `/v1/mcp`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpToken {
    /// Names the token for `DELETE /v1/user/assistant/mcp-tokens/{id}`; it opens nothing itself.
    pub id: String,
    /// The bearer an agent presents to `url`; never the person's sign-in.
    pub token: String,
    /// When the token stops being accepted, Unix seconds.
    pub expires_at: f64,
    /// The MCP endpoint the token opens (Moneypenny's, or `/v1/mcp`), for the agent's `http`
    /// server entry.
    pub url: String,
}

/// What a revoke did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpTokenRevoked {
    /// The token that was withdrawn.
    pub id: String,
}
