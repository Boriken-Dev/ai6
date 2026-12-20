//! What the Station reports as degraded at check-in: the libraries it refused, the Sources it
//! cannot poll or write to, and Runs that make no progress.

use crate::directorates::m::placement::Degradation;
use crate::directorates::m::roster::Agent;
use crate::providers::FoundLibrary;

/// A degradation for each library found on the plugin paths that a pin set refused (a record
/// names the file and does not accept these bytes), naming its kind and what depends on it: the
/// Agents none of whose routes runs on a loaded handler, for a handler library.
pub(crate) fn refused_libraries(
    found: &[FoundLibrary],
    agents: &[Agent],
    loaded_handlers: &[String],
) -> Vec<Degradation> {
    found
        .iter()
        .filter(|library| library.verdict.starts_with("refused"))
        .map(|library| {
            let kinds = library.kinds.join(", ");
            let depends = if library
                .kinds
                .iter()
                .any(|kind| kind.contains("agent_handler"))
            {
                let stranded: Vec<&str> = agents
                    .iter()
                    .filter(|agent| !agent.runs_on(loaded_handlers))
                    .map(|agent| agent.id.as_str())
                    .collect();
                vec![format!(
                    "Agents without a loaded handler: {}",
                    stranded.join(", ")
                )]
            } else {
                vec![format!("providers of kind {kinds}")]
            };
            Degradation::new(
                "library",
                library.file.clone(),
                format!("not loaded, {} ({kinds})", library.verdict),
                depends,
            )
        })
        .collect()
}

/// What a Station knows of one harness an Agent can run on: the program it starts and the
/// programs it starts from that program's directory ([`AgentHandler::companion_programs`]).
///
/// [`AgentHandler::companion_programs`]: crate::directorates::section_00::agent::AgentHandler::companion_programs
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HarnessPrograms {
    /// The Agent.
    pub(crate) agent: String,
    /// The handler provider that starts it.
    pub(crate) handler: String,
    /// The program the handler starts, as it names it.
    pub(crate) program: String,
    /// The programs it expects beside that one.
    pub(crate) companions: Vec<String>,
}

/// A degradation (kind `tool-host`) for each program a harness starts from its executable's
/// directory that is not there, as found with `environment`. A harness this host cannot see
/// (another host's) is not judged.
pub(crate) fn missing_companions(
    harnesses: &[HarnessPrograms],
    environment: &std::collections::BTreeMap<String, String>,
) -> Vec<Degradation> {
    use crate::directorates::section_00::programs::missing_companion;
    let mut found: Vec<Degradation> = Vec::new();
    for harness in harnesses {
        for companion in &harness.companions {
            let Some(missing) = missing_companion(&harness.program, companion, environment) else {
                continue;
            };
            let subject = format!("{}/{}", harness.agent, harness.handler);
            if found.iter().any(|known| known.subject == subject) {
                continue;
            }
            found.push(Degradation::new(
                "tool-host",
                subject,
                format!("{missing}; its threads cannot run a tool"),
                vec![format!("Runs and charge turns of Agent {}", harness.agent)],
            ));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_harness_whose_companion_is_not_beside_it_is_degraded_naming_both_paths() {
        let dir = tempfile::tempdir().unwrap();
        let exe = std::env::consts::EXE_SUFFIX;
        std::fs::write(dir.path().join(format!("ai6-harness{exe}")), "").unwrap();
        let environment = std::collections::BTreeMap::from([(
            "PATH".to_owned(),
            dir.path().to_string_lossy().into_owned(),
        )]);
        let harness = |agent: &str, program: &str| HarnessPrograms {
            agent: agent.to_owned(),
            handler: "fake".to_owned(),
            program: program.to_owned(),
            companions: vec!["ai6-harness-host".to_owned()],
        };
        let harnesses = [
            harness("0014", "ai6-harness"),
            harness("0014", "ai6-harness"),
            harness("0015", "ai6-elsewhere"),
        ];
        let found = missing_companions(&harnesses, &environment);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].kind, "tool-host");
        assert_eq!(found[0].subject, "0014/fake");
        assert!(found[0].reason.contains("ai6-harness-host"), "{found:?}");
        std::fs::write(dir.path().join(format!("ai6-harness-host{exe}")), "").unwrap();
        assert!(missing_companions(&harnesses, &environment).is_empty());
    }

    fn library(file: &str, verdict: &str, kind: &str) -> FoundLibrary {
        FoundLibrary {
            file: file.to_owned(),
            digest: "sha256:0".to_owned(),
            kinds: vec![kind.to_owned()],
            declared: Vec::new(),
            verdict: verdict.to_owned(),
            signed: false,
            publisher: None,
        }
    }

    #[test]
    fn a_refused_library_is_a_degradation_naming_it_its_kind_and_what_needs_it() {
        let mut agent = Agent::new("007");
        agent.handler = Some("claude".to_owned());
        let found = [
            library(
                "claude.dll",
                "refused: digest differs from its pin",
                "ai6_agent_handler",
            ),
            library("spare.dll", "unpinned", "ai6_terminal"),
        ];
        let degraded = refused_libraries(&found, &[agent], &["codex".to_owned()]);
        assert_eq!(
            degraded.len(),
            1,
            "an unpinned library awaits approval; it is not refused"
        );
        assert_eq!(degraded[0].subject, "claude.dll");
        assert!(
            degraded[0].reason.contains("ai6_agent_handler"),
            "{degraded:?}"
        );
        assert!(degraded[0].depends[0].contains("007"), "{degraded:?}");
    }
}
