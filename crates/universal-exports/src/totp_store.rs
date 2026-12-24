//! The one-time code provider's tables, kept in the Registry so every gateway sharing it sees
//! the same accounts, enrolments, spent steps and recovery codes.
//!
//! The secret of a record is sealed ([`FactorSealer`]) before it is written and opened when it is
//! read; with no key a record is neither written nor read.
//!
//! A record is one document under its name; a change made from what was read is written only
//! if the document is still what was read, so two gateways never both accept one code.

use std::borrow::Cow;
use std::io;
use std::marker::PhantomData;
use std::sync::Arc;

use ai6::RegistryBackend;
use ai6::directorates::registry::factors::FactorChange;
use coqui_access_kit::{Keyed, Mutate, Revision, Snapshot, SourceError, Table, Update, UpdateOne};
use coqui_access_totp::{PendingTotp, TotpRecord};
use guatiao::{FromWalk, Walk};
use guatiao_serde::{Presentation, Walked, from_deserializer};
use sha2::{Digest, Sha256};

use crate::factor_seal::{FactorSealer, SealError};

/// The family of enrolled accounts.
pub(crate) const ACCOUNTS: &str = "totp";
/// The family of enrolments waiting for a first code.
pub(crate) const ENROLMENTS: &str = "totp_enrolling";

/// A record that keeps secrets under a name.
pub(crate) trait Sealable {
    fn name(&self) -> &str;
    /// What a log says of the record: its name, unless the name is itself something to keep.
    fn described(&self) -> String {
        self.name().to_owned()
    }
    /// Every secret of the record, each with the part of its sealing context that tells it from
    /// the record's others: empty for a record that keeps one.
    fn secrets_mut(&mut self) -> Vec<(String, &mut String)>;
}

impl Sealable for TotpRecord {
    fn name(&self) -> &str {
        &self.name
    }
    fn secrets_mut(&mut self) -> Vec<(String, &mut String)> {
        vec![(String::new(), &mut self.secret)]
    }
}

impl Sealable for PendingTotp {
    fn name(&self) -> &str {
        &self.name
    }
    fn secrets_mut(&mut self) -> Vec<(String, &mut String)> {
        vec![(String::new(), &mut self.secret)]
    }
}

/// The records of one family of the Registry, as a [`Table`].
pub(crate) struct RegistryTable<T> {
    registry: Arc<dyn RegistryBackend>,
    family: &'static str,
    sealer: Arc<FactorSealer>,
    _records: PhantomData<fn() -> T>,
}

impl<T> RegistryTable<T> {
    pub(crate) fn new(
        registry: Arc<dyn RegistryBackend>,
        family: &'static str,
        sealer: Arc<FactorSealer>,
    ) -> Self {
        Self {
            registry,
            family,
            sealer,
            _records: PhantomData,
        }
    }

    /// What a secret is sealed to: the family, the account's name and, for a record that keeps
    /// several secrets, which one.
    fn context(&self, name: &str, part: &str) -> String {
        if part.is_empty() {
            format!("{}\0{name}", self.family)
        } else {
            format!("{}\0{name}\0{part}", self.family)
        }
    }
}

fn sealing(error: SealError) -> SourceError {
    SourceError::invalid(error.to_string())
}

/// What a Registry failure says to a provider: never the document.
fn unavailable(_: io::Error) -> SourceError {
    SourceError::unavailable("the Registry could not be read or written")
}

/// Why a stored record gave nothing.
enum Unread {
    /// This one record cannot be read or opened; the others may be fine.
    Record(SourceError),
    /// Nothing can be opened: the whole table is refused.
    Table(SourceError),
}

impl Unread {
    fn into_error(self) -> SourceError {
        match self {
            Self::Record(error) | Self::Table(error) => error,
        }
    }
}

impl<T: Walk + FromWalk + Sealable + Clone> RegistryTable<T> {
    /// The record `text` holds, with its secret opened. A record that cannot be is logged by
    /// name; the error it returns does not carry the name.
    fn decode(&self, text: &str) -> Result<T, Unread> {
        let mut record = from_deserializer::<T, _>(
            &mut serde_json::Deserializer::from_str(text),
            Presentation::new(),
        )
        .map_err(|_| Unread::Record(SourceError::invalid("a stored record cannot be read")))?;
        let name = record.name().to_owned();
        let described = record.described();
        for (part, secret) in record.secrets_mut() {
            let context = self.context(&name, &part);
            match self.sealer.open(&context, secret) {
                Ok(opened) => *secret = opened,
                Err(SealError::NoKey) => return Err(Unread::Table(sealing(SealError::NoKey))),
                Err(error) => {
                    tracing::warn!("the sealed record of {described} cannot be opened: {error}");
                    return Err(Unread::Record(sealing(error)));
                }
            }
        }
        Ok(record)
    }

    fn encode(&self, record: &T) -> Result<String, SourceError> {
        let mut sealed = record.clone();
        let name = sealed.name().to_owned();
        for (part, secret) in sealed.secrets_mut() {
            let context = self.context(&name, &part);
            *secret = self.sealer.seal(&context, secret).map_err(sealing)?;
        }
        serde_json::to_string(&Walked::new(&sealed, Presentation::new()))
            .map_err(|_| SourceError::invalid("a record cannot be encoded"))
    }

    /// Every record that can be read, and the keys of those that cannot: a whole-table read
    /// leaves a bad record out so only its own person is affected.
    fn read_all(
        &self,
        documents: &[(String, String)],
    ) -> Result<(Vec<T>, Vec<String>), SourceError> {
        let mut records = Vec::with_capacity(documents.len());
        let mut unreadable = Vec::new();
        for (key, text) in documents {
            match self.decode(text) {
                Ok(record) => records.push(record),
                Err(Unread::Record(_)) => unreadable.push(key.clone()),
                Err(Unread::Table(error)) => return Err(error),
            }
        }
        Ok((records, unreadable))
    }

    fn documents(&self) -> Result<Vec<(String, String)>, SourceError> {
        self.registry
            .factor_documents(self.family)
            .map_err(unavailable)
    }

    /// Writes `record` in place of `read` (what it was decided from); `false` when the
    /// document changed meanwhile and nothing was written.
    fn replace(&self, record: &T, read: Option<&str>) -> Result<bool, SourceError>
    where
        T: Keyed,
    {
        let text = self.encode(record)?;
        let key: Cow<'_, str> = record.key();
        let mut raced = false;
        self.registry
            .factor_update(self.family, &key, &mut |held| {
                if held == read {
                    raced = false;
                    Ok(FactorChange::Put(text.clone()))
                } else {
                    raced = true;
                    Ok(FactorChange::Keep)
                }
            })
            .map_err(unavailable)?;
        Ok(!raced)
    }
}

impl<T> Table<T> for RegistryTable<T>
where
    T: Keyed + Clone + Send + Walk + FromWalk + Sealable,
{
    fn load(&self) -> Result<Snapshot<T>, SourceError> {
        let documents = self.documents()?;
        let mut digest = Sha256::new();
        for (key, text) in &documents {
            digest.update(key.as_bytes());
            digest.update([0]);
            digest.update(text.as_bytes());
            digest.update([0]);
        }
        let (records, _) = self.read_all(&documents)?;
        let head: [u8; 8] = digest.finalize()[..8]
            .try_into()
            .map_err(|_| SourceError::invalid("a revision cannot be made"))?;
        Ok(Snapshot::new(
            Revision::new(u64::from_be_bytes(head)),
            records,
        ))
    }

    /// Reads the one document under `key`: a record that cannot be read fails this call only.
    fn get(&self, key: &str) -> Result<Option<T>, SourceError> {
        self.registry
            .factor_get(self.family, key)
            .map_err(unavailable)?
            .map(|text| self.decode(&text).map_err(Unread::into_error))
            .transpose()
    }

    fn put(&self, record: T) -> Result<(), SourceError> {
        let text = self.encode(&record)?;
        let key = record.key().into_owned();
        self.registry
            .factor_update(self.family, &key, &mut |_| {
                Ok(FactorChange::Put(text.clone()))
            })
            .map_err(unavailable)
    }

    fn remove(&self, key: &str) -> Result<bool, SourceError> {
        let mut found = false;
        self.registry
            .factor_update(self.family, key, &mut |held| {
                found = held.is_some();
                Ok(FactorChange::Remove)
            })
            .map_err(unavailable)?;
        Ok(found)
    }

    /// Decides from the records read and writes the result only while the document it
    /// replaces is still what was read; otherwise it decides again from what is there now.
    /// A record that cannot be opened is never written over.
    fn update(&self, make: &mut Update<'_, T>) -> Result<(), SourceError> {
        loop {
            let documents = self.documents()?;
            let (records, unreadable) = self.read_all(&documents)?;
            let Some(record) = make(&records)? else {
                return Ok(());
            };
            if unreadable.iter().any(|key| *key == record.key()) {
                return Err(SourceError::invalid(
                    "a record that cannot be opened is not rewritten",
                ));
            }
            let read = documents
                .iter()
                .find(|(held, _)| held.as_str() == record.key().as_ref())
                .map(|(_, text)| text.as_str());
            if self.replace(&record, read)? {
                return Ok(());
            }
        }
    }

    /// Decides from every record and writes the whole change in one step of the Registry (one
    /// transaction in SQL, one hold of the lock on the files), so that gateways changing related
    /// records at the same moment each decide from what the other left. A record that cannot be
    /// opened is never written over; removing one is allowed.
    fn mutate(&self, make: &mut Mutate<'_, T>) -> Result<(), SourceError> {
        let mut failure = None;
        let result = self.registry.factor_mutate(self.family, &mut |documents| {
            failure = None;
            let (records, unreadable) = match self.read_all(documents) {
                Ok(read) => read,
                Err(error) => {
                    failure = Some(error);
                    return Err(io::Error::other("the records cannot be read"));
                }
            };
            let change = match make(&records) {
                Ok(change) => change,
                Err(error) => {
                    failure = Some(error);
                    return Err(io::Error::other("the change was refused"));
                }
            };
            let mut changes = Vec::with_capacity(change.remove.len() + change.put.len());
            for key in change.remove {
                changes.push((key, FactorChange::Remove));
            }
            for record in &change.put {
                let key = record.key().into_owned();
                if unreadable.contains(&key) {
                    failure = Some(SourceError::invalid(
                        "a record that cannot be opened is not rewritten",
                    ));
                    return Err(io::Error::other("a record cannot be rewritten"));
                }
                match self.encode(record) {
                    Ok(text) => changes.push((key, FactorChange::Put(text))),
                    Err(error) => {
                        failure = Some(error);
                        return Err(io::Error::other("a record cannot be encoded"));
                    }
                }
            }
            Ok(changes)
        });
        match (result, failure) {
            (_, Some(error)) => Err(error),
            (result, None) => result.map_err(unavailable),
        }
    }

    /// Reads and writes the one document under `key`, as [`update`](Table::update) does.
    fn update_one(&self, key: &str, make: &mut UpdateOne<'_, T>) -> Result<(), SourceError> {
        loop {
            let text = self
                .registry
                .factor_get(self.family, key)
                .map_err(unavailable)?;
            let current = text
                .as_deref()
                .map(|text| self.decode(text).map_err(Unread::into_error))
                .transpose()?;
            let Some(record) = make(current.as_ref())? else {
                return Ok(());
            };
            if self.replace(&record, text.as_deref())? {
                return Ok(());
            }
        }
    }
}

/// The accounts table over `registry`.
pub(crate) fn accounts(
    registry: &Arc<dyn RegistryBackend>,
    sealer: &Arc<FactorSealer>,
) -> Arc<dyn Table<TotpRecord>> {
    Arc::new(RegistryTable::new(
        registry.clone(),
        ACCOUNTS,
        sealer.clone(),
    ))
}

/// The enrolments table over `registry`.
pub(crate) fn enrolments(
    registry: &Arc<dyn RegistryBackend>,
    sealer: &Arc<FactorSealer>,
) -> Arc<dyn Table<PendingTotp>> {
    Arc::new(RegistryTable::new(
        registry.clone(),
        ENROLMENTS,
        sealer.clone(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ai6::FileRegistry;

    fn record(name: &str) -> TotpRecord {
        let text = format!(
            r#"{{"name":"{name}","secret":"JBSWY3DPEHPK3PXP","algorithm":"sha1","digits":6,"period":30}}"#
        );
        from_deserializer(
            &mut serde_json::Deserializer::from_str(&text),
            Presentation::new(),
        )
        .unwrap()
    }

    fn table(dir: &std::path::Path) -> (Arc<dyn RegistryBackend>, RegistryTable<TotpRecord>) {
        let registry: Arc<dyn RegistryBackend> = Arc::new(FileRegistry::open(dir));
        let sealer =
            Arc::new(FactorSealer::new(Some("a sealing key of enough bytes....."), 8).unwrap());
        let table = RegistryTable::new(registry.clone(), ACCOUNTS, sealer);
        (registry, table)
    }

    /// Puts `stored` (each `<sealed:PART:TEXT>` sealed for its place) where a gateway of an
    /// earlier build left it under `key`, reads it, writes it back and gives the record. What is
    /// written is `stored` again, but for the seals, whose nonces are new.
    fn kept<T: Walk + FromWalk + Keyed + Sealable + Clone + Send>(
        family: &'static str,
        key: &str,
        stored: &str,
    ) -> T {
        let dir = crate::controls::tests::CaseDir::new();
        let registry: Arc<dyn RegistryBackend> = Arc::new(FileRegistry::open(dir.path()));
        let sealer =
            Arc::new(FactorSealer::new(Some("a sealing key of enough bytes....."), 8).unwrap());
        let table = RegistryTable::<T>::new(registry.clone(), family, sealer.clone());
        let mut document = String::new();
        let mut masked = String::new();
        let mut rest = stored;
        while let Some((before, after)) = rest.split_once("<sealed:") {
            let (inside, after) = after.split_once('>').unwrap();
            let (part, plain) = inside.split_once(':').unwrap();
            document.push_str(before);
            document.push_str(&sealer.seal(&table.context(key, part), plain).unwrap());
            masked.push_str(before);
            masked.push_str("<sealed>");
            rest = after;
        }
        document.push_str(rest);
        masked.push_str(rest);
        registry
            .factor_update(family, key, &mut |_| {
                Ok(FactorChange::Put(document.clone()))
            })
            .unwrap();
        let record = table.get(key).unwrap().expect("the stored record reads");
        table.put(record.clone()).unwrap();
        let written = registry.factor_get(family, key).unwrap().unwrap();
        let mut again = String::new();
        let mut rest = written.as_str();
        while let Some((before, after)) = rest.split_once("aes256gcm1:") {
            again.push_str(before);
            again.push_str("<sealed>");
            rest = &after[after.find('"').unwrap()..];
        }
        again.push_str(rest);
        assert_eq!(again, masked);
        record
    }

    #[test]
    fn one_time_code_records_of_an_earlier_gateway_read_and_write_back_alike() {
        let held: TotpRecord = kept(
            ACCOUNTS,
            "alice-id",
            concat!(
                r#"{"name":"alice-id","label":"alice","secret":"<sealed::JBSWY3DPEHPK3PXP>","#,
                r#""algorithm":"sha1","digits":6,"period":30,"last_step":58880000,"#,
                r#""codes":["2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae"],"#,
                r#""made_unix":1766400000,"failures":2,"locked_until_unix":1766400900,"#,
                r#""unlocked_unix":1766300000}"#
            ),
        );
        assert_eq!(held.secret, "JBSWY3DPEHPK3PXP");
        assert_eq!(held.last_step, Some(58_880_000));
        assert_eq!(held.failures, 2);
        assert_eq!(held.codes.len(), 1);
        let waiting: PendingTotp = kept(
            ENROLMENTS,
            "alice-id",
            concat!(
                r#"{"name":"alice-id","label":"alice","secret":"<sealed::JBSWY3DPEHPK3PXP>","#,
                r#""algorithm":"sha1","digits":6,"period":30,"created_unix":1766400000}"#
            ),
        );
        assert_eq!(waiting.secret, "JBSWY3DPEHPK3PXP");
    }

    #[test]
    fn passkey_records_of_an_earlier_gateway_read_and_write_back_alike() {
        use crate::passkey_store;
        use coqui_access_passkey::{Ceremony, PasskeyAccount, PendingRegistration};

        let held: PasskeyAccount = kept(
            passkey_store::ACCOUNTS,
            "alice-id",
            concat!(
                r#"{"name":"alice-id","id":"0f1e2d3c4b5a69788796a5b4c3d2e1f0","#,
                r#""display_name":"alice","made_unix":1766400000,"credentials":["#,
                r#"{"id":"Zmlyc3Q","label":"laptop","made_unix":1766400000,"#,
                r#""used_unix":1766400100,"key":"<sealed:Zmlyc3Q:first key>"},"#,
                r#"{"id":"c2Vjb25k","made_unix":1766400001,"disabled":true,"#,
                r#""key":"<sealed:c2Vjb25k:second key>"}]}"#
            ),
        );
        assert_eq!(held.credentials[0].key, "first key");
        assert_eq!(held.credentials[1].key, "second key");
        assert!(held.credentials[1].disabled);
        let registering: PendingRegistration = kept(
            passkey_store::REGISTRATIONS,
            "alice-id",
            concat!(
                r#"{"name":"alice-id","id":"0f1e2d3c4b5a69788796a5b4c3d2e1f0","#,
                r#""state":"<sealed::a challenge>","created_unix":1766400000}"#
            ),
        );
        assert_eq!(registering.state, "a challenge");
        let asked: Ceremony = kept(
            passkey_store::CEREMONIES,
            "Y2hhbGxlbmdl",
            concat!(
                r#"{"challenge":"Y2hhbGxlbmdl","name":"alice-id","source":"192.0.2.7","#,
                r#""created_unix":1766400000,"state":"<sealed::what was asked>"}"#
            ),
        );
        assert_eq!(asked.state, "what was asked");
    }

    /// Two gateways, each deciding from every record that the one account may hold one record
    /// only, at the same moment: whichever writes first leaves the other nothing to add.
    #[test]
    fn two_gateways_changing_related_records_at_once_leave_one() {
        for round in 0..20 {
            let dir = crate::controls::tests::CaseDir::new();
            let (registry, first) = table(dir.path());
            let (_, second) = table(dir.path());
            let barrier = std::sync::Barrier::new(2);
            let claim = |table: &RegistryTable<TotpRecord>, name: &str| {
                barrier.wait();
                table
                    .mutate(&mut |records| {
                        if records.iter().any(|held| held.name.starts_with("held-")) {
                            return Ok(coqui_access_kit::TableChange::none());
                        }
                        std::thread::sleep(std::time::Duration::from_millis(5));
                        Ok(coqui_access_kit::TableChange::put_one(record(name)))
                    })
                    .unwrap();
            };
            std::thread::scope(|scope| {
                scope.spawn(|| claim(&first, "held-first"));
                scope.spawn(|| claim(&second, "held-second"));
            });
            let held = registry.factor_documents(ACCOUNTS).unwrap();
            assert_eq!(held.len(), 1, "round {round}: {held:?}");
        }
    }

    #[test]
    fn a_change_of_several_records_is_one_write() {
        let dir = crate::controls::tests::CaseDir::new();
        let (registry, table) = table(dir.path());
        table.put(record("old-a")).unwrap();
        table.put(record("old-b")).unwrap();
        table
            .mutate(&mut |records| {
                assert_eq!(records.len(), 2);
                Ok(coqui_access_kit::TableChange::replace_with(
                    vec!["old-a".to_owned(), "old-b".to_owned()],
                    vec![record("new-a"), record("new-b")],
                ))
            })
            .unwrap();
        let keys: Vec<_> = registry
            .factor_documents(ACCOUNTS)
            .unwrap()
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        assert_eq!(keys, ["new-a", "new-b"]);
        // A record the table cannot open is not written over, and then nothing is written.
        registry
            .factor_update(ACCOUNTS, "bad", &mut |_| {
                Ok(FactorChange::Put("not a record".to_owned()))
            })
            .unwrap();
        let refused = table.mutate(&mut |_| {
            Ok(coqui_access_kit::TableChange::replace_with(
                vec!["new-a".to_owned()],
                vec![record("bad")],
            ))
        });
        assert!(refused.is_err());
        assert!(registry.factor_get(ACCOUNTS, "new-a").unwrap().is_some());
    }

    #[test]
    fn a_read_and_an_update_touch_only_their_own_record() {
        let dir = crate::controls::tests::CaseDir::new();
        let (registry, table) = table(dir.path());
        table.put(record("alice")).unwrap();
        // Bob's document is garbage: any read of it fails, so a success never read it.
        registry
            .factor_update(ACCOUNTS, "bob", &mut |_| {
                Ok(FactorChange::Put("not a record".to_owned()))
            })
            .unwrap();

        assert_eq!(table.get("alice").unwrap().unwrap().name, "alice");
        assert!(table.get("carol").unwrap().is_none());
        assert!(table.get("bob").is_err());

        table
            .update_one("alice", &mut |current| {
                let mut next = current.unwrap().clone();
                next.failures = 2;
                Ok(Some(next))
            })
            .unwrap();
        assert_eq!(table.get("alice").unwrap().unwrap().failures, 2);
        assert!(table.update_one("bob", &mut |_| Ok(None)).is_err());
    }

    #[test]
    fn a_whole_table_read_leaves_a_bad_record_out_and_never_writes_over_it() {
        let dir = crate::controls::tests::CaseDir::new();
        let (registry, table) = table(dir.path());
        table.put(record("alice")).unwrap();
        registry
            .factor_update(ACCOUNTS, "bob", &mut |_| {
                Ok(FactorChange::Put("not a record".to_owned()))
            })
            .unwrap();

        let names: Vec<_> = table
            .load()
            .unwrap()
            .records
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(names, ["alice"]);
        assert!(table.update(&mut |_| Ok(Some(record("bob")))).is_err());
        assert_eq!(
            registry.factor_get(ACCOUNTS, "bob").unwrap().as_deref(),
            Some("not a record")
        );
    }
}
