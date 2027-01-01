//! The terminal a harness starts in on this host, for one the `PATH` it runs with does not reach.

use guatiao::library::{Object, ProviderError};
use guatiao::{FromValue as _, ToValue as _, Value};

use crate::directorates::q::terminal::{Spec, Terminal, TerminalRun};
use crate::directorates::section_00::programs::HarnessSearch;

/// A Terminal that starts a program named without a directory from where the Station finds it, when
/// the environment it is given does not reach it. That environment is passed on as it is: what the
/// harness starts itself is found on the `PATH` it has.
pub(crate) struct FoundTerminal {
    inner: Box<dyn Terminal>,
    search: HarnessSearch,
}

impl FoundTerminal {
    pub(crate) fn new(inner: Box<dyn Terminal>) -> Self {
        Self::searching(inner, HarnessSearch::own())
    }

    fn searching(inner: Box<dyn Terminal>, search: HarnessSearch) -> Self {
        Self { inner, search }
    }

    /// `spec` with its program's whole path, or `None` when it starts as it is: by its name, or
    /// with the terminal's own refusal when it is nowhere.
    fn by_path(&self, spec: &Value) -> Option<Value> {
        let mut spec = Spec::from_value(spec).ok()?;
        let program = spec.argv.first_mut()?;
        // With no environment of its own the program has this process's.
        let environment = spec
            .env
            .clone()
            .unwrap_or_else(|| std::env::vars().collect());
        let found = self
            .search
            .find(program, &environment)
            .filter(|found| !found.by_name)?;
        tracing::info!(
            "ai6: the harness {program:?} is not on the PATH it runs with, and is started from {}",
            found.path.display()
        );
        *program = found.path.to_string_lossy().into_owned();
        spec.to_value().ok()
    }
}

impl Terminal for FoundTerminal {
    fn spawn(&self, spec: &Value) -> Result<Object<dyn TerminalRun>, ProviderError> {
        match self.by_path(spec) {
            Some(spec) => self.inner.spawn(&spec),
            None => self.inner.spawn(spec),
        }
    }

    fn tty(&self) -> bool {
        self.inner.tty()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use guatiao::Status;

    use super::*;

    /// Keeps what it was asked to start, and starts nothing.
    #[derive(Clone, Default)]
    struct Asked(Arc<Mutex<Vec<Spec>>>);

    impl Terminal for Asked {
        fn spawn(&self, spec: &Value) -> Result<Object<dyn TerminalRun>, ProviderError> {
            self.0.lock().unwrap().push(Spec::from_value(spec).unwrap());
            Err(ProviderError::new(Status::GUATIAO_ERR_INTERNAL, "not here"))
        }

        fn tty(&self) -> bool {
            false
        }
    }

    fn program_in(dir: &Path) -> String {
        std::fs::create_dir_all(dir).unwrap();
        // `PATHEXT` is in capitals, and a program is named by the ending it was found by.
        let ending = std::env::consts::EXE_SUFFIX.to_uppercase();
        let file = dir.join(format!("ai6-harness{ending}"));
        std::fs::write(&file, "").unwrap();
        file.to_string_lossy().into_owned()
    }

    #[test]
    fn a_harness_off_its_path_is_started_by_its_whole_path_with_its_environment_untouched() {
        let root = tempfile::tempdir().unwrap();
        let (own, station) = (root.path().join("own"), root.path().join("station"));
        let whole = program_in(&station);
        let asked = Asked::default();
        let terminal = FoundTerminal::searching(
            Box::new(asked.clone()),
            HarnessSearch::new(Some(station.to_string_lossy().into_owned()), None),
        );
        assert!(!terminal.tty(), "as the terminal it starts in");
        let environment = BTreeMap::from([
            ("PATH".to_owned(), own.to_string_lossy().into_owned()),
            ("ONLY".to_owned(), "this".to_owned()),
        ]);
        let start = |program: &str| {
            let spec = Spec {
                argv: vec![program.to_owned(), "--stdio".to_owned()],
                cwd: Some("work".to_owned()),
                env: Some(environment.clone()),
                rows: 24,
                cols: 80,
            };
            assert!(terminal.spawn(&spec.to_value().unwrap()).is_err());
            let started = asked.0.lock().unwrap().pop().unwrap();
            let named = started.argv[0].clone();
            let rest = Spec {
                argv: vec![program.to_owned(), started.argv[1].clone()],
                ..started
            };
            assert_eq!(rest, spec, "nothing else changes");
            named
        };
        assert_eq!(start("ai6-harness"), whole);
        // Nowhere: the terminal says so of the name it was given.
        assert_eq!(start("ai6-harness-nowhere"), "ai6-harness-nowhere");
        // On its own PATH it starts by its name.
        program_in(&own);
        assert_eq!(start("ai6-harness"), "ai6-harness");
    }
}
