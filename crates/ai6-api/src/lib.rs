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
//! The Agent handler, terminal, secret and Theater provider kinds are declared in `ai6`.

#![forbid(unsafe_code)]

pub mod account;
pub mod safehouse;
pub mod source;
pub mod tracker;
