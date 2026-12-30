//! Documents of the sign-in factors: pending sign-ins and the one-time code accounts and
//! enrolments, shared by every gateway on one Registry.
//!
//! A document is text a family's owner writes and reads back; the Registry keeps it under a
//! family and a key and runs each change under the same lock (file Registry) or transaction (SQL
//! Registry) that serializes every other write, so a change made from what was read is never
//! made from something already replaced, whichever gateway made it.

use std::fs;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::newer::{self, Kind};
use super::store::{FileRegistry, hex_digest, invalid_data, unix_time, validate_registry_key};

/// What a change made to a document comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FactorChange {
    /// Leave the document as it is.
    Keep,
    /// Write this text under the key.
    Put(String),
    /// Remove the document.
    Remove,
}

/// A change to one document: sees the text held under the key, if any, and says what to do.
pub type FactorEdit<'a> = dyn FnMut(Option<&str>) -> io::Result<FactorChange> + 'a;

/// [`FactorEdit`] that also sees the Registry's own clock, in Unix seconds, read in the same
/// step: the SQL database's clock for a SQL Registry, so gateways whose own clocks differ
/// agree on it.
pub type FactorTimedEdit<'a> = dyn FnMut(Option<&str>, f64) -> io::Result<FactorChange> + 'a;

/// Whether to keep a document: sees its key and text.
pub type FactorKeep<'a> = dyn FnMut(&str, &str) -> bool + 'a;

/// A change of several documents of one family: sees every document (key and text) and answers
/// what to do with the keys it names; a key it leaves out stays as it is.
pub type FactorMutate<'a> =
    dyn FnMut(&[(String, String)]) -> io::Result<Vec<(String, FactorChange)>> + 'a;

/// Documents the sign-in factors keep in the Registry.
pub trait FactorStore {
    /// Every document of `family` as its key and text.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a family that is not letters, digits, `.`, `_` or `-`; the store's
    /// own errors.
    fn factor_documents(&self, family: &str) -> io::Result<Vec<(String, String)>>;

    /// The documents of each of `families`, as [`factor_documents`](Self::factor_documents) reads
    /// them, in the order the families are named. A Registry in a database reads them all in one
    /// statement, one snapshot and one round trip; the default asks one family at a time.
    ///
    /// # Errors
    ///
    /// As [`factor_documents`](Self::factor_documents).
    fn factor_documents_of(&self, families: &[&str]) -> io::Result<Vec<Vec<(String, String)>>> {
        families
            .iter()
            .map(|family| self.factor_documents(family))
            .collect()
    }

    /// The document under `key` in `family`, read without a write: no lock is taken for a
    /// writer's turn and the Registry's revision does not move, so a request that only looks
    /// costs the shared store nothing.
    ///
    /// # Errors
    ///
    /// As [`factor_documents`](Self::factor_documents).
    fn factor_get(&self, family: &str, key: &str) -> io::Result<Option<String>>;

    /// The documents of `family` written after the revision `since` (0 for every one), as key,
    /// text and the revision of the write that made it, oldest write first, at most `limit` of
    /// them. A reader that keeps a copy asks again with the greatest revision it was given. Reads
    /// without a write; a document that was removed is not told of.
    ///
    /// # Errors
    ///
    /// As [`factor_documents`](Self::factor_documents).
    fn factor_since(
        &self,
        family: &str,
        since: u64,
        limit: usize,
    ) -> io::Result<Vec<(String, String, u64)>>;

    /// Changes the document under `key` in `family`, from what is held there now, as one step.
    /// `edit` may run more than once where the store retries; it must not keep state between
    /// runs.
    ///
    /// # Errors
    ///
    /// What `edit` returns, `InvalidData` for a document past the size limit, and the
    /// store's own errors.
    fn factor_update(&self, family: &str, key: &str, edit: &mut FactorEdit<'_>) -> io::Result<()>;

    /// [`factor_update`](Self::factor_update) with the Registry's clock: `edit` is given the time
    /// the Registry reads when the step starts, so a window kept in a document is the Registry's
    /// and not each gateway's.
    ///
    /// # Errors
    ///
    /// As [`factor_update`](Self::factor_update).
    fn factor_update_timed(
        &self,
        family: &str,
        key: &str,
        edit: &mut FactorTimedEdit<'_>,
    ) -> io::Result<()>;

    /// Removes every document of `family` that `keep` refuses, and answers how many went.
    ///
    /// # Errors
    ///
    /// As [`factor_documents`](Self::factor_documents).
    fn factor_retain(&self, family: &str, keep: &mut FactorKeep<'_>) -> io::Result<usize>;

    /// Changes several documents of `family`, from every document held now, under the lock
    /// (file Registry) or in the transaction (SQL Registry) that serializes every other write: no
    /// other gateway's write comes between the read and the writes, so a change of related
    /// documents is decided from what is there and made whole. `edit` may run more than once
    /// where the store retries; it must not keep state between runs. A SQL Registry writes the
    /// changes in one transaction; the file Registry writes them one by one under its lock, and a
    /// reader that takes no lock (`factor_get`) may see some of them before the rest.
    ///
    /// # Errors
    ///
    /// What `edit` returns, `InvalidInput` for a family or a key that is not allowed,
    /// `InvalidData` for a document past the size limit, and the store's own errors. Nothing is
    /// written when `edit` or the check of a key or size fails.
    fn factor_mutate(&self, family: &str, edit: &mut FactorMutate<'_>) -> io::Result<()>;
}

/// The most bytes in a document's key.
pub(super) const KEY_BYTES: usize = 512;

/// Whether `key` may name a document: not empty, no control characters, within [`KEY_BYTES`].
pub(super) fn validate_factor_key(key: &str) -> io::Result<()> {
    if key.is_empty() || key.len() > KEY_BYTES || key.chars().any(char::is_control) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a factor document key must be 1 to 512 bytes with no control characters",
        ));
    }
    Ok(())
}

/// A document as the file Registry writes it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Stored {
    key: String,
    text: String,
    /// The revision of the write that made it; 0 for a document from before there were any.
    #[serde(default)]
    revision: u64,
}

impl FileRegistry {
    fn factors_root(&self, family: &str) -> PathBuf {
        self.root().join("factors").join(family)
    }

    fn factor_path(&self, family: &str, key: &str) -> PathBuf {
        let digest = hex_digest(&Sha256::digest(key.as_bytes()));
        self.factors_root(family).join(format!("{digest}.json"))
    }

    fn read_factor(&self, path: &std::path::Path) -> io::Result<Option<Stored>> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        // Not the same as none: a person whose second factor cannot be read still has one.
        serde_json::from_slice::<Stored>(&bytes)
            .map(Some)
            .map_err(|_| {
                let key = newer::key_of(path);
                invalid_data(format!("the second factor document {key} cannot be read"))
            })
    }

    /// As [`read_factor`](Self::read_factor), for a list of a family.
    fn listed_factor(&self, path: &std::path::Path) -> Option<Stored> {
        newer::listed_as(Kind::Factor, &newer::key_of(path), self.read_factor(path))?
    }

    /// The keys of `family`'s documents, read with no lock (a document is replaced whole): the
    /// caller may hold the lock already.
    pub(super) fn factor_keys(&self, family: &str) -> io::Result<Vec<String>> {
        validate_registry_key(family)?;
        let entries = match fs::read_dir(self.factors_root(family)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut keys = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if let Some(stored) = self.listed_factor(&path)
                && self.factor_path(family, &stored.key) == path
            {
                keys.push(stored.key);
            }
        }
        Ok(keys)
    }
}

impl FactorStore for FileRegistry {
    fn factor_update_timed(
        &self,
        family: &str,
        key: &str,
        edit: &mut FactorTimedEdit<'_>,
    ) -> io::Result<()> {
        self.factor_update(family, key, &mut |held| edit(held, unix_time()?))
    }

    fn factor_get(&self, family: &str, key: &str) -> io::Result<Option<String>> {
        validate_registry_key(family)?;
        validate_factor_key(key)?;
        // A document is replaced whole, so a read needs no lock.
        Ok(self
            .read_factor(&self.factor_path(family, key))?
            .filter(|stored| stored.key == key)
            .map(|stored| stored.text))
    }

    fn factor_documents(&self, family: &str) -> io::Result<Vec<(String, String)>> {
        validate_registry_key(family)?;
        let _lock = self.lock()?;
        let entries = match fs::read_dir(self.factors_root(family)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut found = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if let Some(stored) = self.listed_factor(&path)
                && self.factor_path(family, &stored.key) == path
            {
                found.push((stored.key, stored.text));
            }
        }
        found.sort();
        Ok(found)
    }

    fn factor_since(
        &self,
        family: &str,
        since: u64,
        limit: usize,
    ) -> io::Result<Vec<(String, String, u64)>> {
        validate_registry_key(family)?;
        // Documents are replaced whole, so the scan needs no lock; it reads the directory, which
        // serves gateways on one host.
        let entries = match fs::read_dir(self.factors_root(family)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut moved = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if let Some(stored) = self.listed_factor(&path)
                && (stored.revision > since || since == 0)
                && self.factor_path(family, &stored.key) == path
            {
                moved.push((stored.key, stored.text, stored.revision));
            }
        }
        moved.sort_by_key(|(_, _, revision)| *revision);
        moved.truncate(limit);
        Ok(moved)
    }

    fn factor_update(&self, family: &str, key: &str, edit: &mut FactorEdit<'_>) -> io::Result<()> {
        validate_registry_key(family)?;
        validate_factor_key(key)?;
        let _lock = self.lock()?;
        let path = self.factor_path(family, key);
        let held = self.read_factor(&path)?.filter(|stored| stored.key == key);
        match edit(held.as_ref().map(|stored| stored.text.as_str()))? {
            FactorChange::Keep => Ok(()),
            FactorChange::Put(text) => {
                let bytes = serde_json::to_vec(&Stored {
                    key: key.to_owned(),
                    text,
                    revision: self.next_revision()?,
                })
                .map_err(io::Error::other)?;
                if !self
                    .current_limits()
                    .tokens
                    .record_bytes
                    .allows(bytes.len())
                {
                    return Err(invalid_data("a factor document exceeds the size limit"));
                }
                self.write_atomic(&path, &bytes)
            }
            FactorChange::Remove => match fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
            },
        }
    }

    fn factor_mutate(&self, family: &str, edit: &mut FactorMutate<'_>) -> io::Result<()> {
        validate_registry_key(family)?;
        let _lock = self.lock()?;
        let mut held = Vec::new();
        for key in self.factor_keys(family)? {
            if let Some(stored) = self.read_factor(&self.factor_path(family, &key))?
                && stored.key == key
            {
                held.push((stored.key, stored.text));
            }
        }
        held.sort();
        let changes = edit(&held)?;
        // Every key and size is checked before the first write, so a refusal changes nothing.
        let mut writes = Vec::new();
        for (key, change) in changes {
            validate_factor_key(&key)?;
            let path = self.factor_path(family, &key);
            match change {
                FactorChange::Keep => {}
                FactorChange::Put(text) => {
                    let bytes = serde_json::to_vec(&Stored {
                        key,
                        text,
                        revision: self.next_revision()?,
                    })
                    .map_err(io::Error::other)?;
                    if !self
                        .current_limits()
                        .tokens
                        .record_bytes
                        .allows(bytes.len())
                    {
                        return Err(invalid_data("a factor document exceeds the size limit"));
                    }
                    writes.push((path, Some(bytes)));
                }
                FactorChange::Remove => writes.push((path, None)),
            }
        }
        for (path, bytes) in writes {
            match bytes {
                Some(bytes) => self.write_atomic(&path, &bytes)?,
                None => match fs::remove_file(&path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                },
            }
        }
        Ok(())
    }

    fn factor_retain(&self, family: &str, keep: &mut FactorKeep<'_>) -> io::Result<usize> {
        validate_registry_key(family)?;
        let _lock = self.lock()?;
        let entries = match fs::read_dir(self.factors_root(family)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error),
        };
        let mut removed = 0;
        for entry in entries {
            let path = entry?.path();
            let Some(stored) = self.listed_factor(&path) else {
                continue;
            };
            if self.factor_path(family, &stored.key) == path && !keep(&stored.key, &stored.text) {
                match fs::remove_file(&path) {
                    Ok(()) => removed += 1,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::registry::suite::{Store, backend_tests};

    backend_tests!(
        a_document_is_changed_from_what_is_held_and_removed,
        documents_are_kept_per_family_and_swept_by_what_they_say,
        a_persons_other_logins_end_and_the_one_kept_goes_on,
        a_removed_passkey_ends_the_sign_ins_it_opened_and_those_nothing_names_and_no_others,
        several_documents_change_in_one_step_from_what_is_held,
        a_change_of_several_documents_that_is_refused_changes_none
    );

    fn a_persons_other_logins_end_and_the_one_kept_goes_on(store: &dyn Store) {
        let registry = store.handle();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        let id = |number: u8| format!("00000000-0000-4000-8000-0000000000{number:02}");
        let digest = |character: char| character.to_string().repeat(64);
        let record = |number: u8, person: &str| {
            crate::AccessTokenRecord::try_new(
                id(number),
                digest((b'a' + number) as char),
                person,
                now,
                now + 3600.0,
                None,
            )
            .unwrap()
        };
        let cookie = record(0, "person-1").into_session_cookie();
        let token = record(1, "person-1").in_sign_in(id(0)).unwrap();
        let other = record(2, "person-1");
        let someone = record(3, "person-2");
        for kept in [&cookie, &token, &other, &someone] {
            registry.store_access_token(kept).unwrap();
        }
        let ended = registry.revoke_person_logins("person-1", &[id(0)]).unwrap();
        assert_eq!(ended, 1, "only the other sign-in");
        assert!(registry.find_access_token(&digest('b')).unwrap().is_some());
        assert!(registry.find_access_token(&digest('c')).unwrap().is_none());
        assert!(registry.find_access_token(&digest('d')).unwrap().is_some());
        let ended = registry.revoke_person_logins("person-1", &[]).unwrap();
        assert_eq!(ended, 2, "the cookie and its token");
        assert!(registry.find_access_token(&digest('b')).unwrap().is_none());
        assert!(registry.find_access_token(&digest('d')).unwrap().is_some());
    }

    fn a_removed_passkey_ends_the_sign_ins_it_opened_and_those_nothing_names_and_no_others(
        store: &dyn Store,
    ) {
        use crate::SignInFactor;
        let registry = store.handle();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        let id = |number: u8| format!("00000000-0000-4000-8000-0000000000{number:02}");
        let digest = |number: u8| format!("{number:x}").repeat(64);
        let passkey = |credential: Option<&str>| {
            let step = SignInFactor::try_new("passkey", Some("p".into()), Some("person-1".into()))
                .unwrap();
            match credential {
                Some(credential) => step.with_credential(credential).unwrap(),
                None => step,
            }
        };
        let password = SignInFactor::try_new("password", None, Some("person-1".into())).unwrap();
        let record = |number: u8, person: &str, steps: Vec<SignInFactor>| {
            crate::AccessTokenRecord::try_builder(
                id(number),
                digest(number),
                person,
                now,
                now + 3600.0,
                None,
            )
            .unwrap()
            .factors(steps)
            .build()
        };
        // 0 and 1: a sign-in that the removed passkey opened, its cookie and its token.
        let opened = record(0, "person-1", vec![passkey(Some("gone"))]).into_session_cookie();
        let opened_token = record(1, "person-1", vec![passkey(Some("gone"))])
            .in_sign_in(id(0))
            .unwrap();
        // 2: opened by another passkey. 3: a passkey nothing names. 4: a password.
        // 5: a token of no sign-in, as an API key is. 6: password then the removed passkey.
        // 7: the removed passkey's ID on another person's sign-in.
        let others = [
            record(2, "person-1", vec![passkey(Some("kept"))]),
            record(3, "person-1", vec![passkey(None)]),
            record(4, "person-1", vec![password.clone()]),
            record(5, "person-1", Vec::new()),
            record(6, "person-1", vec![password, passkey(Some("gone"))]),
            record(7, "person-2", vec![passkey(Some("gone"))]),
        ];
        registry.store_access_token(&opened).unwrap();
        registry.store_access_token(&opened_token).unwrap();
        for other in &others {
            registry.store_access_token(other).unwrap();
        }
        let ended = registry.revoke_passkey_logins("person-1", "gone").unwrap();
        assert_eq!((ended.opened, ended.unknown), (2, 1), "{ended:?}");
        let stands = |number: u8| {
            registry
                .find_access_token(&digest(number))
                .unwrap()
                .is_some()
        };
        assert!(!stands(1), "the token of the sign-in the passkey opened");
        assert!(
            !stands(6),
            "a passkey step after another step still opened it"
        );
        assert!(!stands(3), "nothing says which passkey: it may be this one");
        assert!(stands(2), "another passkey's sign-in");
        assert!(stands(4), "a password sign-in");
        assert!(stands(5), "a token of no sign-in");
        assert!(stands(7), "another person's");
        let again = registry.revoke_passkey_logins("person-1", "gone").unwrap();
        assert_eq!((again.opened, again.unknown), (0, 0));
    }

    fn put(registry: &dyn FactorStore, family: &str, key: &str, text: &str) {
        registry
            .factor_update(family, key, &mut |_| Ok(FactorChange::Put(text.to_owned())))
            .unwrap();
    }

    fn a_document_is_changed_from_what_is_held_and_removed(store: &dyn Store) {
        let registry = store.handle();
        let mut seen = Vec::new();
        registry
            .factor_update("totp", "id-alice", &mut |held| {
                seen.push(held.map(str::to_owned));
                Ok(FactorChange::Put("one".to_owned()))
            })
            .unwrap();
        // A second handle, as another gateway's, changes it from what the first wrote.
        store
            .handle()
            .factor_update("totp", "id-alice", &mut |held| {
                seen.push(held.map(str::to_owned));
                Ok(FactorChange::Put(format!("{}-two", held.unwrap())))
            })
            .unwrap();
        assert_eq!(seen, [None, Some("one".to_owned())]);
        let held = registry.factor_documents("totp").unwrap();
        assert_eq!(held, [("id-alice".to_owned(), "one-two".to_owned())]);
        // Keep changes nothing and an error from the edit changes nothing.
        registry
            .factor_update("totp", "id-alice", &mut |_| Ok(FactorChange::Keep))
            .unwrap();
        assert!(
            registry
                .factor_update("totp", "id-alice", &mut |_| Err(io::Error::other("no")))
                .is_err()
        );
        assert_eq!(registry.factor_documents("totp").unwrap(), held);
        registry
            .factor_update("totp", "id-alice", &mut |_| Ok(FactorChange::Remove))
            .unwrap();
        registry
            .factor_update("totp", "id-alice", &mut |_| Ok(FactorChange::Remove))
            .unwrap();
        assert!(registry.factor_documents("totp").unwrap().is_empty());
        for bad in ["", "a\nb"] {
            assert!(
                registry
                    .factor_update("totp", bad, &mut |_| Ok(FactorChange::Keep))
                    .is_err(),
                "{bad:?}"
            );
        }
        assert!(registry.factor_documents("../x").is_err());
        put(registry.as_ref(), "totp", "id-bob", "kept");
        assert_eq!(
            registry.factor_get("totp", "id-bob").unwrap().as_deref(),
            Some("kept")
        );
        assert_eq!(registry.factor_get("totp", "id-nobody").unwrap(), None);
        assert!(registry.factor_get("../x", "k").is_err());
    }

    fn several_documents_change_in_one_step_from_what_is_held(store: &dyn Store) {
        let registry = store.handle();
        put(registry.as_ref(), "session", "a", "1");
        put(registry.as_ref(), "session", "b", "2");
        put(registry.as_ref(), "other", "a", "kept");
        let mut seen = Vec::new();
        registry
            .factor_mutate("session", &mut |held| {
                seen = held.to_vec();
                Ok(vec![
                    ("a".to_owned(), FactorChange::Remove),
                    ("b".to_owned(), FactorChange::Put("22".to_owned())),
                    ("c".to_owned(), FactorChange::Put("3".to_owned())),
                    ("d".to_owned(), FactorChange::Keep),
                ])
            })
            .unwrap();
        assert_eq!(
            seen,
            [
                ("a".to_owned(), "1".to_owned()),
                ("b".to_owned(), "2".to_owned())
            ]
        );
        // A second handle, as another gateway's, decides from what the first left.
        let mut seen = Vec::new();
        store
            .handle()
            .factor_mutate("session", &mut |held| {
                seen = held.to_vec();
                Ok(Vec::new())
            })
            .unwrap();
        assert_eq!(
            seen,
            [
                ("b".to_owned(), "22".to_owned()),
                ("c".to_owned(), "3".to_owned())
            ]
        );
        assert_eq!(registry.factor_documents("other").unwrap().len(), 1);
    }

    fn a_change_of_several_documents_that_is_refused_changes_none(store: &dyn Store) {
        let registry = store.handle();
        put(registry.as_ref(), "session", "a", "1");
        let refused = registry.factor_mutate("session", &mut |_| Err(io::Error::other("no")));
        assert!(refused.is_err());
        let bad_key = registry.factor_mutate("session", &mut |_| {
            Ok(vec![
                ("a".to_owned(), FactorChange::Remove),
                ("b\nc".to_owned(), FactorChange::Put("x".to_owned())),
            ])
        });
        assert!(bad_key.is_err(), "a key with a control character");
        assert_eq!(
            registry.factor_documents("session").unwrap(),
            [("a".to_owned(), "1".to_owned())],
            "nothing was written"
        );
    }

    fn documents_are_kept_per_family_and_swept_by_what_they_say(store: &dyn Store) {
        let registry = store.handle();
        put(registry.as_ref(), "pending", "a", "old");
        put(registry.as_ref(), "pending", "b/\u{e9}", "new");
        put(registry.as_ref(), "totp", "a", "old");
        assert_eq!(
            registry.factor_documents("pending").unwrap(),
            [
                ("a".to_owned(), "old".to_owned()),
                ("b/\u{e9}".to_owned(), "new".to_owned())
            ]
        );
        let removed = registry
            .factor_retain("pending", &mut |_, text| text != "old")
            .unwrap();
        assert_eq!(removed, 1);
        assert_eq!(registry.factor_documents("pending").unwrap().len(), 1);
        assert_eq!(
            registry.factor_documents("totp").unwrap().len(),
            1,
            "its own family"
        );
        assert_eq!(
            registry.factor_retain("none", &mut |_, _| false).unwrap(),
            0
        );
    }
}
