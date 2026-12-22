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

/// What a Station knows of one harness an Agent can run on: the program it starts, the programs it
/// starts from that program's directory ([`AgentHandler::companion_programs`]) and the files its
/// installation needs ([`AgentHandler::companion_files`]).
///
/// [`AgentHandler::companion_programs`]: crate::directorates::section_00::agent::AgentHandler::companion_programs
/// [`AgentHandler::companion_files`]: crate::directorates::section_00::agent::AgentHandler::companion_files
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
    /// The executable `program` resolves to, when this host can see it, and the files its
    /// installation needs, as the handler named them for it.
    pub(crate) installed: Option<(std::path::PathBuf, Vec<String>)>,
}

/// The harnesses `agents` can run on through the handlers `plugins` loaded, with what each needs of
/// its installation as `environment` finds the executable. A handler is built once for each
/// provider and settings, however many Agents name them; one that does not build, names no program
/// or needs nothing beside it is left out.
pub(crate) fn harnesses_of(
    plugins: &crate::station::plugins::Plugins,
    agents: &[Agent],
    environment: &std::collections::BTreeMap<String, String>,
) -> Vec<HarnessPrograms> {
    use crate::directorates::section_00::programs::resolve_program;
    let loaded: Vec<String> = plugins
        .handlers()
        .into_iter()
        .filter(|provider| provider.unavailable.is_none())
        .map(|provider| provider.id)
        .collect();
    let mut built: std::collections::BTreeMap<String, Option<HarnessNeeds>> =
        std::collections::BTreeMap::new();
    let mut harnesses = Vec::new();
    for agent in agents {
        for route in agent.route_list() {
            if !loaded.contains(&route.handler) {
                continue;
            }
            let key = format!("{}|{:?}", route.handler, route.handler_settings);
            let needs = built.entry(key).or_insert_with(|| {
                let handler = plugins
                    .handler_from_settings(&route.handler, &route.handler_settings)
                    .ok()?;
                let (Ok(Some(program)), Ok(companions)) =
                    (handler.program(), handler.companion_programs())
                else {
                    return None;
                };
                let installed = resolve_program(&program, environment).and_then(|found| {
                    let files = handler
                        .companion_files(found.to_string_lossy().into_owned())
                        .ok()?;
                    Some((found, files))
                });
                let empty = companions.is_empty()
                    && installed.as_ref().is_none_or(|(_, files)| files.is_empty());
                (!empty).then_some(HarnessNeeds {
                    program,
                    companions,
                    installed,
                })
            });
            let Some(needs) = needs.clone() else {
                continue;
            };
            harnesses.push(HarnessPrograms {
                agent: agent.id.clone(),
                handler: route.handler.clone(),
                program: needs.program,
                companions: needs.companions,
                installed: needs.installed,
            });
        }
    }
    harnesses
}

/// What one handler built with some settings says its harness needs.
#[derive(Clone)]
struct HarnessNeeds {
    program: String,
    companions: Vec<String>,
    installed: Option<(std::path::PathBuf, Vec<String>)>,
}

/// A degradation (kind `tool-host`) for each harness whose installation lacks a program it starts
/// from its executable's directory or a file it needs, as found with `environment`, naming each
/// path. A harness this host cannot see (another host's) is not judged.
pub(crate) fn missing_companions(
    harnesses: &[HarnessPrograms],
    environment: &std::collections::BTreeMap<String, String>,
) -> Vec<Degradation> {
    use crate::directorates::section_00::programs::{missing_companion, missing_files};
    let mut found: Vec<Degradation> = Vec::new();
    for harness in harnesses {
        let subject = format!("{}/{}", harness.agent, harness.handler);
        if found.iter().any(|known| known.subject == subject) {
            continue;
        }
        let mut missing: Vec<_> = harness
            .companions
            .iter()
            .filter_map(|companion| missing_companion(&harness.program, companion, environment))
            .collect();
        if let Some((program, files)) = &harness.installed {
            missing.extend(missing_files(program, files));
        }
        if missing.is_empty() {
            continue;
        }
        let said: Vec<String> = missing.iter().map(ToString::to_string).collect();
        found.push(Degradation::new(
            "tool-host",
            subject,
            format!("{}; its threads cannot run a tool", said.join("; ")),
            vec![format!("Runs and charge turns of Agent {}", harness.agent)],
        ));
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
            installed: None,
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

    #[test]
    fn a_harness_whose_installation_lacks_a_file_is_degraded_naming_it() {
        let dir = tempfile::tempdir().unwrap();
        let needed = dir.path().join("harness-package.json");
        let harness = HarnessPrograms {
            agent: "0014".to_owned(),
            handler: "fake".to_owned(),
            program: "ai6-harness".to_owned(),
            companions: Vec::new(),
            installed: Some((
                dir.path().join("bin").join("ai6-harness"),
                vec![needed.to_string_lossy().into_owned()],
            )),
        };
        let environment = std::collections::BTreeMap::new();
        let found = missing_companions(std::slice::from_ref(&harness), &environment);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].kind, "tool-host");
        assert!(
            found[0].reason.contains("harness-package.json"),
            "{found:?}"
        );
        assert!(found[0].reason.contains("in its installation"), "{found:?}");
        std::fs::write(&needed, "").unwrap();
        assert!(missing_companions(&[harness], &environment).is_empty());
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
