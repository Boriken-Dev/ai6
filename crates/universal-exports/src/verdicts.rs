//! A person's verdict on a Mission's outcome: the latest run that ended done or held is marked
//! confirmed, disputed or failed verification, under `mission.verify`.
//!
//! The scorecard reads it from the Run record; a Station settles a held Mission by it. A
//! verdict is audited with its word and never its note, and goes on the Operation's timeline.
//!
//! A Mission whose Run ended done is `verifying`, and nothing but a decision settles it: the
//! same action asks the Station to probe what it was to deliver (`probe`) and decides it (`verify`:
//! done, redispatch as the next run, or failed), each with its reason.

use ai6::directorates::registry::backend::RegistryBackend;
use ai6::directorates::registry::decisions::{self, VerifyingDecision};
use ai6::wire::controls::{ProbeRequest, ProbeRequested};
use ai6::wire::missions::{GivenDecision, GivenVerdict, VerdictRequest, VerifyRequest};
use ai6::{
    AuditRecord, Judging, MissionVerdict, OutcomeVerdict, RunError, RunRecord, TimelineEvent,
};
use ai6_diptel::OperationId;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use uuid::Uuid;

use crate::refused::{self, Refused};
use crate::{
    ApiError, Gateway, authorize_operation_action, bearer, ensure_operation_registered,
    named_mission, resolve_user, unix_timestamp,
};

/// As [`refused_by`], except that a Registry that cannot be read or written is unavailable, with
/// the reason, not a bare 500.
fn refused_unavailable(error: RunError) -> Refused {
    match error {
        RunError::Io(error) if error.kind() != std::io::ErrorKind::InvalidInput => {
            tracing::warn!(%error, "the Registry could not take the request");
            refused::refused(
                StatusCode::SERVICE_UNAVAILABLE,
                format!("the Registry could not take the request: {error}"),
            )
        }
        other => refused_by(other),
    }
}

fn refused_by(error: RunError) -> Refused {
    match error {
        RunError::NotFound => ApiError::not_found().into(),
        RunError::Unsettled(_) | RunError::WrongRun { .. } | RunError::BriefMoved { .. } => {
            refused::refused(StatusCode::CONFLICT, error.to_string())
        }
        RunError::Undelivered(open) => refused::refused_with(
            StatusCode::CONFLICT,
            ai6::wire::missions::Undelivered::of(&open),
        ),
        RunError::Io(error) if error.kind() == std::io::ErrorKind::InvalidInput => {
            refused::refused(StatusCode::BAD_REQUEST, error.to_string())
        }
        _ => ApiError::internal().into(),
    }
}

/// An override that gives no reason is a mistake in the request, not a way past the check.
fn refuse_blank_override(reason: Option<&str>) -> Result<(), Refused> {
    if reason.is_some_and(|reason| reason.trim().is_empty()) {
        return Err(refused::refused(
            StatusCode::BAD_REQUEST,
            "passing over deliverables needs its reason".to_owned(),
        ));
    }
    Ok(())
}

/// Files the brief of a Mission whose closed Run just took a verdict when its claim is still
/// held by a Station that does not answer, so a dark Station does not strand it. A Station that
/// answers settles its own claim, and a claim for a later window than the Run's is left as it is.
fn settle_dark_claim(
    registry: &dyn RegistryBackend,
    operation: &str,
    key: &str,
    verdict: &MissionVerdict,
    record: &RunRecord,
) -> std::io::Result<()> {
    let Some(filed) = registry.filed_brief(key)? else {
        return Ok(());
    };
    if filed.state != ai6::BriefState::Claimed
        || filed.brief.operation.as_deref() != Some(operation)
    {
        return Ok(());
    }
    let Some(lease) = registry.lease(key)? else {
        return Ok(());
    };
    if crate::orders::station_answers(registry, &lease)? {
        return Ok(());
    }
    let done = verdict.verdict == OutcomeVerdict::Confirmed;
    let ended = ai6::Ended {
        mission_id: Some(key.to_owned()),
        verdict: Some(verdict.clone()),
        station: Some(lease.station().to_owned()),
        run_id: Some(record.provider_id.clone()),
        ..ai6::Ended::default()
    };
    let outcome = if done {
        ai6::MissionOutcome::Done(ended)
    } else {
        ai6::MissionOutcome::Failed(ended)
    };
    crate::orders::finish_claimed(registry, &lease, done, &outcome, Some(&record.id))?;
    Ok(())
}

/// `POST /v1/user/operations/{operation_id}/missions/{mission_id}/verdict` with
/// `{"verdict", "note"?, "run"?, "override_deliverables"?}`: `mission.verify`. A later verdict
/// replaces it. A refusal is `{"error": TEXT}`: 409 when the Run has not ended done or held, or
/// `run` names a Run that is not the one to judge (the error names the Run that holds
/// verification); and for `confirmed` over deliverables the Station does not find, 409 with
/// `{"error", "open": [{"deliverable", "why", "detail"?, "claimed"?}]}`, unless
/// `override_deliverables` gives the reason to pass over them (audited with what was passed over).
pub(crate) async fn give(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, mission_id)): Path<(String, String)>,
    Json(request): Json<VerdictRequest>,
) -> Result<Json<GivenVerdict>, Refused> {
    let word = ai6_diptel::from_word::<OutcomeVerdict>(&request.verdict)
        .filter(|word| *word != OutcomeVerdict::Redispatch)
        .ok_or_else(|| {
            refused::refused(
                StatusCode::BAD_REQUEST,
                "a verdict is confirmed, disputed or failed-verification".to_owned(),
            )
        })?;
    refuse_blank_override(request.override_deliverables.as_deref())?;
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person.clone(), &operation, "mission.verify").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(&registry, &operation).await?;
    let uid = named_mission(&gateway, &mission_id).await?.mission_id;
    let at = unix_timestamp()?;
    let verdict = MissionVerdict::new(word, person.id.clone(), at, request.note);
    let audit = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: "mission.verdict".to_owned(),
        operation: operation.to_string(),
        resource: Some(format!("mission:{uid}")),
        target: format!("{uid} {}", ai6_diptel::word_of(&word)),
        at,
    };
    let (key, recorded, named) = (operation.to_string(), verdict.clone(), request.run);
    let passing = request.override_deliverables;
    let by = person.id.clone();
    let store = registry.clone();
    let record = tokio::task::spawn_blocking(move || {
        // Audited first: a verdict that cannot be audited is not given. The write judges the
        // Run again in its own transaction.
        let judged = decisions::check_judged(
            store.as_ref(),
            &key,
            &uid,
            named.as_deref(),
            Judging::Verdict,
        )?;
        if word == OutcomeVerdict::Confirmed {
            decisions::check_delivered(
                store.as_ref(),
                &judged,
                passing.as_deref(),
                (&key, &by, at),
            )?;
        }
        store.record_audit(&audit)?;
        let record = store.record_verdict_on(&key, &uid, named.as_deref(), &recorded)?;
        if record.status.is_closed()
            && let Err(error) = settle_dark_claim(store.as_ref(), &key, &uid, &recorded, &record)
        {
            tracing::warn!(%error, "Mission {uid:?}: its claim was not settled with the verdict");
        }
        Ok::<_, RunError>(record)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(refused_by)?;
    let event = TimelineEvent::new(
        "verdict",
        ai6_diptel::word_of(&word),
        operation.to_string(),
        at,
    )
    .mission(record.mission_id.clone())
    .run(record.id.clone())
    .actor(person.id);
    // A timeline entry that fails is left out; the audit record and the verdict stand.
    let _ = tokio::task::spawn_blocking(move || registry.record_event(&event)).await;
    Ok(Json(GivenVerdict {
        operation_id: operation.to_string(),
        mission_id: record.mission_id,
        number: record.number,
        run_id: record.id,
        verdict,
    }))
}

/// `POST /v1/user/operations/{operation_id}/missions/{mission_id}/verify` with
/// `{"decision", "reason", "amendment"?, "run"?, "override_deliverables"?}`: `mission.verify`. It
/// decides a Mission's Run that is verifying; its Station then settles it done or failed, or
/// queues the next run. 409 when that Run is not verifying, or `run` names another than the one
/// that holds verification (the error names it); and for `done` over deliverables the Station does
/// not find, 409 naming each with why (`open`), as for a charge, unless `override_deliverables`
/// gives the reason to pass over them: the same right, audited with what was passed over.
pub(crate) async fn verify(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, mission_id)): Path<(String, String)>,
    Json(request): Json<VerifyRequest>,
) -> Result<Json<GivenDecision>, Refused> {
    let Some(word) = VerifyingDecision::verdict_named(&request.decision) else {
        return Err(refused::refused(
            StatusCode::BAD_REQUEST,
            "a decision is done, redispatch or failed".to_owned(),
        ));
    };
    if request.reason.trim().is_empty()
        || (request.amendment.is_some() && word != OutcomeVerdict::Redispatch)
    {
        return Err(refused::refused(
            StatusCode::BAD_REQUEST,
            "a decision needs its reason, and only a redispatch takes an amendment".to_owned(),
        ));
    }
    refuse_blank_override(request.override_deliverables.as_deref())?;
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person.clone(), &operation, "mission.verify").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(&registry, &operation).await?;
    let uid = named_mission(&gateway, &mission_id).await?.mission_id;
    let at = unix_timestamp()?;
    let verdict = MissionVerdict::new(word, person.id.clone(), at, Some(request.reason.clone()))
        .amendment(request.amendment.clone());
    let key = operation.to_string();
    let (reason, amendment, by, named) =
        (request.reason, request.amendment, person.id, request.run);
    let passing = request.override_deliverables;
    let record = tokio::task::spawn_blocking(move || {
        decisions::decide(
            registry.as_ref(),
            &VerifyingDecision::new(&key, &uid, word, &reason, &by, at)
                .amendment(amendment.as_deref())
                .override_deliverables(passing.as_deref())
                .run(named.as_deref()),
        )
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(refused_by)?;
    Ok(Json(GivenDecision {
        operation_id: operation.to_string(),
        mission_id: record.mission_id,
        number: record.number,
        run_id: record.id,
        decision: request.decision,
        verdict,
    }))
}

/// `POST /v1/user/operations/{operation_id}/missions/{mission_id}/probe`: `mission.verify`. Asks
/// the Station holding a verifying Mission to read back what it was to deliver; the findings
/// appear as the latest run's `evidence` in the Mission's detail, and `probe_requested`
/// clears when they have. The query `run` names the Run (UID or handle). 409 when the Run is
/// not verifying, or `run` names another than the one that holds verification (the error names
/// it).
pub(crate) async fn probe(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, mission_id)): Path<(String, String)>,
    Query(request): Query<ProbeRequest>,
) -> Result<Json<ProbeRequested>, Refused> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person.clone(), &operation, "mission.verify").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(&registry, &operation).await?;
    let uid = named_mission(&gateway, &mission_id).await?.mission_id;
    let at = unix_timestamp()?;
    let audit = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: "mission.probe".to_owned(),
        operation: operation.to_string(),
        resource: Some(format!("mission:{uid}")),
        target: uid.clone(),
        at,
    };
    let (key, named) = (operation.to_string(), request.run);
    let record = tokio::task::spawn_blocking(move || {
        decisions::check_judged(
            registry.as_ref(),
            &key,
            &uid,
            named.as_deref(),
            Judging::Verifying,
        )?;
        registry.record_audit(&audit)?;
        registry.request_probe_on(&key, &uid, named.as_deref(), at)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(refused_unavailable)?;
    Ok(Json(ProbeRequested {
        operation_id: operation.to_string(),
        mission_id: record.mission_id,
        number: record.number,
        run_id: record.id,
        requested_at: at,
    }))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ai6::directorates::m::mission::MissionState;
    use ai6::directorates::m::scorecard::{self, Judgment, ScorecardPolicy};
    use ai6::directorates::registry::backend::*;
    use ai6::{NewRun, OutcomeVerdict, RunLaunch, RunResult, RunUpdate};

    use crate::controls::tests::{Served, served_with};

    const ROLES: &str = r#"
        [role.viewer]
        actions = ["mission.read", "mission.control", "mission.create", "approval.decide"]

        [role.checker]
        actions = ["mission.read", "mission.verify", "audit.read"]

        [[rule]]
        subject = "person:viewer-007"
        scope = "operation:G"
        role = "viewer"

        [[rule]]
        subject = "person:operator-007"
        scope = "operation:G"
        role = "checker"
    "#;

    fn ended(served: &Served, mission: &str, state: &str) {
        let opened = served
            .registry
            .open_run(
                NewRun::builder(format!("{mission}-1"), mission, "worker")
                    .operation("G")
                    .launch(RunLaunch::new("claude", "pipe", "/w").agent(Some("007".to_owned())))
                    .build(),
                Duration::from_secs(60),
            )
            .unwrap();
        served
            .registry
            .update_run(
                &opened.id,
                "worker",
                opened.fence,
                RunUpdate::default().result(RunResult::new(state)),
            )
            .unwrap();
    }

    async fn verdict(
        served: &Served,
        token: &str,
        mission: &str,
        body: serde_json::Value,
    ) -> reqwest::Response {
        reqwest::Client::new()
            .post(format!(
                "{}/v1/user/operations/G/missions/{mission}/verdict",
                served.base
            ))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_verdict_changes_the_scorecard_and_is_audited() {
        let served = served_with(ROLES).await;
        ended(&served, "m-done", "done");
        let card = |served: &Served| {
            scorecard::from_registry(
                &served.registry,
                "G",
                &ScorecardPolicy::default(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs_f64()
                    + 1.0,
            )
            .unwrap()
        };
        assert_eq!(card(&served).agents[0].standing.failure_rate, Some(0.0));

        let given = verdict(
            &served,
            &served.operator,
            "m-done",
            serde_json::json!({
                "verdict": "failed-verification",
                "note": "the tag was never pushed",
            }),
        )
        .await;
        assert_eq!(given.status(), 200);
        let given: serde_json::Value = given.json().await.unwrap();
        assert_eq!(given["mission_id"], "m-done");
        assert_eq!(given["number"], 1);
        assert_eq!(given["verdict"], "failed-verification");
        assert_eq!(given["by"], "operator-007", "the signer is the caller");

        let standing = card(&served).agents[0].standing.clone();
        assert_eq!(standing.count(Judgment::Disputed), 1);
        assert_eq!(standing.failure_rate, Some(1.0));

        let audit = served.registry.audit_records().unwrap();
        let record = audit
            .iter()
            .find(|record| record.action == "mission.verdict")
            .unwrap();
        assert_eq!(record.actor, "operator-007");
        assert_eq!(record.target, "m-done failed-verification");
        assert!(
            !record.target.contains("tag"),
            "the note stays out of the audit"
        );
        let timeline = served.registry.timeline_events("G").unwrap();
        assert!(
            timeline
                .iter()
                .any(|event| event.kind == "verdict" && event.action == "failed-verification"),
            "{timeline:?}"
        );

        // A person changes their mind, and the Agent gets its credit back.
        let confirmed = verdict(
            &served,
            &served.operator,
            "m-done",
            serde_json::json!({ "verdict": "confirmed" }),
        )
        .await;
        assert_eq!(confirmed.status(), 200);
        assert_eq!(card(&served).agents[0].standing.failure_rate, Some(0.0));
    }

    #[tokio::test]
    async fn only_mission_verify_gives_a_verdict_and_only_on_an_outcome() {
        let served = served_with(ROLES).await;
        ended(&served, "m-done", "done");
        ended(&served, "m-working", "working");
        let body = serde_json::json!({ "verdict": "disputed" });

        let denied = verdict(&served, &served.viewer, "m-done", body.clone()).await;
        assert_eq!(denied.status(), 403);
        assert_eq!(
            served.registry.run("m-done-1").unwrap().unwrap().verdict,
            None
        );

        let working = verdict(&served, &served.operator, "m-working", body.clone()).await;
        assert_eq!(working.status(), 409);
        let refused: serde_json::Value = working.json().await.unwrap();
        assert!(
            refused["error"].as_str().unwrap().contains("working"),
            "{refused}"
        );

        let unknown = verdict(&served, &served.operator, "m-none", body.clone()).await;
        assert_eq!(unknown.status(), 404);

        let word = verdict(
            &served,
            &served.operator,
            "m-done",
            serde_json::json!({ "verdict": "wrong" }),
        )
        .await;
        assert_eq!(word.status(), 400);
        let unknown_field = verdict(
            &served,
            &served.operator,
            "m-done",
            serde_json::json!({ "verdict": "disputed", "reason": "x" }),
        )
        .await;
        assert_eq!(unknown_field.status(), 422);
        let blank = verdict(
            &served,
            &served.operator,
            "m-done",
            serde_json::json!({ "verdict": "disputed", "note": "  " }),
        )
        .await;
        assert_eq!(blank.status(), 400);
    }

    async fn act(
        served: &Served,
        token: &str,
        mission: &str,
        action: &str,
        body: Option<serde_json::Value>,
    ) -> reqwest::Response {
        let request = reqwest::Client::new()
            .post(format!(
                "{}/v1/user/operations/G/missions/{mission}/{action}",
                served.base
            ))
            .bearer_auth(token);
        match body {
            Some(body) => request.json(&body).send().await.unwrap(),
            None => request.send().await.unwrap(),
        }
    }

    #[tokio::test]
    async fn a_decision_on_a_verifying_mission_is_audited_and_recorded_with_its_reason() {
        let served = served_with(ROLES).await;
        ended(&served, "m-verifying", "verifying");
        ended(&served, "m-done", "done");

        let denied = act(
            &served,
            &served.viewer,
            "m-verifying",
            "verify",
            Some(serde_json::json!({ "decision": "done", "reason": "ok" })),
        )
        .await;
        assert_eq!(denied.status(), 403);

        // Only a run being verified is decided here.
        let not_verifying = act(
            &served,
            &served.operator,
            "m-done",
            "verify",
            Some(serde_json::json!({ "decision": "done", "reason": "ok" })),
        )
        .await;
        assert_eq!(not_verifying.status(), 409);

        for (body, status) in [
            (
                serde_json::json!({ "decision": "maybe", "reason": "x" }),
                400,
            ),
            (
                serde_json::json!({ "decision": "done", "reason": "  " }),
                400,
            ),
            (
                serde_json::json!({ "decision": "failed", "reason": "x", "amendment": "y" }),
                400,
            ),
            (serde_json::json!({ "decision": "done" }), 422),
        ] {
            let refused = act(
                &served,
                &served.operator,
                "m-verifying",
                "verify",
                Some(body),
            )
            .await;
            assert_eq!(refused.status(), status);
        }
        assert_eq!(
            served
                .registry
                .run("m-verifying-1")
                .unwrap()
                .unwrap()
                .verdict,
            None,
            "a refused decision leaves nothing"
        );

        let given = act(
            &served,
            &served.operator,
            "m-verifying",
            "verify",
            Some(serde_json::json!({
                "decision": "redispatch",
                "reason": "no branch on the remote",
                "amendment": "Push the branch.",
            })),
        )
        .await;
        assert_eq!(given.status(), 200);
        let given: serde_json::Value = given.json().await.unwrap();
        assert_eq!(given["decision"], "redispatch");
        assert_eq!(given["verdict"], "redispatch");
        assert_eq!(given["note"], "no branch on the remote");
        assert_eq!(given["amendment"], "Push the branch.");
        assert_eq!(given["by"], "operator-007");

        let verdict = served
            .registry
            .run("m-verifying-1")
            .unwrap()
            .unwrap()
            .verdict
            .unwrap();
        assert_eq!(verdict.verdict, ai6::OutcomeVerdict::Redispatch);
        assert_eq!(verdict.amendment.as_deref(), Some("Push the branch."));
        let audit = served.registry.audit_records().unwrap();
        let record = audit
            .iter()
            .find(|record| record.action == "mission.verify")
            .unwrap();
        assert_eq!(record.target, "m-verifying redispatch");
        assert!(
            !record.target.contains("branch"),
            "the reason stays out of the audit"
        );
        let timeline = served.registry.timeline_events("G").unwrap();
        assert!(
            timeline
                .iter()
                .any(|event| event.kind == "verify" && event.action == "redispatch"),
            "{timeline:?}"
        );

        // The verdict route does not redispatch: that needs the reason and the next run.
        let word = verdict_route_redispatch(&served).await;
        assert_eq!(word, 400);
    }

    async fn verdict_route_redispatch(served: &Served) -> u16 {
        verdict(
            served,
            &served.operator,
            "m-verifying",
            serde_json::json!({ "verdict": "redispatch" }),
        )
        .await
        .status()
        .as_u16()
    }

    #[tokio::test]
    async fn an_operation_on_a_remote_theater_is_accepted_and_one_no_station_can_run_is_not() {
        let roles = r#"
            [role.checker]
            actions = ["mission.read", "mission.verify"]

            [[rule]]
            subject = "person:operator-007"
            scope = "operation:R"
            role = "checker"

            [[rule]]
            subject = "person:operator-007"
            scope = "operation:N"
            role = "checker"
        "#;
        let served = served_with(roles).await;
        // Station `station-b` has no checkout of R: it runs it on a Theater it reaches. N is
        // listed by no Station at all.
        served
            .registry
            .check_in(
                "station-b",
                serde_json::from_value(serde_json::json!({
                    "operations": [],
                    "runnable_operations": ["R"]
                }))
                .unwrap(),
            )
            .unwrap();
        for operation in ["R", "N"] {
            let opened = served
                .registry
                .open_run(
                    NewRun::builder(
                        format!("{operation}-1"),
                        format!("{operation}-mission"),
                        "w",
                    )
                    .operation(operation)
                    .build(),
                    Duration::from_secs(60),
                )
                .unwrap();
            served
                .registry
                .update_run(
                    &opened.id,
                    "w",
                    opened.fence,
                    RunUpdate::default().result(RunResult::new(MissionState::Verifying)),
                )
                .unwrap();
        }
        let probe = |operation: &'static str| {
            let served = &served;
            async move {
                reqwest::Client::new()
                    .post(format!(
                        "{}/v1/user/operations/{operation}/missions/{operation}-mission/probe",
                        served.base
                    ))
                    .bearer_auth(&served.operator)
                    .send()
                    .await
                    .unwrap()
                    .status()
                    .as_u16()
            }
        };
        assert_eq!(probe("R").await, 200);
        assert_eq!(probe("N").await, 404);
    }

    #[tokio::test]
    async fn a_verdict_on_a_run_whose_station_is_dark_settles_its_claimed_brief() {
        let served = served_with(ROLES).await;
        let brief: ai6::Brief = serde_json::from_value(serde_json::json!({
            "title": "Crash on save", "body": "words", "id": "org/repo#9",
            "source": "source:github", "operation": "G",
        }))
        .unwrap();
        served.registry.submit_brief(&brief).unwrap();
        let key = brief.key();
        served
            .registry
            .claim_with_lease(
                Some(&key),
                "gone-station",
                Duration::from_secs(60),
                Default::default(),
            )
            .unwrap()
            .unwrap();
        let opened = served
            .registry
            .open_run(
                NewRun::builder(format!("{key}-1"), key.as_str(), "gone-station")
                    .operation("G")
                    .build(),
                Duration::from_secs(60),
            )
            .unwrap();
        served
            .registry
            .update_run(
                &opened.id,
                "gone-station",
                opened.fence,
                RunUpdate::default()
                    .result(RunResult::new(MissionState::Done))
                    .status(ai6::RunStatus::Ended),
            )
            .unwrap();
        let given = act(
            &served,
            &served.operator,
            &key,
            "verdict",
            Some(serde_json::json!({"verdict": "confirmed"})),
        )
        .await;
        assert_eq!(given.status(), 200, "{:?}", given.text().await);
        let filed = served.registry.filed_brief(&key).unwrap().unwrap();
        assert_eq!(
            filed.state,
            ai6::BriefState::Done,
            "the dark Station's claim is settled"
        );
    }

    /// A standing Mission of `G` whose claim for the window `20261202T0300Z` is `gone-station`'s,
    /// with one Run there that ended done for the window `ran`.
    fn window_of_a_dark_station(served: &Served, id: &str, ran: &str) -> String {
        let brief: ai6::Brief = serde_json::from_value(serde_json::json!({
            "title": "Daily", "id": id, "source": "sleeper", "operation": "G",
            "data": {"sleeper": {
                "operation": "G", "name": id, "window": "20261202T0300Z", "standing": true,
            }},
        }))
        .unwrap();
        assert!(brief.data.sleeper.is_some());
        served.registry.submit_brief(&brief).unwrap();
        let key = brief.key();
        let ttl = Duration::from_secs(60);
        served
            .registry
            .claim_with_lease(Some(&key), "gone-station", ttl, Default::default())
            .unwrap()
            .unwrap();
        let new = NewRun::builder(format!("{key}-1"), key.as_str(), "gone-station")
            .operation("G")
            .window(ran)
            .provider_id(format!("provider-{id}"))
            .build();
        let opened = served.registry.open_run(new, ttl).unwrap();
        let update = RunUpdate::default()
            .result(RunResult::new(MissionState::Done))
            .status(ai6::RunStatus::Ended);
        served
            .registry
            .update_run(&opened.id, "gone-station", opened.fence, update)
            .unwrap();
        key
    }

    #[tokio::test]
    async fn a_late_verdict_on_the_last_window_does_not_file_the_one_a_dark_station_claimed() {
        let served = served_with(ROLES).await;
        for (id, ran, state) in [
            ("last-window", "20261201T0300Z", ai6::BriefState::Claimed),
            ("this-window", "20261202T0300Z", ai6::BriefState::Done),
        ] {
            let key = window_of_a_dark_station(&served, id, ran);
            let word = serde_json::json!({"verdict": "confirmed"});
            let given = act(&served, &served.operator, &key, "verdict", Some(word)).await;
            assert_eq!(given.status(), 200, "{:?}", given.text().await);
            let run = served.registry.run(&format!("{key}-1")).unwrap().unwrap();
            assert!(run.verdict.is_some(), "{id}: the Run keeps its verdict");
            let filed = served.registry.filed_brief(&key).unwrap().unwrap();
            assert_eq!(filed.state, state, "{id}: {filed:?}");
        }
    }

    #[tokio::test]
    async fn a_window_settled_without_its_station_names_only_a_run_of_its_own() {
        let served = served_with(ROLES).await;
        for (id, ran, named) in [
            ("no-run", "20261201T0300Z", None),
            ("own-run", "20261202T0300Z", Some("provider-own-run")),
        ] {
            let key = window_of_a_dark_station(&served, id, ran);
            let why = serde_json::json!({"reason": "stuck"});
            let settled = act(&served, &served.viewer, &key, "settle", Some(why)).await;
            assert_eq!(settled.status(), 200, "{:?}", settled.text().await);
            let outcome = served.registry.filed_brief(&key).unwrap().unwrap().outcome;
            let ended = outcome.unwrap().as_ended().unwrap().clone();
            assert_eq!(ended.run_id.flatten().as_deref(), named, "{id}");
        }
    }

    #[tokio::test]
    async fn a_probe_the_registry_cannot_record_is_unavailable_not_a_500() {
        let served = served_with(ROLES).await;
        ended(&served, "m-verifying", "verifying");
        std::fs::write(
            served.directory.path().join("runs").join("broken.json"),
            "{",
        )
        .unwrap();
        let asked = act(&served, &served.operator, "m-verifying", "probe", None).await;
        assert_eq!(asked.status(), 503);
        let body: serde_json::Value = asked.json().await.unwrap();
        assert!(
            body["error"].as_str().unwrap().contains("Registry"),
            "{body}"
        );
    }

    /// A newer attempt at `mission` that was lost after `ended` left run 1 in `state`.
    fn lost_after(served: &Served, mission: &str) {
        served
            .registry
            .open_run(
                NewRun::builder(format!("{mission}-2"), mission, "worker")
                    .operation("G")
                    .number(2, Some(format!("{mission}-1")))
                    .build(),
                Duration::from_millis(1),
            )
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));
        served
            .registry
            .lose_run(&format!("{mission}-2"), "its Station went dark")
            .unwrap();
    }

    #[tokio::test]
    async fn a_verdict_names_the_verifying_run_behind_a_newer_lost_attempt() {
        let served = served_with(ROLES).await;
        ended(&served, "m-behind", "verifying");
        lost_after(&served, "m-behind");

        // The lost newer attempt is not the Run to judge, and nothing is written to it.
        let masked = verdict(
            &served,
            &served.operator,
            "m-behind",
            serde_json::json!({ "verdict": "disputed", "run": "m-behind-2" }),
        )
        .await;
        assert_eq!(masked.status(), 409);
        let refused: serde_json::Value = masked.json().await.unwrap();
        assert!(
            refused["error"].as_str().unwrap().contains("m-behind-1"),
            "the refusal names the Run that holds verification: {refused}"
        );
        for run in ["m-behind-1", "m-behind-2"] {
            assert_eq!(served.registry.run(run).unwrap().unwrap().verdict, None);
        }

        // Unnamed, the verdict goes to the Run that holds verification, not the lost latest.
        let unnamed = verdict(
            &served,
            &served.operator,
            "m-behind",
            serde_json::json!({ "verdict": "disputed" }),
        )
        .await;
        assert_eq!(unnamed.status(), 200);
        let given: serde_json::Value = unnamed.json().await.unwrap();
        assert_eq!(
            (given["run_id"].as_str(), given["number"].as_u64()),
            (Some("m-behind-1"), Some(1))
        );

        // Named, it is that Run, and it replaces the earlier verdict.
        let named = verdict(
            &served,
            &served.operator,
            "m-behind",
            serde_json::json!({ "verdict": "confirmed", "run": "m-behind-1" }),
        )
        .await;
        assert_eq!(named.status(), 200);
        let judged = served.registry.run("m-behind-1").unwrap().unwrap();
        assert_eq!(
            judged.verdict.map(|verdict| verdict.verdict),
            Some(OutcomeVerdict::Confirmed)
        );
        assert_eq!(
            served.registry.run("m-behind-2").unwrap().unwrap().verdict,
            None
        );
    }

    #[tokio::test]
    async fn a_verdict_for_a_run_of_another_mission_is_refused() {
        let served = served_with(ROLES).await;
        ended(&served, "m-one", "done");
        ended(&served, "m-two", "done");

        for run in ["m-two-1", "no-such-run"] {
            let refused = verdict(
                &served,
                &served.operator,
                "m-one",
                serde_json::json!({ "verdict": "disputed", "run": run }),
            )
            .await;
            assert_eq!(refused.status(), 409, "{run}");
        }
        for run in ["m-one-1", "m-two-1"] {
            assert_eq!(
                served.registry.run(run).unwrap().unwrap().verdict,
                None,
                "{run}"
            );
        }
        let named = verdict(
            &served,
            &served.operator,
            "m-one",
            serde_json::json!({ "verdict": "disputed", "run": "m-one-1" }),
        )
        .await;
        assert_eq!(named.status(), 200);
    }

    #[tokio::test]
    async fn a_probe_and_a_decision_name_the_run_they_judge() {
        let served = served_with(ROLES).await;
        ended(&served, "m-behind", "verifying");
        lost_after(&served, "m-behind");
        let url = |action: &str, query: &str| {
            format!(
                "{}/v1/user/operations/G/missions/m-behind/{action}{query}",
                served.base
            )
        };
        let post = |url: String, body: Option<serde_json::Value>| {
            let request = reqwest::Client::new()
                .post(url)
                .bearer_auth(&served.operator);
            async move {
                match body {
                    Some(body) => request.json(&body).send().await.unwrap(),
                    None => request.send().await.unwrap(),
                }
            }
        };

        let masked = post(url("probe", "?run=m-behind-2"), None).await;
        assert_eq!(masked.status(), 409);
        let refused: serde_json::Value = masked.json().await.unwrap();
        assert!(
            refused["error"].as_str().unwrap().contains("m-behind-1"),
            "{refused}"
        );
        let decided = post(
            url("verify", ""),
            Some(serde_json::json!({ "decision": "failed", "reason": "no", "run": "m-behind-2" })),
        )
        .await;
        assert_eq!(decided.status(), 409);
        assert_eq!(
            served
                .registry
                .run("m-behind-1")
                .unwrap()
                .unwrap()
                .probe_requested,
            None
        );

        let probed = post(url("probe", "?run=m-behind-1"), None).await;
        assert_eq!(probed.status(), 200);
        let probed: serde_json::Value = probed.json().await.unwrap();
        assert_eq!(probed["run_id"], "m-behind-1");
        let decided = post(
            url("verify", ""),
            Some(serde_json::json!({ "decision": "failed", "reason": "no" })),
        )
        .await;
        assert_eq!(decided.status(), 200);
        let decided: serde_json::Value = decided.json().await.unwrap();
        assert_eq!(decided["run_id"], "m-behind-1");
        assert_eq!(
            served.registry.run("m-behind-2").unwrap().unwrap().verdict,
            None
        );
    }

    #[tokio::test]
    async fn a_probe_is_asked_for_by_a_person_with_mission_verify_on_a_verifying_run() {
        let served = served_with(ROLES).await;
        ended(&served, "m-verifying", "verifying");
        ended(&served, "m-done", "done");

        let denied = act(&served, &served.viewer, "m-verifying", "probe", None).await;
        assert_eq!(denied.status(), 403);
        let settled = act(&served, &served.operator, "m-done", "probe", None).await;
        assert_eq!(settled.status(), 409);
        assert_eq!(
            served
                .registry
                .run("m-verifying-1")
                .unwrap()
                .unwrap()
                .probe_requested,
            None
        );

        let asked = act(&served, &served.operator, "m-verifying", "probe", None).await;
        assert_eq!(asked.status(), 200);
        let on_board = served.registry.run("record-g").unwrap().unwrap();
        served
            .registry
            .update_run(
                "record-g",
                "worker",
                on_board.fence,
                RunUpdate::default().result(RunResult::new(MissionState::Verifying)),
            )
            .unwrap();
        let board = act(&served, &served.operator, "mission-g", "probe", None).await;
        assert_eq!(board.status(), 200);
        let asked: serde_json::Value = asked.json().await.unwrap();
        assert_eq!(asked["number"], 1);
        let requested = served
            .registry
            .run("m-verifying-1")
            .unwrap()
            .unwrap()
            .probe_requested;
        assert_eq!(requested, asked["requested_at"].as_f64());
        assert!(
            served
                .registry
                .audit_records()
                .unwrap()
                .iter()
                .any(|record| record.action == "mission.probe" && record.target == "m-verifying")
        );

        // The Station's findings appear in the detail of a Mission on the board.
        let opened = served.registry.run("record-g").unwrap().unwrap();
        served
            .registry
            .update_run(
                "record-g",
                "worker",
                opened.fence,
                RunUpdate::default()
                    .deliverables(vec![
                        ai6::directorates::m::deliverables::Deliverable::parse(
                            "branch:never-pushed",
                        )
                        .unwrap(),
                    ])
                    .evidence(vec![ai6::Evidence::new(
                        ai6::directorates::m::deliverables::Deliverable::parse(
                            "branch:never-pushed",
                        )
                        .unwrap(),
                        ai6::ProbeResult::Missing,
                        "branch never-pushed is not on the remote",
                        2.0,
                    )])
                    .probed(),
            )
            .unwrap();
        let detail: serde_json::Value = reqwest::Client::new()
            .get(format!(
                "{}/v1/operations/G/missions/mission-g",
                served.base
            ))
            .bearer_auth(&served.operator)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let attempt = &detail["history"][0];
        assert_eq!(
            attempt["deliverables"][0], "branch:never-pushed",
            "{detail}"
        );
        assert_eq!(attempt["evidence"][0]["result"], "missing");
        assert_eq!(
            attempt["evidence_flags"][0]["freshness"], "unattributed",
            "a finding that names no Run is flagged beside the Run's claim"
        );
        assert!(
            attempt["evidence"][0]["detail"]
                .as_str()
                .unwrap()
                .contains("never-pushed")
        );
        assert!(attempt.get("probe_requested").is_none(), "answered");
    }

    #[tokio::test]
    async fn the_board_shows_a_verdict_and_the_detail_the_final_report() {
        let served = served_with(ROLES).await;
        let opened = served.registry.run("record-g").unwrap().unwrap();
        served
            .registry
            .update_run(
                "record-g",
                "worker",
                opened.fence,
                RunUpdate::default().result(RunResult::new(MissionState::Done)),
            )
            .unwrap();
        served
            .registry
            .file_final_report(
                &ai6::FinalReport::new(
                    "record-g",
                    "mission-g",
                    "All merged.",
                    1.0,
                    ai6::Limit::UNBOUNDED,
                ),
                "worker",
                opened.fence,
            )
            .unwrap();
        verdict(
            &served,
            &served.operator,
            "mission-g",
            serde_json::json!({ "verdict": "disputed", "note": "not on main" }),
        )
        .await;

        let client = reqwest::Client::new();
        let detail: serde_json::Value = client
            .get(format!(
                "{}/v1/operations/G/missions/mission-g",
                served.base
            ))
            .bearer_auth(&served.operator)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let attempt = &detail["history"][0];
        assert_eq!(attempt["verdict"]["verdict"], "disputed", "{detail}");
        assert_eq!(attempt["verdict"]["note"], "not on main");
        assert_eq!(attempt["final_report"], "All merged.");

        let board: serde_json::Value = client
            .get(format!("{}/v1/missions", served.base))
            .bearer_auth(&served.operator)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let listed = board
            .as_array()
            .unwrap()
            .iter()
            .find(|mission| mission["mission_id"] == "mission-g")
            .map(|mission| &mission["history"][0])
            .unwrap();
        assert_eq!(listed["verdict"]["verdict"], "disputed", "{board}");
        assert!(
            listed.get("final_report").is_none(),
            "only the detail has it"
        );
    }

    /// A Mission whose Run is at `state` and that owes a branch nobody pushed and an approval nobody used.
    fn owing(served: &Served, mission: &str, state: &str) {
        ended(served, mission, state);
        let record = served
            .registry
            .run(&format!("{mission}-1"))
            .unwrap()
            .unwrap();
        let wanted =
            |text: &str| ai6::directorates::m::deliverables::Deliverable::parse(text).unwrap();
        let look = |text: &str, result, detail: &str| {
            ai6::Evidence::new(wanted(text), result, detail, 2.0).produced_by(
                record.id.clone(),
                0.0,
                4_000_000_000.0,
            )
        };
        served
            .registry
            .update_run(
                &record.id,
                "worker",
                record.fence,
                RunUpdate::default()
                    .deliverables(vec![
                        wanted("branch:never-pushed"),
                        wanted("approval_used:release"),
                    ])
                    .evidence(vec![
                        look(
                            "branch:never-pushed",
                            ai6::ProbeResult::Missing,
                            "branch never-pushed is not on the remote",
                        ),
                        look(
                            "approval_used:release",
                            ai6::ProbeResult::Unused,
                            "approved by someone, and no step ran under it",
                        ),
                    ])
                    .probed(),
            )
            .unwrap();
    }

    #[tokio::test]
    async fn a_persons_done_over_a_missing_deliverable_names_it() {
        let served = served_with(ROLES).await;
        owing(&served, "m-owing", "verifying");
        let done = |body: serde_json::Value| {
            act(&served, &served.operator, "m-owing", "verify", Some(body))
        };

        // Failing a Mission is not held to what it owed.
        let failed = done(serde_json::json!({ "decision": "failed", "reason": "no" })).await;
        assert_eq!(failed.status(), 200);

        // Done is refused as a charge's is, naming each deliverable with why.
        let refused = done(serde_json::json!({ "decision": "done", "reason": "looks fine" })).await;
        assert_eq!(refused.status(), 409);
        let refused: serde_json::Value = refused.json().await.unwrap();
        let open = refused["open"].as_array().unwrap();
        assert_eq!(open.len(), 2, "{refused}");
        assert_eq!(open[0]["deliverable"], "branch:never-pushed");
        assert_eq!(open[0]["why"], "missing");
        assert_eq!(open[1]["deliverable"], "approval_used:release");
        assert_eq!(open[1]["why"], "approved-not-used");
        let error = refused["error"].as_str().unwrap();
        assert!(
            error.contains("branch:never-pushed") && error.contains("approved but not used"),
            "{error}"
        );
        let verdict = served.registry.run("m-owing-1").unwrap().unwrap().verdict;
        assert_eq!(
            verdict.map(|given| given.verdict),
            Some(OutcomeVerdict::FailedVerification),
            "the refused done recorded nothing"
        );

        // Passing over them needs a reason, and the right to decide at all.
        let blank = done(serde_json::json!({
            "decision": "done", "reason": "ok", "override_deliverables": "  ",
        }))
        .await;
        assert_eq!(blank.status(), 400);
        let denied = act(
            &served,
            &served.viewer,
            "m-owing",
            "verify",
            Some(serde_json::json!({
                "decision": "done", "reason": "ok", "override_deliverables": "the owner said so",
            })),
        )
        .await;
        assert_eq!(denied.status(), 403);

        // The override is explicit, takes its reason, and is audited with what was passed over.
        let passed = done(serde_json::json!({
            "decision": "done", "reason": "ok", "override_deliverables": "shipped by hand, the owner said so",
        }))
        .await;
        assert_eq!(passed.status(), 200);
        let verdict = served.registry.run("m-owing-1").unwrap().unwrap().verdict;
        assert_eq!(
            verdict.map(|given| given.verdict),
            Some(OutcomeVerdict::Confirmed)
        );
        let audited = served.registry.audit_records().unwrap();
        let record = audited
            .iter()
            .find(|record| record.action == "mission.verify.override")
            .expect("the override is audited");
        for said in [
            "branch:never-pushed",
            "approval_used:release",
            "approved but not used",
            "shipped by hand, the owner said so",
        ] {
            assert!(record.target.contains(said), "{said}: {}", record.target);
        }
        assert_eq!(
            audited
                .iter()
                .filter(|record| record.action == "mission.verify.override")
                .count(),
            1,
            "refused attempts audit nothing"
        );
    }

    #[tokio::test]
    async fn a_confirmed_verdict_is_held_to_the_same_deliverables() {
        let served = served_with(ROLES).await;
        owing(&served, "m-held", "done");
        let given = |body: serde_json::Value| verdict(&served, &served.operator, "m-held", body);
        let refused = given(serde_json::json!({ "verdict": "confirmed" })).await;
        assert_eq!(refused.status(), 409);
        let refused: serde_json::Value = refused.json().await.unwrap();
        assert_eq!(refused["open"].as_array().unwrap().len(), 2, "{refused}");
        // A verdict that disputes it is not held to them, and neither is the detail of the Mission.
        let disputed = given(serde_json::json!({ "verdict": "disputed" })).await;
        assert_eq!(disputed.status(), 200);
        let confirmed = given(serde_json::json!({
            "verdict": "confirmed", "override_deliverables": "checked by hand",
        }))
        .await;
        assert_eq!(confirmed.status(), 200);
    }
}
