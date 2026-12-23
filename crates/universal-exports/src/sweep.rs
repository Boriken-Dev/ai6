//! The sweep of the Registry's lapsed documents that gateways leave behind: proof nonces, Cable
//! claims and notes of links. The counts of sign-in tries sweep themselves (the kit's throttle
//! forgets a try when its window passes), and the counts the gateway kept before it are removed
//! once. Waiting sign-ins an older gateway keeps are removed when their time is up.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ai6::UnexRelayLimits;
use ai6::directorates::registry::backend::RegistryBackend;
use serde::Deserialize;

use crate::relay::{Driver, Relay};
use crate::throttle::RETIRED_FAMILIES;

/// A document that lapses: what the sweep reads of every family it keeps, whatever else the
/// document says. `expires` is on the Registry's clock.
#[derive(Deserialize)]
struct Lapsing {
    expires: f64,
}

/// The family an older gateway keeps its waiting sign-ins in, plain documents that lapse.
const WAITING_BEFORE: &str = "pending";

/// Removes, at each `resync`, the documents of the families it keeps whose `expires` has passed by
/// more than `presence_ttl` on the Registry's clock (proof nonces, Cable claims and notes of
/// links), and those that do not open (left under another key, or damaged), once this gateway's
/// key is checked against the Registry's so a gateway with the wrong key removes nothing.
pub(crate) struct Sweep {
    due: Mutex<Option<Instant>>,
    relay: std::sync::Weak<Relay>,
    /// Whether the families of counts the gateway no longer keeps were removed.
    retired: AtomicBool,
}

impl Sweep {
    /// The families this sweep keeps.
    const FAMILIES: [&'static str; 3] = [
        crate::station_auth::PROOF_FAMILY,
        crate::liaison::CARRY_FAMILY,
        crate::liaison::LINK_FAMILY,
    ];

    pub(crate) fn start(relay: &Arc<Relay>) {
        relay.attach(Arc::new(Self {
            due: Mutex::new(None),
            relay: Arc::downgrade(relay),
            retired: AtomicBool::new(false),
        }));
    }
}

impl Driver for Sweep {
    fn every(&self, limits: &UnexRelayLimits) -> Duration {
        limits.resync.0
    }

    fn due(&self) -> &Mutex<Option<Instant>> {
        &self.due
    }

    fn wants(&self, _heads: Option<&ai6::RelayHeads>) -> bool {
        false
    }

    fn poll(&self, _registry: &dyn RegistryBackend, _page: usize) -> io::Result<bool> {
        Ok(false)
    }

    fn resync(&self, registry: &dyn RegistryBackend) -> io::Result<()> {
        let Some(relay) = self.relay.upgrade() else {
            return Ok(());
        };
        if !relay.shares() || relay.check_key().is_err() || !relay.key_verified() {
            return Ok(());
        }
        if !self.retired.swap(true, Ordering::SeqCst) {
            // The old counts are dropped, and nobody is locked out by their going: a session
            // stands without them.
            for family in RETIRED_FAMILIES {
                registry.factor_retain(family, &mut |_, _| false)?;
            }
        }
        let now = registry.store_now()?;
        let margin = relay.limits().relay.presence_ttl.0.as_secs_f64();
        // Read before it is swept: a sweep takes the Registry's write lock, and there is seldom one.
        if !registry.factor_documents(WAITING_BEFORE)?.is_empty() {
            registry.factor_retain(WAITING_BEFORE, &mut |_, text| {
                serde_json::from_str::<Lapsing>(text).is_ok_and(|doc| doc.expires + margin >= now)
            })?;
        }
        for family in Self::FAMILIES {
            let mut gone = std::collections::HashMap::new();
            for (key, text) in registry.factor_documents(family)? {
                let lapsed = relay
                    .open_doc(family, &key, &text)
                    .and_then(|plain| serde_json::from_str::<Lapsing>(&plain).ok())
                    .is_none_or(|doc| doc.expires + margin < now);
                if lapsed {
                    gone.insert(key, text);
                }
            }
            if !gone.is_empty() {
                // A document written again since it was read is not the one that was judged.
                registry.factor_retain(family, &mut |key, text| {
                    gone.get(key).is_none_or(|judged| judged != text)
                })?;
            }
        }
        Ok(())
    }
}
