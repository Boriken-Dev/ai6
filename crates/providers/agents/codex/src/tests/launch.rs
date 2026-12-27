//! What Codex is launched with: the code mode host, its package files and the web search policy.

use super::*;

/// A Codex executable in a directory of its own, with no code-mode host beside it.
fn codex_without_a_host() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let executable = dir
        .path()
        .join(format!("codex{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&executable, "").unwrap();
    let executable = executable.to_string_lossy().into_owned();
    (dir, executable)
}

/// A thread given the shell and the MCP tools runs them through `exec`, which needs the host:
/// Codex at a path with none beside it is refused at the start, naming both paths, and the
/// answer-only thread with every tool switched off is not.
#[test]
fn a_thread_that_needs_code_mode_is_refused_when_no_host_sits_beside_codex() {
    let (dir, executable) = codex_without_a_host();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: executable.clone(),
        ..CodexConfig::default()
    })
    .unwrap();
    assert_eq!(
        handler.companion_programs().unwrap(),
        [CODE_MODE_HOST_PROGRAM]
    );
    let mut field = answer_only_start(BTreeMap::new());
    field.answer_only = false;
    field.clearance = "field".to_owned();
    let terminal = ProcessTerminal::new();
    let refused = handler
        .start(field, terminal.clone().into_object())
        .err()
        .unwrap_or_else(|| panic!("a thread with no tool host was started"));
    let said = refused.to_string();
    let host = dir.path().join(format!(
        "{CODE_MODE_HOST_PROGRAM}{}",
        std::env::consts::EXE_SUFFIX
    ));
    let shown = |path: &std::path::Path| {
        ai6::directorates::section_00::programs::path_text(
            &ai6::directorates::section_00::programs::canonical(path),
        )
    };
    assert!(
        said.contains(&shown(std::path::Path::new(&executable)))
            && said.contains(&shown(&host)),
        "{said}"
    );
    assert!(
        terminal.specs.lock().unwrap().is_empty(),
        "nothing was started"
    );
    // With the host there it is let through; an answer-only thread needs none.
    let environment = BTreeMap::new();
    assert!(refuse_without_installation(&executable, &environment, false).is_ok());
    assert!(refuse_without_installation(&executable, &environment, true).is_err());
    std::fs::write(&host, "").unwrap();
    assert!(refuse_without_installation(&executable, &environment, true).is_ok());
}

/// A Codex package keeps its executable and code-mode host in `bin/`, and beside that its
/// `codex-package.json`, the exec server that file names and, on Linux, `codex-resources/bwrap`.
/// A package that lacks one is refused at the start naming it, and so is it reported to the
/// Station's health and `ai6 config check` ([`CodexHandler::companion_files`]); an executable in
/// no package is judged by none of them.
#[test]
fn a_package_that_lacks_a_file_it_needs_is_refused_naming_each() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let exe = std::env::consts::EXE_SUFFIX;
    let executable = bin.join(format!("codex{exe}"));
    for name in ["codex", CODE_MODE_HOST_PROGRAM, "codex-exec-server"] {
        std::fs::write(bin.join(format!("{name}{exe}")), "").unwrap();
    }
    let given = executable.to_string_lossy().into_owned();
    let environment = BTreeMap::new();
    let handler = CodexHandler::try_from(CodexConfig {
        executable: given.clone(),
        ..CodexConfig::default()
    })
    .unwrap();
    // Not a package: nothing above `bin/` names one.
    assert!(installation_files(&executable).is_empty());
    assert!(refuse_without_installation(&given, &environment, true).is_ok());
    // A package's directories are there, its files are not.
    std::fs::create_dir_all(root.join(RESOURCES_DIR)).unwrap();
    let refused = refuse_without_installation(&given, &environment, true)
        .expect_err("the package has no codex-package.json")
        .to_string();
    assert!(refused.contains(PACKAGE_FILE), "{refused}");
    let listed = handler.companion_files(given.clone()).unwrap().join("\n");
    assert!(listed.contains(PACKAGE_FILE), "{listed}");
    // Its manifest names the exec server, which is missing, and on Linux `bwrap` is too.
    std::fs::write(
        root.join(PACKAGE_FILE),
        r#"{"execServer":"bin/codex-exec-server-gone","resourcesDir":"codex-resources"}"#,
    )
    .unwrap();
    let refused = refuse_without_installation(&given, &environment, true)
        .expect_err("the exec server is gone")
        .to_string();
    assert!(
        refused.contains("codex-exec-server-gone") && !refused.contains(PACKAGE_FILE),
        "{refused}"
    );
    if cfg!(target_os = "linux") {
        assert!(refused.contains("bwrap"), "{refused}");
        std::fs::write(root.join(RESOURCES_DIR).join("bwrap"), "").unwrap();
    }
    std::fs::write(
        root.join(PACKAGE_FILE),
        format!(r#"{{"execServer":"bin/codex-exec-server{exe}"}}"#),
    )
    .unwrap();
    assert!(refuse_without_installation(&given, &environment, true).is_ok());
    // A thread with every tool switched off needs none of it.
    std::fs::remove_file(root.join(PACKAGE_FILE)).unwrap();
    assert!(refuse_without_installation(&given, &environment, false).is_ok());
}

#[test]
fn the_app_server_never_resumes_into_an_unconfirmed_environment() {
    let settings = session_settings(&CodexConfig::default());
    assert!(!settings.resume_unconfirmed_environment);
}

fn web_search_of(
    environment: &std::collections::BTreeMap<String, String>,
    web: &RunNetwork,
) -> Vec<String> {
    let argv = app_server_argv("codex", environment, web);
    argv.windows(2)
        .filter(|pair| pair[0] == "-c" && pair[1].starts_with("web_search="))
        .map(|pair| pair[1].clone())
        .collect()
}

/// `denied`, `limited` and `open` give `disabled`, `disabled` and `live`: a search takes no host
/// list, so `limited` has none, and a thread with no policy of its own has none either.
#[test]
fn a_missions_web_policy_sets_codex_web_search() {
    let none = std::collections::BTreeMap::new();
    for (web, expected) in [
        (RunNetwork::default(), "disabled"),
        (web_of("denied", &[]), "disabled"),
        (web_of("limited", &["docs.example.com"]), "disabled"),
        (web_of("open", &[]), "live"),
    ] {
        assert_eq!(
            web_search_of(&none, &web),
            [format!("web_search=\"{expected}\"")],
            "{web:?}"
        );
    }
}

#[test]
fn a_trial_has_web_search_off_whatever_its_policy() {
    let trial =
        std::collections::BTreeMap::from([("AI6_TRIAL_MAX_TURNS".to_owned(), "2".to_owned())]);
    assert_eq!(
        web_search_of(&trial, &web_of("open", &[])),
        ["web_search=\"disabled\""]
    );
}
