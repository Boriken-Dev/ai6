//! A run's questions and requests for green ink: asking a person, revising, and the charge's answer.

use super::*;

impl Desk {
    /// `[approvals] checked_steps`.
    pub(in super::super) fn checked_steps(&self) -> crate::bounds::Limit {
        self.state.station.limits().approvals.checked_steps
    }

    /// Whether `agent` may propose Missions in `operation` now: it works at `00` there.
    pub(in super::super) fn may_propose(&self, operation: &str, agent: &str) -> bool {
        super::super::agents::effective(&self.state, Some(operation), agent)
            .is_ok_and(|agent| agent.clearance == "00")
    }

    /// Records a request and answers at once: approved by a class authorisation, not
    /// required by the Operation's policy, or pending while the Mission waits for a person.
    ///
    /// # Errors
    ///
    /// A message the Agent may read: the step is out of bounds, the Agent may not ask, or the
    /// Registry could not be written.
    pub(in super::super) fn request(&self, asked: Asked) -> Result<Answer, String> {
        self.ask(asked, false, None, false)
    }

    /// As [`Desk::request`], except that a step the Operation's policy would let the Agent
    /// take without asking still waits for a person: for what the Station itself never does
    /// unattended, whatever the policy says.
    ///
    /// # Errors
    ///
    /// As [`Desk::request`].
    pub(in super::super) fn request_always(&self, asked: Asked) -> Result<Answer, String> {
        self.ask(asked, true, None, false)
    }

    /// The reviewed text can arrive at Headquarters after the author moved or ended.
    /// It needs its own request covering the reviewed text.
    pub(in super::super) fn request_publication(&self, asked: Asked) -> Result<Answer, String> {
        self.ask(asked, true, None, true)
    }

    /// As [`Desk::request`] for a request a person sent back: the same request, asked again as
    /// its next revision, with `asked`'s reason, target and links.
    ///
    /// # Errors
    ///
    /// As [`Desk::request`], and a message for a request that is not this Mission's, was not
    /// sent back, was decided, or whose step is of another kind.
    pub(in super::super) fn revise(&self, asked: Asked, request_id: &str) -> Result<Answer, String> {
        self.ask(asked, false, Some(request_id), false)
    }

    /// Asks a person a form question with no green ink step behind it; blocks the Mission until
    /// answered or expired.
    ///
    /// # Errors
    ///
    /// A message the Agent may read: the Operation or Mission is absent, or the title, reason or
    /// form schema is out of bounds.
    pub(in super::super) fn ask_question(&self, asked: AskPerson) -> Result<Answer, String> {
        let state = &self.state;
        let now = state.clock.now() as f64;
        let operation = state
            .roster
            .operation(&asked.operation)
            .map_err(|_| "the Operation is not configured on this Station".to_owned())?;
        let _mission = state
            .missions
            .lock()
            .ok()
            .and_then(|missions| missions.get(&asked.mission).cloned())
            .ok_or("this Station has no such Mission")?;
        let _agent = super::super::agents::effective(state, Some(&asked.operation), &asked.agent)
            .map_err(|_| "the Agent is not configured for this Operation".to_owned())?;
        let scope = ActionScope::try_new(QUESTION_KIND, &asked.title).map_err(|e| e.to_string())?;
        let request = ApprovalRequest::try_new(
            &asked.operation,
            MissionId::try_new(&asked.mission).map_err(|e| e.to_string())?,
            RunId::try_new(&asked.run).map_err(|e| e.to_string())?,
            &asked.agent,
            scope,
            asked.reason,
            &asked.idempotency_key,
            &state.intake.limits().approvals,
        )
        .map_err(|e| e.to_string())?
        .asking_question(asked.title)
        .form(asked.form)
        .recommending(
            None,
            match self.default_on_expiry(&asked.operation) {
                // A question offers no option to enact.
                OnExpiry::EnactRecommendation => OnExpiry::Park,
                mode => mode,
            },
        )
        .expiring(now, operation.green_ink.request_ttl());
        let registry = &state.intake;
        let unavailable = |error: std::io::Error| format!("the question was not recorded: {error}");
        if let Some(status) = registry
            .approval(&asked.operation, &request.id, now)
            .map_err(unavailable)?
        {
            if matches!(status, ApprovalStatus::Pending(_)) {
                hold(state, &asked.mission);
            }
            return Ok(answer_at(&status, now));
        }
        let status = registry.request_approval(&request).map_err(unavailable)?;
        record_event(state, &request, "asked", &request.agent);
        audit(
            state,
            "green_ink.question_asked",
            &format!("agent:{}", request.agent),
            &request,
            now,
        );
        queue_event(
            state,
            &asked.mission,
            AgentEvent {
                kind: GREEN_INK_EVENT.to_owned(),
                text: Some(format!(
                    "waiting for person's answer to {} ({})",
                    request.scope.target, request.id
                )),
                data: None,
                limit: None,
                tools: Vec::new(),
                report: None,
            },
        );
        hold(state, &asked.mission);
        Ok(answer(&status))
    }

    /// Files a `secret-use` request: one use of a secret a person gave, shown to them whole, for
    /// them to allow once, allow for the Run, or refuse. No class authorisation approves it, and
    /// the Mission is not held: the Run is inside the tool call that asks, and the answer is read
    /// back by [`Desk::secret_use_decision`], not sent to the Agent. Returns the request's ID.
    ///
    /// # Errors
    ///
    /// A message for the log: the Operation or Agent is not configured, the Operation denies or
    /// does not govern the step, or the Registry could not record it.
    pub(in super::super) fn ask_secret_use(&self, asked: UseAsked) -> Result<String, String> {
        let state = &self.state;
        let now = state.clock.now() as f64;
        let operation = state
            .roster
            .operation(&asked.operation)
            .map_err(|_| "the Operation is not configured on this Station".to_owned())?;
        let clearance = super::super::agents::effective(state, Some(&asked.operation), &asked.agent)
            .map_err(|_| "the Agent is not configured for this Operation".to_owned())?
            .clearance;
        let (scope, _, _) = check_step(
            &operation.green_ink,
            &state.station.limits().approvals,
            &clearance,
            SECRET_USE,
            &asked.target,
        )?;
        let request = ApprovalRequest::try_new(
            &asked.operation,
            MissionId::try_new(&asked.mission).map_err(|e| e.to_string())?,
            RunId::try_new(&asked.run).map_err(|e| e.to_string())?,
            &asked.agent,
            scope,
            asked.reason,
            &format!("secret-use-{}", uuid::Uuid::new_v4().simple()),
            &state.intake.limits().approvals,
        )
        .map_err(|e| e.to_string())?
        .options(vec![
            ApprovalOption::new(USE_ONCE, "Allow once", "", asked.target.clone()),
            ApprovalOption::new(
                USE_SESSION,
                "Allow for this Run",
                "The same action on the same secret is not asked again until the Run ends.",
                asked.target,
            ),
        ])
        // What the person does not decide in time is parked, never enacted: nothing here has a
        // recommendation to enact.
        .recommending(None, OnExpiry::Park)
        .expiring(now, asked.wait);
        let unavailable = |error: std::io::Error| format!("the request was not recorded: {error}");
        request
            .validate(&state.intake.limits().approvals)
            .map_err(unavailable)?;
        let (_, filed) = state
            .intake
            .file_approval(&request, false)
            .map_err(unavailable)?;
        if !filed {
            return Err("the request was already filed".to_owned());
        }
        record_event(state, &request, "requested", &request.agent);
        audit(
            state,
            "green_ink.requested",
            &format!("agent:{}", request.agent),
            &request,
            now,
        );
        Ok(request.id)
    }

    /// What a person decided on `request_id` of `operation`, once they have or it ran out:
    /// `None` while it waits. A decision read here is marked told, so the Agent is not sent it.
    ///
    /// # Errors
    ///
    /// The Registry could not be read.
    pub(in super::super) fn secret_use_decision(
        &self,
        operation: &str,
        request_id: &str,
    ) -> std::io::Result<Option<UseDecision>> {
        let now = self.state.clock.now() as f64;
        let Some(ApprovalStatus::Decided(approval)) =
            self.state.intake.approval(operation, request_id, now)?
        else {
            return Ok(None);
        };
        if approval.notified_at.is_none() {
            told(&self.state, &approval, now);
        }
        Ok(Some(
            match (approval.decision, approval.option.as_deref()) {
                (Decision::Approved, Some(USE_SESSION)) => UseDecision::Session,
                (Decision::Approved, _) if approval.is_live(now) => UseDecision::Once,
                _ => UseDecision::Refused,
            },
        ))
    }

    /// The Agent's answer to what a person said on a request. The request stays pending and the
    /// Mission waits for a person again.
    ///
    /// # Errors
    ///
    /// A message the Agent may read: the request is not this Mission's or is decided, or the
    /// text is out of bounds.
    pub(in super::super) fn reply(
        &self,
        operation: &str,
        mission: &str,
        agent: &str,
        request_id: &str,
        text: String,
    ) -> Result<Answer, String> {
        let state = &self.state;
        let now = state.clock.now() as f64;
        let current = self.pending_of(operation, mission, request_id, now)?;
        if current.awaiting != Awaiting::Agent {
            return Err(format!(
                "request {request_id} is waiting for a person; nothing asks for an answer"
            ));
        }
        let amended = state
            .intake
            .amend_approval(
                operation,
                request_id,
                &Amendment::Reply {
                    by: agent.to_owned(),
                    text,
                    at: now,
                },
                now,
            )
            .map_err(|error| format!("the answer was not recorded: {error}"))?;
        record_event(state, &amended, "replied", &format!("agent:{agent}"));
        audit(
            state,
            "green_ink.replied",
            &format!("agent:{agent}"),
            &amended,
            now,
        );
        hold(state, mission);
        Ok(answer(&ApprovalStatus::Pending(amended)))
    }

    /// The pending request `request_id` of `mission`, or why the Agent may not act on it.
    fn pending_of(
        &self,
        operation: &str,
        mission: &str,
        request_id: &str,
        now: f64,
    ) -> Result<ApprovalRequest, String> {
        let status = self
            .state
            .intake
            .approval(operation, request_id, now)
            .map_err(|error| format!("the request was not read: {error}"))?;
        match status {
            Some(ApprovalStatus::Pending(request)) if request.mission.as_str() == mission => {
                Ok(request)
            }
            Some(ApprovalStatus::Decided(approval))
                if approval.request.mission.as_str() == mission =>
            {
                Err(format!(
                    "request {request_id} was already {}; ask again as a new request with a new \
                     idempotency_key",
                    ai6_diptel::word_of(&approval.decision)
                ))
            }
            _ => Err("this Mission has no such request".to_owned()),
        }
    }

    /// What becomes of a request of `operation` that names no mode and expires undecided: its
    /// charge's `default_on_expiry`.
    fn default_on_expiry(&self, operation: &str) -> OnExpiry {
        let scope = crate::directorates::m::charges::ChargeScope::Operation(operation.to_owned());
        let charge = self.state.roster.charges().get(&scope.to_string());
        let mode = charge.map_or(
            crate::directorates::m::charges::ChargeDefinition::DEFAULTS.default_on_expiry,
            |charge| charge.settings.default_on_expiry,
        );
        // Asking again is the charge's choice only where the effective policy accepts it.
        match (mode, self.state.roster.operation(operation)) {
            (OnExpiry::ReAsk, Ok(record))
                if !self.state.config.effective_policy().accepts_operation(
                    &crate::directorates::m::policies::OperationKeys::of(record)
                        .with_charge(charge),
                    "green_ink.re_asks_on_expiry",
                ) =>
            {
                OnExpiry::Park
            }
            (mode, _) => mode,
        }
    }

    /// Whether the Operation's charge decides a request of `kind` first: the Operation keeps a
    /// charge, its settings give the kind to it (and not to a person), and the effective policy
    /// accepts that choice.
    fn charge_decides(
        &self,
        operation: &crate::directorates::m::roster::Operation,
        kind: &str,
    ) -> bool {
        operation.green_ink.charge_decides(kind)
            && self.state.roster.charges().contains_key(
                &crate::directorates::m::charges::ChargeScope::Operation(operation.id.clone())
                    .to_string(),
            )
            && self.state.config.effective_policy().accepts_operation(
                &crate::directorates::m::policies::OperationKeys::of(operation),
                "green_ink.charge_decides",
            )
    }

    fn ask(
        &self,
        asked: Asked,
        always: bool,
        revises: Option<&str>,
        publication: bool,
    ) -> Result<Answer, String> {
        let state = &self.state;
        let now = state.clock.now() as f64;
        let operation = state
            .roster
            .operation(&asked.operation)
            .map_err(|_| "the Operation is not configured on this Station".to_owned())?;
        let mission = state
            .missions
            .lock()
            .ok()
            .and_then(|missions| missions.get(&asked.mission).cloned());
        if mission.is_none() && !publication {
            return Err("this Station has no such Mission".to_owned());
        }
        let clearance = super::super::agents::effective(state, Some(&asked.operation), &asked.agent)
            .map_err(|_| "the Agent is not configured for this Operation".to_owned())?
            .clearance;
        let most_options = state.intake.limits().approvals.options;
        if !most_options.allows(asked.options.len()) {
            return Err(format!(
                "a request offers at most {most_options} options (registry.limits.approvals options)"
            ));
        }
        let limits = &state.station.limits().approvals;
        let policy = &operation.green_ink;
        let (scope, req, mut parked) =
            check_step(policy, limits, &clearance, &asked.kind, &asked.target)?;
        let tracker = |name: &str, lookup| ask_tracker(state, operation, name, lookup);
        let mut unchecked = Vec::new();
        if mission.is_some() {
            check_links(state, policy, &asked.mission, &scope)?;
            unchecked.extend(check_targets(
                state,
                policy,
                &asked.mission,
                &scope,
                &tracker,
            )?);
        }
        let mut needs_ink = req == Requirement::GreenInk;
        for option in &asked.options {
            let (option_scope, opt_req, opt_parked) =
                check_step(policy, limits, &clearance, &asked.kind, &option.target)?;
            if mission.is_some() {
                check_links(state, policy, &asked.mission, &option_scope)?;
                unchecked.extend(check_targets(
                    state,
                    policy,
                    &asked.mission,
                    &option_scope,
                    &tracker,
                )?);
            }
            parked |= opt_parked;
            needs_ink |= opt_req == Requirement::GreenInk;
        }
        let (always, exposed) = (always || parked, asked.exposed || parked);
        if !needs_ink && !always {
            return Ok(Answer {
                request_id: None,
                status: "not_required".to_owned(),
                expires_at: None,
                message: Some("the Operation's policy lets this Agent take the step".into()),
                different_step: false,
                option: None,
                answers: None,
            });
        }
        let enact_refusal = || {
            needs_ink
                .then(|| enact_on_expiry_refusal(&state.config.effective_policy(), limits))
                .flatten()
        };
        let on_expiry = match asked.on_expiry {
            Some(OnExpiry::EnactRecommendation) => match enact_refusal() {
                Some(refusal) => {
                    return Err(format!(
                        "on_expiry enact_recommendation is not accepted for a step that needs \
                         green ink: {refusal}"
                    ));
                }
                None => OnExpiry::EnactRecommendation,
            },
            Some(mode) => mode,
            // The charge's default is an offer to every request: one with no recommendation, or
            // one the policy does not let be enacted, is parked instead.
            None => match self.default_on_expiry(&asked.operation) {
                OnExpiry::EnactRecommendation
                    if asked.recommended.is_none() || enact_refusal().is_some() =>
                {
                    OnExpiry::Park
                }
                mode => mode,
            },
        };
        if let Some(request_id) = revises {
            return self.revise_pending(
                &asked,
                scope,
                request_id,
                on_expiry,
                policy.request_ttl(),
                now,
            );
        }
        let mut request = ApprovalRequest::try_new(
            &asked.operation,
            MissionId::try_new(&asked.mission).map_err(|e| e.to_string())?,
            RunId::try_new(&asked.run).map_err(|e| e.to_string())?,
            &asked.agent,
            scope,
            asked.reason,
            &asked.idempotency_key,
            &state.intake.limits().approvals,
        )
        .map_err(|e| e.to_string())?
        .links(asked.links)
        .options(asked.options)
        .recommending(asked.recommended, on_expiry)
        .unchecked(unchecked)
        .expiring(now, policy.request_ttl());
        if let Some(form) = asked.form {
            request = request.form(form);
        }
        // The Operation's charge decides the kinds its settings give it, where the effective
        // policy accepts that; what a person must decide (a parked step, a request the Station
        // asks always, a publication) never goes to it.
        if needs_ink && !always && !publication && self.charge_decides(operation, &asked.kind) {
            request = request.decided_by_charge();
        }
        let registry = &state.intake;
        let unavailable = |error: std::io::Error| format!("the request was not recorded: {error}");
        request
            .validate(&state.intake.limits().approvals)
            .map_err(unavailable)?;
        if let Some(status) = registry
            .approval(&asked.operation, &request.id, now)
            .map_err(unavailable)?
        {
            if !publication
                && matches!(&status, ApprovalStatus::Pending(request) if request.awaiting == Awaiting::Person)
            {
                hold(state, &asked.mission);
            }
            return Ok(answer_at(&status, now));
        }
        let coalesce = policy.coalesce();
        if !publication && let Some(earlier) = self.earlier(&request, coalesce, now)? {
            return Ok(earlier);
        }
        if !exposed
            && let Some(approval) = registry
                .approve_by_class(
                    &request,
                    mission
                        .as_ref()
                        .and_then(|mission| mission.role_id.as_deref()),
                    &clearance,
                    now,
                )
                .map_err(unavailable)?
        {
            record_class_use(state, &approval);
            return Ok(answer(&ApprovalStatus::Decided(approval)));
        }
        let (status, filed) = registry
            .file_approval(
                &request,
                !publication && coalesce == GreenInkCoalesce::Incident,
            )
            .map_err(unavailable)?;
        if !filed {
            if let ApprovalStatus::Pending(first) = &status {
                return Ok(self.already_requested(&request, first, coalesce));
            }
            return Ok(answer_at(&status, now));
        }
        record_event(state, &request, "requested", &request.agent);
        audit(
            state,
            "green_ink.requested",
            &format!("agent:{}", request.agent),
            &request,
            now,
        );
        queue_event(
            state,
            &asked.mission,
            AgentEvent {
                kind: GREEN_INK_EVENT.to_owned(),
                text: Some(format!(
                    "waiting for green ink to {} {} ({})",
                    request.scope.kind, request.scope.target, request.id
                )),
                data: None,
                limit: None,
                tools: Vec::new(),
                report: None,
            },
        );
        if !publication {
            hold(state, &asked.mission);
        }
        Ok(answer(&status))
    }

    /// Asks again the request `request_id`, which a person sent back, as its next revision.
    fn revise_pending(
        &self,
        asked: &Asked,
        scope: ActionScope,
        request_id: &str,
        on_expiry: OnExpiry,
        ttl: std::time::Duration,
        now: f64,
    ) -> Result<Answer, String> {
        let state = &self.state;
        let current = self.pending_of(&asked.operation, &asked.mission, request_id, now)?;
        if current.agent != asked.agent {
            return Err("this Mission has no such request".to_owned());
        }
        if current.scope.kind != scope.kind {
            return Err(format!(
                "request {request_id} is to {}; a revision keeps the kind of its step",
                current.scope.kind
            ));
        }
        if current.revision > 1
            && current.awaiting == Awaiting::Person
            && current.reason == asked.reason
            && current.scope.target == scope.target
            && current.links == asked.links
            && current.options == asked.options
            && current.form == asked.form
            && current.recommended == asked.recommended
            && current.on_expiry == on_expiry
        {
            // The same revision asked twice, as a retry does, is the one already filed.
            return Ok(answer(&ApprovalStatus::Pending(current)));
        }
        let revising = Revising::new(
            RunId::try_new(&asked.run).map_err(|e| e.to_string())?,
            asked.reason.clone(),
            scope.target,
            asked.links.clone(),
            now,
            now + ttl.as_secs_f64(),
        )
        .options(asked.options.clone())
        .form(asked.form.clone())
        .recommending(asked.recommended.clone(), on_expiry);
        let revised = state
            .intake
            .amend_approval(
                &asked.operation,
                request_id,
                &Amendment::Revise(revising),
                now,
            )
            .map_err(|error| format!("the request was not revised: {error}"))?;
        let actor = format!("agent:{}", asked.agent);
        record_event(state, &revised, "revised", &actor);
        audit(state, "green_ink.revised", &actor, &revised, now);
        queue_event(
            state,
            &asked.mission,
            AgentEvent {
                kind: GREEN_INK_EVENT.to_owned(),
                text: Some(format!(
                    "waiting for green ink to {} {} (revision {}, {})",
                    revised.scope.kind, revised.scope.target, revised.revision, revised.id
                )),
                data: None,
                limit: None,
                tools: Vec::new(),
                report: None,
            },
        );
        hold(state, &asked.mission);
        Ok(answer(&ApprovalStatus::Pending(revised)))
    }

    /// An open request for the incident, then any answer that still stands for the exact step.
    /// Only a ruling on the step itself can answer it after the incident's decision.
    fn earlier(
        &self,
        asked: &ApprovalRequest,
        coalesce: GreenInkCoalesce,
        now: f64,
    ) -> Result<Option<Answer>, String> {
        let state = &self.state;
        let (operation, mission, scope) = (&asked.operation, asked.mission.as_str(), &asked.scope);
        let statuses = match coalesce {
            GreenInkCoalesce::Incident => state.intake.mission_approvals(operation, mission, now),
            GreenInkCoalesce::Step => state.intake.step_requests(operation, &scope.kind),
        }
        .map_err(|error| format!("the request was not recorded: {error}"))?;
        if coalesce == GreenInkCoalesce::Incident
            && let Some(first) = first_open_decision(&statuses, false)
        {
            return Ok(Some(self.already_requested(asked, first, coalesce)));
        }
        if !asked.options.is_empty() || asked.form.is_some() {
            return Ok(None);
        }
        let mut same = statuses
            .into_iter()
            .filter(|status| status.request().scope.same_step(scope))
            .collect::<Vec<_>>();
        let when = |status: &ApprovalStatus| match status {
            ApprovalStatus::Pending(request) => request.requested_at,
            ApprovalStatus::Decided(approval) => approval.at,
        };
        same.sort_by(|left, right| when(right).total_cmp(&when(left)));
        for status in &same {
            let request = status.request();
            let found = match status {
                ApprovalStatus::Pending(request) if request.expires_at > now => {
                    return Ok(Some(self.already_requested(asked, request, coalesce)));
                }
                ApprovalStatus::Decided(approval) if approval.is_live(now) => answer(status),
                ApprovalStatus::Decided(approval) if approval.decision == Decision::Rejected => {
                    Answer {
                        request_id: Some(request.id.clone()),
                        status: "rejected".to_owned(),
                        expires_at: None,
                        different_step: false,
                        option: None,
                        answers: None,
                        message: Some(format!(
                            "{} rejected this step{}. The rejection stands until an operator \
                             reopens request {}; do not ask again and do not take the step",
                            approval.signer,
                            approval
                                .note
                                .as_deref()
                                .map(|note| format!(": {note}"))
                                .unwrap_or_default(),
                            request.id
                        )),
                    }
                }
                _ => continue,
            };
            gate_line(
                state,
                operation,
                mission,
                &scope.kind,
                &scope.target,
                &format!("{} by request {}", found.status, request.id),
            );
            return Ok(Some(found));
        }
        Ok(None)
    }

    fn already_requested(
        &self,
        asked: &ApprovalRequest,
        first: &ApprovalRequest,
        coalesce: GreenInkCoalesce,
    ) -> Answer {
        let state = &self.state;
        if first.mission == asked.mission && first.awaiting == Awaiting::Person {
            hold(state, asked.mission.as_str());
        }
        let about = match coalesce {
            GreenInkCoalesce::Incident => "this Mission already has a green ink request",
            GreenInkCoalesce::Step => "this step is already requested",
        };
        gate_line(
            state,
            &asked.operation,
            asked.mission.as_str(),
            &asked.scope.kind,
            &asked.scope.target,
            &format!("pending by request {}", first.id),
        );
        Answer {
            request_id: Some(first.id.clone()),
            status: "pending".to_owned(),
            expires_at: Some(first.expires_at),
            message: Some(format!(
                "{about} ({}) for {} {}. Only the step the operator approves may be taken.",
                first.id, first.scope.kind, first.scope.target
            )),
            different_step: first.mission != asked.mission
                || !first.scope.same_step(&asked.scope)
                || !first.options.is_empty(),
            option: None,
            answers: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path as FsPath;
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    use super::super::super::tests::{
        RECORDED_MESSAGES, RECORDED_RESUMES, start_mission_by_id, test_state, wait_for_state,
    };
    use super::super::*;
    use crate::directorates::registry::approvals::{ClassAuthorization, Ruling};
    use crate::directorates::registry::mission_issues::LinkState;

    fn secret_use(mission_id: &str, run: &str) -> UseAsked {
        UseAsked {
            operation: "G".to_owned(),
            mission: mission_id.to_owned(),
            run: run.to_owned(),
            agent: "007".to_owned(),
            target: "run make deploy with $PW #0011223344556677".to_owned(),
            reason: "Run make deploy\nwith the secret in $PW\n".to_owned(),
            wait: Duration::from_secs(600),
        }
    }

    #[test]
    fn a_secret_use_waits_for_the_person_and_reads_back_only_their_word() {
        let root = tempfile::tempdir().unwrap();
        let (state, mission_id) = station(root.path(), "secret-use");
        let desk = Desk::new(state.clone());
        let decide = |ruling: Ruling| {
            let id = desk
                .ask_secret_use(secret_use(&mission_id, "run-su"))
                .expect("a secret use is filed");
            // Filed, and waiting: no class authorisation answered it.
            assert_eq!(desk.secret_use_decision("G", &id).unwrap(), None);
            let status = state
                .intake
                .approval("G", &id, now(&state))
                .unwrap()
                .unwrap();
            assert!(matches!(status, ApprovalStatus::Pending(_)));
            assert_eq!(status.request().scope.kind, SECRET_USE);
            state.intake.decide_approval("G", &id, &ruling).unwrap();
            desk.secret_use_decision("G", &id).unwrap()
        };
        let at = now(&state);
        assert_eq!(
            decide(Ruling::approve("operator-m", 1, at, at + 600.0).option(USE_ONCE)),
            Some(UseDecision::Once)
        );
        assert_eq!(
            decide(Ruling::approve("operator-m", 1, at, at + 600.0).option(USE_SESSION)),
            Some(UseDecision::Session)
        );
        assert_eq!(
            decide(Ruling::reject("operator-m", 1, at, None)),
            Some(UseDecision::Refused)
        );
    }

    #[tokio::test]
    async fn a_request_sent_back_reaches_the_agent_and_returns_as_its_second_revision() {
        let root = tempfile::tempdir().unwrap();
        let (state, mission_id) = patient_station(root.path(), "rework");
        let _stop = StopAtEnd(state.clone());
        start_mission_by_id(&state, &mission_id).await;
        wait_for_state(&state, &mission_id, MissionState::Blocked).await;
        let first: serde_json::Value =
            serde_json::from_str(&call_tool(&state, &mission_id, push_main("rework-1")).await)
                .unwrap();
        let request_id = first["request_id"].as_str().unwrap().to_owned();
        assert_eq!(mission(&state, &mission_id).state, MissionState::Blocked);

        // What Universal Exports writes when a person sends it back.
        state
            .intake
            .amend_approval(
                "G",
                &request_id,
                &Amendment::Rework {
                    by: "operator-m".into(),
                    revision: 1,
                    note: "push the release branch, not main".into(),
                    at: now(&state),
                },
                now(&state),
            )
            .unwrap();
        deliver_decisions(&state).await;
        assert!(
            is_told(&request_id, "push the release branch, not main").await,
            "the notes reach the Run"
        );
        let told = recorded_about(&request_id);
        assert!(
            told[0].1.contains("sent back by operator-m"),
            "{}",
            told[0].1
        );
        assert!(told[0].1.contains("revises"), "{}", told[0].1);
        // The Agent is to answer, so the Mission works and its Watchdog runs.
        let working = mission(&state, &mission_id);
        assert_eq!(working.state, MissionState::Working);
        let watchdog = state.runs.lock().unwrap()[&mission_id].watchdog.clone();
        assert!(!watchdog.is_paused());
        let Some(ApprovalStatus::Pending(sent)) = state
            .intake
            .approval("G", &request_id, now(&state))
            .unwrap()
        else {
            panic!("the request stays pending");
        };
        assert!(sent.thread[0].told_at.is_some());
        deliver_decisions(&state).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(recorded_about(&request_id).len(), 1, "told once");

        // The Agent asks again as the next revision of the same request.
        let mut again = push_main("rework-2");
        again["target"] = "origin:refs/tags/v1.0.0".into();
        again["reason"] = "now the release branch".into();
        again["revises"] = request_id.clone().into();
        let second: serde_json::Value =
            serde_json::from_str(&call_tool(&state, &mission_id, again.clone()).await).unwrap();
        assert_eq!(second["status"], "pending", "{second}");
        assert_eq!(second["request_id"], request_id.as_str());
        let waiting = mission(&state, &mission_id);
        assert_eq!(waiting.state, MissionState::Blocked);
        assert_eq!(waiting.blocked_reason.as_deref(), Some(GREEN_INK_REASON));
        assert!(watchdog.is_paused());
        let retried: serde_json::Value =
            serde_json::from_str(&call_tool(&state, &mission_id, again).await).unwrap();
        assert_eq!(
            retried["request_id"],
            request_id.as_str(),
            "a retry is the same"
        );
        let Some(ApprovalStatus::Pending(revised)) = state
            .intake
            .approval("G", &request_id, now(&state))
            .unwrap()
        else {
            panic!("the request stays pending");
        };
        assert_eq!(revised.revision, 2);
        assert_eq!(revised.earlier.len(), 1);
        assert_eq!(revised.earlier[0].target, "origin:refs/heads/main");
        assert_eq!(revised.earlier[0].reason, "the release branch is green");
        assert_eq!(revised.scope.target, "origin:refs/tags/v1.0.0");
        assert_eq!(revised.awaiting, Awaiting::Person);
        assert_eq!(
            state
                .intake
                .pending_approvals("G", now(&state))
                .unwrap()
                .len(),
            1,
            "one request holds both revisions"
        );

        // Approving signs the latest revision only.
        state
            .intake
            .decide_approval(
                "G",
                &request_id,
                &Ruling::approve("operator-m", 2, now(&state), now(&state) + 600.0),
            )
            .unwrap();
        let first_step = ActionScope::try_new("push", "origin:refs/heads/main").unwrap();
        let second_step = ActionScope::try_new("push", "origin:refs/tags/v1.0.0").unwrap();
        assert!(
            state
                .intake
                .live_approval("G", &mission_id, &first_step, now(&state))
                .unwrap()
                .is_none()
        );
        assert!(
            state
                .intake
                .live_approval("G", &mission_id, &second_step, now(&state))
                .unwrap()
                .is_some()
        );
        // A request that was approved cannot be revised.
        let late: String = call_tool(
            &state,
            &mission_id,
            serde_json::json!({
                "kind": "push", "target": "origin:refs/tags/v2.0.0", "reason": "again",
                "revises": request_id, "idempotency_key": "rework-3"
            }),
        )
        .await;
        assert!(late.contains("already approved"), "{late}");
        let audit = state.intake.audit_records().unwrap();
        assert!(
            audit
                .iter()
                .any(|record| record.action == "green_ink.revised")
        );
    }

    #[test]
    fn asks_for_one_incident_across_attempt_batches_are_one_request() {
        let root = tempfile::tempdir().unwrap();
        let (state, mission_id) = station(root.path(), "incident");
        let desk = Desk::new(state.clone());
        let first = desk
            .request(asked(&mission_id, "007", "release", "tag v1.2.0"))
            .unwrap();
        assert_eq!(first.status, "pending");

        let mut later = asked(&mission_id, "007", "merge", "PR 7");
        later.run = "provider-id-later".to_owned();
        let repeated = desk.request(later).unwrap();
        assert_eq!(repeated.status, "pending");
        assert_eq!(
            repeated.request_id, first.request_id,
            "one Mission incident"
        );

        let mut other_mission = asked("mission-1", "007", "release", "tag v1.2.0");
        other_mission.run = "provider-id-other-mission".to_owned();
        let other = desk.request(other_mission).unwrap();
        assert_eq!(other.status, "pending");
        assert_ne!(other.request_id, first.request_id, "a separate Mission");
        assert_eq!(
            state
                .intake
                .audit_records()
                .unwrap()
                .iter()
                .filter(|record| record.action == "green_ink.requested")
                .count(),
            2,
        );

        let id = first.request_id.unwrap();
        state
            .intake
            .decide_approval(
                "G",
                &id,
                &Ruling::approve("m", 1, now(&state), now(&state) + 60.0),
            )
            .unwrap();
        let next = desk
            .request(asked(&mission_id, "007", "merge", "PR 7"))
            .unwrap();
        assert_eq!(
            next.status, "pending",
            "the ruling covered only the release"
        );
        assert_ne!(next.request_id.as_deref(), Some(id.as_str()));
    }

    #[test]
    fn one_step_named_two_ways_is_one_request_and_a_rejection_stands_until_reopened() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(
            root.path(),
            "[operation.G.green_ink]\ncoalesce = \"step\"\npause_lane = false\n",
            AGENTS,
        );
        let mission_id = "mission-1";
        let op = state.roster.operation("G").unwrap();
        let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_operation(&crate::directorates::m::policies::OperationKeys::of(op))
            .unwrap();
        assert!(
            findings.iter().any(|f| f.key == "green_ink.coalesce"),
            "{findings:?}"
        );
        assert!(
            findings.iter().any(|f| f.key == "green_ink.pause_lane"),
            "{findings:?}"
        );
        let desk = Desk::new(state.clone());
        let first = desk
            .request(asked(mission_id, "007", "release", "tag v1.2.0"))
            .unwrap();
        assert_eq!(first.status, "pending");
        assert!(super::super::super::decision_pause(&state, Some("G"), mission_id).is_none());
        let mut drifted = asked(mission_id, "007", "release", "origin:refs/tags/v1.2.0");
        drifted.idempotency_key = "another-window".to_owned();
        drifted.run = "provider-id-later".to_owned();
        let again = desk.request(drifted).unwrap();
        assert_eq!(again.status, "pending");
        assert_eq!(again.request_id, first.request_id);
        assert_eq!(
            state
                .intake
                .pending_approvals("G", now(&state))
                .unwrap()
                .len(),
            1,
            "no second row"
        );
        let other = desk
            .request(asked(mission_id, "007", "release", "tag v1.2.1"))
            .unwrap();
        assert_ne!(
            other.request_id, first.request_id,
            "another tag is another step"
        );

        let id = first.request_id.unwrap();
        state
            .intake
            .decide_approval(
                "G",
                &id,
                &Ruling::reject("operator-m", 1, now(&state), Some("no such tag".to_owned())),
            )
            .unwrap();
        let mut refile = asked(mission_id, "007", "release", "refs/tags/v1.2.0");
        refile.idempotency_key = "after-rejection".to_owned();
        let refused = desk.request(refile).unwrap();
        assert_eq!(refused.status, "rejected");
        assert_eq!(refused.request_id.as_deref(), Some(id.as_str()));
        let said = refused.message.unwrap();
        assert!(
            said.contains("no such tag") && said.contains("reopens"),
            "{said}"
        );
        assert_eq!(
            state
                .intake
                .pending_approvals("G", now(&state))
                .unwrap()
                .len(),
            1,
            "only the other tag waits"
        );

        let at = now(&state) + 1.0;
        state
            .intake
            .rearm_approval(
                "G",
                &id,
                &crate::directorates::registry::approvals::Rearming::new("operator-m", at, None),
                at + 600.0,
            )
            .unwrap();
        let reopened = desk
            .request(asked(mission_id, "007", "release", "tag v1.2.0"))
            .unwrap();
        assert_eq!(reopened.status, "pending");
        assert_eq!(reopened.request_id.as_deref(), Some(id.as_str()));
    }

    #[tokio::test]
    async fn a_queued_mission_waits_for_its_own_decision_until_expiry() {
        use super::super::super::{ApiErrorResponse, Clock, StartMission, start_mission};
        use axum::http::StatusCode;
        use std::sync::atomic::AtomicI64;

        let root = tempfile::tempdir().unwrap();
        let (mut state, mission_id) = patient_station(root.path(), "paused-retry");
        let clock = Arc::new(AtomicI64::new(state.clock.now()));
        let reading = Arc::clone(&clock);
        state.clock = Clock(Arc::new(move || reading.load(Ordering::Relaxed)));
        let _stop = StopAtEnd(state.clone());
        let pending = Desk::new(state.clone())
            .request(asked(&mission_id, "007", "merge", "PR 7"))
            .unwrap();
        let attempted = start_mission(
            State(state.clone()),
            Path(mission_id.clone()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: Default::default(),
            }),
        )
        .await;
        let Err(ApiErrorResponse(StatusCode::LOCKED, Json(error))) = attempted else {
            panic!("the Mission must wait for the decision");
        };
        assert!(error.error.contains(&pending.request_id.unwrap()));
        assert_eq!(mission(&state, &mission_id).state, MissionState::Queued);
        start_mission_by_id(&state, "mission-2").await;

        clock.store(pending.expires_at.unwrap() as i64, Ordering::Relaxed);
        start_mission_by_id(&state, &mission_id).await;
    }

    #[test]
    fn an_operation_may_relax_the_issue_link_check_and_it_is_reported() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(
            root.path(),
            "[operation.G.green_ink]\ncheck_issue_links = false\n",
            AGENTS,
        );
        let op = state.roster.operation("G").unwrap();
        let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_operation(&crate::directorates::m::policies::OperationKeys::of(op))
            .unwrap();
        assert!(
            findings
                .iter()
                .any(|f| f.key == "green_ink.check_issue_links"),
            "{findings:?}"
        );
        let loose = Desk::new(state.clone())
            .request(asked("mission-1", "007", "issue-comment", "gh:o/r#99"))
            .unwrap();
        assert_eq!(loose.status, "pending");
    }

    #[test]
    fn the_policy_answers_before_anything_is_stored() {
        let root = tempfile::tempdir().unwrap();
        let (state, mission_id) = station(root.path(), "policy");
        let desk = Desk::new(state.clone());
        let own_branch = desk
            .request(asked(&mission_id, "007", "push", "origin:ai6/work"))
            .unwrap();
        assert_eq!(own_branch.status, "not_required");
        let desk_agent = desk
            .request(asked(&mission_id, "desk", "push", "origin:main"))
            .unwrap_err();
        assert!(
            desk_agent.contains("desk Agent may not ask"),
            "{desk_agent}"
        );
        let unknown = desk
            .request(asked(&mission_id, "007", "deploy", "production"))
            .unwrap_err();
        assert!(unknown.contains("push"), "{unknown}");
        assert!(
            state
                .intake
                .pending_approvals("G", now(&state))
                .unwrap()
                .is_empty()
        );
    }
}
