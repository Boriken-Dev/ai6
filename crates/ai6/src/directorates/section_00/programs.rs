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
    if names_a_path(program) {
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

/// Where an installer that needs no administrator puts a user's programs, under the home
/// directory: a service's `PATH` often lacks it.
const USER_PROGRAMS: [&str; 2] = [".local", "bin"];

/// The directories of a `PATH` a reason names before it only counts the rest.
const SHOWN_DIRS: usize = 8;

/// Where a Station looks for a harness: on the `PATH` it was started with, then in the
/// `.local/bin` of the user it runs as. Its first start, its health, its check of its own host and
/// the start of a Run all look here, so what one finds the others find.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessSearch {
    path: Option<String>,
    user_programs: Option<PathBuf>,
}

/// A harness as [`HarnessSearch::find`] found it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundHarness {
    /// The executable.
    pub path: PathBuf,
    /// Whether a process started with the environment finds it by its name too; otherwise it is
    /// started by [`path`](Self::path).
    pub by_name: bool,
}

impl HarnessSearch {
    /// The search of this process, from its own environment.
    #[must_use]
    pub fn own() -> Self {
        let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        Self::new(
            std::env::var("PATH").ok(),
            std::env::var_os(home).map(PathBuf::from).as_deref(),
        )
    }

    pub(crate) fn new(path: Option<String>, home: Option<&Path>) -> Self {
        Self {
            path,
            user_programs: home
                .filter(|home| home.is_absolute())
                .map(|home| home.join(USER_PROGRAMS[0]).join(USER_PROGRAMS[1])),
        }
    }

    /// The directories looked in, as one `PATH`.
    #[must_use]
    pub fn path(&self) -> String {
        let own = self.path.as_deref().unwrap_or(NO_PATH_SEARCH);
        let mut dirs: Vec<PathBuf> = std::env::split_paths(own)
            .filter(|dir| !dir.as_os_str().is_empty())
            .collect();
        dirs.extend(
            self.user_programs
                .clone()
                .filter(|programs| !dirs.contains(programs)),
        );
        std::env::join_paths(dirs)
            .ok()
            .and_then(|joined| joined.into_string().ok())
            .unwrap_or_else(|| own.to_owned())
    }

    /// Where the harness `program` is: itself when it names a path, else where a process started
    /// with `environment` finds the name, else where this search finds it.
    #[must_use]
    pub fn find(
        &self,
        program: &str,
        environment: &BTreeMap<String, String>,
    ) -> Option<FoundHarness> {
        let found = |by_name| move |path| FoundHarness { path, by_name };
        find_by_name(program, environment)
            .map(found(true))
            .or_else(|| {
                let mut searched = environment.clone();
                searched.retain(|name, _| !name.eq_ignore_ascii_case("PATH"));
                searched.insert("PATH".to_owned(), self.path());
                find_program(program, &searched).map(found(false))
            })
    }

    /// Why `agent`'s harness `program` cannot be started with `environment`, in words that name
    /// where was looked and who can put it right, or `None` when [`find`](Self::find) finds it.
    #[must_use]
    pub fn missing(
        &self,
        agent: &str,
        program: &str,
        environment: &BTreeMap<String, String>,
    ) -> Option<String> {
        if self.find(program, environment).is_some() {
            return None;
        }
        if names_a_path(program) {
            return Some(format!(
                "Agent {agent:?}'s harness {program:?} is not a file on the Station's host; \
                 whoever holds config.manage can correct the path in the Agent's handler settings"
            ));
        }
        let mut looked = Vec::new();
        let given = self.given_path(environment);
        if let Some(path) = given {
            looked.push(format!(
                "on the PATH its env or a loadout gives it ({})",
                shown_dirs(&path)
            ));
        }
        looked.push(match &self.path {
            Some(path) => format!("on the Station's own PATH ({})", shown_dirs(path)),
            None => "on the Station's own PATH (it was started with none)".to_owned(),
        });
        if let Some(programs) = &self.user_programs {
            looked.push(format!("in {}", path_text(programs)));
        }
        let last = looked.pop().unwrap_or_default();
        let looked = match looked.is_empty() {
            true => last,
            false => format!("{} or {last}", looked.join(", ")),
        };
        let no_path = match self.given_path(environment) {
            Some(_) => "",
            None => " Neither the Agent's env nor a loadout gives it a PATH of its own.",
        };
        Some(format!(
            "Agent {agent:?}'s harness {program:?} is not {looked}.{no_path} Whoever runs the \
             Station's host can install it there, or whoever holds config.manage can name its \
             whole path in the Agent's handler settings"
        ))
    }

    /// The `PATH` `environment` has that is not the Station's own handed on.
    fn given_path(&self, environment: &BTreeMap<String, String>) -> Option<String> {
        variable(environment, "PATH").filter(|path| Some(path) != self.path.as_ref())
    }
}

/// The directories of `path` for a reason, the first [`SHOWN_DIRS`] by name.
fn shown_dirs(path: &str) -> String {
    let dirs: Vec<String> = std::env::split_paths(path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| path_text(&dir))
        .collect();
    let mut shown = dirs[..dirs.len().min(SHOWN_DIRS)].join(", ");
    if dirs.len() > SHOWN_DIRS {
        shown.push_str(&format!(" and {} more", dirs.len() - SHOWN_DIRS));
    }
    shown
}

/// Where a process started with `environment` finds `program`: with no `PATH`, where the system
/// looks then ([`NO_PATH_SEARCH`]), and nowhere on Windows.
fn find_by_name(program: &str, environment: &BTreeMap<String, String>) -> Option<PathBuf> {
    if names_a_path(program) || variable(environment, "PATH").is_some() {
        return find_program(program, environment);
    }
    if cfg!(windows) {
        return None;
    }
    let mut searched = environment.clone();
    searched.insert("PATH".to_owned(), NO_PATH_SEARCH.to_owned());
    find_program(program, &searched)
}

fn names_a_path(program: &str) -> bool {
    let given = Path::new(program);
    given.components().count() > 1 || given.is_absolute()
}

/// Why `agent`'s harness `program` cannot be started with `environment`, or `None` when it can be
/// found: [`HarnessSearch::missing`] of this process.
pub fn missing_program(
    agent: &str,
    program: &str,
    environment: &BTreeMap<String, String>,
) -> Option<String> {
    HarnessSearch::own().missing(agent, program, environment)
}

/// Why `program`, which the harness of `agent` starts itself (an MCP server's command, named as
/// `what`), cannot be started with `environment`: a path must be a file, and a bare name must be on
/// the `PATH` the harness runs with, since nothing but the harness looks for it.
pub fn missing_command(
    agent: &str,
    what: &str,
    program: &str,
    environment: &BTreeMap<String, String>,
) -> Option<String> {
    if names_a_path(program) {
        return (!Path::new(program).is_file())
            .then(|| format!("Agent {agent:?}'s {what} {program:?} is not a file"));
    }
    if find_by_name(program, environment).is_some() {
        return None;
    }
    let where_looked = match HarnessSearch::own().given_path(environment) {
        Some(_) => "is not on its PATH",
        None => {
            "is not on the Station's own PATH, and neither the Agent's env nor a loadout gives it \
             another"
        }
    };
    Some(format!(
        "Agent {agent:?}'s {what} {program:?} {where_looked}"
    ))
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

/// The executable the harness `program` is started from with `environment`, links followed, as
/// [`HarnessSearch::find`] of this process finds it. `None` when it is not found here, where another
/// host may hold it.
pub fn resolve_program(program: &str, environment: &BTreeMap<String, String>) -> Option<PathBuf> {
    HarnessSearch::own()
        .find(program, environment)
        .map(|found| canonical(&found.path))
}

/// What to start the harness `program` by with `environment`: the name given when that starts it, or
/// is found nowhere, else the whole path [`HarnessSearch::find`] of this process gives.
pub fn start_name(program: &str, environment: &BTreeMap<String, String>) -> PathBuf {
    HarnessSearch::own()
        .find(program, environment)
        .filter(|found| !found.by_name)
        .map_or_else(|| PathBuf::from(program), |found| found.path)
}

/// Whether `companion` sits beside the executable `program` resolves to with `environment`, as a
/// harness that starts it from its own directory looks (links followed). `None` when it does, and
/// when `program` is not found here ([`resolve_program`]): [`missing_program`] says that.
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

    /// An empty file that counts as the program `name` in `dir`, which is made.
    fn program_in(dir: &Path, name: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        // `PATHEXT` is in capitals, and a program is named by the ending it was found by.
        let ending = std::env::consts::EXE_SUFFIX.to_uppercase();
        let file = dir.join(format!("{name}{ending}"));
        std::fs::write(&file, "").unwrap();
        file
    }

    fn path_of(dir: &Path) -> BTreeMap<String, String> {
        BTreeMap::from([("PATH".to_owned(), dir.to_string_lossy().into_owned())])
    }

    #[test]
    fn a_harness_is_found_on_the_path_given_then_the_stations_then_in_the_users_programs() {
        let root = tempfile::tempdir().unwrap();
        let (given, station, home) = (
            root.path().join("given"),
            root.path().join("station"),
            root.path().join("home"),
        );
        let search = HarnessSearch::new(
            Some(station.to_string_lossy().into_owned()),
            Some(home.as_path()),
        );
        let environment = path_of(&given);
        let at = |environment: &BTreeMap<String, String>| search.find("ai6-harness", environment);
        assert_eq!(at(&environment), None);

        // The last place first: each later one goes before it.
        let users = program_in(&home.join(".local").join("bin"), "ai6-harness");
        for environment in [&environment, &BTreeMap::new(), &path_of(&station)] {
            let found = at(environment).expect("in the user's programs");
            assert_eq!(found.path, users);
            assert!(!found.by_name, "its name alone does not start it");
        }
        let stations = program_in(&station, "ai6-harness");
        assert_eq!(at(&environment).unwrap().path, stations);
        assert!(at(&path_of(&station)).unwrap().by_name);
        let own = program_in(&given, "ai6-harness");
        let found = at(&environment).unwrap();
        assert_eq!((found.path, found.by_name), (own.clone(), true));

        // A path is that file, wherever the search looks.
        let whole = own.to_string_lossy().into_owned();
        assert_eq!(search.find(&whole, &BTreeMap::new()).unwrap().path, own);
        assert_eq!(search.find(&format!("{whole}-gone"), &environment), None);
    }

    #[test]
    fn a_missing_harness_names_where_was_looked_and_whether_the_agent_has_a_path() {
        let root = tempfile::tempdir().unwrap();
        let (given, station) = (root.path().join("given"), root.path().join("station"));
        let shown = |dir: &Path| path_text(dir);
        let search = HarnessSearch::new(
            Some(station.to_string_lossy().into_owned()),
            Some(root.path()),
        );
        let programs = shown(&root.path().join(".local").join("bin"));

        // The Station's PATH handed on is not a PATH of the Agent's.
        for environment in [BTreeMap::new(), path_of(&station)] {
            let reason = search.missing("007", "ai6-harness", &environment).unwrap();
            assert!(
                reason.starts_with(&format!(
                    "Agent \"007\"'s harness \"ai6-harness\" is not on the Station's own PATH \
                     ({}) or in {programs}. Neither the Agent's env nor a loadout gives it a PATH",
                    shown(&station)
                )),
                "{reason}"
            );
            assert!(!reason.contains("its PATH"), "{reason}");
            assert!(reason.contains("config.manage"), "{reason}");
        }
        let reason = search
            .missing("007", "ai6-harness", &path_of(&given))
            .unwrap();
        assert!(
            reason.contains(&format!("gives it ({})", shown(&given)))
                && reason.contains(&shown(&station))
                && reason.contains(&programs)
                && !reason.contains("Neither"),
            "{reason}"
        );
        let gone = given.join("ai6-harness").to_string_lossy().into_owned();
        let reason = search.missing("007", &gone, &BTreeMap::new()).unwrap();
        assert!(reason.contains("is not a file"), "{reason}");
        program_in(&station, "ai6-harness");
        assert_eq!(search.missing("007", "ai6-harness", &path_of(&given)), None);
    }

    #[test]
    fn a_command_the_harness_starts_itself_is_looked_for_on_its_path_alone() {
        let root = tempfile::tempdir().unwrap();
        let what = "MCP server \"files\" command";
        let said = |environment: &BTreeMap<String, String>| {
            missing_command("007", what, "ai6-command-nowhere", environment)
        };
        assert_eq!(
            said(&path_of(root.path())).as_deref(),
            Some(
                "Agent \"007\"'s MCP server \"files\" command \"ai6-command-nowhere\" is not on \
                 its PATH"
            )
        );
        let none = said(&BTreeMap::new()).unwrap();
        assert!(
            none.contains("the Station's own PATH, and neither the Agent's env nor a loadout"),
            "{none}"
        );
        program_in(root.path(), "ai6-command-nowhere");
        assert_eq!(said(&path_of(root.path())), None);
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
