//! The Registry: the shared record every Station reads and writes. Its store keeps the
//! brief queue, held briefs and each brief's provenance ([`bona_fides`]), leases, Station
//! check-ins, the Headquarters lease, audit records and access tokens, Source cursors and
//! Sleeper approvals, green ink requests and decisions, pool accounts, Station logbooks, Reports and what AI6 knows,
//! the activity timeline, Moneypenny's conversation log, each Run's harness context and each charge's record; its relay carries Cables between Agents. [`backend`] names what a
//! store must do, one trait per record family, and opens a store by location: the
//! [`FileRegistry`](store::FileRegistry) directory, or with the `sqlite` or `postgres`
//! feature a SQL database (`sql::SqlRegistry`).

pub mod account_logins;
pub mod accounts;
pub mod agent_links;
pub mod agent_records;
pub mod api_keys;
pub mod approvals;
pub mod assessments;
pub mod assistant_log;
pub mod backend;
pub mod backfill;
pub mod bona_fides;
pub mod brief_data;
pub mod brief_state;
pub mod cables;
pub(crate) mod canonical;
pub mod charges;
#[cfg(test)]
mod claims_tests;
pub mod clearance;
pub mod contexts;
pub mod control_note;
pub mod controls;
pub mod decisions;
pub mod factors;
pub mod gateway_relay;
pub mod holds;
pub mod knowledge;
pub mod leases;
pub mod ledgers;
pub mod limits;
pub mod logbook;
pub mod login_reach;
pub mod mend;
pub mod mission_ids;
pub mod mission_issues;
pub mod mission_waits;
mod newer;
#[doc(hidden)]
pub use newer::read_past;
#[cfg(test)]
mod newer_tests;
pub mod node_grants;
#[cfg(feature = "daemon")]
pub mod node_seal;
pub mod oo_preferences;
pub mod outcome;
pub mod pins;
pub mod principals;
pub mod products;
pub mod purge;
pub mod quarantine;
pub mod ready;
pub mod referrals;
pub mod renames;
pub mod repair_requests;
pub mod reports;
pub mod reviews;
pub mod run_waits;
pub mod runs;
pub mod sealed;
pub mod sleepers;
pub mod source_items;
pub mod sources;
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub mod sql;
pub mod station_links;
#[cfg(test)]
mod station_rows;
pub mod stops;
pub mod store;
#[cfg(test)]
mod stored_rows;
pub mod subtree;
#[cfg(test)]
pub(crate) mod suite;
pub mod sweeps;
pub mod timeline;
pub mod tracker;
pub mod trials;
pub mod usage;
pub mod vetting;
