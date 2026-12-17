//! A Station checks a Theater's runner against its own wire and build before a Run goes to it.

use std::path::PathBuf;
use std::sync::Arc;

use super::policies_tests::refusing_fact;
use super::tests::start_test_runner;
use crate::directorates::m::policies::{EffectivePolicy, OnUnmet};
use crate::directorates::m::theaters::RunnerBuildMatch;
use crate::station::runner::client::RunnerLink;
use crate::station::runner::{RUNNER_WIRE, RunnerIdentity};

fn refusing_other_builds() -> EffectivePolicy {
    refusing_fact("runner.other_build")
}

fn shipped_default() -> EffectivePolicy {
    EffectivePolicy::shipped_default().clone()
}

/// This binary's identity, built from other source.
fn another_build() -> RunnerIdentity {
    let this = RunnerIdentity::this();
    RunnerIdentity::new(this.wire, this.version, format!("{}-elsewhere", this.build))
}

/// What a Station finds of the runner `link` at `dir` serves, off the async workers.
async fn verified(
    link: Arc<RunnerLink>,
    policy: EffectivePolicy,
    station: RunnerIdentity,
) -> Result<Option<crate::directorates::m::policies::SettingFinding>, String> {
    tokio::task::spawn_blocking(move || link.verify_against(&policy, &station))
        .await
        .unwrap()
}

fn link_to(dir: PathBuf, accepts: RunnerBuildMatch) -> Arc<RunnerLink> {
    Arc::new(RunnerLink::local(dir, PathBuf::from("unused")).serving("field", accepts))
}

#[tokio::test(flavor = "multi_thread")]
async fn an_incompatible_runner_is_refused_naming_provision() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("runner");
    let _runner = start_test_runner(&dir).await;
    let station = RunnerIdentity::new(RUNNER_WIRE + 1, "9.9.9", "future");
    // Another wire cannot work with this Station: refused by every profile and by a Theater
    // that accepts any build.
    for accepts in [RunnerBuildMatch::Same, RunnerBuildMatch::Any] {
        for policy in [shipped_default(), refusing_other_builds()] {
            let refused = verified(link_to(dir.clone(), accepts), policy, station.clone())
                .await
                .unwrap_err();
            assert!(
                refused.contains("ai6 theater provision field")
                    && refused.contains(&format!("wire {RUNNER_WIRE}"))
                    && refused.contains(&format!("wire {}", RUNNER_WIRE + 1)),
                "{refused}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stale_runner_is_reported_against_the_profile() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("runner");
    let _runner = start_test_runner(&dir).await;
    let station = another_build();

    // The shipped default reports a runner of another build on the same wire, and goes on.
    let finding = verified(
        link_to(dir.clone(), RunnerBuildMatch::Same),
        shipped_default(),
        station.clone(),
    )
    .await
    .expect("the default profile does not refuse it")
    .expect("and reports it");
    assert_eq!(finding.key, "runner.other_build");
    assert_eq!(finding.response, OnUnmet::Report);
    assert_eq!(finding.policy, "default");
    let line = finding.line();
    assert!(
        line.contains(&RunnerIdentity::this().build) && line.contains(&station.build),
        "{line}"
    );

    // A stricter profile, written as a `policies` record layer, refuses it.
    let refused = verified(
        link_to(dir.clone(), RunnerBuildMatch::Same),
        refusing_other_builds(),
        station.clone(),
    )
    .await
    .unwrap_err();
    assert!(
        refused.contains("runner.other_build")
            && refused.contains("\"strict\"")
            && refused.contains("ai6 theater provision field"),
        "{refused}"
    );

    // A Theater that accepts any build is not asked, by any profile; nor is the same build.
    for policy in [shipped_default(), refusing_other_builds()] {
        let accepted = verified(
            link_to(dir.clone(), RunnerBuildMatch::Any),
            policy.clone(),
            station.clone(),
        )
        .await;
        assert_eq!(accepted, Ok(None));
        let same = verified(
            link_to(dir.clone(), RunnerBuildMatch::Same),
            policy,
            RunnerIdentity::this(),
        )
        .await;
        assert_eq!(same, Ok(None));
    }
}
