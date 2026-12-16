//! Run attach routing for gateways that share the Registry.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use ai6::directorates::registry::backend::RegistryBackend;
use ai6::directorates::section_00::hub::{HubCommand, HubDelivery, HubFrame, HubOp, RunTarget};
use ai6::{Limit, UnexAttachLimits, UnexRelayLimits};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use super::Refused;
use crate::relay::{
    Driver, MailBody, Mirror, Relay, RelayError, RemoteDelivery, Subscription, unix_now,
};

pub(super) enum DeliveryOutcome {
    Taken,
    Missing,
    Retry,
}

pub(crate) const ATTACH_WATCHES: &str = "gateway-attach-client";
const HUB_COMMAND: &str = "hub_command";

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Route {
    pub gateway: String,
    pub station: String,
    pub target: RunTarget,
    pub expires: f64,
}

pub(super) struct Shared {
    relay: Arc<Relay>,
    local: Mutex<HashMap<String, Route>>,
    routes: Mirror<Route>,
}

impl Shared {
    pub(super) fn new(relay: Arc<Relay>) -> Arc<Self> {
        let routes = relay.sealed_mirror_on_demand(ATTACH_WATCHES);
        relay.attach(Arc::new(Sweep {
            relay: Arc::downgrade(&relay),
            due: Mutex::default(),
        }));
        Arc::new(Self {
            relay,
            local: Mutex::default(),
            routes,
        })
    }

    pub(super) async fn open(
        self: &Arc<Self>,
        limits: &UnexAttachLimits,
        station: String,
        target: RunTarget,
        person: String,
        after: Option<u64>,
    ) -> Result<Client, Refused> {
        let shared = Arc::clone(self);
        let limits = limits.clone();
        // If the socket task is cancelled, the setup still finishes and drops the client after
        // the mail write. Detach cannot reach the Station ahead of its Attach.
        tokio::spawn(async move {
            shared.relay.ready().await.map_err(refused)?;
            let id = format!("c-{}", uuid::Uuid::new_v4().simple());
            let stream = stream(&id);
            let route = Route {
                gateway: shared.relay.instance().to_owned(),
                station,
                target,
                expires: 0.0,
            };
            {
                let mut local = crate::relay::locked(&shared.local);
                let attached = local
                    .values()
                    .filter(|slot| slot.target == route.target)
                    .count();
                if !limits.clients.allows(attached + 1) {
                    return Err(Refused::Full);
                }
                local.insert(id.clone(), route.clone());
            }
            let (tx, rx) = mpsc::unbounded_channel();
            let queued = Arc::new(AtomicUsize::new(0));
            let watch = shared.relay.subscribe_attach(
                &stream,
                route.clone(),
                FrameSender {
                    tx: Some(tx),
                    queued: Arc::clone(&queued),
                },
            );
            let mut client = Client {
                shared,
                id,
                route,
                watch: Some(watch),
                rx,
                queued,
                person,
                attached: false,
            };
            client
                .watch
                .as_ref()
                .expect("subscribed")
                .record()
                .await
                .map_err(|_| Refused::Unavailable)?;
            client
                .shared
                .mail(
                    &client.route.station,
                    client.command(HubOp::Attach { after }),
                    limits.queue,
                )
                .await
                .map_err(refused)?;
            client.attached = true;
            Ok(client)
        })
        .await
        .map_err(|_| Refused::Unavailable)?
    }

    async fn mail(
        &self,
        station: &str,
        command: HubCommand,
        queue: Limit,
    ) -> Result<(), RelayError> {
        self.relay
            .send_bounded(
                &post(station),
                &MailBody::HubCommand { command },
                queue.or_max(),
            )
            .await
            .map(|_| ())
    }

    pub(super) async fn submit(
        &self,
        limits: &UnexAttachLimits,
        id: &str,
        person: &str,
        op: HubOp,
        order: Option<u64>,
    ) -> Result<(), Refused> {
        let route = crate::relay::locked(&self.local)
            .get(id)
            .cloned()
            .ok_or(Refused::Gone)?;
        let mut command = HubCommand::new(route.target, id, person, op);
        command.id = order;
        self.mail(&route.station, command, limits.queue)
            .await
            .map_err(refused)
    }

    pub(super) async fn take(
        &self,
        station: &str,
        wait: Duration,
        queue: Limit,
    ) -> Result<Vec<HubCommand>, RelayError> {
        let post = post(station);
        let page = usize::try_from(self.relay.limits().relay.mail_page).unwrap_or(usize::MAX);
        let batch = queue.or_max().min(page);
        let mut commands = Vec::new();
        loop {
            let delay = if commands.is_empty() {
                wait
            } else {
                Duration::ZERO
            };
            match self.relay.take(&post, &[HUB_COMMAND], delay).await {
                Ok(Some(mail)) => {
                    if let MailBody::HubCommand { command } = mail.body {
                        commands.push(command);
                    }
                }
                Ok(None) => break,
                Err(error) if commands.is_empty() => return Err(error),
                Err(error) => {
                    tracing::warn!("an attach command cannot be taken: {error}");
                    break;
                }
            }
            if commands.len() >= batch {
                break;
            }
        }
        Ok(commands)
    }

    pub(super) async fn deliver(
        self: &Arc<Self>,
        delivery: HubDelivery,
    ) -> Result<DeliveryOutcome, RelayError> {
        self.relay.ready().await?;
        let shared = Arc::clone(self);
        tokio::task::spawn_blocking(move || shared.deliver_batch(delivery))
            .await
            .map_err(io::Error::other)?
    }

    fn deliver_batch(&self, delivery: HubDelivery) -> Result<DeliveryOutcome, RelayError> {
        let local = crate::relay::locked(&self.local).clone();
        let broadcasts = delivery.frames.iter().any(|frame| frame.client.is_none());
        let mut recipients = HashMap::new();
        if broadcasts {
            self.routes.sync(&self.relay)?;
            // A watch's expiry is the Registry's time, so it is judged by that clock.
            let now = self.relay.store_now()?;
            for (stream, route) in self.routes.entries() {
                if route.gateway != self.relay.instance()
                    && route.expires > now
                    && route.station == delivery.station
                    && route.target == delivery.target
                    && let Some(id) = stream.strip_prefix("attach:")
                {
                    recipients.insert(id.to_owned(), false);
                }
            }
            for (id, route) in &local {
                if route.station == delivery.station && route.target == delivery.target {
                    recipients.insert(id.clone(), true);
                }
            }
        }
        let mut known = true;
        let mut expired = false;
        for frame in &delivery.frames {
            if let Some(id) = &frame.client {
                match local.get(id) {
                    Some(route) if route.station != delivery.station => known = false,
                    Some(_) => {
                        recipients.insert(id.clone(), true);
                    }
                    None if id.strip_prefix("c-").is_some_and(|uuid| {
                        uuid.len() == 32 && uuid::Uuid::parse_str(uuid).is_ok()
                    }) =>
                    {
                        recipients.insert(id.clone(), false);
                    }
                    None => known = false,
                }
            }
        }
        for (id, here) in recipients {
            let mut payloads = Vec::new();
            for frame in &delivery.frames {
                let targeted = frame.client.as_deref() == Some(id.as_str());
                let broadcast = frame.client.is_none()
                    && local
                        .get(&id)
                        .is_none_or(|route| route.target == delivery.target);
                if targeted || broadcast {
                    payloads.push((
                        targeted,
                        serde_json::to_vec(frame).map_err(io::Error::other)?,
                    ));
                }
            }
            let targeted = payloads.iter().any(|(targeted, _)| *targeted);
            let stream = stream(&id);
            if here {
                let taken = self.relay.deliver_attach_local(
                    &stream,
                    payloads.into_iter().map(|(_, bytes)| bytes).collect(),
                )?;
                known &= !targeted || taken;
            } else {
                match self.relay.deliver_attach_remote(
                    &stream,
                    &delivery.station,
                    &delivery.target,
                    &payloads,
                )? {
                    RemoteDelivery::Taken => {}
                    RemoteDelivery::Missing => known &= !targeted,
                    RemoteDelivery::Expired => expired = true,
                }
            }
        }
        Ok(if expired {
            DeliveryOutcome::Retry
        } else if known {
            DeliveryOutcome::Taken
        } else {
            DeliveryOutcome::Missing
        })
    }
}

fn post(station: &str) -> String {
    format!("hub:{station}")
}

fn stream(client: &str) -> String {
    format!("attach:{client}")
}

fn refused(error: RelayError) -> Refused {
    if matches!(error, RelayError::Full) {
        Refused::Busy
    } else {
        Refused::Unavailable
    }
}

pub(super) struct Client {
    shared: Arc<Shared>,
    pub(super) id: String,
    route: Route,
    watch: Option<Subscription>,
    rx: mpsc::UnboundedReceiver<Vec<u8>>,
    queued: Arc<AtomicUsize>,
    person: String,
    attached: bool,
}

impl Client {
    fn command(&self, op: HubOp) -> HubCommand {
        HubCommand::new(self.route.target.clone(), &self.id, &self.person, op)
    }

    pub(super) async fn next(&mut self) -> Option<HubFrame> {
        let stream = stream(&self.id);
        loop {
            let ttl = self.shared.relay.limits().relay.watch_ttl.0;
            let mut left = self.shared.relay.watch_remaining(&stream, ttl)?;
            if left.is_zero() {
                // A watch that is not renewed (the Registry stalls) ends the attachment only
                // while another gateway is up to relay frames it would then miss; a gateway
                // alone keeps its person and looks again after a watch_ttl.
                if self.shared.relay.others_up() > 0 {
                    return None;
                }
                left = ttl.max(Duration::from_millis(10));
            }
            tokio::select! {
                received = self.rx.recv() => {
                    let bytes = received?;
                    self.queued.fetch_sub(1, Ordering::AcqRel);
                    if let Ok(frame) = serde_json::from_slice(&bytes) {
                        return Some(frame);
                    }
                }
                () = tokio::time::sleep(left) => {}
            }
        }
    }

    pub(super) async fn close(&mut self, person: &str) {
        self.person = person.to_owned();
        if let Some(task) = self.finish() {
            let _ = task.await;
        }
    }

    fn finish(&mut self) -> Option<tokio::task::JoinHandle<()>> {
        let watch = self.watch.take()?;
        crate::relay::locked(&self.shared.local).remove(&self.id);
        let shared = Arc::clone(&self.shared);
        let station = self.route.station.clone();
        let command = self.attached.then(|| self.command(HubOp::Detach));
        let runtime = tokio::runtime::Handle::try_current().ok()?;
        Some(runtime.spawn(async move {
            if let Err(error) = watch.end().await {
                tracing::warn!("an attachment watch cannot be ended: {error}");
            }
            if let Some(command) = command {
                // Release the socket after ending its watch. A full post can be retried while
                // the Station drains it, up to the normal lifetime of a piece of mail.
                tokio::spawn(async move {
                    retry_detach(
                        || shared.relay.limits(),
                        |queue| shared.mail(&station, command.clone(), queue),
                    )
                    .await;
                });
            }
        }))
    }
}

async fn retry_detach<F, Fut>(limits: impl Fn() -> Arc<ai6::UnexLimits>, mut attempt: F)
where
    F: FnMut(Limit) -> Fut,
    Fut: std::future::Future<Output = Result<(), RelayError>>,
{
    let initial = limits();
    let ttl = initial.relay.mail_ttl.0;
    let mut delay = initial.relay.poll.0;
    let send = async move {
        loop {
            let current = limits();
            match attempt(current.attach.queue).await {
                Ok(()) => break,
                Err(RelayError::Full) => {
                    let cap = current.relay.mail_ttl.0;
                    tokio::time::sleep(delay.min(cap)).await;
                    delay = delay
                        .max(Duration::from_millis(1))
                        .saturating_mul(2)
                        .min(cap);
                }
                Err(error) => {
                    tracing::warn!("an attach detach command cannot be mailed: {error}");
                    break;
                }
            }
        }
    };
    let _ = tokio::time::timeout(ttl, send).await;
}

impl Drop for Client {
    fn drop(&mut self) {
        self.finish();
    }
}

pub(crate) struct FrameSender {
    tx: Option<mpsc::UnboundedSender<Vec<u8>>>,
    queued: Arc<AtomicUsize>,
}

impl FrameSender {
    pub(crate) fn close(&mut self) {
        self.tx = None;
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.tx.is_none()
    }

    pub(crate) fn push(&mut self, frame: Vec<u8>, backlog: Limit) -> bool {
        let Some(tx) = &self.tx else {
            return false;
        };
        if backlog.allows(self.queued.load(Ordering::Acquire) + 1) {
            self.queued.fetch_add(1, Ordering::AcqRel);
            if tx.send(frame).is_ok() {
                return true;
            }
            self.queued.fetch_sub(1, Ordering::AcqRel);
        }
        self.tx = None;
        false
    }
}

struct Sweep {
    relay: Weak<Relay>,
    due: Mutex<Option<Instant>>,
}

impl Driver for Sweep {
    fn every(&self, limits: &UnexRelayLimits) -> Duration {
        limits.resync.0
    }
    fn due(&self) -> &Mutex<Option<Instant>> {
        &self.due
    }
    fn wants(&self, _: Option<&ai6::RelayHeads>) -> bool {
        false
    }
    fn poll(&self, _: &dyn RegistryBackend, _: usize) -> io::Result<bool> {
        Ok(false)
    }

    fn resync(&self, registry: &dyn RegistryBackend) -> io::Result<()> {
        let Some(relay) = self.relay.upgrade() else {
            return Ok(());
        };
        let cutoff = unix_now() - relay.limits().relay.watch_ttl.0.as_secs_f64();
        let expired: HashMap<_, _> = registry
            .factor_documents(ATTACH_WATCHES)?
            .into_iter()
            .filter(|(key, text)| {
                relay
                    .open_doc(ATTACH_WATCHES, key, text)
                    .and_then(|plain| serde_json::from_str::<Route>(&plain).ok())
                    .is_some_and(|route| route.expires < cutoff)
            })
            .collect();
        if !expired.is_empty() {
            registry.factor_retain(ATTACH_WATCHES, &mut |key, text| {
                expired.get(key).is_none_or(|seen| seen != text)
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn detach_retries_back_off_exponentially_up_to_mail_ttl() {
        let mut unex = ai6::UnexLimits::default();
        unex.relay.poll = ai6::Seconds(Duration::from_millis(20));
        unex.relay.mail_ttl = ai6::Seconds(Duration::from_millis(500));
        let unex = Arc::new(unex);

        let attempts = Arc::new(AtomicUsize::new(0));
        retry_detach(
            || Arc::clone(&unex),
            |_| {
                attempts.fetch_add(1, Ordering::Relaxed);
                std::future::ready(Err(RelayError::Full))
            },
        )
        .await;
        // 20 + 40 + 80 + 160 + 320 exceeds 500 ms after 5 tries (versus ~25 at a flat 20 ms poll).
        let count = attempts.load(Ordering::Relaxed);
        assert!(
            count <= 6,
            "expected exponential backoff (<= 6 tries in 500 ms), got {count}"
        );
    }
}
