//! The check of a run's steps against what green ink allows: scopes, links and targets.

use super::*;

/// What a harness gate asks before a command runs: may this Agent take these steps now?
pub(in super::super) struct Checked {
    pub(in super::super) operation: String,
    pub(in super::super) mission: String,
    /// The Run that attempts the steps, when the caller knows it.
    pub(in super::super) run: Option<String>,
    /// Whether the Run's exposure keeps it from class authorisations.
    pub(in super::super) exposed: bool,
    pub(in super::super) agent: String,
    pub(in super::super) steps: Vec<(String, String)>,
}

/// The gate's answer for one step.
#[derive(Debug, Serialize)]
pub(in super::super) struct StepAnswer {
    kind: String,
    target: String,
    /// `approved` (a live approval covers it), `not_required`, `needs_approval` or `refused`.
    pub(in super::super) status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in super::super) message: Option<String>,
}

/// The check the Theater tools make before a command: [`Desk::check`] for `agent` on `mission`.
/// A Mission without an Operation cannot be checked, so its governed steps are held.
pub(in super::super) fn step_check(
    state: &DaemonState,
    mission: &Mission,
    agent: &str,
) -> super::super::theater_mcp::StepCheck {
    let desk = Desk::new(state.clone());
    let operation = mission.operation_id.clone();
    let mission = mission.mission_id.to_string();
    let agent = agent.to_owned();
    Arc::new(move |steps| {
        let operation = operation
            .clone()
            .ok_or("the Mission has no Operation, so green ink cannot be checked")?;
        let answers = desk.check(Checked {
            operation,
            mission: mission.clone(),
            run: None,
            exposed: true,
            agent: agent.clone(),
            steps: steps
                .iter()
                .map(|step| (step.kind.clone(), step.target.clone()))
                .collect(),
        })?;
        Ok(answers
            .into_iter()
            .map(|answer| (answer.status.to_owned(), answer.message))
            .collect())
    })
}

impl Desk {
    /// Answers, for each step, whether the Agent may take it now. A step no approval covers is
    /// filed as a request on the Agent's behalf, so a denial always leaves a request to decide;
    /// when that cannot be filed the step is refused naming why. Every answer is journaled.
    ///
    /// # Errors
    ///
    /// A message the gate passes on: the Operation, Mission or Agent is unknown here, or the
    /// Registry could not be read.
    pub(in super::super) fn check(&self, checked: Checked) -> Result<Vec<StepAnswer>, String> {
        let (operation, mission) = (checked.operation.clone(), checked.mission.clone());
        let (kind, target) = checked
            .steps
            .first()
            .map_or(("-".to_owned(), "-".to_owned()), Clone::clone);
        self.check_steps(checked).inspect_err(|why| {
            gate_line(
                &self.state,
                &operation,
                &mission,
                &kind,
                &target,
                &format!("error: {why}"),
            );
        })
    }

    fn check_steps(&self, checked: Checked) -> Result<Vec<StepAnswer>, String> {
        let state = &self.state;
        if crate::directorates::registry::trials::marked(state.intake.as_ref(), &checked.mission)
            .map_err(|error| error.to_string())?
        {
            return Err("trial Missions cannot take outward steps".to_owned());
        }
        super::super::brief_held(state, &checked.mission)
            .map_err(|error| format!("this Station no longer holds the Run's brief: {error}"))?;
        let now = state.clock.now() as f64;
        let operation = state
            .roster
            .operation(&checked.operation)
            .map_err(|_| "the Operation is not configured on this Station".to_owned())?;
        let clearance = super::super::agents::effective(state, Some(&checked.operation), &checked.agent)
            .map_err(|_| "the Agent is not configured for this Operation".to_owned())?
            .clearance;
        let policy = &operation.green_ink;
        let mut answers = Vec::new();
        for (kind, target) in checked.steps {
            let scope = ActionScope::try_new(&kind, &target)
                .and_then(|scope| checked_scope(scope, &state.station.limits().approvals))
                .map_err(|e| e.to_string())?;
            check_links(state, policy, &checked.mission, &scope)?;
            check_targets(state, policy, &checked.mission, &scope, &|name, lookup| {
                ask_tracker(state, operation, name, lookup)
            })?;
            let rule = policy.rule(&scope);
            let (mut status, mut request_id, mut message) =
                match policy.requirement(&clearance, &scope) {
                    _ if matches!(rule, Some((StepRule::Deny, _))) => (
                        "refused",
                        None,
                        Some(format!(
                            "this Operation denies {kind} {target} (green_ink deny {:?})",
                            rule.map_or("", |(_, entry)| entry)
                        )),
                    ),
                    Requirement::NotRequired if rule.is_none() => ("not_required", None, None),
                    Requirement::NotRequired | Requirement::GreenInk => match state
                        .intake
                        .live_approval(&checked.operation, &checked.mission, &scope, now)
                        .map_err(|error| format!("green ink could not be checked: {error}"))?
                    {
                        Some(approval) => {
                            if let Err(error) = state.intake.mark_approval_used(
                                &checked.operation,
                                &approval.request.id,
                                now,
                            ) {
                                tracing::error!(
                                    "green ink approval {:?} was used but not marked: {error}",
                                    approval.request.id
                                );
                            }
                            ("approved", Some(approval.request.id), None)
                        }
                        None => ("needs_approval", None, None),
                    },
                    _ => (
                        "refused",
                        None,
                        Some(format!(
                            "a {clearance} Agent may not {kind} under this Operation's policy"
                        )),
                    ),
                };
            if status == "needs_approval" {
                let run = checked
                    .run
                    .clone()
                    .or_else(|| super::super::run_hold(state, &checked.mission).map(|hold| hold.id));
                let filed = match run {
                    Some(run) => self.request(Asked {
                        operation: checked.operation.clone(),
                        mission: checked.mission.clone(),
                        run,
                        agent: checked.agent.clone(),
                        kind: kind.clone(),
                        target: target.clone(),
                        reason: format!(
                            "The Agent attempted to {kind} {target} and the gate stopped it \
                             until a person approves. Filed by the gate; the Agent gave no \
                             reason of its own."
                        ),
                        links: Vec::new(),
                        options: Vec::new(),
                        form: None,
                        recommended: None,
                        on_expiry: None,
                        // A fresh key each time: an earlier request for the step that no longer stands
                        // (revoked, spent, lapsed) must not be answered in place of a new one.
                        idempotency_key: format!(
                            "gate:{kind}:{target}:{}",
                            uuid::Uuid::new_v4().simple()
                        ),
                        exposed: checked.exposed,
                    }),
                    None => Err("the Mission has no Run to file it under".to_owned()),
                };
                match filed {
                    Ok(answer) if answer.status == "approved" => {
                        status = "approved";
                        request_id = answer.request_id;
                    }
                    Ok(answer) if answer.status == "pending" => {
                        message = if answer.different_step {
                            answer.message
                        } else {
                            Some(format!(
                                "denied until a person approves; request {} is filed. Wait for the \
                                 decision, which arrives as a message",
                                answer.request_id.as_deref().unwrap_or_default()
                            ))
                        };
                        request_id = answer.request_id;
                    }
                    Ok(answer) => {
                        status = "refused";
                        message = answer.message;
                        request_id = answer.request_id;
                    }
                    Err(why) => {
                        status = "refused";
                        message =
                            Some(format!("denied, and the request could not be filed: {why}"));
                    }
                }
            }
            gate_line(
                state,
                &checked.operation,
                &checked.mission,
                &kind,
                &target,
                &format!(
                    "{status}{}{}",
                    request_id
                        .as_deref()
                        .map(|id| format!(" (request {id})"))
                        .unwrap_or_default(),
                    message
                        .as_deref()
                        .map(|why| format!(": {why}"))
                        .unwrap_or_default()
                ),
            );
            answers.push(StepAnswer {
                kind,
                target,
                status,
                request_id,
                message,
            });
        }
        Ok(answers)
    }
}

/// The Station's journal line for a gate decision: whose step, and what became of it.
pub(super) fn gate_line(
    state: &DaemonState,
    operation: &str,
    mission: &str,
    kind: &str,
    target: &str,
    outcome: &str,
) {
    let line = format!(
        "ai6: green ink at {}: Operation {operation:?}, Mission {mission:?}, {kind} {target:?}: {outcome}",
        state.station_id
    );
    #[cfg(test)]
    JOURNAL.lock().unwrap().push(line.clone());
    tracing::info!("{line}");
}

/// The gate lines journaled so far, for tests.
#[cfg(test)]
pub(super) static JOURNAL: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// As [`answer`], except that an approval a person withdrew, or that has lapsed, is not `approved`.
pub(super) fn answer_at(status: &ApprovalStatus, now: f64) -> Answer {
    let mut found = answer(status);
    if let ApprovalStatus::Decided(approval) = status
        && approval.decision == Decision::Approved
        && !approval.is_live(now)
    {
        found.status = if approval.revoked.is_some() {
            "revoked"
        } else {
            "expired"
        }
        .to_owned();
        found.message = Some(
            "the approval no longer covers the step; ask again with a new idempotency_key"
                .to_owned(),
        );
    }
    found
}

pub(super) fn answer(status: &ApprovalStatus) -> Answer {
    let request = status.request();
    match status {
        ApprovalStatus::Pending(_) => Answer {
            request_id: Some(request.id.clone()),
            status: "pending".to_owned(),
            expires_at: Some(request.expires_at),
            message: Some(if request.question {
                "a person answers; the answers arrive as a message".to_owned()
            } else {
                "an operator decides; the decision arrives as a message. Do not take the step \
                 before it is approved"
                    .to_owned()
            }),
            different_step: false,
            option: None,
            answers: None,
        },
        ApprovalStatus::Decided(approval) => Answer {
            request_id: Some(request.id.clone()),
            status: ai6_diptel::word_of(&approval.decision),
            expires_at: approval.expires_at,
            message: approval.note.clone(),
            different_step: false,
            option: approval.option.clone(),
            answers: approval.answers.clone(),
        },
    }
}

/// Validates a step `kind`/`target` against Station bounds and Operation policy.
pub(super) fn check_step(
    policy: &crate::GreenInkPolicy,
    limits: &crate::station::limits::ApprovalLimits,
    clearance: &str,
    kind: &str,
    target: &str,
) -> Result<(ActionScope, Requirement, bool), String> {
    let scope = ActionScope::try_new(kind, target)
        .and_then(|scope| checked_scope(scope, limits))
        .map_err(|e| e.to_string())?;
    let parked = match policy.rule(&scope) {
        Some((StepRule::Deny, entry)) => {
            return Err(format!(
                "the Operation denies {} {} (green_ink deny {entry:?}); the step is not asked for",
                scope.kind, scope.target
            ));
        }
        Some((StepRule::Park, _)) => true,
        _ => false,
    };
    let req = policy.requirement(clearance, &scope);
    if req == Requirement::Refused {
        if !policy.requesters().any(|known| known == clearance) {
            return Err(format!("a {clearance} Agent may not ask for green ink"));
        }
        return Err(format!(
            "the Operation does not govern {:?}; ask for one of: {}",
            scope.kind,
            policy.kinds().collect::<Vec<_>>().join(", ")
        ));
    }
    Ok((scope, req, parked))
}

/// Blocks the Mission for green ink and pauses its Watchdog: waiting for a person is not a
/// stall.
pub(super) fn hold(state: &DaemonState, mission_id: &str) {
    let blocked = state.missions.lock().ok().is_some_and(|mut missions| {
        !missions.get(mission_id).is_some_and(waits)
            && missions.block_for(mission_id, GREEN_INK_REASON).is_ok()
    });
    if let Ok(runs) = state.runs.lock()
        && let Some(operation) = runs.get(mission_id)
    {
        operation.watchdog.pause();
    }
    if blocked {
        sync_run_record(state, mission_id);
        publish_lifecycle(state, mission_id, MissionState::Blocked);
    }
}

/// Whether a Mission waits for green ink.
pub(super) fn waits(mission: &Mission) -> bool {
    mission.state == MissionState::Blocked
        && mission.blocked_reason.as_deref() == Some(GREEN_INK_REASON)
}

/// Ends a Run whose turn completed while its Mission waits for green ink, keeping the
/// Mission blocked so the decision resumes it. `false` when the Mission does not wait.
pub(in super::super) fn end_turn_waiting(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<std::sync::Mutex<guatiao::library::Object<dyn AgentSession>>>,
) -> bool {
    let Some(mission) = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id).cloned())
    else {
        return false;
    };
    let Some(operation_id) = mission.operation_id.as_deref() else {
        return false;
    };
    let pending = state
        .intake
        .mission_approvals(operation_id, mission_id, state.clock.now() as f64)
        .is_ok_and(|statuses| {
            statuses
                .iter()
                .any(|status| matches!(status, ApprovalStatus::Pending(request) if request.awaiting == Awaiting::Person))
        });
    let asked = mission.state == MissionState::Blocked
        && mission.blocked_reason.as_deref() == Some(crate::station::issues::ISSUE_REASON)
        && state
            .intake
            .issue_questions(mission_id)
            .is_ok_and(|questions| {
                questions.iter().any(|question| {
                    question.state
                        == crate::directorates::registry::mission_issues::QuestionState::Open
                })
            });
    if !(asked || waits(&mission) && pending) {
        return false;
    }
    let operation = state.runs.lock().ok().and_then(|mut runs| {
        runs.get(mission_id)
            .is_some_and(|operation| Arc::ptr_eq(&operation.run, run))
            .then(|| runs.remove(mission_id))
            .flatten()
            .inspect(|operation| operation.gate.close())
    });
    if let Some(operation) = operation
        && let Ok(run) = operation.run.lock()
    {
        let _ = run.close();
    }
    sync_run_record(state, mission_id);
    true
}

/// A Mission's live Run and the gate writes to it go through.
pub(super) type LiveRun = (
    Arc<std::sync::Mutex<guatiao::library::Object<dyn AgentSession>>>,
    super::super::RunGate,
);

/// `scope` when it is within the Station's bounds and, unless the operator turned that off,
/// names something a person can decide on.
fn checked_scope(
    scope: ActionScope,
    limits: &crate::station::limits::ApprovalLimits,
) -> std::io::Result<ActionScope> {
    scope.check_size(limits)?;
    if limits.validate_targets {
        scope.check_target()?;
    }
    Ok(scope)
}

/// Refuses an issue step on an issue `mission` is not linked to, unless the Operation turned
/// that off. An unreadable Registry refuses too: the check is a default that fails closed.
pub(super) fn check_links(
    state: &DaemonState,
    policy: &crate::GreenInkPolicy,
    mission: &str,
    scope: &ActionScope,
) -> Result<(), String> {
    use crate::directorates::registry::mission_issues::LinkState;
    if !policy.check_issue_links() {
        return Ok(());
    }
    let linked: Vec<String> = state
        .intake
        .issue_links(mission)
        .map_err(|error| format!("the Mission's issue links could not be read: {error}"))?
        .iter()
        .filter(|link| link.state == LinkState::Active)
        .map(|link| link.name())
        .collect();
    scope.check_issue_link(&linked).map_err(|e| e.to_string())
}

/// What `mission` is linked to: its active links and the branches they and its safe house name.
fn linked_resources(
    state: &DaemonState,
    mission: &str,
) -> Result<crate::directorates::m::approvals::LinkedResources, String> {
    use crate::directorates::registry::mission_issues::LinkState;
    let links = state
        .intake
        .issue_links(mission)
        .map_err(|error| format!("the Mission's links could not be read: {error}"))?;
    let active = links.iter().filter(|link| link.state == LinkState::Active);
    let mut linked = crate::directorates::m::approvals::LinkedResources::default();
    for link in active {
        linked.items.push(link.name());
        linked.branches.extend(link.branch.clone());
    }
    let own = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission).cloned())
        .and_then(|mission| mission.safe_house.and_then(|house| house.branch));
    linked.branches.extend(own);
    linked.branches.sort();
    linked.branches.dedup();
    Ok(linked)
}

/// Checks the target of a `merge`, `push`, `release` or `delete` step against what `mission` is
/// linked to, and where `tracker` answers, against the tracker. Refused naming the target and
/// what it was compared with. Otherwise the step as `KIND TARGET` when the tracker could not be
/// asked about it (so the request says it was not checked there), or `None` when it was.
pub(super) fn check_targets(
    state: &DaemonState,
    policy: &crate::GreenInkPolicy,
    mission: &str,
    scope: &ActionScope,
    tracker: &dyn Fn(&str, crate::TargetLookup) -> Option<crate::TargetAnswer>,
) -> Result<Option<String>, String> {
    let Some(kind) = crate::TargetKind::of_step(&scope.kind) else {
        return Ok(None);
    };
    let unchecked = Some(format!("{} {}", scope.kind, scope.target.trim()));
    if !policy.check_issue_links() {
        return Ok(unchecked);
    }
    let linked = linked_resources(state, mission)?;
    scope
        .check_resource_link(&linked)
        .map_err(|error| error.to_string())?;
    let Some((name, item)) = scope
        .linked_pull(&linked)
        .and_then(|held| held.split_once(':'))
    else {
        return Ok(unchecked);
    };
    let lookup = crate::TargetLookup {
        kind,
        target: item.to_owned(),
    };
    let Some(answer) = tracker(name, lookup).filter(|answer| answer.answered) else {
        return Ok(unchecked);
    };
    if !answer.resolves {
        return Err(format!(
            "a merge step names {:?}, which {name} does not find as {item:?}",
            scope.target.trim()
        ));
    }
    if let Some(head) = answer
        .head
        .filter(|head| !linked.branches.is_empty() && !linked.branches.contains(head))
    {
        return Err(format!(
            "a merge step names {:?}, which {name} says is opened from {:?}, and the Mission's \
             branches are {}",
            scope.target.trim(),
            head,
            linked.branches.join(", ")
        ));
    }
    Ok(None)
}

/// The tracker of `operation`'s source `name` asked about a step target; `None` when there is no
/// such source, its provider cannot be built here, or the call fails.
pub(super) fn ask_tracker(
    state: &DaemonState,
    operation: &crate::directorates::m::roster::Operation,
    name: &str,
    lookup: crate::TargetLookup,
) -> Option<crate::TargetAnswer> {
    use crate::station::sources::{build_tracker, source_setups};
    let setup = source_setups(operation, &crate::station::limits::SourceLimits::default())
        .into_iter()
        .find_map(|setup| setup.ok().filter(|setup| setup.name == name))?;
    build_tracker(&state.plugins, &setup.provider, &setup.settings)
        .ok()?
        .target(lookup)
        .ok()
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

    #[tokio::test]
    async fn a_turn_that_ends_while_waiting_is_resumed_with_the_refusal() {
        let root = tempfile::tempdir().unwrap();
        let (state, mission_id) = station(root.path(), "reject");
        start_mission_by_id(&state, &mission_id).await;
        wait_for_state(&state, &mission_id, MissionState::Blocked).await;
        let answer: serde_json::Value =
            serde_json::from_str(&call_tool(&state, &mission_id, push_main("push-2")).await)
                .unwrap();
        let request_id = answer["request_id"].as_str().unwrap().to_owned();
        let run = state.runs.lock().unwrap()[&mission_id].run.clone();

        assert!(end_turn_waiting(&state, &mission_id, &run));
        assert!(!state.runs.lock().unwrap().contains_key(&mission_id));
        assert_eq!(mission(&state, &mission_id).state, MissionState::Blocked);
        deliver_decisions(&state).await;
        let resumed_for = |mission_id: &str| {
            RECORDED_RESUMES
                .lock()
                .unwrap()
                .iter()
                .find(|resume| resume.mission_id.as_str() == mission_id)
                .cloned()
        };
        assert!(
            resumed_for(&mission_id).is_none(),
            "nothing resumes before the decision"
        );

        state
            .intake
            .decide_approval(
                "G",
                &request_id,
                &Ruling::reject(
                    "operator-q",
                    1,
                    now(&state),
                    Some("not before the audit".into()),
                ),
            )
            .unwrap();
        deliver_decisions(&state).await;
        let message = resumed_for(&mission_id)
            .expect("the decision resumes the Run")
            .message
            .unwrap_or_default();
        assert!(
            message.contains(&request_id)
                && message.contains("rejected by operator-q: not before the audit"),
            "{message}"
        );
        state.stopping.store(true, Ordering::Release);
    }

    #[tokio::test]
    async fn a_turn_that_ends_while_waiting_is_resumed_with_notes() {
        let root = tempfile::tempdir().unwrap();
        let (state, mission_id) = station(root.path(), "rework-resume");
        start_mission_by_id(&state, &mission_id).await;
        wait_for_state(&state, &mission_id, MissionState::Blocked).await;
        let answer: serde_json::Value = serde_json::from_str(
            &call_tool(&state, &mission_id, push_main("rework-resume-1")).await,
        )
        .unwrap();
        let request_id = answer["request_id"].as_str().unwrap().to_owned();
        let run = state.runs.lock().unwrap()[&mission_id].run.clone();

        assert!(end_turn_waiting(&state, &mission_id, &run));
        assert!(!state.runs.lock().unwrap().contains_key(&mission_id));
        state
            .intake
            .amend_approval(
                "G",
                &request_id,
                &Amendment::Rework {
                    by: "operator-q".into(),
                    revision: 1,
                    note: "push the release branch instead".into(),
                    at: now(&state),
                },
                now(&state),
            )
            .unwrap();
        deliver_decisions(&state).await;
        let message = RECORDED_RESUMES
            .lock()
            .unwrap()
            .iter()
            .find(|resume| resume.mission_id.as_str() == mission_id)
            .and_then(|resume| resume.message.clone())
            .expect("notes resume the closed Run");
        assert!(
            message.contains(&request_id) && message.contains("push the release branch instead"),
            "{message}"
        );
        let Some(ApprovalStatus::Pending(request)) = state
            .intake
            .approval("G", &request_id, now(&state))
            .unwrap()
        else {
            panic!("the request stays pending");
        };
        assert!(request.thread[0].told_at.is_some());
        state.stopping.store(true, Ordering::Release);
    }

    #[tokio::test]
    async fn ask_person_blocks_the_mission_and_resumes_it_with_typed_answers() {
        let root = tempfile::tempdir().unwrap();
        let (state, mission_id) = station(root.path(), "ask-person");
        start_mission_by_id(&state, &mission_id).await;
        wait_for_state(&state, &mission_id, MissionState::Blocked).await;

        let form = serde_json::json!({
            "type": "object",
            "properties": {
                "target_env": {
                    "type": "string",
                    "title": "Environment",
                    "enum": ["staging", "production"]
                },
                "replicas": {
                    "type": "integer",
                    "title": "Replicas",
                    "minimum": 1,
                    "maximum": 10
                }
            },
            "required": ["target_env", "replicas"]
        });

        let sensitive = call_named(
            &state,
            &mission_id,
            "ask_person",
            serde_json::json!({
                "title": "Credentials",
                "reason": "need token",
                "form": {
                    "type": "object",
                    "properties": { "token": { "type": "string", "x-sensitive": true } }
                },
                "idempotency_key": "ask-secret"
            }),
        )
        .await;
        assert!(sensitive.contains("secret_request"), "{sensitive}");

        let asked: serde_json::Value = serde_json::from_str(
            &call_named(
                &state,
                &mission_id,
                "ask_person",
                serde_json::json!({
                    "title": "Deploy settings",
                    "reason": "Pick environment and replica count",
                    "form": form,
                    "idempotency_key": "ask-1"
                }),
            )
            .await,
        )
        .unwrap();
        assert_eq!(asked["status"], "pending", "{asked}");
        let request_id = asked["request_id"].as_str().unwrap().to_owned();
        assert_eq!(mission(&state, &mission_id).state, MissionState::Blocked);

        let run = state.runs.lock().unwrap()[&mission_id].run.clone();
        assert!(end_turn_waiting(&state, &mission_id, &run));

        let answers = serde_json::from_value(
            serde_json::json!({ "target_env": "production", "replicas": 4 }),
        )
        .unwrap();
        state
            .intake
            .decide_approval(
                "G",
                &request_id,
                &Ruling::approve("operator-q", 1, now(&state), now(&state) + 600.0)
                    .answers(answers),
            )
            .unwrap();
        deliver_decisions(&state).await;
        let message = RECORDED_RESUMES
            .lock()
            .unwrap()
            .iter()
            .find(|resume| resume.mission_id.as_str() == mission_id)
            .and_then(|resume| resume.message.clone())
            .expect("the answers resume the closed Run");
        assert!(
            message.contains(&request_id)
                && message.contains("\"target_env\":\"production\"")
                && message.contains("\"replicas\":4"),
            "{message}"
        );
        state.stopping.store(true, Ordering::Release);
    }

    /// What Claude Code's `PreToolUse` hook gets for a Bash call, answered as `ai6 green-ink
    /// gate` answers it, through the Run's own Cable endpoint.
    async fn hook(
        environment: &std::collections::BTreeMap<String, String>,
        cwd: &FsPath,
        command: &str,
    ) -> Option<serde_json::Value> {
        use crate::directorates::section_00::gate::{GateClient, pre_tool_use};
        let input = serde_json::json!({
            "session_id": "claude-session",
            "transcript_path": "/tmp/transcript.jsonl",
            "cwd": cwd,
            "permission_mode": "default",
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": { "command": command, "description": "run it", "timeout": 120000 },
            "tool_use_id": "toolu_01"
        })
        .to_string();
        let client = GateClient::from_environment(environment);
        tokio::task::spawn_blocking(move || pre_tool_use(&input, client.as_ref()))
            .await
            .unwrap()
            .map(|output| serde_json::from_str(&output).unwrap())
    }

    /// The events of Mission `mission_id` on Operation G's timeline named `action`.
    fn run_events(state: &DaemonState, mission_id: &str, action: &str) -> Vec<TimelineEvent> {
        state
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .filter(|event| {
                event.kind == "run"
                    && event.action == action
                    && event.mission.as_deref() == Some(mission_id)
            })
            .collect()
    }

    /// The way a Run in this process reaches its own gate.
    fn own_path(state: &DaemonState, mission_id: &str) -> Option<super::super::super::recovery::GatePath> {
        let runs = state.runs.lock().unwrap();
        let endpoint = runs.get(mission_id)?.cables_mcp.as_ref()?;
        Some(super::super::super::recovery::GatePath::Local {
            url: endpoint.url().to_owned(),
            token: endpoint.token().to_owned(),
        })
    }

    /// A check of `path` with `tries` tries, as quick as a test needs.
    fn checked(
        state: &DaemonState,
        path: Option<super::super::super::recovery::GatePath>,
        tries: u32,
    ) -> super::super::super::recovery::GateCheck {
        let mut check = super::super::super::recovery::GateCheck::new(state, path);
        check.tries = tries;
        check.wait = Duration::from_millis(5);
        check.timeout = Duration::from_secs(5);
        check
    }

    #[tokio::test]
    async fn a_cause_longer_than_the_timeline_takes_is_cut_and_still_written() {
        use super::super::super::recovery::{note_cause, timeline_text};
        let root = tempfile::tempdir().unwrap();
        let (state, mission_id) = patient_station(root.path(), "long-cause");
        let max = state.intake.limits().timeline.text_bytes.or_max();
        let long = format!("first line\n{}\u{7}", "x".repeat(300));
        assert!(long.len() > max);
        note_cause(
            &state,
            &mission_id,
            "fenced",
            Some("run-1"),
            [(TimelineDetailKey::Reason, long)],
        );
        let written = run_events(&state, &mission_id, "fenced");
        assert_eq!(written.len(), 1, "the event is not dropped for its length");
        let reason = &written[0].detail[TimelineDetailKey::Reason];
        assert!(reason.len() <= max && !reason.contains(char::is_control));
        assert!(reason.starts_with("first line"), "{reason}");

        // A multi-byte character is never cut in two, and an empty value is not an empty one.
        let wide = "\u{e9}".repeat(max);
        assert!(timeline_text(&wide, max).len() <= max);
        assert_eq!(timeline_text("\n\t", max), "-");
    }

    #[tokio::test]
    async fn a_reattached_runs_gate_is_checked_and_the_outcome_is_reported() {
        use super::super::super::recovery::{GatePath, check_gate_after_reattach};
        let root = tempfile::tempdir().unwrap();
        let (state, mission_id) = patient_station(root.path(), "reattach-gate");
        start_mission_by_id(&state, &mission_id).await;
        wait_for_state(&state, &mission_id, MissionState::Blocked).await;

        // The Run's own endpoint answers a check with no steps.
        let own = checked(
            &state,
            Some(own_path(&state, &mission_id).expect("the started Run has a Cable endpoint")),
            2,
        );
        let (worker, id) = (state.clone(), mission_id.clone());
        tokio::task::spawn_blocking(move || {
            check_gate_after_reattach(&worker, &id, Some("run-1"), own)
        })
        .await
        .unwrap()
        .expect("a gate that answers is not refused");
        assert_eq!(run_events(&state, &mission_id, "gate-checked").len(), 1);

        // A port nothing listens on, as the channel of a forward that did not come back.
        let closed = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!(
                "http://127.0.0.1:{}/mcp",
                listener.local_addr().unwrap().port()
            )
        };
        // A channel that does not answer is refused, with its cause on the timeline.
        let unreachable = closed.clone();
        let (worker, id) = (state.clone(), mission_id.clone());
        let refused = tokio::task::spawn_blocking(move || {
            check_gate_after_reattach(
                &worker,
                &id,
                Some("run-1"),
                checked(
                    &worker,
                    Some(GatePath::Local {
                        url: unreachable,
                        token: "token".to_owned(),
                    }),
                    2,
                ),
            )
        })
        .await
        .unwrap()
        .expect_err("a gate that cannot be reached is refused");
        assert!(refused.contains("unavailable after re-attach"), "{refused}");
        let down = run_events(&state, &mission_id, "gate-unavailable");
        assert_eq!(down.len(), 1);
        assert_eq!(down[0].run.as_deref(), Some("run-1"));
        assert!(down[0].detail[TimelineDetailKey::Reason].contains("unavailable"));

        // Switching the check off is allowed and reported.
        let (worker, id) = (state.clone(), mission_id.clone());
        tokio::task::spawn_blocking(move || {
            check_gate_after_reattach(
                &worker,
                &id,
                None,
                checked(
                    &worker,
                    Some(GatePath::Local {
                        url: closed,
                        token: "token".to_owned(),
                    }),
                    0,
                ),
            )
        })
        .await
        .unwrap()
        .expect("a skipped check refuses nothing");
        assert_eq!(
            run_events(&state, &mission_id, "gate-check-skipped").len(),
            1
        );
        state.stopping.store(true, Ordering::Release);
    }

    #[tokio::test]
    async fn the_gate_holds_a_protected_push_until_green_ink_covers_it() {
        let root = tempfile::tempdir().unwrap();
        // A quiet Run must not stall while a loaded runner makes the gate's calls.
        let agents = "[agent.007]\nhandler = \"mock-recorder\"\nclearance = \"field\"\n\
                      [agent.007.limits]\nstall_timeout = 300\n";
        let state = test_state(root.path(), "", agents);
        let mission_id = format!("green-ink-gate-{}", std::process::id());
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new(&mission_id).unwrap(),
                Some("G".to_owned()),
                "push the release".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        start_mission_by_id(&state, &mission_id).await;
        wait_for_state(&state, &mission_id, MissionState::Blocked).await;
        let environment = state.runs.lock().unwrap()[&mission_id].environment.clone();
        // The hook runs in the Agent's checkout: a repository on `main` with a Mission branch.
        let checkout = tempfile::tempdir().unwrap();
        let path = checkout.path().to_string_lossy().into_owned();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "first",
            ],
            &["branch", "ai6/work"],
        ] {
            let mut full = vec!["-C".to_owned(), path.clone()];
            full.extend(args.iter().map(|arg| (*arg).to_owned()));
            assert!(
                crate::directorates::section_00::gate::local_git(&full)
                    .unwrap()
                    .0,
                "git {full:?}"
            );
        }
        let cwd = checkout.path();

        let held = hook(&environment, cwd, "git push origin main")
            .await
            .expect("a protected push is held");
        let output = &held["hookSpecificOutput"];
        assert_eq!(output["hookEventName"], "PreToolUse");
        assert_eq!(output["permissionDecision"], "deny");
        let reason = output["permissionDecisionReason"].as_str().unwrap();
        assert!(
            reason.contains("is filed") && reason.contains("origin:refs/heads/main"),
            "{reason}"
        );
        assert!(
            hook(&environment, cwd, "git push origin ai6/work")
                .await
                .is_none(),
            "a Mission branch needs no green ink"
        );
        assert!(hook(&environment, cwd, "cargo test").await.is_none());
        let filed = state.intake.pending_approvals("G", now(&state)).unwrap();
        assert_eq!(filed.len(), 1, "the gate files the push it denied");
        assert!(reason.contains(&filed[0].id), "{reason}");

        let answer: serde_json::Value = serde_json::from_str(
            &call_tool(
                &state,
                &mission_id,
                serde_json::json!({
                    "kind": "push",
                    "target": "origin:main",
                    "reason": "release 2.0 is tagged",
                    "idempotency_key": "gate-push",
                }),
            )
            .await,
        )
        .unwrap();
        let request_id = answer["request_id"].as_str().unwrap().to_owned();
        assert_eq!(
            request_id, filed[0].id,
            "the Agent's own request is the one filed"
        );
        assert!(
            hook(&environment, cwd, "git push origin main")
                .await
                .is_some(),
            "a pending request does not cover the step"
        );
        state
            .intake
            .decide_approval(
                "G",
                &request_id,
                &Ruling::approve("operator-m", 1, now(&state), now(&state) + 600.0),
            )
            .unwrap();
        assert_eq!(
            hook(&environment, cwd, "git push --force-with-lease origin main").await,
            None,
            "the approval covers the push"
        );
        assert!(
            hook(&environment, cwd, "git push origin refs/tags/v2.0")
                .await
                .is_some(),
            "and nothing else"
        );

        state
            .intake
            .revoke_approval(
                "G",
                &request_id,
                &crate::directorates::registry::approvals::Revocation::new(
                    "operator-m",
                    now(&state),
                    None,
                ),
            )
            .unwrap();
        assert!(
            hook(&environment, cwd, "git push origin main")
                .await
                .is_some(),
            "a revoked approval covers nothing"
        );
        state.stopping.store(true, Ordering::Release);
    }

    /// Runs one turn of a fake external ACP agent that asks leave to run `command`, with the
    /// gate as its decider, and answers the events the Run produced and the option the
    /// agent was answered with.
    async fn external_turn(
        environment: &std::collections::BTreeMap<String, String>,
        cwd: &FsPath,
        command: &'static str,
    ) -> (Vec<AgentEvent>, String) {
        use crate::directorates::section_00::acp::{AcpOptions, AcpRun, GateDecider};
        use coqui_acp_provider::AgentSession as _;
        let outcome = Arc::new(std::sync::Mutex::new(None));
        let channel = crate::station::acp::testing::command_agent(command, outcome.clone());
        let options = AcpOptions {
            cwd: cwd.to_string_lossy().into_owned(),
            prompt: Some("go".to_owned()),
            decider: Arc::new(GateDecider::from_environment(environment, cwd)),
            ..AcpOptions::default()
        };
        tokio::task::spawn_blocking(move || {
            let run = AcpRun::connect(channel, options, None).unwrap();
            let mut events = Vec::new();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while std::time::Instant::now() < deadline {
                if let Some(event) = run.next_event(100).unwrap() {
                    let done = event.kind == "completed";
                    events.push(event);
                    if done {
                        break;
                    }
                }
            }
            let answered = outcome
                .lock()
                .unwrap()
                .clone()
                .expect("the agent was answered");
            let chosen = answered["outcome"]["optionId"].as_str().unwrap().to_owned();
            (events, chosen)
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn an_external_agents_permission_request_is_judged_by_the_same_gate() {
        let root = tempfile::tempdir().unwrap();
        let agents = "[agent.007]\nhandler = \"mock-recorder\"\nclearance = \"field\"\n\
                      [agent.007.limits]\nstall_timeout = 300\n";
        let state = test_state(root.path(), "", agents);
        let mission_id = format!("green-ink-acp-{}", std::process::id());
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new(&mission_id).unwrap(),
                Some("G".to_owned()),
                "push the release".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        start_mission_by_id(&state, &mission_id).await;
        wait_for_state(&state, &mission_id, MissionState::Blocked).await;
        let environment = state.runs.lock().unwrap()[&mission_id].environment.clone();
        let checkout = tempfile::tempdir().unwrap();
        let path = checkout.path().to_string_lossy().into_owned();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "first",
            ],
        ] {
            let mut full = vec!["-C".to_owned(), path.clone()];
            full.extend(args.iter().map(|arg| (*arg).to_owned()));
            assert!(
                crate::directorates::section_00::gate::local_git(&full)
                    .unwrap()
                    .0,
                "git {full:?}"
            );
        }
        let cwd = checkout.path();

        // A protected push is refused, and the refusal is in the Run's events.
        let (events, chosen) = external_turn(&environment, cwd, "git push origin main").await;
        assert_eq!(chosen, "no");
        let refusal = events
            .iter()
            .find(|event| event.kind == "permission")
            .and_then(|event| event.text.as_deref())
            .expect("the refusal is an event");
        assert!(
            refusal.contains("refused") && refusal.contains("is filed"),
            "{refusal}"
        );
        // A command that takes no governed step goes ahead.
        let (events, chosen) = external_turn(&environment, cwd, "cargo test").await;
        assert_eq!(chosen, "yes");
        assert!(events.iter().any(|event| {
            event.kind == "permission" && event.text.as_deref().unwrap().contains("granted")
        }));

        // Once green ink covers the push, the same request is allowed.
        let answer: serde_json::Value = serde_json::from_str(
            &call_tool(
                &state,
                &mission_id,
                serde_json::json!({
                    "kind": "push",
                    "target": "origin:main",
                    "reason": "release 2.0 is tagged",
                    "idempotency_key": "acp-push",
                }),
            )
            .await,
        )
        .unwrap();
        let request_id = answer["request_id"].as_str().unwrap().to_owned();
        state
            .intake
            .decide_approval(
                "G",
                &request_id,
                &Ruling::approve("operator-m", 1, now(&state), now(&state) + 600.0),
            )
            .unwrap();
        let (_, chosen) = external_turn(&environment, cwd, "git push origin main").await;
        assert_eq!(chosen, "yes");
        state.stopping.store(true, Ordering::Release);
    }

    #[tokio::test]
    async fn a_request_keeps_the_links_its_agent_gave_and_refuses_a_bad_one() {
        let root = tempfile::tempdir().unwrap();
        let (state, mission_id) = patient_station(root.path(), "links");
        let _stop = StopAtEnd(state.clone());
        start_mission_by_id(&state, &mission_id).await;
        wait_for_state(&state, &mission_id, MissionState::Blocked).await;

        let mut bad = push_main("links-bad");
        bad["links"] = serde_json::json!([{ "label": "PR", "url": "http://a.example/1" }]);
        let refused = call_tool(&state, &mission_id, bad).await;
        assert!(refused.contains("https"), "{refused}");
        assert!(
            state
                .intake
                .pending_approvals("G", now(&state))
                .unwrap()
                .is_empty()
        );

        let mut good = push_main("links-good");
        good["links"] = serde_json::json!([
            { "label": "PR 42", "url": "https://github.com/o/n/pull/42" },
        ]);
        let answer: serde_json::Value =
            serde_json::from_str(&call_tool(&state, &mission_id, good).await).unwrap();
        assert_eq!(answer["status"], "pending", "{answer}");
        let pending = state.intake.pending_approvals("G", now(&state)).unwrap();
        assert_eq!(
            pending[0].links,
            [ApprovalLink::new("PR 42", "https://github.com/o/n/pull/42")]
        );
    }

    #[test]
    fn the_policy_denies_and_parks_the_steps_it_lists() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(
            root.path(),
            "[operation.G.green_ink]\ndeny = [\"release refs/tags/v0.*\"]\npark = [\"merge PR 7\"]\n\
             [operation.G.green_ink.unattended]\nfield = [\"merge\"]\n",
            AGENTS,
        );
        let mission_id = format!("green-ink-rules-{}", std::process::id());
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new(&mission_id).unwrap(),
                Some("G".to_owned()),
                "release the work".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        let desk = Desk::new(state.clone());
        let denied = desk
            .request(asked(&mission_id, "007", "release", "tag v0.3.0"))
            .unwrap_err();
        assert!(
            denied.contains("denies") && denied.contains("v0.*"),
            "{denied}"
        );
        let checked = desk
            .check(Checked {
                operation: "G".to_owned(),
                mission: mission_id.clone(),
                run: Some("provider-id-direct".to_owned()),
                exposed: false,
                agent: "007".to_owned(),
                steps: vec![("release".to_owned(), "refs/tags/v0.3.0".to_owned())],
            })
            .unwrap();
        assert_eq!(checked[0].status, "refused");
        assert!(
            state
                .intake
                .pending_approvals("G", now(&state))
                .unwrap()
                .is_empty(),
            "a denied step files nothing"
        );

        assert_eq!(
            desk.request(asked(&mission_id, "007", "merge", "PR 8"))
                .unwrap()
                .status,
            "not_required",
            "unattended for field"
        );
        assert_eq!(
            desk.request(asked(&mission_id, "007", "merge", "PR 7"))
                .unwrap()
                .status,
            "pending",
            "a parked step waits whatever the policy lets through"
        );
    }

    #[test]
    fn a_gate_check_that_errors_is_journaled_and_names_why() {
        let root = tempfile::tempdir().unwrap();
        let (state, mission_id) = station(root.path(), "errors");
        let desk = Desk::new(state);
        let error = desk
            .check(Checked {
                operation: "Nowhere".to_owned(),
                mission: mission_id.clone(),
                run: None,
                exposed: false,
                agent: "007".to_owned(),
                steps: vec![("push".to_owned(), "origin:refs/heads/errors".to_owned())],
            })
            .unwrap_err();
        assert!(error.contains("not configured"), "{error}");
        let lines: Vec<String> = JOURNAL
            .lock()
            .unwrap()
            .iter()
            .filter(|line| line.contains("origin:refs/heads/errors"))
            .cloned()
            .collect();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains("error: the Operation is not configured"),
            "{lines:?}"
        );
    }

    #[test]
    fn a_denied_step_is_filed_or_refused_naming_why_it_was_not() {
        let root = tempfile::tempdir().unwrap();
        let (state, mission_id) = station(root.path(), "denied");
        let desk = Desk::new(state.clone());
        let check = |run: Option<&str>| {
            desk.check(Checked {
                operation: "G".to_owned(),
                mission: mission_id.clone(),
                run: run.map(str::to_owned),
                exposed: false,
                agent: "007".to_owned(),
                steps: vec![("push".to_owned(), "origin:refs/heads/main".to_owned())],
            })
            .unwrap()
            .remove(0)
        };
        // The Mission has no Run on record, so nothing can be filed under one: loud, not silent.
        let unfiled = check(None);
        assert_eq!(unfiled.status, "refused");
        assert!(
            unfiled
                .message
                .as_deref()
                .unwrap()
                .contains("could not be filed"),
            "{unfiled:?}"
        );
        assert!(
            state
                .intake
                .pending_approvals("G", now(&state))
                .unwrap()
                .is_empty()
        );

        let filed = check(Some("provider-id-direct"));
        assert_eq!(filed.status, "needs_approval");
        let id = filed
            .request_id
            .clone()
            .expect("the filed request is named");
        let pending = state.intake.pending_approvals("G", now(&state)).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, id);
        let again = check(Some("provider-id-later"));
        assert_eq!(
            again.request_id.as_deref(),
            Some(id.as_str()),
            "one request"
        );
        assert_eq!(
            state
                .intake
                .pending_approvals("G", now(&state))
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn a_malformed_merge_or_release_target_is_refused_at_filing_unless_the_operator_turns_the_check_off()
     {
        let root = tempfile::tempdir().unwrap();
        let (mut state, mission_id) = station(root.path(), "targets");
        let desk = Desk::new(state.clone());
        let pending = |state: &DaemonState| {
            state
                .intake
                .pending_approvals("G", now(state))
                .unwrap()
                .len()
        };
        for (kind, target) in [("merge", "PR banana"), ("release", "tag ")] {
            let refused = desk
                .request(asked(&mission_id, "007", kind, target))
                .unwrap_err();
            assert!(refused.contains(kind), "{refused}");
            let checked = desk
                .check(Checked {
                    operation: "G".to_owned(),
                    mission: mission_id.clone(),
                    run: Some("provider-id-direct".to_owned()),
                    exposed: false,
                    agent: "007".to_owned(),
                    steps: vec![(kind.to_owned(), target.to_owned())],
                })
                .unwrap_err();
            assert!(checked.contains(kind), "{checked}");
        }
        assert_eq!(pending(&state), 0, "nothing was filed");
        let filed = desk
            .request(asked(&mission_id, "007", "merge", "PR 12"))
            .unwrap();
        assert_eq!(filed.status, "pending");
        let at = now(&state);
        state
            .intake
            .decide_approval(
                "G",
                &filed.request_id.unwrap(),
                &Ruling::reject("m", 1, at, None),
            )
            .unwrap();

        // The operator may turn the check off: the same garbage is then filed.
        let mut limits = state.station.limits().clone();
        limits.approvals.validate_targets = false;
        let runtime = crate::directorates::m::config::StationRuntime {
            approvals: limits.approvals.clone(),
            ..Default::default()
        };
        let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_section("station", &runtime)
            .unwrap();
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].key, "approvals.validate_targets");
        state.station = state.station.clone().into_builder().limits(limits).build();
        let loose = Desk::new(state.clone())
            .request(asked(&mission_id, "007", "merge", "PR banana"))
            .unwrap();
        assert_eq!(loose.status, "pending");
        assert_eq!(pending(&state), 1);
    }

    #[test]
    fn an_issue_step_names_only_an_issue_its_mission_is_linked_to() {
        let root = tempfile::tempdir().unwrap();
        let (state, mission_id) = station(root.path(), "linked");
        link_issue(&state, &mission_id, "o/r#12", LinkState::Active);
        link_issue(&state, &mission_id, "o/r#13", LinkState::Unlinked);
        let desk = Desk::new(state.clone());
        for (kind, target) in [
            ("issue-comment", "gh:o/r#99"),
            ("issue-close", "gh:o/r#13"),
            ("issue-assign", "jira:o/r#12"),
        ] {
            let refused = desk
                .request(asked(&mission_id, "007", kind, target))
                .unwrap_err();
            assert!(
                refused.contains("gh:o/r#12") && refused.contains("not among"),
                "{refused}"
            );
            let gated = desk
                .check(Checked {
                    operation: "G".to_owned(),
                    mission: mission_id.clone(),
                    run: Some("provider-id-direct".to_owned()),
                    exposed: false,
                    agent: "007".to_owned(),
                    steps: vec![(kind.to_owned(), target.to_owned())],
                })
                .unwrap_err();
            assert!(gated.contains("gh:o/r#12"), "{gated}");
        }
        assert!(
            state
                .intake
                .pending_approvals("G", now(&state))
                .unwrap()
                .is_empty(),
            "nothing was filed for a person to sign"
        );
        // A Mission with no link at all says so.
        let bare = desk
            .request(asked("mission-2", "007", "issue-close", "gh:o/r#12"))
            .unwrap_err();
        assert!(bare.contains("linked to no issue"), "{bare}");

        let linked = desk
            .request(asked(&mission_id, "007", "issue-comment", "gh:o/r#12"))
            .unwrap();
        assert_eq!(linked.status, "pending");
    }
}
