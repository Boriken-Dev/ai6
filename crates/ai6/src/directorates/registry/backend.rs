//! Where the Registry keeps its records: one trait per record family, and
//! [`RegistryBackend`] for all of them together.
//!
//! The Station and Universal Exports hold an `Arc<dyn RegistryBackend>`, so any type that
//! implements every family serves as the Registry. [`FileRegistry`] keeps them in a shared
//! directory. Bring the traits into scope with `use ai6::directorates::registry::backend::*`
//! to call them through the trait object.
//!
//! The traits are synchronous: callers on an async runtime run them on a blocking thread.
//!
//! [`open`] picks the store from a location: a directory for the
//! [`FileRegistry`], `sqlite:PATH` or a `postgres://` URL for the SQL Registry.
//!
//! [`FileRegistry`]: super::store::FileRegistry

use std::io;
use std::sync::Arc;

use super::limits::RegistryLimits;
use super::store::FileRegistry;

pub use super::mission_ids::MissionEntry;

pub use super::accounts::AccountStore;
pub use super::agent_links::AgentLinkStore;
pub use super::agent_records::AgentRecordStore;
pub use super::api_keys::ApiKeyStore;
pub use super::approvals::ApprovalStore;
pub use super::assistant_log::AssistantLogStore;
pub use super::charges::ChargeStore;
pub use super::clearance::ClearanceStore;
pub use super::contexts::RunContextStore;
pub use super::controls::ControlStore;
pub use super::factors::FactorStore;
pub use super::gateway_relay::GatewayRelayStore;
pub use super::holds::HoldStore;
pub use super::knowledge::KnowledgeStore;
pub use super::leases::LeaseStore;
pub use super::ledgers::RunLedgerStore;
pub use super::logbook::LogbookStore;
pub use super::login_reach::LoginReachStore;
pub use super::mend::BriefMendStore;
pub use super::mission_issues::MissionIssueStore;
pub use super::mission_waits::MissionWaitStore;
pub use super::oo_preferences::OoPreferenceStore;
pub use super::principals::PrincipalStore;
pub use super::purge::PurgeStore;
pub use super::quarantine::QuarantineStore;
pub use super::referrals::ReferralStore;
pub use super::renames::{HeldLogin, RenameError, RenameStore, Renaming};
pub use super::reports::ReportStore;
pub use super::reviews::MissionReviewStore;
pub use super::runs::RunStore;
pub use super::sealed::SealedStore;
pub use super::sleepers::SleeperStore;
pub use super::sources::SourceStore;
pub use super::station_links::StationLinkStore;
pub use super::stops::StationStopStore;
pub use super::store::{
    AccessTokenStore, AgentRoleStore, AuditStore, BriefStore, CableStore, StationStore,
};
pub use super::timeline::TimelineStore;
pub use super::trials::TrialStore;
pub use super::usage::UsageStore;
pub use super::vetting::VettingStore;

/// The bounds a Registry applies to what it keeps and accepts.
pub trait Limited {
    /// The [`RegistryLimits`] in force now.
    fn limits(&self) -> Arc<RegistryLimits>;

    /// Replaces the limits for every operation that starts after this call, on this handle and
    /// its clones. A lower limit refuses new writes past it and removes nothing already stored.
    fn set_limits(&self, limits: RegistryLimits);
}

impl Limited for FileRegistry {
    fn limits(&self) -> Arc<RegistryLimits> {
        self.limits.get()
    }

    fn set_limits(&self, limits: RegistryLimits) {
        self.limits.set(limits);
    }
}

/// Every Registry record family. Implemented for each type that implements them all.
pub trait RegistryBackend:
    super::ready::Readiness
    + Limited
    + AccountStore
    + AgentLinkStore
    + AgentRecordStore
    + ApiKeyStore
    + PrincipalStore
    + PurgeStore
    + BriefStore
    + BriefMendStore
    + StationStore
    + AccessTokenStore
    + CableStore
    + AuditStore
    + AgentRoleStore
    + ApprovalStore
    + AssistantLogStore
    + ClearanceStore
    + FactorStore
    + GatewayRelayStore
    + ControlStore
    + HoldStore
    + KnowledgeStore
    + LeaseStore
    + LogbookStore
    + LoginReachStore
    + MissionIssueStore
    + MissionReviewStore
    + MissionWaitStore
    + OoPreferenceStore
    + QuarantineStore
    + ReferralStore
    + RenameStore
    + ReportStore
    + SealedStore
    + RunContextStore
    + RunLedgerStore
    + RunStore
    + SleeperStore
    + SourceStore
    + TimelineStore
    + TrialStore
    + UsageStore
    + VettingStore
    + StationStopStore
    + ChargeStore
    + Send
    + Sync
{
}

/// Opens the Registry at `location`: `sqlite:PATH` (or `sqlite://PATH`) for a SQLite file,
/// a `postgres://` or `postgresql://` URL for PostgreSQL, anything else a Registry
/// directory.
///
/// # Errors
///
/// `Unsupported` for a SQL location when this build lacks its cargo feature (`sqlite`,
/// `postgres`); the SQL Registry's errors when its database cannot be opened. A directory
/// is not changed until the Registry is used, except to rewrite the green ink records an earlier
/// build wrote in a shape this one does not read ([`ApprovalStore::migrate_approvals`]); the SQL
/// Registry does the same as it opens.
pub fn open(location: &str) -> io::Result<Arc<dyn RegistryBackend>> {
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    return super::sql::SqlOptions::default().open_registry(location);
    #[cfg(not(any(feature = "sqlite", feature = "postgres")))]
    if is_sql(location) {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "this build of ai6 has no SQL Registry support (cargo features `sqlite`, `postgres`)",
        ))
    } else {
        let registry = FileRegistry::open(location);
        super::approvals::migrate_at_open(&registry);
        Ok(Arc::new(registry))
    }
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
impl super::sql::SqlOptions {
    /// As [`open`], with these options: the limits either store applies
    /// ([`SqlOptionsBuilder::limits`](super::sql::SqlOptionsBuilder::limits)), and a SQL
    /// Registry's password and timeouts.
    ///
    /// # Errors
    ///
    /// As [`open`].
    pub fn open_registry(&self, location: &str) -> io::Result<Arc<dyn RegistryBackend>> {
        if is_sql(location) {
            Ok(Arc::new(self.open_sql_registry(location)?))
        } else {
            let registry = FileRegistry::builder(location)
                .limits(self.limits().clone())
                .build();
            if self.migrates() {
                super::approvals::migrate_at_open(&registry);
            }
            Ok(Arc::new(registry))
        }
    }
}

fn is_sql(location: &str) -> bool {
    location.starts_with("sqlite:")
        || location.starts_with("postgres://")
        || location.starts_with("postgresql://")
}

impl<T> RegistryBackend for T where
    T: super::ready::Readiness
        + Limited
        + AccountStore
        + AgentLinkStore
        + AgentRecordStore
        + BriefStore
        + BriefMendStore
        + StationStore
        + AccessTokenStore
        + CableStore
        + AuditStore
        + AgentRoleStore
        + ApprovalStore
        + AssistantLogStore
        + ClearanceStore
        + FactorStore
        + GatewayRelayStore
        + ControlStore
        + HoldStore
        + KnowledgeStore
        + LeaseStore
        + ApiKeyStore
        + PrincipalStore
        + PurgeStore
        + LogbookStore
        + LoginReachStore
        + MissionIssueStore
        + MissionReviewStore
        + MissionWaitStore
        + OoPreferenceStore
        + QuarantineStore
        + ReferralStore
        + RenameStore
        + ReportStore
        + SealedStore
        + RunContextStore
        + RunLedgerStore
        + RunStore
        + SleeperStore
        + SourceStore
        + TimelineStore
        + TrialStore
        + UsageStore
        + VettingStore
        + StationStopStore
        + ChargeStore
        + Send
        + Sync
{
}
