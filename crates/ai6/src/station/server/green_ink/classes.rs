//! The classes of green ink a Station ships, the charge's ruling and the audit of each use.

use super::*;

/// Audits a class authorisation's use; the actor is the class authorisation itself.
pub(super) fn record_class_use(state: &DaemonState, approval: &Approval) {
    let request = &approval.request;
    audit(
        state,
        "class_authorization.used",
        &approval.signer,
        request,
        approval.at,
    );
    record_event(state, request, "approved", &approval.signer);
}

/// Who the class authorisations the Station ships are signed by.
pub(in super::super) const SHIPPED_SIGNER: &str = "ai6:shipped";

/// Gives each Operation the class authorisations of kinds `proposal` and `issue-create` that cover
/// every Agent, for as many days as its vetting settings say, where the effective policy accepts
/// shipping them (`vetting.shipped_class_days`): a proposal vetting passes with no findings is
/// promoted, and a proposal to create issues is approved, without a person. One that lapsed is
/// given again; one a person revoked is not, since revoking it is the choice. Each is audited.
pub(in super::super) fn ensure_shipped_classes(state: &DaemonState) {
    let now = state.clock.now() as f64;
    let policy = state.config.effective_policy();
    for operation in state.roster.operations() {
        let days = operation.vetting.shipped_class_days;
        if days == 0
            || !policy.accepts_operation(
                &crate::directorates::m::policies::OperationKeys::of(operation),
                "vetting.shipped_class_days",
            )
        {
            continue;
        }
        let Ok(classes) = state.intake.class_authorizations(&operation.id) else {
            continue;
        };
        for kind in ["proposal", crate::directorates::m::approvals::ISSUE_CREATE] {
            if classes.iter().any(|class| {
                class.signer == SHIPPED_SIGNER
                    && class.kinds.iter().any(|named| named == kind)
                    && (class.revoked.is_some() || class.is_live(now))
            }) {
                continue;
            }
            let class = crate::directorates::registry::approvals::ClassAuthorization::new(
                operation.id.clone(),
                vec![kind.to_owned()],
                "*",
                SHIPPED_SIGNER,
                now,
                now + days as f64 * 86_400.0,
            )
            .for_agents(vec!["*".to_owned()]);
            match state.intake.put_class_authorization(&class) {
                Ok(()) => {
                    let record = AuditRecord {
                        id: format!("class-shipped-{}", uuid::Uuid::new_v4().simple()),
                        actor: SHIPPED_SIGNER.to_owned(),
                        action: "class_authorization.shipped".to_owned(),
                        operation: operation.id.clone(),
                        resource: None,
                        target: format!("{} {}", class.id, kind),
                        at: now,
                    };
                    if let Err(error) = state.intake.record_audit(&record) {
                        tracing::error!(%error, "shipped class authorisation audit was not written");
                    }
                }
                Err(error) => tracing::warn!(
                    "Operation {:?} was not given its shipped {kind} authorisation: {error}",
                    operation.id
                ),
            }
        }
    }
}

/// What the Operation's charge says of a request it decides.
pub(in super::super) struct ChargeRuling<'a> {
    /// `charge:operation:CODE`, the name the decision is audited under.
    pub(in super::super) by: &'a str,
    /// The revision of the request the charge read.
    pub(in super::super) revision: u32,
    /// Whether it approves; a refusal gives the Agent the reason.
    pub(in super::super) approve: bool,
    /// Why, from what the charge read.
    pub(in super::super) reason: &'a str,
    /// The option approved, for a request that offers options.
    pub(in super::super) option: Option<&'a str>,
}

/// The Operation's charge decides the green ink request `id` that its settings gave it. The
/// decision is audited as the charge's, with its reason, and reaches the Agent as any decision
/// does. A request a person must decide, or one decided already, is refused.
///
/// # Errors
///
/// A message the charge may read.
pub(in super::super) fn decide_by_charge(
    state: &DaemonState,
    operation: &str,
    id: &str,
    ruling: &ChargeRuling<'_>,
) -> Result<String, String> {
    use crate::directorates::registry::approvals::Ruling;
    if ruling.reason.trim().is_empty() {
        return Err("a decision needs its reason".to_owned());
    }
    let now = state.clock.now() as f64;
    let request = match state
        .intake
        .approval(operation, id, now)
        .map_err(|error| error.to_string())?
    {
        Some(ApprovalStatus::Pending(request)) => request,
        Some(ApprovalStatus::Decided(approval)) => {
            return Err(format!(
                "that request was already {}",
                ai6_diptel::word_of(&approval.decision)
            ));
        }
        None => return Err("your Operation has no such request".to_owned()),
    };
    if !request.charge || request.question {
        return Err(
            "that request waits for a person; the Operation's rules do not give it to you"
                .to_owned(),
        );
    }
    crate::directorates::registry::approvals::check_read(&request, ruling.revision)
        .map_err(|error| error.to_string())?;
    let operation_record = state
        .roster
        .operation(operation)
        .map_err(|_| "the Operation is not configured on this Station".to_owned())?;
    let signed = if ruling.approve {
        let option = match (ruling.option, request.options.as_slice()) {
            (None, []) => None,
            (Some(chosen), options) if options.iter().any(|option| option.id == chosen) => {
                Some(chosen.to_owned())
            }
            (None, _) => request.recommended.clone(),
            (Some(_), _) => return Err("that is not one of the options offered".to_owned()),
        };
        if option.is_none() && !request.options.is_empty() {
            return Err("name the option you approve: this request offers options".to_owned());
        }
        let mut signed = Ruling::approve(
            ruling.by,
            ruling.revision,
            now,
            now + operation_record.green_ink.approval_ttl().as_secs_f64(),
        )
        .note(ruling.reason);
        signed.option = option;
        signed
    } else {
        Ruling::reject(
            ruling.by,
            ruling.revision,
            now,
            Some(ruling.reason.to_owned()),
        )
    };
    let approval = state
        .intake
        .decide_approval(operation, id, &signed)
        .map_err(|error| format!("the decision was not recorded: {error}"))?;
    let action = if ruling.approve {
        "green_ink.charge_approved"
    } else {
        "green_ink.charge_rejected"
    };
    audit(state, action, ruling.by, &approval.request, now);
    record_event(
        state,
        &approval.request,
        if ruling.approve {
            "approved"
        } else {
            "rejected"
        },
        ruling.by,
    );
    Ok(ai6_diptel::word_of(&approval.decision))
}

/// Audits `action` on a request: the target names the request and its step, never the
/// Agent's reason.
pub(super) fn audit(state: &DaemonState, action: &str, actor: &str, request: &ApprovalRequest, at: f64) {
    let record = AuditRecord {
        id: format!("{action}-{}", uuid::Uuid::new_v4().simple()),
        actor: actor.to_owned(),
        action: action.to_owned(),
        operation: request.operation.clone(),
        resource: None,
        target: format!(
            "{} {} {}",
            request.id, request.scope.kind, request.scope.target
        ),
        at,
    };
    if let Err(error) = state.intake.record_audit(&record) {
        tracing::error!(%error, "green ink audit record {action} was not written");
    }
}

pub(super) fn record_event(state: &DaemonState, request: &ApprovalRequest, action: &str, actor: &str) {
    let event = TimelineEvent::new(
        TIMELINE_KIND,
        action,
        request.operation.clone(),
        state.clock.now() as f64,
    )
    .station(state.station_id.clone())
    .mission(request.mission.to_string())
    .run(request.run.to_string())
    .actor(actor)
    .detail(TimelineDetailKey::Request, request.id.clone())
    .detail(TimelineDetailKey::Step, request.scope.kind.clone())
    .detail(TimelineDetailKey::Target, request.scope.target.clone());
    if let Err(error) = state.intake.record_event(&event) {
        tracing::warn!(%error, "green ink timeline event was not recorded");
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

    #[test]
    fn a_class_authorisation_approves_at_once_unless_the_run_is_exposed() {
        let root = tempfile::tempdir().unwrap();
        let (state, mission_id) = station(root.path(), "class");
        let class = ClassAuthorization::new(
            "G",
            vec!["push".to_owned()],
            "origin:refs/heads/release/*",
            "operator-m",
            now(&state),
            now(&state) + 3600.0,
        )
        .for_agents(vec!["007".to_owned()]);
        state.intake.put_class_authorization(&class).unwrap();
        let desk = Desk::new(state.clone());

        let covered = desk
            .request(asked(
                &mission_id,
                "007",
                "push",
                "origin:refs/heads/release/2",
            ))
            .unwrap();
        assert_eq!(covered.status, "approved");
        assert_eq!(
            mission(&state, &mission_id).state,
            MissionState::Queued,
            "an approved request does not hold the Mission"
        );
        assert_eq!(state.intake.class_authorizations("G").unwrap()[0].uses, 1);
        let audit = state.intake.audit_records().unwrap();
        assert!(
            audit
                .iter()
                .any(|record| record.action == "class_authorization.used"
                    && record.actor == format!("class:{}", class.id)),
            "{audit:?}"
        );

        let mut exposed = asked(&mission_id, "007", "push", "origin:refs/heads/release/3");
        exposed.exposed = true;
        assert_eq!(desk.request(exposed).unwrap().status, "pending");
        assert_eq!(state.intake.class_authorizations("G").unwrap()[0].uses, 1);
    }

    #[test]
    fn an_agent_naming_its_own_gate_program_is_outside_default_policy() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-recorder\"\n[agent.007.env]\nAI6_GREEN_INK_GATE = \"/opt/gate\"\n\
             [agent.008]\nhandler = \"mock-recorder\"\n",
        );
        let facts = crate::directorates::m::policies::facts::StationFacts::of(
            &state.roster,
            None,
            None,
            None,
            false,
        );
        assert_eq!(facts.agents.green_ink_gate, ["007"]);
        let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_facts(&facts)
            .unwrap();
        assert!(
            findings
                .found
                .iter()
                .any(|f| f.key == "agents.green_ink_gate"),
            "{:?}",
            findings.places()
        );
    }
}
