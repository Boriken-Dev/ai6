//! AI6's provider kinds, declared where a provider can implement them without linking the
//! Station.
//!
//! Each module holds one kind, as a Guatiao `#[guatiao::kind]` trait, and the value types its
//! slots carry. A provider written in Rust depends on this crate alone; one written in another
//! language reads `kinds.json` beside the `ai6` crate, which is generated from these
//! declarations. `ai6` re-exports every item at the paths it always had.
//!
//! The account provider kind is coqui-acp's with a host the Station lends each call.
//!
//! The Agent handler, terminal provider, secret and Theater provider kinds are declared in `ai6`;
//! the terminal a handler starts its harness through ([`terminal::AgentTerminal`]) is here, with
//! the terminal module the Claude Code and Codex handlers share (feature `handler-terminal`).

#![forbid(unsafe_code)]

pub mod account;
#[cfg(feature = "handler-terminal")]
pub mod handler_terminal;
mod limit;
mod opaque_json;
pub mod safehouse;
pub mod source;
#[cfg(feature = "source-http")]
pub mod source_http;
pub mod terminal;
pub mod tracker;

pub use limit::{Limit, NO_BOUND, NO_BOUND_LABEL, is_no_bound, unbounded_in};
pub use opaque_json::OpaqueJson;
