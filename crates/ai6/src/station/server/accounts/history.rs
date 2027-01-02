//! The record of a Run's session, taken to the account that goes on with it.
//!
//! Claude Code and Codex keep a session in the directory of their login. A Run that moves to an
//! account with a directory of its own needs that one session's files there: no other session's,
//! and never a login.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::directorates::q::harness_accounts::Harness;
use crate::directorates::q::transport::{self, ReadSpec, RunSpec, TransportClient, WriteSpec};

/// The most one session file may hold, as the harness crates read it.
const MAX_FILE_BYTES: u64 = 256 << 20;
const CHUNK_BYTES: u64 = 1 << 20;
/// Files of one session (its transcript and what its subagents and tools left).
const MAX_FILES: usize = 10_000;
const HOME_TIMEOUT_MS: u64 = 30_000;

/// Where a harness runs, so where its session files are.
#[derive(Clone, Copy)]
pub(in super::super) enum Host<'a> {
    Station,
    Theater(&'a TransportClient),
}

/// The directory a harness keeps its sessions in: what `environment` names, else its default
/// under `home`. `None` when neither says.
pub(in super::super) fn directory(
    harness: Harness,
    environment: &BTreeMap<String, String>,
    home: Option<&Path>,
) -> Option<String> {
    let environment: BTreeMap<OsString, OsString> = environment
        .iter()
        .map(|(name, value)| (name.into(), value.into()))
        .collect();
    let named = match harness {
        Harness::Claude => coqui_acp_claude::config_dir(&environment, true),
        Harness::Codex => coqui_acp_codex::history::codex_home(&environment, true),
    };
    named
        .or_else(|| home.map(|home| home.join(default_name(harness))))
        .map(|directory| directory.display().to_string())
}

fn default_name(harness: Harness) -> &'static str {
    match harness {
        Harness::Claude => ".claude",
        Harness::Codex => ".codex",
    }
}

/// Copies session `id`, started in `cwd`, from the directory `from` to `to`; `None` is the
/// harness's own default on `host`. Answers without a copy when both are one directory.
///
/// # Errors
///
/// Why the session cannot go on under `to`, in words for the timeline.
pub(in super::super) fn carry(
    host: Host<'_>,
    harness: Harness,
    (from, to): (Option<&str>, Option<&str>),
    cwd: &str,
    id: &str,
) -> Result<(), String> {
    if from == to {
        return Ok(());
    }
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("the session's id cannot name a record".to_owned());
    }
    match host {
        Host::Station => {
            let resolved = |directory: Option<&str>| {
                directory
                    .map(PathBuf::from)
                    .or_else(|| std::env::home_dir().map(|home| home.join(default_name(harness))))
                    .ok_or_else(|| "the harness's directory is not known".to_owned())
            };
            carry_here(harness, &resolved(from)?, &resolved(to)?, cwd, id)
        }
        Host::Theater(theater) => {
            let mut home = None;
            let mut resolved = |directory: Option<&str>| -> Result<String, String> {
                if let Some(directory) = directory {
                    return Ok(directory.to_owned());
                }
                if home.is_none() {
                    home = Some(remote_home(theater)?);
                }
                Ok(format!(
                    "{}/{}",
                    home.as_deref().unwrap_or_default(),
                    default_name(harness)
                ))
            };
            let (from, to) = (resolved(from)?, resolved(to)?);
            if from == to {
                return Ok(());
            }
            carry_there(theater, harness, &from, &to, cwd, id)
        }
    }
}

fn gone() -> String {
    "the session's record is not where the harness kept it".to_owned()
}

fn carry_here(harness: Harness, from: &Path, to: &Path, cwd: &str, id: &str) -> Result<(), String> {
    if same_directory(from, to) {
        return Ok(());
    }
    let mut files = Vec::new();
    match harness {
        Harness::Claude => {
            // Claude Code names the project by the directory's real path.
            let real = fs::canonicalize(cwd).ok();
            let transcript = coqui_acp_claude::transcript(from, Path::new(cwd), id)
                .or_else(|error| match &real {
                    Some(real) => coqui_acp_claude::transcript(from, real, id),
                    None => Err(error),
                })
                .map_err(|_| gone())?;
            if let Some(project) = transcript.parent() {
                below(&project.join(id), &mut files).map_err(|_| gone())?;
            }
            // Last, so a copy cut short leaves no transcript to resume.
            files.push(transcript);
        }
        Harness::Codex => {
            files.push(coqui_acp_codex::history::rollout(from, id).map_err(|_| gone())?);
        }
    }
    for file in files {
        let relative = file.strip_prefix(from).map_err(|_| gone())?;
        copy_file(&file, &to.join(relative))
            .map_err(|error| format!("the session's record was not copied: {error}"))?;
    }
    Ok(())
}

fn same_directory(one: &Path, other: &Path) -> bool {
    one == other
        || matches!(
            (fs::canonicalize(one), fs::canonicalize(other)),
            (Ok(one), Ok(other)) if one == other
        )
}

/// The regular files under `directory`, which need not be there; a link is not followed.
fn below(directory: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    let entries = match fs::symlink_metadata(directory) {
        Ok(meta) if meta.is_dir() => fs::read_dir(directory)?,
        _ => return Ok(()),
    };
    for entry in entries {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            below(&entry.path(), files)?;
        } else if kind.is_file() {
            if files.len() >= MAX_FILES {
                return Err(io::Error::other("the session has too many files"));
            }
            files.push(entry.path());
        }
    }
    Ok(())
}

/// Writes `source` at `target` for this user alone, replacing what is there (an older copy from
/// an earlier move) rather than writing through a link.
fn copy_file(source: &Path, target: &Path) -> io::Result<()> {
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::other("no directory"))?;
    let mut directories = fs::DirBuilder::new();
    directories.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut directories, 0o700);
    directories.create(parent)?;
    // A link where a record belongs could name a login, which is never copied.
    if !fs::symlink_metadata(source)?.is_file() {
        return Err(io::Error::other("a session file is not a plain file"));
    }
    let mut source = fs::File::open(source)?;
    if source.metadata()?.len() > MAX_FILE_BYTES {
        return Err(io::Error::other("a session file is too large"));
    }
    let part = parent.join(format!(".ai6-{}", uuid::Uuid::new_v4().simple()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options
        .open(&part)
        .and_then(|mut file| {
            io::copy(&mut source, &mut file)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&part, target));
    if written.is_err() {
        let _ = fs::remove_file(&part);
    }
    written
}

/// The home of the user a Theater's commands run as.
fn remote_home(theater: &TransportClient) -> Result<String, String> {
    let ask = |argv: &[&str]| {
        let spec = RunSpec {
            argv: argv.iter().map(|part| (*part).to_owned()).collect(),
            timeout_ms: HOME_TIMEOUT_MS,
            ..RunSpec::default()
        };
        theater
            .run(&spec)
            .ok()
            .filter(|output| output.code == Some(0))
            .map(|output| String::from_utf8_lossy(&output.stdout.0).trim().to_owned())
            .filter(|home| !home.is_empty() && !home.contains('%'))
    };
    ask(&["sh", "-c", "printf %s \"$HOME\""])
        .or_else(|| ask(&["cmd", "/c", "echo %USERPROFILE%"]))
        .ok_or_else(|| "the Theater did not say where its harness keeps sessions".to_owned())
}

/// The names of `directory`'s entries of `kind`; none when it cannot be listed.
fn entries(theater: &TransportClient, directory: &str, kind: &str) -> Vec<String> {
    theater
        .list_dir(directory)
        .map(|listing| {
            listing
                .entries
                .into_iter()
                .filter(|entry| entry.kind == kind)
                .map(|entry| entry.name)
                .filter(|name| !matches!(name.as_str(), "." | "..") && !name.contains(['/', '\\']))
                .collect()
        })
        .unwrap_or_default()
}

fn below_there(
    theater: &TransportClient,
    directory: &str,
    relative: &str,
    files: &mut Vec<String>,
) -> Result<(), String> {
    for name in entries(theater, &format!("{directory}/{relative}"), "file") {
        if files.len() >= MAX_FILES {
            return Err("the session has too many files".to_owned());
        }
        files.push(format!("{relative}/{name}"));
    }
    for name in entries(theater, &format!("{directory}/{relative}"), "dir") {
        below_there(theater, directory, &format!("{relative}/{name}"), files)?;
    }
    Ok(())
}

/// The path of thread `id`'s rollout under `home`, `sessions/Y/M/D/rollout-*-<id>.jsonl`.
fn rollout_there(theater: &TransportClient, home: &str, id: &str) -> Option<String> {
    let suffix = format!("-{id}.jsonl");
    // Newest first: the Run's thread is most likely among the latest days.
    let newest = |directory: &str, kind: &str| {
        let mut names = entries(theater, &format!("{home}/{directory}"), kind);
        names.sort_unstable_by(|one, other| other.cmp(one));
        names
    };
    for year in newest("sessions", "dir") {
        for month in newest(&format!("sessions/{year}"), "dir") {
            for day in newest(&format!("sessions/{year}/{month}"), "dir") {
                let day = format!("sessions/{year}/{month}/{day}");
                if let Some(name) = newest(&day, "file")
                    .into_iter()
                    .find(|name| name.starts_with("rollout-") && name.ends_with(&suffix))
                {
                    return Some(format!("{day}/{name}"));
                }
            }
        }
    }
    None
}

fn carry_there(
    theater: &TransportClient,
    harness: Harness,
    from: &str,
    to: &str,
    cwd: &str,
    id: &str,
) -> Result<(), String> {
    let mut files = Vec::new();
    match harness {
        Harness::Claude => {
            let project = format!(
                "projects/{}",
                coqui_acp_claude::project_directory(Path::new(cwd))
            );
            let transcript = format!("{id}.jsonl");
            if !entries(theater, &format!("{from}/{project}"), "file").contains(&transcript) {
                return Err(gone());
            }
            below_there(theater, from, &format!("{project}/{id}"), &mut files)?;
            files.push(format!("{project}/{transcript}"));
        }
        Harness::Codex => files.push(rollout_there(theater, from, id).ok_or_else(gone)?),
    }
    let failed = |error: guatiao::library::ProviderError| {
        format!(
            "the session's record was not copied: {}",
            transport::describe(&error)
        )
    };
    for file in files {
        let (source, target) = (format!("{from}/{file}"), format!("{to}/{file}"));
        let mut offset = 0;
        loop {
            let read = theater
                .read_file(&ReadSpec {
                    path: source.clone(),
                    offset,
                    limit: CHUNK_BYTES,
                })
                .map_err(failed)?;
            if read.size > MAX_FILE_BYTES {
                return Err("a session file is too large".to_owned());
            }
            let length = read.data.0.len() as u64;
            theater
                .write_file(&WriteSpec {
                    path: target.clone(),
                    data: read.data,
                    append: offset > 0,
                    create_dirs: true,
                })
                .map_err(failed)?;
            offset += length;
            if length == 0 || offset >= read.size {
                break;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use guatiao::Bytes;
    use guatiao::library::ProviderError;

    use super::*;
    use crate::directorates::q::transport::{
        Capabilities, DirEntry, DirListing, FileData, Output, Transport,
    };

    const ID: &str = "0199c0de-0000-7000-8000-00000000000a";
    const OTHER: &str = "0199c0de-0000-7000-8000-00000000000b";

    fn put(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn carry_between(harness: Harness, from: &Path, to: &Path, cwd: &str) -> Result<(), String> {
        let (from, to) = (from.display().to_string(), to.display().to_string());
        carry(Host::Station, harness, (Some(&from), Some(&to)), cwd, ID)
    }

    #[test]
    fn only_the_sessions_own_files_are_copied() {
        let root = tempfile::tempdir().unwrap();
        let (from, to) = (root.path().join("a"), root.path().join("b"));
        let cwd = "/work/here";
        let project =
            Path::new("projects").join(coqui_acp_claude::project_directory(Path::new(cwd)));
        put(&from.join(&project).join(format!("{ID}.jsonl")), "mine\n");
        put(
            &from.join(&project).join(ID).join("subagents/one.jsonl"),
            "part\n",
        );
        put(
            &from.join(&project).join(format!("{OTHER}.jsonl")),
            "theirs\n",
        );
        put(&from.join(".credentials.json"), "a login");
        // An older copy from an earlier move is replaced.
        put(&to.join(&project).join(format!("{ID}.jsonl")), "old\n");

        carry_between(Harness::Claude, &from, &to, cwd).unwrap();
        let read = |path: PathBuf| fs::read_to_string(path).ok();
        let there = to.join(&project);
        assert_eq!(
            read(there.join(format!("{ID}.jsonl"))).as_deref(),
            Some("mine\n")
        );
        assert_eq!(
            read(there.join(ID).join("subagents/one.jsonl")).as_deref(),
            Some("part\n")
        );
        assert_eq!(read(there.join(format!("{OTHER}.jsonl"))), None);
        assert_eq!(read(to.join(".credentials.json")), None);
        assert_eq!(
            fs::read_dir(&there).unwrap().count(),
            2,
            "no part file is left"
        );
    }

    #[test]
    fn a_codex_rollout_is_found_by_its_thread() {
        let root = tempfile::tempdir().unwrap();
        let (from, to) = (root.path().join("a"), root.path().join("b"));
        let day = Path::new("sessions/2026/12/31");
        let mine = day.join(format!("rollout-2026-12-31T10-00-00-{ID}.jsonl"));
        put(&from.join(&mine), "mine\n");
        put(
            &from
                .join(day)
                .join(format!("rollout-2026-12-31T09-00-00-{OTHER}.jsonl")),
            "x\n",
        );
        put(&from.join("auth.json"), "a login");

        carry_between(Harness::Codex, &from, &to, "/work").unwrap();
        assert_eq!(fs::read_to_string(to.join(&mine)).unwrap(), "mine\n");
        assert_eq!(fs::read_dir(to.join(day)).unwrap().count(), 1);
        assert!(!to.join("auth.json").exists());
    }

    #[test]
    fn a_record_that_is_gone_is_said_to_be_and_an_id_names_no_path() {
        let root = tempfile::tempdir().unwrap();
        let (from, to) = (root.path().join("a"), root.path().join("b"));
        for harness in [Harness::Claude, Harness::Codex] {
            let why = carry_between(harness, &from, &to, "/work").unwrap_err();
            assert!(why.contains("not where the harness kept it"), "{why}");
        }
        let from = from.display().to_string();
        let why = carry(
            Host::Station,
            Harness::Claude,
            (Some(&from), None),
            "/work",
            "../../x",
        )
        .unwrap_err();
        assert!(why.contains("cannot name"), "{why}");
    }

    /// A Theater's files, in memory.
    #[derive(Clone, Default)]
    struct Files(Arc<Mutex<BTreeMap<String, Vec<u8>>>>);

    impl Transport for Files {
        fn capabilities(&self) -> Result<Capabilities, ProviderError> {
            Ok(Capabilities::default())
        }

        fn run(&self, _spec: &RunSpec) -> Result<Output, ProviderError> {
            Ok(Output {
                code: Some(0),
                stdout: Bytes(b"/home/op".to_vec()),
                ..Output::default()
            })
        }

        fn read_file(&self, spec: &ReadSpec) -> Result<FileData, ProviderError> {
            let files = self.0.lock().unwrap();
            let held = files
                .get(&spec.path)
                .ok_or_else(|| transport::unsupported("that"))?;
            let start = held.len().min(spec.offset as usize);
            let end = held.len().min(start + spec.limit as usize);
            Ok(FileData {
                data: Bytes(held[start..end].to_vec()),
                size: held.len() as u64,
            })
        }

        fn write_file(&self, spec: &WriteSpec) -> Result<(), ProviderError> {
            let mut files = self.0.lock().unwrap();
            let held = files.entry(spec.path.clone()).or_default();
            if !spec.append {
                held.clear();
            }
            held.extend_from_slice(&spec.data.0);
            Ok(())
        }

        fn list_dir(&self, path: &str) -> Result<DirListing, ProviderError> {
            let under = format!("{path}/");
            let mut entries = BTreeMap::new();
            for name in self.0.lock().unwrap().keys() {
                if let Some(rest) = name.strip_prefix(&under) {
                    match rest.split_once('/') {
                        Some((directory, _)) => entries.insert(directory.to_owned(), "dir"),
                        None => entries.insert(rest.to_owned(), "file"),
                    };
                }
            }
            Ok(DirListing {
                entries: entries
                    .into_iter()
                    .map(|(name, kind)| DirEntry {
                        name,
                        kind: kind.to_owned(),
                        size: 0,
                    })
                    .collect(),
            })
        }
    }

    #[test]
    fn on_a_theater_the_record_is_copied_through_its_files() {
        let files = Files::default();
        let long = vec![b'x'; CHUNK_BYTES as usize + 7];
        let seed = |path: String, data: &[u8]| {
            files.0.lock().unwrap().insert(path, data.to_vec());
        };
        // The default directory is under the home the Theater names; the other account's is given.
        seed(format!("/home/op/.claude/projects/-w/{ID}.jsonl"), &long);
        seed(
            format!("/home/op/.claude/projects/-w/{ID}/tool/out.txt"),
            b"out",
        );
        seed(
            format!("/home/op/.claude/projects/-w/{OTHER}.jsonl"),
            b"theirs",
        );
        seed("/home/op/.claude/.credentials.json".to_owned(), b"a login");
        let theater = TransportClient::new(Box::new(files.clone()));
        let copy = |harness, cwd| {
            carry(
                Host::Theater(&theater),
                harness,
                (None, Some("/b")),
                cwd,
                ID,
            )
        };

        copy(Harness::Claude, "/w").unwrap();
        let there: Vec<String> = files
            .0
            .lock()
            .unwrap()
            .keys()
            .filter(|path| path.starts_with("/b/"))
            .cloned()
            .collect();
        assert_eq!(
            there,
            [
                format!("/b/projects/-w/{ID}.jsonl"),
                format!("/b/projects/-w/{ID}/tool/out.txt"),
            ]
        );
        assert_eq!(files.0.lock().unwrap()[&there[0]], long);

        let why = copy(Harness::Codex, "/w").unwrap_err();
        assert!(why.contains("not where the harness kept it"), "{why}");
        let rollout = format!("sessions/2026/12/31/rollout-t-{ID}.jsonl");
        seed(format!("/home/op/.codex/{rollout}"), b"thread");
        copy(Harness::Codex, "/w").unwrap();
        assert_eq!(files.0.lock().unwrap()[&format!("/b/{rollout}")], b"thread");
    }
}
