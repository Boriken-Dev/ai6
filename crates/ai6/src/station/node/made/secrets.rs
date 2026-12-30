// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The secrets of a made node's sources: what its Bohío resolver answers with.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::Duration;

use bohio::secret::{Secret, SecretError, SecretResolver};
use zeroize::Zeroizing;

use crate::bootstrap::SecretRef;
use crate::directorates::m::config::ConfigRecord;
use crate::directorates::q::outbound::SecretSet;
use crate::station::plugins::RecordSecrets;

/// Who reads the secrets the configuration names; none until a Station serves, another after its configuration changed.
pub(crate) type SecretReader = Arc<RwLock<Option<Arc<dyn RecordSecrets>>>>;

/// What stands in a source's settings for a secret: the node asks for it by this text at every opening.
const ASKED: &str = "secret:";

/// The secrets one Theater's sources name.
pub(crate) struct SourceSecrets {
    theater: String,
    reader: SecretReader,
    wait: Duration,
    asked: BTreeMap<String, SecretRef>,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    /// The references whose reading has not ended in time and still goes on.
    overdue: BTreeSet<String>,
    /// What each reference read last, to take it out of what a source says went wrong.
    last: BTreeMap<String, Zeroizing<String>>,
    /// The last refusal, whose words are this program's own.
    refused: Option<String>,
    /// Why the setting `source.<name>.<key>` was not read when it was last asked for.
    unread: BTreeMap<String, String>,
}

/// The setting that `text` of [`SourceSecrets::stand_for`] stands in, as Bohío names it.
fn setting_of(text: &str) -> String {
    let place = text.strip_prefix(ASKED).unwrap_or(text);
    format!("source.{}", place.replacen('/', ".", 1))
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SourceSecrets {
    /// None yet, for the sources of `theater`; a reading that takes more than `wait` is refused.
    pub(crate) fn new(theater: &str, reader: SecretReader, wait: Duration) -> Self {
        Self {
            theater: theater.to_owned(),
            reader,
            wait,
            asked: BTreeMap::new(),
            state: Arc::default(),
        }
    }

    /// The text that stands for `reference` in the setting `key` of `source`.
    pub(crate) fn stand_for(&mut self, source: &str, key: &str, reference: SecretRef) -> String {
        let text = format!("{ASKED}{source}/{key}");
        self.asked.insert(text.clone(), reference);
        text
    }

    /// Whether a source is given a secret.
    pub(crate) fn any(&self) -> bool {
        !self.asked.is_empty() || !lock(&self.state).last.is_empty()
    }

    /// Whether `words` are this program's refusal of a secret, which quote nothing.
    pub(crate) fn said(&self, words: &str) -> bool {
        lock(&self.state)
            .refused
            .as_ref()
            .is_some_and(|refused| words.contains(refused.as_str()))
    }

    /// Why a setting that `words` name was not read, when its last reading was refused.
    pub(crate) fn why_unread(&self, words: &str) -> Option<String> {
        let state = lock(&self.state);
        let mut named = state.unread.iter();
        named
            .find(|(setting, _)| words.contains(setting.as_str()))
            .map(|(_, why)| why.clone())
    }

    /// `words` without the secrets that were read.
    pub(crate) fn redact(&self, words: &str) -> String {
        let read: Vec<String> = lock(&self.state)
            .last
            .values()
            .map(|value| value.as_str().to_owned())
            .collect();
        SecretSet::new(read, 1).redact(words)
    }

    fn reader(&self) -> Result<Arc<dyn RecordSecrets>, String> {
        self.reader
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| "names a secret, which only a running Station reads".to_owned())
    }

    /// Whether the secret `name` was typed into the Theater's record and moved out of it.
    pub(crate) fn moved_out(&self, name: &str) -> bool {
        self.reader()
            .is_ok_and(|reader| reader.moved_out_of(name, (ConfigRecord::Theater, &self.theater)))
    }

    /// What `reference` reads now. It is read on a thread of its own, so a provider that does not answer holds an
    /// opening no longer than the limit, and is not asked again while it still has not.
    pub(crate) fn read(&self, reference: &SecretRef) -> Result<Zeroizing<String>, String> {
        let name = format!("{reference:?}");
        let late = || "its secret provider has not answered in time".to_owned();
        let read = || {
            if lock(&self.state).overdue.contains(&name) {
                return Err(late());
            }
            let reader = self.reader()?;
            let (answer, answered) = sync_channel(1);
            let (state, theater) = (Arc::clone(&self.state), self.theater.clone());
            let (asked, key) = (reference.clone(), name.clone());
            std::thread::Builder::new()
                .name("ai6-source-secret".to_owned())
                .spawn(move || {
                    let read = reader.read(&asked, (ConfigRecord::Theater, &theater));
                    let mut state = lock(&state);
                    if let Ok(value) = &read {
                        state.last.insert(key.clone(), value.clone());
                    }
                    let _ = answer.send(read);
                    state.overdue.remove(&key);
                })
                .map_err(|_| "the thread that reads its secret did not start".to_owned())?;
            match answered.recv_timeout(self.wait) {
                Ok(read) => read,
                Err(RecvTimeoutError::Disconnected) => {
                    Err("the reading of its secret failed".to_owned())
                }
                Err(RecvTimeoutError::Timeout) => {
                    // The answer is sent and the mark taken off under one lock: one that came just now is used.
                    let mut state = lock(&self.state);
                    match answered.try_recv() {
                        Ok(read) => read,
                        Err(_) => {
                            state.overdue.insert(name.clone());
                            Err(late())
                        }
                    }
                }
            }
        };
        read().inspect_err(|why| lock(&self.state).refused = Some(why.clone()))
    }
}

impl SecretResolver for SourceSecrets {
    fn resolve(&self, reference: &str, max_bytes: usize) -> Result<Secret, SecretError> {
        let named = self
            .asked
            .get(reference)
            .ok_or_else(|| SecretError::new("is no secret of this Theater"))?;
        let read = self.read(named).and_then(|read| {
            if read.len() <= max_bytes {
                return Ok(read);
            }
            let why = format!("its secret is longer than {max_bytes} bytes");
            lock(&self.state).refused = Some(why.clone());
            Err(why)
        });
        let setting = setting_of(reference);
        let mut state = lock(&self.state);
        match read {
            Ok(read) => {
                state.unread.remove(&setting);
                Ok(Secret::new(read.as_str()))
            }
            Err(why) => {
                state.unread.insert(setting, why.clone());
                Err(SecretError::new(why))
            }
        }
    }
}
