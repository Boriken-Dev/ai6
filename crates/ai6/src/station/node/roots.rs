//! The directories the node's default grant reaches.
//!
//! The default grant is Headquarters', and Headquarters reaches the host's files. Whoever may read
//! or write the Station's state (the node's key, the Station's identity and the Registry login),
//! its configuration or the installed releases is the Station, so none of them is ever a root, and
//! a `[node] file_roots` entry that is one, holds one or lies in one is left out and named.

use std::path::{Component, Path, PathBuf};

/// Where the host keeps what a default root must never reach.
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct Layout {
    /// The Station's state directory.
    pub state_dir: PathBuf,
    /// The Station's sealing and identity directory, when there is one.
    pub identity_dir: Option<PathBuf>,
    /// The bootstrap file the node runs with, when it has one; its directory is protected.
    pub config_path: Option<PathBuf>,
    /// The directory of the installed releases (`<install_dir>`), when releases are installed.
    pub install_dir: Option<PathBuf>,
}

impl Layout {
    /// A host whose Station keeps its state in `state_dir`.
    #[must_use]
    pub fn new(state_dir: impl Into<PathBuf>) -> Self {
        Self {
            state_dir: state_dir.into(),
            identity_dir: None,
            config_path: None,
            install_dir: None,
        }
    }

    /// The Station's identity directory.
    #[must_use]
    pub fn identity_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.identity_dir = dir;
        self
    }

    /// The bootstrap file the node runs with.
    #[must_use]
    pub fn config_path(mut self, path: Option<PathBuf>) -> Self {
        self.config_path = path;
        self
    }

    /// The directory the releases are installed in.
    #[must_use]
    pub fn install_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.install_dir = dir;
        self
    }

    /// The directories no default root may be, hold or lie in.
    fn protected(&self) -> Vec<PathBuf> {
        let mut dirs = vec![self.state_dir.clone()];
        dirs.extend(self.identity_dir.clone());
        if let Some(config) = &self.config_path {
            dirs.extend(config.parent().map(Path::to_path_buf));
            dirs.push(config.clone());
        }
        if let Some(install) = &self.install_dir {
            for name in ["releases", "current", "node"] {
                dirs.push(install.join(name));
            }
        }
        dirs
    }

    /// The directory of the Station's logs, which lies in the state directory and is a root.
    fn logs(&self) -> PathBuf {
        self.state_dir.join("logs")
    }
}

/// The roots of the default grant, and the entries of `[node] file_roots` that were left out.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roots {
    /// The directories the default grant reaches.
    pub roots: Vec<String>,
    /// Each entry left out, with why.
    pub refused: Vec<String>,
}

/// The default roots of the node on `layout`: the Station's log directory, the release staging
/// directory (`<install_dir>/incoming`) and the entries of `file_roots` that reach none of what
/// the layout protects.
#[must_use]
pub fn default_roots(layout: &Layout, file_roots: &[String]) -> Roots {
    let mut roots = vec![layout.logs().display().to_string()];
    if let Some(install) = &layout.install_dir {
        roots.push(install.join("incoming").display().to_string());
    }
    let protected = layout.protected();
    let logs = layout.logs();
    let mut refused = Vec::new();
    for entry in file_roots {
        let path = Path::new(entry);
        if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
            refused.push(format!(
                "{entry}: not an absolute path without `..`, which cannot be told from a protected directory"
            ));
            continue;
        }
        if within(path, &logs) {
            roots.push(entry.clone());
            continue;
        }
        match protected
            .iter()
            .find(|held| within(path, held) || within(held, path))
        {
            Some(held) => refused.push(format!(
                "{entry}: it overlaps {}, which the node's files are in and no default root reaches",
                held.display()
            )),
            None => roots.push(entry.clone()),
        }
    }
    Roots { roots, refused }
}

/// Whether `inner` is `outer` or lies in it, by their components (case apart on Windows).
fn within(inner: &Path, outer: &Path) -> bool {
    let inner = parts(inner);
    let outer = parts(outer);
    inner.len() >= outer.len() && inner[..outer.len()] == outer[..]
}

fn parts(path: &Path) -> Vec<String> {
    path.components()
        .filter(|part| !matches!(part, Component::CurDir))
        .map(|part| {
            let text = part.as_os_str().to_string_lossy().into_owned();
            if cfg!(windows) {
                text.to_lowercase()
            } else {
                text
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
