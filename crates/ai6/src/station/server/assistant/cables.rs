//! The cables a Desk opens for a run and how it decides on them.

use super::*;

impl Desk {
    /// With Cable grants, serves the conversation its Cable endpoint, as a further server of
    /// `mode` reached through `environment`; `None` without grants.
    #[cfg(feature = "cables-mcp")]
    pub(super) async fn open_cables(
        &self,
        job: &AssistantJob,
        agent: &str,
        mode: &mut AssistantMode,
        environment: &mut BTreeMap<String, String>,
        flags: &Arc<Flags>,
    ) -> Result<Option<Arc<AssistantEndpoint>>, String> {
        let Some(person) = job.person_id.clone().filter(|_| !job.cables.is_empty()) else {
            return Ok(None);
        };
        let (outbox, station, conversation) = (
            self.outbox.clone(),
            self.state.station_id.clone(),
            job.conversation_id.clone(),
        );
        let reporter = Arc::new(move |event: AssistantEvent| {
            outbox.send(AssistantReport {
                route: None,
                run: None,
                station_id: station.clone(),
                conversation_id: conversation.clone(),
                job_id: None,
                run_id: None,
                events: vec![event],
            });
        });
        let endpoint = AssistantEndpoint::start(
            self.state.cables.clone(),
            self.state.intake.clone(),
            AssistantIdentity {
                agent: agent.to_owned(),
                station: self.state.station_id.clone(),
                conversation: job.conversation_id.clone(),
                run: format!("assistant-{}", conversation_digest(&job.conversation_id)),
                person,
            },
            job.cables.clone(),
            &(self.tables)().1,
            reporter,
            Arc::new(ExportsGate(self.exports.clone())),
            // A job with a new token starts the harness again, and this with it; a turn that
            // outlasts the job's token keeps it until the turn ends or the person stops it.
            job.token_expires_at,
            {
                let flags = flags.clone();
                Arc::new(move || {
                    flags.busy.load(Ordering::Acquire)
                        && !flags.interrupting.load(Ordering::Acquire)
                })
            },
        )
        .await
        .map_err(|error| format!("the conversation's Cable endpoint did not start: {error}"))?;
        endpoint.add_environment(environment);
        *mode = std::mem::replace(mode, AssistantMode::moneypenny()).cables();
        if let Some(earlier) = self
            .left_held
            .lock()
            .ok()
            .and_then(|mut left| left.remove(&job.conversation_id))
        {
            endpoint.adopt_held(&earlier);
        }
        Ok(Some(Arc::new(endpoint)))
    }

    #[cfg(feature = "cables-mcp")]
    pub(super) fn cables_of(&self, conversation: &str) -> Option<Arc<AssistantEndpoint>> {
        let running = self
            .live
            .lock()
            .ok()?
            .get(conversation)
            .and_then(|live| live.cables.clone());
        running.or_else(|| self.left_held.lock().ok()?.get(conversation).cloned())
    }

    /// Forgets the endpoints with nothing left to decide; each is otherwise kept for the Cables'
    /// time limit, however long no job comes.
    #[cfg(feature = "cables-mcp")]
    pub(super) fn sweep_left_held(&self) {
        if let Ok(mut left) = self.left_held.lock() {
            left.retain(|_, endpoint| endpoint.holds_cables());
        }
    }

    /// Sends or drops the Cable the conversation's endpoint holds for the person; a confirm
    /// that sends nothing is refused with the reason.
    pub(super) async fn decide_cable(&self, job: &AssistantJob) -> Result<(), String> {
        #[cfg(feature = "cables-mcp")]
        {
            let cables = self.cables_of(&job.conversation_id);
            if let Some(decision) = job.cable_discard.clone() {
                if let Some(cables) = cables {
                    cables.discard(&decision.id);
                }
                self.sweep_left_held();
                return Ok(());
            }
            let (Some(cables), Some(decision)) = (cables, job.cable_confirm.clone()) else {
                return Err(
                    "nothing is held here: the Cable was sent, dropped or expired, or the \
                     Station restarted, which drops what it holds; nothing was sent"
                        .to_owned(),
                );
            };
            // Universal Exports gives up on a confirmation that waited this long.
            if job.token_expires_at <= unix_now() {
                return Err("the confirmation came too late; nothing was sent".to_owned());
            }
            let sent = tokio::task::spawn_blocking(move || cables.confirm(&decision))
                .await
                .map_err(|error| error.to_string())?
                .map(|_| ());
            self.sweep_left_held();
            sent
        }
        #[cfg(not(feature = "cables-mcp"))]
        {
            if job.cable_discard.is_some() {
                return Ok(());
            }
            Err("this Station serves no Cables".to_owned())
        }
    }
}
