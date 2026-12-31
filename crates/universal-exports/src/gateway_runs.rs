//! The Gateway's record of Runs and Missions: registering, sequencing, ingesting events, attach tokens and agent input.

use super::*;
use crate::run_share::{SizeNote, unix_now};

impl Gateway {
    /// Registers one active Run after authenticating the Station. The Run belongs to no Station
    /// in particular: see [`register_run_for`](Self::register_run_for).
    pub async fn register_run(
        &self,
        station_token: &str,
        operation_id: OperationId,
        mission_id: MissionId,
        run_id: RunId,
    ) -> Result<(), GatewayError> {
        self.register_run_for(station_token, operation_id, mission_id, run_id, None)
            .await
    }

    /// Registers one active Run held by `station`, so the input typed into it goes to that
    /// Station alone. A Run registered by one Station is not registered by another (`Conflict`);
    /// one registered with no Station takes the first that names itself.
    pub async fn register_run_for(
        &self,
        station_token: &str,
        operation_id: OperationId,
        mission_id: MissionId,
        run_id: RunId,
        station: Option<&str>,
    ) -> Result<(), GatewayError> {
        self.register_run_as(
            station_token,
            &StationCaller::Shared,
            operation_id,
            mission_id,
            run_id,
            station,
        )
        .await
    }

    pub(super) async fn register_run_as(
        &self,
        station_token: &str,
        caller: &StationCaller,
        operation_id: OperationId,
        mission_id: MissionId,
        run_id: RunId,
        station: Option<&str>,
    ) -> Result<(), GatewayError> {
        self.authenticate_station(station_token)?;
        if let StationCaller::Station { id, .. } = caller
            && self
                .mission_held_by_another(&mission_id, &run_id, id)
                .await?
        {
            return Err(GatewayError::Forbidden);
        }
        let may_claim = matches!(caller, StationCaller::Shared);
        // The Registry holds the one registration of a Run, whichever gateway it came to.
        if self.shared.is_some() {
            self.serve_history();
            self.register_shared(&run_id, &operation_id, &mission_id, station, may_claim)
                .await?;
        }
        let mut inner = self.inner.lock().await;
        if let Some(record) = inner.runs.get_mut(&run_id) {
            if record.operation_id != operation_id || record.mission_id != mission_id {
                return Err(GatewayError::Conflict);
            }
            match (&record.station, station) {
                (Some(held), Some(named)) if held != named => return Err(GatewayError::Conflict),
                (None, Some(_)) if !may_claim && self.shared.is_none() => {
                    return Err(GatewayError::Conflict);
                }
                (None, Some(named)) => record.station = Some(named.to_owned()),
                _ => {}
            }
            return Ok(());
        }
        if inner.runs.len() >= self.config.limits.max_runs {
            return Err(GatewayError::Conflict);
        }
        inner.runs.insert(
            run_id.clone(),
            RunRecord::new(
                operation_id,
                mission_id,
                station.map(str::to_owned),
                self.config.limits.fanout_capacity,
            ),
        );
        Ok(())
    }

    /// Returns the next event cursor for an authenticated registered Run.
    pub async fn next_sequence(
        &self,
        station_token: &str,
        run_id: &RunId,
    ) -> Result<u64, GatewayError> {
        self.authenticate_station(station_token)?;
        self.ensure_run(run_id).await?;
        // A gateway that did not ingest the latest frames learns the lifecycle ones from the Registry.
        let known = match &self.shared {
            Some(share) => share
                .runs
                .peek(run_id.as_str(), |doc| doc.high)
                .unwrap_or(0),
            None => 0,
        };
        let inner = self.inner.lock().await;
        let run = inner.runs.get(run_id).ok_or(GatewayError::NotFound)?;
        run.last_sequence
            .max(known)
            .checked_add(1)
            .ok_or(GatewayError::Conflict)
    }

    /// Returns the Runs, their latest lifecycle states and the Agent of each one's
    /// Mission.
    ///
    /// The Registry's Run records say what ended or is waiting to be checked, which no
    /// Station sends again after the gateway restarts; the lifecycle frames received since say
    /// what is happening now and win while their sequence is above zero, unless the record has
    /// closed. Records past `[gateway] board_runs`, the least recently updated, are left out.
    pub async fn board_runs(&self) -> Vec<BoardRun> {
        let (mut live, briefs) = {
            let mut inner = self.inner.lock().await;
            // What the other gateways registered and published is listed with this one's, and what
            // was ended at one is gone from all.
            let (shared_runs, _ended) = self.board_shared(&mut inner);
            let mut briefs: HashMap<(String, String), String> = self
                .briefs_shared()
                .into_iter()
                .filter_map(|(key, brief)| Some((key, brief.agent_id?)))
                .collect();
            briefs.extend(
                inner
                    .missions
                    .iter()
                    .filter_map(|((operation, mission), brief)| {
                        Some((
                            (operation.to_string(), mission.to_string()),
                            brief.agent_id.clone()?,
                        ))
                    }),
            );
            let mut live: BTreeMap<String, BoardRun> = inner
                .runs
                .iter()
                .map(|(run_id, run)| {
                    let operation_id = run.operation_id.to_string();
                    let mission_id = run.mission_id.to_string();
                    let agent = briefs
                        .get(&(operation_id.clone(), mission_id.clone()))
                        .cloned();
                    (
                        run_id.to_string(),
                        BoardRun {
                            operation_id,
                            mission_id,
                            run_id: run_id.to_string(),
                            state: run.lifecycle_state.clone(),
                            reason: run.lifecycle_reason.clone(),
                            sequence: run.lifecycle_sequence,
                            updated_at: run.lifecycle_at,
                            exposure: Vec::new(),
                            station_id: None,
                            number: None,
                            agent,
                            attention: None,
                        },
                    )
                })
                .collect();
            for (run_id, mut shared_run) in shared_runs {
                shared_run.agent = briefs
                    .get(&(
                        shared_run.operation_id.clone(),
                        shared_run.mission_id.clone(),
                    ))
                    .cloned();
                match live.get_mut(&run_id) {
                    // The newer lifecycle event, wherever it was ingested.
                    Some(held) if shared_run.sequence > held.sequence => {
                        held.state = shared_run.state;
                        held.reason = shared_run.reason;
                        held.sequence = shared_run.sequence;
                        held.updated_at = shared_run.updated_at;
                    }
                    Some(_) => {}
                    None => {
                        live.insert(run_id, shared_run);
                    }
                }
            }
            (live, briefs)
        };
        let keep = self.config.unex().gateway.board_runs.or_max();
        // Each Mission's latest Run a provider has named, and the earlier Runs live frames name:
        // what they are of is told only by comparing the two.
        let named: Vec<String> = live.keys().cloned().collect();
        let recorded = match self.registry.clone() {
            Some(registry) => tokio::task::spawn_blocking(move || -> std::io::Result<_> {
                let mut found = registry.find_runs(&ai6::RunQuery::new().provided().latest())?;
                found.extend(registry.find_runs(&ai6::RunQuery::new().providers(named))?);
                found.sort_by(|left, right| left.id.cmp(&right.id));
                found.dedup_by(|left, right| left.id == right.id);
                Ok(found)
            })
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default(),
            None => Vec::new(),
        };
        // A Mission is listed once, by its latest Run: a Run a later one supersedes (a resume or
        // a redispatch) is history, whatever state it last reported, and its live frames are
        // dropped with it.
        let mut latest = HashMap::<String, (ai6::RunRecord, String)>::new();
        let mut superseded = HashSet::<String>::new();
        for record in recorded {
            let Some(provider) = record.provider_id.clone() else {
                continue;
            };
            match latest.get_mut(&record.mission_id) {
                Some(held) if held.0.number > record.number => {
                    superseded.insert(provider);
                }
                Some(held) => {
                    superseded.insert(std::mem::replace(held, (record, provider)).1);
                }
                None => {
                    latest.insert(record.mission_id.clone(), (record, provider));
                }
            }
        }
        for (_, provider) in latest.values() {
            superseded.remove(provider);
        }
        live.retain(|provider, _| !superseded.contains(provider));
        let mut recorded: Vec<(ai6::RunRecord, String)> = latest.into_values().collect();
        recorded.sort_by(|(left, _), (right, _)| {
            record_updated_at(right)
                .partial_cmp(&record_updated_at(left))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| left.id.cmp(&right.id))
        });
        let mut runs = Vec::new();
        for (record, provider) in recorded {
            let overlaid = live.remove(&provider);
            if runs.len() >= keep && overlaid.is_none() {
                continue;
            }
            let Some(operation_id) = record
                .operation
                .clone()
                .or_else(|| overlaid.as_ref().map(|live| live.operation_id.clone()))
                .or_else(|| {
                    briefs
                        .keys()
                        .find(|(_, mission)| *mission == record.mission_id)
                        .map(|(operation, _)| operation.clone())
                })
            else {
                continue;
            };
            let agent = briefs
                .get(&(operation_id.clone(), record.mission_id.clone()))
                .cloned();
            let from_record = board_run_from_record(&record, operation_id, agent);
            runs.push(match overlaid {
                Some(frames) if frames.sequence > 0 && !record.status.is_closed() => BoardRun {
                    exposure: from_record.exposure,
                    station_id: from_record.station_id,
                    number: from_record.number,
                    ..frames
                },
                _ => from_record,
            });
        }
        // Runs the Registry has not recorded (yet), or has no Registry for.
        runs.extend(live.into_values());
        for run in &mut runs {
            run.attention = attention::run_attention(run.state.as_deref(), run.reason.as_deref());
        }
        runs.sort_by(|left, right| {
            (&left.operation_id, &left.mission_id, &left.run_id).cmp(&(
                &right.operation_id,
                &right.mission_id,
                &right.run_id,
            ))
        });
        runs
    }

    /// Returns registered Missions grouped by Station with their Runs.
    pub async fn board_missions(&self) -> Vec<BoardMission> {
        self.enrich_missions(group_missions(self.board_runs().await))
            .await
    }

    /// Forgets the live Runs and the published brief of a Mission whose records were deleted, so
    /// the board stops listing them.
    pub(crate) async fn forget_mission(&self, operation: &str, mission: &str) {
        let mut inner = self.inner.lock().await;
        inner.runs.retain(|_, run| {
            run.operation_id.as_str() != operation || run.mission_id.as_str() != mission
        });
        inner
            .missions
            .retain(|(station, id), _| station.as_str() != operation || id.as_str() != mission);
        drop(inner);
        self.end_mission(operation, mission).await;
    }

    pub(super) async fn publish_mission_brief(
        &self,
        station_token: &str,
        operation_id: OperationId,
        mission_id: MissionId,
        brief: LaunchManifest,
    ) -> Result<(), GatewayError> {
        self.authenticate_station(station_token)?;
        if self.shared.is_some()
            && let Err(error) = self.note_brief(&operation_id, &mission_id, &brief).await
        {
            // The other gateways show the brief a little later or not at all; the Run is registered.
            tracing::warn!("a Mission's brief was not kept for the other gateways: {error}");
        }
        let mut inner = self.inner.lock().await;
        // AI6 is authoritative: a resumed operation can publish a refreshed manifest.
        inner.missions.insert((operation_id, mission_id), brief);
        Ok(())
    }

    pub(super) async fn enrich_missions(
        &self,
        mut missions: Vec<BoardMission>,
    ) -> Vec<BoardMission> {
        {
            let inner = self.inner.lock().await;
            for mission in &mut missions {
                mission.brief = self.brief_of(&inner, &mission.operation_id, &mission.mission_id);
            }
        }
        if let Some(registry) = self.registry.clone() {
            let roster = self.roster.clone();
            missions = tokio::task::spawn_blocking(move || {
                let shown = missions.iter().map(|mission| mission.mission_id.as_str());
                let records = registry
                    .find_runs(&ai6::RunQuery::new().missions(shown))
                    .unwrap_or_default();
                let mut by_mission = HashMap::<String, Vec<ai6::RunRecord>>::new();
                for record in &records {
                    by_mission
                        .entry(record.mission_id.clone())
                        .or_default()
                        .push(record.clone());
                }
                let roster = roster.as_deref().and_then(crate::roster::roster_of);
                let waits =
                    ai6::RunWaits::new(registry.as_ref(), unix_now()).roster(roster.as_ref());
                let mut attempts = runs_by_mission(records);
                for mission in &mut missions {
                    mission.wait = by_mission
                        .get(&mission.mission_id)
                        .and_then(|runs| waits.of(runs));
                    mission.usage = registry
                        .mission_usage(Some(&mission.operation_id), &mission.mission_id)
                        .ok()
                        .flatten();
                    mission.history = attempts.remove(&mission.mission_id).unwrap_or_default();
                    mission.disposition = disposition_of(
                        registry.as_ref(),
                        &mission.operation_id,
                        &mission.mission_id,
                    );
                    mission.conversation_tokens =
                        conversation_tokens(&mission.history, mission.usage.as_ref());
                    if let Ok(Some(found)) = registry.resolve_mission(&mission.mission_id)
                        && found.mission_id == mission.mission_id
                    {
                        mission.handle = found.handle;
                    }
                    if let Some(brief) = &mut mission.brief
                        && brief.prompt.is_empty()
                        && let Ok(Some(filed)) = registry.filed_brief(&mission.mission_id)
                        && filed.brief.operation.as_deref() == Some(mission.operation_id.as_str())
                    {
                        brief.prompt = filed.brief.prompt();
                    }
                }
                missions
            })
            .await
            .unwrap_or_default();
        }
        missions
    }

    /// Encodes and publishes one lifecycle event for a registered Run.
    pub async fn publish_lifecycle(
        &self,
        station_token: &str,
        event: LifecycleEvent,
    ) -> Result<(), GatewayError> {
        let (schema, value) = lifecycle_frames(&event).map_err(|_| GatewayError::InvalidFrame)?;
        self.ingest(station_token, &event.run_id, 0, schema).await?;
        self.ingest(station_token, &event.run_id, event.sequence, value)
            .await
    }

    /// Encodes and publishes raw terminal output without requiring the Station to encode guatiao.
    pub async fn publish_terminal_output(
        &self,
        station_token: &str,
        run_id: RunId,
        sequence: u64,
        bytes: Vec<u8>,
    ) -> Result<(), GatewayError> {
        let terminal =
            TerminalData::new(run_id.clone(), sequence, TerminalDirection::Output, bytes)
                .map_err(|_| GatewayError::TooLarge)?;
        let (schema, value) = terminal_frames(&terminal).map_err(|_| GatewayError::InvalidFrame)?;
        self.ingest(station_token, &run_id, 0, schema).await?;
        self.ingest(station_token, &run_id, sequence, value).await
    }

    /// Records the size of a Run's terminal, and tells it to the Run's viewers: now, and to
    /// each as it attaches.
    ///
    /// # Errors
    ///
    /// The token is not the Station's, a dimension is zero or the Run is unknown.
    pub async fn publish_terminal_size(
        &self,
        station_token: &str,
        run_id: &RunId,
        columns: u16,
        rows: u16,
    ) -> Result<(), GatewayError> {
        self.authenticate_station(station_token)?;
        if columns == 0 || rows == 0 {
            return Err(GatewayError::InvalidFrame);
        }
        self.ensure_run(run_id).await?;
        let note = {
            let mut inner = self.inner.lock().await;
            let run = inner.runs.get_mut(run_id).ok_or(GatewayError::NotFound)?;
            let size = SizeNote {
                columns,
                rows,
                at: unix_now(),
            };
            run.resize(run_id, size);
            self.sharing().map(|(relay, _)| {
                let mut note = run.ingest_doc(relay.instance());
                note.size = run.size;
                note
            })
        };
        if let Some(note) = note {
            self.note_ingest(run_id, note, None).await?;
        }
        Ok(())
    }

    /// The most terminal output that fits one frame of `run_id` at any sequence, and that the
    /// wire contract allows: what a Station is told, so that it splits longer output itself.
    pub fn terminal_bytes(&self, run_id: &RunId) -> usize {
        let header = TerminalData::new(
            run_id.clone(),
            u64::MAX,
            TerminalDirection::Output,
            Vec::new(),
        )
        .ok()
        .and_then(|empty| terminal_frames(&empty).ok())
        .map_or(usize::MAX, |(_, frame)| {
            frame.len().saturating_add(LENGTH_GROWTH)
        });
        self.config
            .limits
            .max_frame_bytes
            .saturating_sub(header)
            .min(ai6_diptel::MAX_TERMINAL_BYTES)
    }

    /// Mints an opaque, short-lived, single-use token for an existing Run.
    pub async fn issue_attach_token(
        &self,
        station_token: &str,
        grant: AttachGrant,
    ) -> Result<String, GatewayError> {
        self.authenticate_station(station_token)?;
        self.store_attach_token(grant).await
    }

    pub(super) async fn store_attach_token(
        &self,
        grant: AttachGrant,
    ) -> Result<String, GatewayError> {
        if self.shared.is_some() {
            return self.store_attach_token_shared(grant).await;
        }
        let mut inner = self.inner.lock().await;
        let run = inner
            .runs
            .get(&grant.run_id)
            .ok_or(GatewayError::NotFound)?;
        if run.operation_id != grant.operation_id || run.mission_id != grant.mission_id {
            return Err(GatewayError::Forbidden);
        }
        prune_expired(&mut inner);
        if inner.attach_tokens.len() + inner.connection_tickets.len()
            >= pending_credential_capacity(&self.config)
        {
            return Err(GatewayError::Conflict);
        }
        let token = new_secret();
        inner.attach_tokens.insert(
            token.clone(),
            TimedGrant {
                grant,
                expires: Instant::now() + self.config.attach_token_ttl(),
            },
        );
        Ok(token)
    }

    /// Exchanges an attach token for a cookie-only, one-connection ticket.
    pub async fn exchange_attach_token(&self, token: &str) -> Result<String, GatewayError> {
        if self.shared.is_some() {
            return self.exchange_attach_token_shared(token).await;
        }
        let mut inner = self.inner.lock().await;
        prune_expired(&mut inner);
        if inner.attach_tokens.len() + inner.connection_tickets.len()
            >= pending_credential_capacity(&self.config)
        {
            return Err(GatewayError::Conflict);
        }
        let timed = inner
            .attach_tokens
            .remove(token)
            .ok_or(GatewayError::InvalidCredential)?;
        let ticket = new_secret();
        inner.connection_tickets.insert(ticket.clone(), timed);
        Ok(ticket)
    }

    /// Consumes a connection ticket and grants one bounded viewer slot.
    ///
    /// The returned replay starts with the latest schema announcement for each
    /// channel, followed by scrollback newer than `after_sequence`. Where that scrollback starts
    /// later than `after_sequence` or skips a sequence, a [`TerminalGap`](ai6_diptel::TerminalGap)
    /// says so, ahead of the frame after it.
    pub async fn attach(
        &self,
        run_id: &RunId,
        ticket: &str,
        after_sequence: u64,
    ) -> Result<Attachment, GatewayError> {
        let timed = if self.shared.is_some() {
            self.take_ticket_shared(ticket).await?
        } else {
            let mut inner = self.inner.lock().await;
            prune_expired(&mut inner);
            inner
                .connection_tickets
                .remove(ticket)
                .ok_or(GatewayError::InvalidCredential)?
        };
        if &timed.grant.run_id != run_id {
            return Err(GatewayError::Forbidden);
        }
        self.open_attachment(timed, after_sequence).await
    }

    /// Validates and records a Station-originated guatiao frame, then fans it out.
    pub async fn ingest(
        &self,
        station_token: &str,
        run_id: &RunId,
        sequence: u64,
        frame: Vec<u8>,
    ) -> Result<(), GatewayError> {
        self.authenticate_station(station_token)?;
        if frame.len() > self.config.limits.max_frame_bytes {
            return Err(GatewayError::TooLarge);
        }
        // A Run registered at another gateway is this one's to take frames of too.
        self.ensure_run(run_id).await?;
        let mut inner = self.inner.lock().await;
        let ingested = self.ingest_locked(&mut inner, run_id, sequence, frame.clone())?;
        let note = self.sharing().and_then(|(relay, share)| {
            let version = share.runs.version();
            let announced = share.runs.peek(run_id.as_str(), |doc| {
                doc.ingest
                    .iter()
                    .any(|instance| instance == relay.instance())
            });
            let run = inner.runs.get_mut(run_id)?;
            if announced == Some(true) {
                run.announced = None;
            }
            let reannounce = announced != Some(true) && run.announced != Some(version);
            if !reannounce && ingested.schema.is_none() && !ingested.lifecycle {
                return None;
            }
            Some((version, run.ingest_doc(relay.instance())))
        });
        drop(inner);
        if let Some(relay) = &self.relay {
            // Offered to the gateways that show the Run; written to the Registry only while one does.
            if ingested.value {
                relay.publish(&run_share::stream_of(run_id.as_str()), sequence, frame);
            }
            if let Some((version, note)) = note {
                self.note_ingest(run_id, note, ingested.schema).await?;
                if let Some(run) = self.inner.lock().await.runs.get_mut(run_id) {
                    run.announced = Some(version);
                }
            }
        }
        if let Some(transition) = ingested.transition {
            timeline::record_transition(self, transition).await;
        }
        Ok(())
    }

    /// Validates, records and fans out one frame; says what it made of the Run.
    fn ingest_locked(
        &self,
        inner: &mut Inner,
        run_id: &RunId,
        sequence: u64,
        frame: Vec<u8>,
    ) -> Result<Ingested, GatewayError> {
        let hold = inner.runs.get(run_id).and_then(|run| self.hold_for(run));
        let run = inner.runs.get_mut(run_id).ok_or(GatewayError::NotFound)?;
        let mut receiver = guatiao::value::wire::channel::Receiver::new();
        for schema in run.schemas.values() {
            receiver
                .accept(schema)
                .map_err(|_| GatewayError::InvalidFrame)?;
        }
        let received = receiver
            .accept(&frame)
            .map_err(|_| GatewayError::InvalidFrame)?;
        let channel = match received {
            guatiao::value::wire::channel::Received::Schema(channel) => channel,
            guatiao::value::wire::channel::Received::Value { channel, .. } => channel,
            guatiao::value::wire::channel::Received::Closed(channel) => channel,
        };
        if !matches!(channel, 1 | 2) {
            return Err(GatewayError::InvalidFrame);
        }
        let is_value = matches!(
            &received,
            guatiao::value::wire::channel::Received::Value { .. }
        );
        if (is_value && (sequence == 0 || sequence <= run.last_sequence))
            || (!is_value && sequence != 0)
        {
            return Err(GatewayError::Conflict);
        }
        if matches!(
            &received,
            guatiao::value::wire::channel::Received::Schema(_)
        ) && run.schemas.get(&channel) == Some(&frame)
        {
            return Ok(Ingested::default());
        }
        match &received {
            guatiao::value::wire::channel::Received::Value { channel: 1, value } => {
                validate_lifecycle_value(
                    value,
                    &run.operation_id,
                    &run.mission_id,
                    run_id,
                    sequence,
                )?
            }
            guatiao::value::wire::channel::Received::Value { channel: 2, value } => {
                validate_terminal_output(
                    value,
                    run_id,
                    sequence,
                    self.config.limits.max_frame_bytes,
                )?
            }
            _ => {}
        }
        let lifecycle_state = match &received {
            guatiao::value::wire::channel::Received::Value { channel: 1, value } => {
                let map: &Map = value.try_as_ref().ok_or(GatewayError::InvalidFrame)?;
                let reason = match map.get("reason") {
                    Some(reason) => Some(
                        <&str>::try_from(reason)
                            .ok()
                            .filter(|reason| ai6_diptel::valid_reason(reason))
                            .ok_or(GatewayError::InvalidFrame)?
                            .to_owned(),
                    ),
                    None => None,
                };
                Some((read_text(map, "state")?.to_owned(), reason))
            }
            _ => None,
        };
        let mut schema = None;
        let lifecycle = lifecycle_state.is_some();
        match received {
            guatiao::value::wire::channel::Received::Schema(_) => {
                run.schemas.insert(channel, frame.clone());
                schema = Some(channel);
            }
            guatiao::value::wire::channel::Received::Closed(_) => {
                run.schemas.remove(&channel);
            }
            guatiao::value::wire::channel::Received::Value { .. } => {}
        }
        let mut transition = None;
        if is_value {
            if let Some((state, reason)) = lifecycle_state {
                let at = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0.0, |elapsed| elapsed.as_secs_f64());
                // A repeated state is a re-publication, not a transition.
                if run.lifecycle_state.as_deref() != Some(state.as_str()) {
                    transition = Some(timeline::Transition {
                        operation: run.operation_id.to_string(),
                        mission: run.mission_id.to_string(),
                        run: run_id.to_string(),
                        state: state.clone(),
                        station: None,
                        at,
                    });
                }
                run.lifecycle_state = Some(state);
                run.lifecycle_reason = reason;
                run.lifecycle_sequence = sequence;
                run.lifecycle_at = Some(at);
            }
            // Held in sequence order beside the frames of other gateways, and told to the viewers
            // in that order: a viewer past a gap's start ignores it, so there is no need to know
            // here what each has seen.
            run.insert(sequence, frame, self.config.limits.scrollback_events);
            run.release(run_id, hold, Instant::now())?;
        } else {
            let _ = run.events.send(frame);
        }
        if let Some(transition) = &mut transition {
            transition.station = inner
                .missions
                .iter()
                .find(|((operation, mission), _)| {
                    operation.as_str() == transition.operation
                        && mission.as_str() == transition.mission
                })
                .map(|(_, brief)| brief.station_id.clone());
        }
        Ok(Ingested {
            transition,
            value: is_value,
            schema,
            lifecycle,
        })
    }

    /// Queues one browser frame for the Station after confirming an active write lease.
    pub async fn submit_input(
        &self,
        run_id: &RunId,
        connection_id: &str,
        frame: Vec<u8>,
    ) -> Result<(), GatewayError> {
        if frame.len() > self.config.limits.max_frame_bytes {
            return Err(GatewayError::TooLarge);
        }
        let input_sequence = validate_input_frame(run_id, &frame)?;
        let mut inner = self.inner.lock().await;
        let now = Instant::now();
        let connection = inner
            .connections
            .get(connection_id)
            .ok_or(GatewayError::InvalidCredential)?;
        if &connection.run_id != run_id
            || connection.mode != AttachMode::Write
            || connection.expires <= now
        {
            return Err(GatewayError::Forbidden);
        }
        if input_sequence <= connection.last_input_sequence {
            return Err(GatewayError::Conflict);
        }
        if let Some(run) = inner.runs.get(run_id)
            && !run
                .lease
                .as_ref()
                .is_some_and(|lease| lease.connection_id == connection_id && lease.expires > now)
        {
            return Err(GatewayError::Forbidden);
        }
        let connection = inner
            .connections
            .get_mut(connection_id)
            .ok_or(GatewayError::InvalidCredential)?;
        if now.duration_since(connection.input_window_started) >= Duration::from_secs(1) {
            connection.input_window_started = now;
            connection.input_window_count = 0;
        }
        if connection.input_window_count >= self.config.limits.max_input_frames_per_second {
            return Err(GatewayError::Backpressure);
        }
        connection.input_window_count += 1;
        connection.last_input_sequence = input_sequence;
        let run = inner.runs.get(run_id).ok_or(GatewayError::NotFound)?;
        let body = relay::MailBody::AgentInput {
            operation: run.operation_id.to_string(),
            mission: run.mission_id.to_string(),
            run: run_id.to_string(),
            frame,
        };
        let held = run.station.clone();
        drop(inner);
        // The Station may have named itself at another gateway since this one took its copy.
        let named = match (held, &self.shared) {
            (None, Some(share)) => share
                .runs
                .peek(run_id.as_str(), |doc| doc.station.clone())
                .flatten(),
            (held, _) => held,
        };
        // A Run no Station is known to hold has nobody to take what is typed into it.
        let Some(station) = named else {
            return Err(GatewayError::NoStation);
        };
        let post = format!("{INPUT_POST}{station}");
        if !self.station_reachable(&station).await {
            return Err(GatewayError::StationAway);
        }
        let relay = self.relay.as_ref().ok_or_else(|| {
            tracing::warn!("terminal input needs a Registry to be mailed through");
            GatewayError::InvalidConfiguration
        })?;
        // The Station that holds the Run takes it, at whichever gateway its link or poll is.
        let most = self.config.limits.input_queue_capacity;
        match relay.send_bounded(&post, &body, most).await {
            Ok(_) => Ok(()),
            Err(relay::RelayError::Full) => Err(GatewayError::Backpressure),
            Err(
                error @ (relay::RelayError::NoKey
                | relay::RelayError::KeyMismatch(_)
                | relay::RelayError::Unavailable(_)),
            ) => {
                tracing::warn!("terminal input cannot be mailed: {error}");
                Err(GatewayError::InvalidConfiguration)
            }
            Err(error) => {
                tracing::warn!("terminal input cannot be mailed: {error}");
                Err(GatewayError::Backpressure)
            }
        }
    }

    /// Releases a viewer slot and its write lease when a socket closes.
    pub async fn disconnect(&self, attachment: Attachment) {
        self.disconnect_connection(&attachment.run_id, &attachment.connection_id)
            .await;
    }

    /// Releases an active connection by its non-secret internal handle.
    pub async fn disconnect_connection(&self, run_id: &RunId, connection_id: &str) {
        self.close_connection(run_id, connection_id).await;
    }

    /// Waits for the next terminal input of a Run no Station is known to hold: for a caller that
    /// serves those.
    pub async fn receive_agent_input(&self) -> Option<AgentInput> {
        loop {
            if let Some(input) = self
                .receive_agent_input_within(Duration::from_secs(3_600))
                .await
            {
                return Some(input);
            }
        }
    }

    /// Waits at most `wait` for the next input of a Run no Station is known to hold; `None` when
    /// none came.
    pub async fn receive_agent_input_within(&self, wait: Duration) -> Option<AgentInput> {
        self.receive_agent_input_from(None, wait).await
    }

    /// Waits at most `wait` for the next input of a Run `station` registered; `None` when none
    /// came. Input typed into another Station's Run is left for
    /// that Station, on whichever gateway it is taken.
    pub async fn receive_agent_input_for(
        &self,
        station: &str,
        wait: Duration,
    ) -> Option<AgentInput> {
        self.receive_agent_input_from(Some(station), wait).await
    }

    async fn receive_agent_input_from(
        &self,
        station: Option<&str>,
        wait: Duration,
    ) -> Option<AgentInput> {
        match self.take_agent_input(station, false, wait).await {
            Ok(input) => input,
            Err(error) => {
                // A caller that loops must not spin on a relay that cannot answer.
                tracing::warn!("terminal input cannot be taken: {error}");
                tokio::time::sleep(wait.min(Duration::from_secs(1))).await;
                None
            }
        }
    }

    /// The next input for `station` (`None`: for the Runs no Station holds), waiting at most `wait`.
    /// Whichever gateway the input was typed at, it is taken here once and in the order it was typed.
    pub(crate) async fn take_agent_input(
        &self,
        station: Option<&str>,
        drain_unowned: bool,
        wait: Duration,
    ) -> Result<Option<AgentInput>, relay::RelayError> {
        let relay = self.relay.as_ref().ok_or_else(|| {
            relay::RelayError::Unavailable("the gateway has no Registry".to_owned())
        })?;
        let own = station.map(|station| format!("{INPUT_POST}{station}"));
        // A Station's own post, and only a caller of the shared token also drains what is left in
        // the post of the Runs no Station holds (nothing is put there now).
        let posts: Vec<&str> = own
            .iter()
            .map(String::as_str)
            .chain((drain_unowned || station.is_none()).then_some(INPUT_POST))
            .collect();
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            let Some(delivered) = relay.take_any(&posts, &[INPUT_KIND], left).await? else {
                return Ok(None);
            };
            // Only input is asked for, so no other kind comes back; the compiler also sees the
            // kinds a case adds.
            #[allow(irrefutable_let_patterns)]
            let relay::MailBody::AgentInput {
                operation,
                mission,
                run,
                frame,
            } = delivered.body
            else {
                continue;
            };
            match (
                OperationId::new(operation),
                MissionId::new(mission),
                RunId::new(run),
            ) {
                (Ok(operation_id), Ok(mission_id), Ok(run_id)) => {
                    return Ok(Some(AgentInput {
                        operation_id,
                        mission_id,
                        run_id,
                        frame,
                    }));
                }
                _ => tracing::warn!(
                    "input mail {} names an invalid Run and is dropped",
                    delivered.id
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use ai6::FileRegistry;
    use ai6_diptel::{
        LifecycleEvent, RunState, TerminalData, TerminalDirection, TerminalResize,
        lifecycle_frames, resize_frames, terminal_frames,
    };

    use super::super::test_support::*;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    /// A gateway over a file Registry in a directory of its own, with a relay key: input is mailed
    /// through the Registry.
    fn relayed(limits: GatewayLimits) -> (Gateway, crate::controls::tests::CaseDir) {
        let directory = crate::controls::tests::CaseDir::new();
        let registry = FileRegistry::open(directory.path());
        registry
            .check_in(
                "worker-a",
                serde_json::from_value(serde_json::json!({"operations": []})).unwrap(),
            )
            .unwrap();
        let gateway = Gateway::with_registry(
            GatewayConfig::new(
                "https://localhost",
                "m-token-that-is-long-enough-for-testing",
                limits,
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap(),
            Arc::new(registry),
        )
        .relay_key(
            crate::relay::RelayKey::parse(&base64::Engine::encode(
                &base64::engine::general_purpose::URL_SAFE_NO_PAD,
                [9u8; 32],
            ))
            .unwrap(),
        );
        (gateway, directory)
    }

    /// As [`register`], for a Run held by Station `worker-a`, which the Registry of
    /// [`relayed`] knows has checked in.
    async fn register_held(gateway: &Gateway) -> (OperationId, MissionId, RunId) {
        let operation = OperationId::new("station-a").unwrap();
        let mission = MissionId::new("mission-a").unwrap();
        let run = RunId::new("provider-id-a").unwrap();
        gateway
            .register_run_for(
                "m-token-that-is-long-enough-for-testing",
                operation.clone(),
                mission.clone(),
                run.clone(),
                Some("worker-a"),
            )
            .await
            .unwrap();
        (operation, mission, run)
    }

    #[tokio::test]
    async fn the_board_shows_why_a_run_is_held_until_its_next_state() {
        let gateway = gateway();
        let (operation, mission, run) = register(&gateway).await;
        let event = |state, reason: Option<&str>, sequence| LifecycleEvent {
            operation_id: operation.clone(),
            mission_id: mission.clone(),
            run_id: run.clone(),
            state,
            reason: reason.map(str::to_owned),
            sequence,
        };
        let token = "m-token-that-is-long-enough-for-testing";
        gateway
            .publish_lifecycle(token, event(RunState::Blocked, Some("green-ink"), 1))
            .await
            .unwrap();
        let board = gateway.board_runs().await;
        assert_eq!(
            (board[0].state.as_deref(), board[0].reason.as_deref()),
            (Some("blocked"), Some("green-ink"))
        );
        gateway
            .publish_lifecycle(token, event(RunState::Working, None, 2))
            .await
            .unwrap();
        assert_eq!(gateway.board_runs().await[0].reason, None);
        assert!(
            gateway
                .publish_lifecycle(token, event(RunState::Blocked, Some("Green Ink"), 3))
                .await
                .is_err(),
            "a reason is a name"
        );
    }

    #[tokio::test]
    async fn attach_tokens_are_single_use_and_write_lease_is_exclusive() {
        let gateway = gateway();
        let token = grant(&gateway, AttachMode::Write).await;
        let cookie = gateway.exchange_attach_token(&token).await.unwrap();
        assert_eq!(
            gateway.exchange_attach_token(&token).await.unwrap_err(),
            GatewayError::InvalidCredential
        );
        let run = RunId::new("provider-id-a").unwrap();
        let attachment = gateway.attach(&run, &cookie, 0).await.unwrap();

        let second_token = grant(&gateway, AttachMode::Write).await;
        let second_cookie = gateway.exchange_attach_token(&second_token).await.unwrap();
        assert_eq!(
            gateway.attach(&run, &second_cookie, 0).await.unwrap_err(),
            GatewayError::Conflict
        );
        gateway.disconnect(attachment).await;
        let next = grant(&gateway, AttachMode::Write).await;
        let next = gateway.exchange_attach_token(&next).await.unwrap();
        assert!(gateway.attach(&run, &next, 0).await.is_ok());
    }

    #[tokio::test]
    async fn credentials_and_write_leases_expire() {
        let gateway = Gateway::new(
            GatewayConfig::new(
                "https://localhost",
                "m-token-that-is-long-enough-for-testing",
                test_limits(),
                Duration::from_millis(40),
                Duration::from_millis(10),
            )
            .unwrap(),
        );
        let (_, _, run) = register(&gateway).await;
        let token = grant(&gateway, AttachMode::Read).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(
            gateway.exchange_attach_token(&token).await.unwrap_err(),
            GatewayError::InvalidCredential
        );

        let old_token = grant(&gateway, AttachMode::Write).await;
        let old_ticket = gateway.exchange_attach_token(&old_token).await.unwrap();
        let old_writer = gateway.attach(&run, &old_ticket, 0).await.unwrap();
        tokio::time::sleep(Duration::from_millis(15)).await;
        let new_token = grant(&gateway, AttachMode::Write).await;
        let new_ticket = gateway.exchange_attach_token(&new_token).await.unwrap();
        let new_writer = gateway.attach(&run, &new_ticket, 0).await.unwrap();
        assert_eq!(new_writer.mode, AttachMode::Write);
        let stale_input =
            TerminalData::new(run.clone(), 1, TerminalDirection::Input, vec![b'x']).unwrap();
        let (_, stale_frame) = terminal_frames(&stale_input).unwrap();
        assert_eq!(
            gateway
                .submit_input(&run, &old_writer.connection_id, stale_frame)
                .await
                .unwrap_err(),
            GatewayError::Forbidden,
            "an expired writer cannot submit after another writer takes the lease"
        );
        gateway.disconnect(old_writer).await;
        gateway.disconnect(new_writer).await;
    }

    #[tokio::test]
    async fn attachment_ticket_is_run_scoped_and_read_is_default() {
        let gateway = gateway();
        let token = grant(&gateway, AttachMode::Read).await;
        let cookie = gateway.exchange_attach_token(&token).await.unwrap();
        assert_eq!(
            gateway
                .attach(&RunId::new("other").unwrap(), &cookie, 0)
                .await
                .unwrap_err(),
            GatewayError::Forbidden
        );

        let token = grant(&gateway, AttachMode::Read).await;
        let cookie = gateway.exchange_attach_token(&token).await.unwrap();
        let attachment = gateway
            .attach(&RunId::new("provider-id-a").unwrap(), &cookie, 0)
            .await
            .unwrap();
        assert_eq!(attachment.mode, AttachMode::Read);
        gateway.disconnect(attachment).await;
    }

    #[tokio::test]
    async fn scrollback_is_bounded_and_replay_honors_the_sequence_cursor() {
        let gateway = gateway();
        let (_, _, run) = register(&gateway).await;
        let (schema, first) = output(&run, 1);
        gateway
            .ingest("m-token-that-is-long-enough-for-testing", &run, 0, schema)
            .await
            .unwrap();
        gateway
            .ingest("m-token-that-is-long-enough-for-testing", &run, 1, first)
            .await
            .unwrap();
        let (_, second) = output(&run, 2);
        gateway
            .ingest("m-token-that-is-long-enough-for-testing", &run, 2, second)
            .await
            .unwrap();
        let (_, third) = output(&run, 3);
        gateway
            .ingest("m-token-that-is-long-enough-for-testing", &run, 3, third)
            .await
            .unwrap();

        let token = grant(&gateway, AttachMode::Read).await;
        let ticket = gateway.exchange_attach_token(&token).await.unwrap();
        let mut attachment = gateway.attach(&run, &ticket, 1).await.unwrap();
        assert_eq!(
            attachment.replay.len(),
            3,
            "current schema plus both retained events newer than the cursor"
        );
        assert!(matches!(
            attachment.events.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
        gateway.disconnect(attachment).await;
    }

    #[tokio::test]
    async fn what_a_station_is_told_fits_one_frame_at_any_sequence() {
        let gateway = gateway();
        let longest = RunId::new("s".repeat(ai6_diptel::MAX_ID_BYTES)).unwrap();
        let token = "m-token-that-is-long-enough-for-testing";
        gateway
            .register_run(
                token,
                OperationId::new("station-a").unwrap(),
                MissionId::new("mission-a").unwrap(),
                longest.clone(),
            )
            .await
            .unwrap();
        let stated = gateway.terminal_bytes(&longest);
        assert!(stated > 0, "the test's frames hold more than a header");
        gateway
            .publish_terminal_output(token, longest.clone(), u64::MAX, vec![7; stated])
            .await
            .expect("as much as it states fits, at the longest sequence");
        // A frame's length field grows by at most this much, so this is past the frame.
        let over = stated + LENGTH_GROWTH + 1;
        assert!(matches!(
            gateway
                .publish_terminal_output(token, longest, u64::MAX, vec![7; over])
                .await,
            Err(GatewayError::TooLarge)
        ));
    }

    #[test]
    fn the_wire_limit_caps_what_a_station_is_told() {
        let gateway = Gateway::new(
            GatewayConfig::new(
                "https://localhost",
                "m-token-that-is-long-enough-for-testing",
                GatewayLimits {
                    max_frame_bytes: 4 * ai6_diptel::MAX_TERMINAL_BYTES,
                    ..test_limits()
                },
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap(),
        );
        assert_eq!(
            gateway.terminal_bytes(&RunId::new("run").unwrap()),
            ai6_diptel::MAX_TERMINAL_BYTES
        );
    }

    #[tokio::test]
    async fn a_viewer_whose_position_was_trimmed_is_told_of_the_gap() {
        let gateway = gateway();
        let (_, _, run) = register(&gateway).await;
        // The test's scrollback holds two events.
        let attachment = attach_after(&gateway, &run, &[1, 2, 3, 4, 5], 1).await;
        let (gaps, values) = gaps_and_values(&attachment.replay);
        assert_eq!(gaps, [(1, 4)], "2 and 3 are gone");
        assert_eq!(
            values,
            [4000, 4, 5],
            "the gap comes ahead of what follows it"
        );
        gateway.disconnect(attachment).await;

        let attachment = attach_after(&gateway, &run, &[], 0).await;
        assert_eq!(
            gaps_and_values(&attachment.replay).0,
            [(0, 4)],
            "from the start too"
        );
        gateway.disconnect(attachment).await;

        let attachment = attach_after(&gateway, &run, &[], 3).await;
        assert_eq!(
            gaps_and_values(&attachment.replay).0,
            [],
            "nothing it lacks is gone"
        );
        gateway.disconnect(attachment).await;

        let attachment = attach_after(&gateway, &run, &[], 5).await;
        let (gaps, values) = gaps_and_values(&attachment.replay);
        assert_eq!(
            (gaps, values),
            (Vec::new(), Vec::new()),
            "it has everything"
        );
        gateway.disconnect(attachment).await;
    }

    #[tokio::test]
    async fn a_gateway_that_restarted_tells_a_new_viewer_and_spares_one_that_has_it_all() {
        let gateway = gateway();
        let (_, _, run) = register(&gateway).await;
        // A Station's first event after this gateway restarted, its sequence going on from 40.
        let attachment = attach_after(&gateway, &run, &[41], 0).await;
        assert_eq!(gaps_and_values(&attachment.replay).0, [(0, 41)]);
        gateway.disconnect(attachment).await;
        let attachment = attach_after(&gateway, &run, &[], 40).await;
        assert_eq!(gaps_and_values(&attachment.replay).0, []);
        gateway.disconnect(attachment).await;
    }

    #[tokio::test]
    async fn slow_viewers_are_bounded_and_report_lag() {
        let gateway = gateway();
        let (_, _, run) = register(&gateway).await;
        let (schema, value) = output(&run, 1);
        gateway
            .ingest("m-token-that-is-long-enough-for-testing", &run, 0, schema)
            .await
            .unwrap();
        let token = grant(&gateway, AttachMode::Read).await;
        let ticket = gateway.exchange_attach_token(&token).await.unwrap();
        let mut attachment = gateway.attach(&run, &ticket, 0).await.unwrap();
        for sequence in 1..=3 {
            let (_, frame) = output(&run, sequence);
            gateway
                .ingest(
                    "m-token-that-is-long-enough-for-testing",
                    &run,
                    sequence,
                    frame,
                )
                .await
                .unwrap();
        }
        assert!(matches!(
            attachment.events.recv().await,
            Err(broadcast::error::RecvError::Lagged(_))
        ));
        gateway.disconnect(attachment).await;
        assert!(!value.is_empty());
    }

    /// What a viewer reads out of `frames` of sizes and output, in order.
    fn sizes_and_output(receiver: &mut FrameReceiver, frames: &[Vec<u8>]) -> Vec<String> {
        frames
            .iter()
            .filter_map(|frame| match receiver.accept(frame).unwrap() {
                Some(IncomingFrame::Resize(size)) => Some(format!(
                    "size {}x{} at {}",
                    size.columns(),
                    size.rows(),
                    size.sequence()
                )),
                Some(IncomingFrame::Terminal(data)) => Some(format!("output {}", data.sequence())),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn a_viewer_is_told_the_size_of_the_terminal_first_and_when_it_changes() {
        let gateway = gateway();
        let (_, _, run) = register(&gateway).await;
        let token = "m-token-that-is-long-enough-for-testing";
        gateway
            .publish_terminal_size(token, &run, 100, 30)
            .await
            .unwrap();
        let (schema, value) = output(&run, 1);
        gateway.ingest(token, &run, 0, schema).await.unwrap();
        gateway.ingest(token, &run, 1, value).await.unwrap();

        let ticket = gateway
            .exchange_attach_token(&grant(&gateway, AttachMode::Read).await)
            .await
            .unwrap();
        let mut attachment = gateway.attach(&run, &ticket, 0).await.unwrap();
        let mut receiver = FrameReceiver::new();
        // Sequence 0 is past no viewer's position, so one that does not know sizes skips it.
        assert_eq!(
            sizes_and_output(&mut receiver, &attachment.replay),
            ["size 100x30 at 0", "output 1"]
        );

        gateway
            .publish_terminal_size(token, &run, 100, 30)
            .await
            .unwrap();
        assert!(matches!(
            attachment.events.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
        gateway
            .publish_terminal_size(token, &run, 80, 24)
            .await
            .unwrap();
        let live = [
            attachment.events.try_recv().unwrap(),
            attachment.events.try_recv().unwrap(),
        ];
        assert_eq!(sizes_and_output(&mut receiver, &live), ["size 80x24 at 0"]);
        gateway.disconnect(attachment).await;

        assert_eq!(
            gateway
                .publish_terminal_size(token, &run, 0, 24)
                .await
                .unwrap_err(),
            GatewayError::InvalidFrame
        );
        assert!(
            gateway
                .publish_terminal_size("another-token-that-is-long-enough-too", &run, 80, 24)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn a_viewer_that_fell_behind_is_told_the_size_it_missed() {
        let gateway = gateway();
        let (_, _, run) = register(&gateway).await;
        let token = "m-token-that-is-long-enough-for-testing";
        gateway
            .publish_terminal_size(token, &run, 100, 30)
            .await
            .unwrap();
        let (schema, first) = output(&run, 1);
        gateway.ingest(token, &run, 0, schema).await.unwrap();
        gateway.ingest(token, &run, 1, first).await.unwrap();
        let ticket = gateway
            .exchange_attach_token(&grant(&gateway, AttachMode::Read).await)
            .await
            .unwrap();
        let mut attachment = gateway.attach(&run, &ticket, 0).await.unwrap();
        let mut receiver = FrameReceiver::new();
        sizes_and_output(&mut receiver, &attachment.replay);

        // The change of size is pushed out of the viewer's queue by what follows it.
        gateway
            .publish_terminal_size(token, &run, 80, 24)
            .await
            .unwrap();
        for sequence in 2..=5 {
            let (_, frame) = output(&run, sequence);
            gateway.ingest(token, &run, sequence, frame).await.unwrap();
        }
        let mut told = Vec::new();
        while let Ok(Some(frame)) =
            tokio::time::timeout(Duration::from_millis(500), attachment.next_frame(&gateway)).await
        {
            told.extend(sizes_and_output(&mut receiver, &[frame]));
        }
        assert_eq!(
            told.first().map(String::as_str),
            Some("size 80x24 at 0"),
            "{told:?}"
        );
        gateway.disconnect(attachment).await;
    }

    #[tokio::test]
    async fn only_the_write_lease_can_submit_valid_input_to_m() {
        let (gateway, _directory) = relayed(test_limits());
        let (_, _, run) = register_held(&gateway).await;
        let reader_token = grant(&gateway, AttachMode::Read).await;
        let reader_ticket = gateway.exchange_attach_token(&reader_token).await.unwrap();
        let reader = gateway.attach(&run, &reader_ticket, 0).await.unwrap();

        let input =
            TerminalData::new(run.clone(), 1, TerminalDirection::Input, vec![0xff, 0x00]).unwrap();
        let (_, input_frame) = terminal_frames(&input).unwrap();
        let resize = TerminalResize::new(run.clone(), 2, 120, 40).unwrap();
        let (_, resize_frame) = resize_frames(&resize).unwrap();
        assert_eq!(
            gateway
                .submit_input(&run, &reader.connection_id, input_frame.clone())
                .await
                .unwrap_err(),
            GatewayError::Forbidden
        );
        assert_eq!(
            gateway
                .submit_input(&run, &reader.connection_id, resize_frame.clone())
                .await
                .unwrap_err(),
            GatewayError::Forbidden
        );
        gateway.disconnect(reader).await;

        let writer_token = grant(&gateway, AttachMode::Write).await;
        let writer_ticket = gateway.exchange_attach_token(&writer_token).await.unwrap();
        let writer = gateway.attach(&run, &writer_ticket, 0).await.unwrap();
        gateway
            .submit_input(&run, &writer.connection_id, input_frame)
            .await
            .unwrap();
        gateway
            .submit_input(&run, &writer.connection_id, resize_frame)
            .await
            .unwrap();
        let queued = gateway
            .receive_agent_input_for("worker-a", Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(queued.run_id, run);
        assert!(!queued.frame.is_empty());
        assert!(format!("{queued:?}").contains("[REDACTED;"));
        assert!(!format!("{queued:?}").contains("ff00"));
        let queued_resize = gateway
            .receive_agent_input_for("worker-a", Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(queued_resize.run_id, run);
        assert!(!queued_resize.frame.is_empty());

        let stale_resize = TerminalResize::new(queued_resize.run_id.clone(), 1, 80, 24).unwrap();
        let (_, stale_resize_frame) = resize_frames(&stale_resize).unwrap();
        assert_eq!(
            gateway
                .submit_input(
                    &queued_resize.run_id,
                    &writer.connection_id,
                    stale_resize_frame
                )
                .await
                .unwrap_err(),
            GatewayError::Conflict
        );

        let duplicate = TerminalData::new(
            RunId::new("provider-id-a").unwrap(),
            1,
            TerminalDirection::Input,
            vec![0xff, 0x00],
        )
        .unwrap();
        let (_, duplicate_frame) = terminal_frames(&duplicate).unwrap();
        assert_eq!(
            gateway
                .submit_input(
                    &RunId::new("provider-id-a").unwrap(),
                    &writer.connection_id,
                    duplicate_frame
                )
                .await
                .unwrap_err(),
            GatewayError::Conflict
        );

        let (_, output_frame) = output(&queued.run_id, 3);
        assert_eq!(
            gateway
                .submit_input(&run, &writer.connection_id, output_frame)
                .await
                .unwrap_err(),
            GatewayError::Forbidden
        );
        gateway.disconnect(writer).await;
    }

    #[tokio::test]
    async fn http_m_publisher_accepts_lifecycle_and_binary_output() {
        let gateway = gateway();
        let observer = gateway.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, gateway.router()).await });
        let base = format!("http://{address}");
        let client = reqwest::Client::new();
        let token = "m-token-that-is-long-enough-for-testing";

        let registered = client
            .post(format!("{base}/v1/station/runs"))
            .bearer_auth(token)
            .json(&serde_json::json!({
                "operation_id": "station-a",
                "mission_id": "mission-a",
                "run_id": "provider-id-a",
                "mission": {
                    "prompt": "Inspect this change",
                    "agent_id": "analyst",
                    "handler_provider": "claude",
                    "terminal_provider": "pty",
                    "working_directory": "C:/stations/a",
                    "model": "sonnet",
                    "effort": "high",
                    "environment_keys": ["API_TOKEN"],
                    "station_id": "station-a",
                    "theater_id": "local",
                    "mode": "field"
                }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(registered.status(), StatusCode::CREATED);
        assert_eq!(
            registered.json::<serde_json::Value>().await.unwrap()["next_sequence"],
            1
        );
        let mission = observer.board_missions().await.remove(0);
        let brief = mission.brief.unwrap();
        assert_eq!(brief.prompt, "Inspect this change");
        assert_eq!(brief.environment_keys, ["API_TOKEN"]);
        assert_eq!(brief.station_id, "station-a");

        let lifecycle = client
            .post(format!("{base}/v1/station/runs/provider-id-a/lifecycle/1"))
            .bearer_auth(token)
            .json(&serde_json::json!({
                "operation_id": "station-a",
                "mission_id": "mission-a",
                "state": "failed"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(lifecycle.status(), StatusCode::ACCEPTED);

        let board = client.get(format!("{base}/v1/board")).send().await.unwrap();
        assert_eq!(board.status(), StatusCode::UNAUTHORIZED);

        let terminal = client
            .post(format!("{base}/v1/station/runs/provider-id-a/terminal/2"))
            .bearer_auth(token)
            .body(vec![0xff, 0x00, 0x80])
            .send()
            .await
            .unwrap();
        assert_eq!(terminal.status(), StatusCode::ACCEPTED);

        let resumed = client
            .post(format!("{base}/v1/station/runs"))
            .bearer_auth(token)
            .json(&serde_json::json!({
                "operation_id": "station-a",
                "mission_id": "mission-a",
                "run_id": "provider-id-a"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resumed.status(), StatusCode::CREATED);
        assert_eq!(
            resumed.json::<serde_json::Value>().await.unwrap()["next_sequence"],
            3
        );

        // A Run a provider limit paused is a board state of its own.
        let parked = client
            .post(format!("{base}/v1/station/runs/provider-id-a/lifecycle/3"))
            .bearer_auth(token)
            .json(&serde_json::json!({
                "operation_id": "station-a",
                "mission_id": "mission-a",
                "state": "parked"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(parked.status(), StatusCode::ACCEPTED);
        let run = observer.board_missions().await.remove(0).runs.remove(0);
        assert_eq!(run.state.as_deref(), Some("parked"));
        let unknown = client
            .post(format!("{base}/v1/station/runs/provider-id-a/lifecycle/4"))
            .bearer_auth(token)
            .json(&serde_json::json!({
                "operation_id": "station-a",
                "mission_id": "mission-a",
                "state": "paused"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(unknown.status(), StatusCode::BAD_REQUEST);

        let denied = client
            .post(format!("{base}/v1/station/runs/provider-id-a/lifecycle/4"))
            .json(&serde_json::json!({
                "operation_id": "station-a",
                "mission_id": "mission-a",
                "state": "done"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
        server.abort();
    }

    #[tokio::test]
    async fn http_ingress_and_websocket_replay_work_over_loopback() {
        let gateway = gateway();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let observed = gateway.clone();
        let server = tokio::spawn(async move { axum::serve(listener, gateway.router()).await });
        let base = format!("http://{address}");
        let client = reqwest::Client::new();

        let unauthorized = client
            .post(format!("{base}/v1/station/runs"))
            .json(&serde_json::json!({"operation_id":"station-a","mission_id":"mission-a","run_id":"provider-id-a"}))
            .send()
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

        let authorized = client
            .post(format!("{base}/v1/station/runs"))
            .bearer_auth("m-token-that-is-long-enough-for-testing")
            .json(&serde_json::json!({"operation_id":"station-a","mission_id":"mission-a","run_id":"provider-id-a"}))
            .send()
            .await
            .unwrap();
        assert_eq!(authorized.status(), StatusCode::CREATED);

        let grant = client
            .post(format!("{base}/v1/station/attach-grants"))
            .bearer_auth("m-token-that-is-long-enough-for-testing")
            .json(&serde_json::json!({"operation_id":"station-a","mission_id":"mission-a","run_id":"provider-id-a","mode":"read"}))
            .send()
            .await
            .unwrap();
        assert_eq!(grant.status(), StatusCode::OK);
        let token: serde_json::Value = grant.json().await.unwrap();

        let wrong_origin = client
            .post(format!("{base}/v1/attach"))
            .header("origin", "https://other.example")
            .header("x-forwarded-proto", "https")
            .json(&serde_json::json!({"token":token["token"]}))
            .send()
            .await
            .unwrap();
        assert_eq!(wrong_origin.status(), StatusCode::FORBIDDEN);

        let exchanged = client
            .post(format!("{base}/v1/attach"))
            .header("origin", "https://localhost")
            .header("x-forwarded-proto", "https")
            .json(&serde_json::json!({"token":token["token"]}))
            .send()
            .await
            .unwrap();
        assert_eq!(exchanged.status(), StatusCode::NO_CONTENT);
        let cookie = exchanged
            .headers()
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("Secure"));
        assert!(cookie.contains("SameSite=Strict"));
        assert!(cookie.contains("Path=/v1/socket"));
        let cookie = cookie.split(';').next().unwrap();

        let run = RunId::new("provider-id-a").unwrap();
        let event = LifecycleEvent {
            operation_id: OperationId::new("station-a").unwrap(),
            mission_id: MissionId::new("mission-a").unwrap(),
            run_id: run.clone(),
            state: RunState::Working,
            reason: None,
            sequence: 1,
        };
        let (schema, value) = lifecycle_frames(&event).unwrap();
        let terminal = TerminalData::new(
            run.clone(),
            2,
            TerminalDirection::Output,
            vec![0xff, 0x00, 0x80],
        )
        .unwrap();
        let (terminal_schema, terminal_value) = terminal_frames(&terminal).unwrap();
        let size_of = format!("{base}/v1/station/runs/{run}/size/100/30");
        let refused = client.post(&size_of).send().await.unwrap();
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
        let sized = client
            .post(&size_of)
            .bearer_auth("m-token-that-is-long-enough-for-testing")
            .send()
            .await
            .unwrap();
        assert_eq!(sized.status(), StatusCode::ACCEPTED);
        for (sequence, frame) in [
            (0, schema),
            (1, value),
            (0, terminal_schema),
            (2, terminal_value.clone()),
        ] {
            let ingested = client
                .post(format!("{base}/v1/station/runs/{run}/events/{sequence}"))
                .bearer_auth("m-token-that-is-long-enough-for-testing")
                .body(frame)
                .send()
                .await
                .unwrap();
            assert_eq!(ingested.status(), StatusCode::ACCEPTED);
        }

        let request = format!("ws://{address}/v1/socket/{run}?after=0")
            .into_client_request()
            .unwrap();
        let mut request = request;
        request
            .headers_mut()
            .insert("origin", "https://localhost".parse().unwrap());
        request
            .headers_mut()
            .insert("x-forwarded-proto", "https".parse().unwrap());
        request
            .headers_mut()
            .insert("cookie", cookie.parse().unwrap());
        let (mut socket, response) = tokio_tungstenite::connect_async(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
        let mut received_frames = Vec::new();
        // Two schemas and two events, and the size's schema and value.
        for _ in 0..6 {
            let message = tokio::time::timeout(Duration::from_secs(60), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let tokio_tungstenite::tungstenite::Message::Binary(frame) = message else {
                panic!("websocket replay must use binary frames");
            };
            received_frames.push(frame.to_vec());
        }
        assert!(received_frames.contains(&terminal_value));
        assert_eq!(
            sizes_and_output(&mut FrameReceiver::new(), &received_frames),
            ["size 100x30 at 0", "output 2"]
        );
        socket.close(None).await.unwrap();
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                if observed
                    .inner
                    .lock()
                    .await
                    .runs
                    .get(&run)
                    .is_some_and(|record| record.active_clients == 0)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        server.abort();
    }

    #[tokio::test]
    async fn full_agent_input_queue_rejects_new_input_without_growing() {
        let mut limits = test_limits();
        limits.input_queue_capacity = 1;
        let (gateway, _directory) = relayed(limits);
        let (_, _, run) = register_held(&gateway).await;
        let token = grant(&gateway, AttachMode::Write).await;
        let ticket = gateway.exchange_attach_token(&token).await.unwrap();
        let writer = gateway.attach(&run, &ticket, 0).await.unwrap();

        for sequence in [1, 2] {
            let input = TerminalData::new(
                run.clone(),
                sequence,
                TerminalDirection::Input,
                vec![sequence as u8],
            )
            .unwrap();
            let (_, frame) = terminal_frames(&input).unwrap();
            let result = gateway
                .submit_input(&run, &writer.connection_id, frame)
                .await;
            if sequence == 1 {
                result.unwrap();
            } else {
                assert_eq!(result.unwrap_err(), GatewayError::Backpressure);
            }
        }
        assert!(
            gateway
                .receive_agent_input_for("worker-a", Duration::from_secs(5))
                .await
                .is_some()
        );
        assert!(
            gateway
                .receive_agent_input_for("worker-a", Duration::from_millis(10))
                .await
                .is_none(),
            "an idle poll ends with nothing instead of waiting for ever"
        );
        gateway.disconnect(writer).await;
    }
}
