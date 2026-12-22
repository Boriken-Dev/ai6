//! Where a harness's programs are, for the sandboxes that must let them be read: the harness
//! and the interpreters an assistant's scripts run, found on the harness's `PATH`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::assistant::credential_dir_var;

/// The directories a sandbox opens for reading so `programs` run in it: each one's install
/// directory ([`install_dir`]) as found on the `PATH` of `environment` with links followed. A
/// directory that is or holds the home directory, `cwd` or its parent (other conversations),
/// or a credential directory ([`credential_dir_var`]), or lies inside a credential directory,
/// is left out, so a program there is unreachable; so are `/` and duplicates.
pub fn program_dirs(
    programs: &[&str],
    cwd: &Path,
    environment: &BTreeMap<String, String>,
) -> Vec<PathBuf> {
    let credentials: Vec<PathBuf> = environment
        .iter()
        .filter(|(name, _)| credential_dir_var(name))
        .map(|(_, path)| canonical(Path::new(path)))
        .collect();
    let mut kept: Vec<PathBuf> = ["HOME", "USERPROFILE"]
        .into_iter()
        .filter_map(|name| variable(environment, name).or_else(|| std::env::var(name).ok()))
        .map(|home| canonical(Path::new(&home)))
        .collect();
    kept.push(canonical(cwd));
    kept.extend(cwd.parent().map(canonical));
    kept.extend(credentials.iter().cloned());
    let mut dirs = Vec::new();
    for program in programs {
        let Some(dir) =
            find_program(program, environment).map(|found| install_dir(&canonical(&found)))
        else {
            continue;
        };
        let holds = |inner: &Path| lies_under(inner, &dir);
        if dir.parent().is_none()
            || kept.iter().any(|path| holds(path))
            || credentials.iter().any(|path| lies_under(&dir, path))
            || dirs.contains(&dir)
        {
            continue;
        }
        dirs.push(dir);
    }
    dirs
}

/// Where the program at `path` is installed: its directory, or the one above when that is
/// `bin` (`/opt/python3.12/bin/python3` is `/opt/python3.12`, beside its `lib`).
pub fn install_dir(path: &Path) -> PathBuf {
    let dir = path.parent().unwrap_or(path);
    match (dir.file_name(), dir.parent()) {
        (Some(name), Some(above))
            if name.eq_ignore_ascii_case("bin") && above.parent().is_some() =>
        {
            above.to_path_buf()
        }
        _ => dir.to_path_buf(),
    }
}

/// `name`'s value in `environment`, case ignored as Windows ignores it.
pub fn variable(environment: &BTreeMap<String, String>, name: &str) -> Option<String> {
    environment
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
}

/// `path` with links followed and without Windows' verbatim `\\?\` prefix, or as given when it
/// cannot be resolved.
pub fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path)
        .map(|resolved| PathBuf::from(path_text(&resolved)))
        .unwrap_or_else(|_| path.to_path_buf())
}

/// `path` as text, without Windows' verbatim `\\?\` prefix on a drive path.
pub fn path_text(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\")
        .filter(|rest| rest.as_bytes().get(1) == Some(&b':'))
        .unwrap_or(&text)
        .to_owned()
}

/// Whether `path` is `base` or lies under it, case ignored on Windows.
pub fn lies_under(path: &Path, base: &Path) -> bool {
    if cfg!(windows) {
        let lower = |path: &Path| PathBuf::from(path_text(path).to_lowercase());
        lower(path).starts_with(lower(base))
    } else {
        path.starts_with(base)
    }
}

/// Where `program` is: itself when it names a path, else the first match on the `PATH` of
/// `environment` (the process's own when it has none), with Windows' executable extensions.
pub fn find_program(program: &str, environment: &BTreeMap<String, String>) -> Option<PathBuf> {
    let given = Path::new(program);
    if given.components().count() > 1 || given.is_absolute() {
        return given.is_file().then(|| given.to_path_buf());
    }
    let path = variable(environment, "PATH").or_else(|| std::env::var("PATH").ok())?;
    let extensions: Vec<String> = if cfg!(windows) && given.extension().is_none() {
        variable(environment, "PATHEXT")
            .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".to_owned())
            .split(';')
            .filter(|ext| !ext.is_empty())
            .map(str::to_owned)
            .collect()
    } else {
        vec![String::new()]
    };
    std::env::split_paths(&path).find_map(|dir| {
        extensions
            .iter()
            .map(|ext| dir.join(format!("{program}{ext}")))
            .find(|candidate| candidate.is_file())
    })
}

/// Where a process started with no `PATH` looks for a bare name on Unix: the C library's default
/// search path, which `execvp` uses then. Windows looks nowhere.
pub const NO_PATH_SEARCH: &str = if cfg!(windows) { "" } else { "/bin:/usr/bin" };

/// Why `agent`'s harness `program` cannot be started with `environment` and nothing else, or
/// `None` when it can be found: a path must be a file; a bare name must be on the environment's
/// own `PATH`, never the Station's, and with none only where a process given no `PATH` looks.
pub fn missing_program(
    agent: &str,
    program: &str,
    environment: &BTreeMap<String, String>,
) -> Option<String> {
    missing_command(agent, "harness", program, environment)
}

/// [`missing_program`] for any program of the Agent's launch, named as `what` (`harness`, or an
/// MCP server's command).
pub fn missing_command(
    agent: &str,
    what: &str,
    program: &str,
    environment: &BTreeMap<String, String>,
) -> Option<String> {
    let given = Path::new(program);
    if given.components().count() > 1 || given.is_absolute() {
        return (!given.is_file())
            .then(|| format!("Agent {agent:?}'s {what} {program:?} is not a file"));
    }
    match variable(environment, "PATH") {
        Some(_) => find_program(program, environment)
            .is_none()
            .then(|| format!("Agent {agent:?}'s {what} {program:?} is not on its PATH")),
        None => {
            let mut searched = environment.clone();
            searched.insert("PATH".to_owned(), NO_PATH_SEARCH.to_owned());
            (cfg!(windows) || find_program(program, &searched).is_none()).then(|| {
                format!(
                    "Agent {agent:?} has no PATH in its environment (no `[loadout.{agent}] env`), \
                     so its {what} {program:?} cannot be found"
                )
            })
        }
    }
}

/// A file a harness needs from its own installation, which is not there: a program it starts from
/// beside its executable, or a file of the package the executable belongs to.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingCompanion {
    /// The harness executable as found, with links followed: the directory a harness looks in.
    pub program: PathBuf,
    /// Where the file is looked for.
    pub expected: PathBuf,
    /// Whether it is looked for in the executable's own directory; otherwise elsewhere in its
    /// installation.
    pub beside: bool,
}

impl std::fmt::Display for MissingCompanion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} needs {} {}, and there is no such file",
            path_text(&self.program),
            path_text(&self.expected),
            if self.beside {
                "beside it"
            } else {
                "in its installation"
            }
        )
    }
}

/// The executable `program` resolves to with `environment`, links followed: where it is looked
/// for on the environment's own `PATH`, or with none where a process given no `PATH` looks. `None`
/// when it cannot be seen from here (a bare name not on that `PATH`, which another host may hold).
pub fn resolve_program(program: &str, environment: &BTreeMap<String, String>) -> Option<PathBuf> {
    let found = match variable(environment, "PATH") {
        Some(_) => find_program(program, environment),
        None => {
            let mut searched = environment.clone();
            searched.insert("PATH".to_owned(), NO_PATH_SEARCH.to_owned());
            find_program(program, &searched)
        }
    }?;
    Some(canonical(&found))
}

/// Whether `companion` sits beside the executable `program` resolves to with `environment`, as a
/// harness that starts it from its own directory looks (links followed). `None` when it does, and
/// when `program` cannot be seen from here (a bare name not on the environment's own `PATH`, which
/// another host may hold): [`missing_program`] says that.
pub fn missing_companion(
    program: &str,
    companion: &str,
    environment: &BTreeMap<String, String>,
) -> Option<MissingCompanion> {
    let found = resolve_program(program, environment)?;
    let dir = found.parent()?;
    let named = format!("{companion}{}", std::env::consts::EXE_SUFFIX);
    let expected = dir.join(&named);
    (!expected.is_file() && !dir.join(companion).is_file()).then_some(MissingCompanion {
        program: found,
        expected,
        beside: true,
    })
}

/// The files of `files` (paths, as the handler's `companion_files` names them for the executable
/// `program`, which is as [`resolve_program`] found it) that are not there.
pub fn missing_files(program: &Path, files: &[String]) -> Vec<MissingCompanion> {
    files
        .iter()
        .map(PathBuf::from)
        .filter(|expected| !expected.is_file())
        .map(|expected| MissingCompanion {
            program: program.to_path_buf(),
            expected,
            beside: false,
        })
        .collect()
}

/// Where a Station on Unix may keep its configuration and secrets inside what `:minimal` or an
/// interpreter's install directory (`/usr`) re-opens.
pub const STATION_CONFIG_ROOTS: [&str; 3] = ["/etc/ai6", "/usr/local/etc", "/usr/etc"];

/// The Station's own paths a profile denies again: [`STATION_CONFIG_ROOTS`] (not on Windows),
/// the platform's AI6 state directory, the directories `station` names (the Station's state,
/// identity and secrets directories, from
/// [`AssistantMode::station_paths`](crate::AssistantMode::station_paths)), and the directory
/// of the program hosting this handler.
pub fn station_paths(cwd: &Path, open: &[PathBuf], station: &[String]) -> Vec<PathBuf> {
    let mut own: Vec<PathBuf> = crate::bootstrap::platform_state_dir()
        .ok()
        .into_iter()
        .collect();
    own.extend(
        station
            .iter()
            .filter(|path| !path.is_empty())
            .map(PathBuf::from),
    );
    denied_station_paths(cwd, open, &own, std::env::current_exe().ok())
}

/// [`station_paths`] from the given Station directories and program. The program's directory
/// is denied unless it holds or lies in an `open` directory, which keeps it readable, and then
/// only the program itself is. A path that is or holds `cwd` or an `open` directory is left
/// out: its deny would take those with it.
pub fn denied_station_paths(
    cwd: &Path,
    open: &[PathBuf],
    station: &[PathBuf],
    program: Option<PathBuf>,
) -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = if cfg!(windows) {
        Vec::new()
    } else {
        STATION_CONFIG_ROOTS.iter().map(PathBuf::from).collect()
    };
    candidates.extend(
        station
            .iter()
            .filter(|path| !path.as_os_str().is_empty())
            .cloned(),
    );
    if let Some(program) = program.map(|program| canonical(&program)) {
        let overlaps = |dir: &Path| {
            open.iter()
                .any(|open| lies_under(dir, open) || lies_under(open, dir))
        };
        match program.parent() {
            Some(dir) if !overlaps(dir) => candidates.push(dir.to_path_buf()),
            _ => candidates.push(program),
        }
    }
    let cwd = canonical(cwd);
    let mut paths: Vec<PathBuf> = Vec::new();
    for path in candidates.iter().map(|path| canonical(path)) {
        if lies_under(&cwd, &path)
            || open.iter().any(|dir| lies_under(dir, &path))
            || paths.contains(&path)
        {
            continue;
        }
        paths.push(path);
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_harness_is_found_only_on_the_path_its_environment_gives() {
        let dir = tempfile::tempdir().unwrap();
        let file = if cfg!(windows) {
            "ai6-harness.exe"
        } else {
            "ai6-harness"
        };
        std::fs::write(dir.path().join(file), "").unwrap();
        let with_path =
            BTreeMap::from([("PATH".to_owned(), dir.path().to_string_lossy().into_owned())]);
        assert_eq!(missing_program("007", "ai6-harness", &with_path), None);
        let elsewhere = BTreeMap::from([(
            "PATH".to_owned(),
            std::env::temp_dir().display().to_string(),
        )]);
        assert_eq!(
            missing_program("007", "ai6-harness", &elsewhere).as_deref(),
            Some("Agent \"007\"'s harness \"ai6-harness\" is not on its PATH")
        );
        // The Station's own PATH is never searched in its place.
        assert_eq!(
            missing_program("007", "ai6-harness-nowhere", &BTreeMap::new()).as_deref(),
            Some(
                "Agent \"007\" has no PATH in its environment (no `[loadout.007] env`), so its \
                 harness \"ai6-harness-nowhere\" cannot be found"
            )
        );
        let full = dir.path().join(file).to_string_lossy().into_owned();
        assert_eq!(missing_program("007", &full, &BTreeMap::new()), None);
        assert!(
            missing_program("007", &format!("{full}-gone"), &BTreeMap::new())
                .is_some_and(|reason| reason.ends_with("is not a file"))
        );
    }

    #[test]
    fn a_companion_is_looked_for_beside_the_executable_the_harness_resolves_to() {
        let dir = tempfile::tempdir().unwrap();
        let exe = std::env::consts::EXE_SUFFIX;
        let harness = dir.path().join(format!("ai6-harness{exe}"));
        std::fs::write(&harness, "").unwrap();
        let with_path =
            BTreeMap::from([("PATH".to_owned(), dir.path().to_string_lossy().into_owned())]);
        let missing = missing_companion("ai6-harness", "ai6-harness-host", &with_path)
            .expect("no host beside the harness");
        assert_eq!(missing.program, canonical(&harness));
        assert_eq!(
            missing.expected.file_name().unwrap().to_string_lossy(),
            format!("ai6-harness-host{exe}")
        );
        let said = missing.to_string();
        assert!(
            said.contains(&path_text(&missing.program))
                && said.contains(&path_text(&missing.expected)),
            "{said}"
        );
        std::fs::write(dir.path().join(format!("ai6-harness-host{exe}")), "").unwrap();
        assert_eq!(
            missing_companion("ai6-harness", "ai6-harness-host", &with_path),
            None
        );
        // A harness this host cannot see is not judged.
        assert_eq!(
            missing_companion("ai6-harness-nowhere", "ai6-harness-host", &with_path),
            None
        );
    }

    #[test]
    fn a_program_in_bin_is_installed_in_the_directory_above() {
        assert_eq!(
            install_dir(Path::new("/opt/python3.12/bin/python3")),
            Path::new("/opt/python3.12")
        );
        assert_eq!(
            install_dir(Path::new("/usr/bin/python3")),
            Path::new("/usr")
        );
        assert_eq!(install_dir(Path::new("/bin/sh")), Path::new("/bin"));
        assert_eq!(
            install_dir(Path::new("/opt/tools/python3")),
            Path::new("/opt/tools")
        );
    }
}
