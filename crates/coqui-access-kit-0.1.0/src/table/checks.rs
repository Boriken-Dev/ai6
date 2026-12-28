//! What a provider asks of its records, one by one and across them, so that a record that fails
//! closes its own account and nobody else's.

use core::fmt;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use super::{Keyed, SourceError, TableChange, upsert};

/// Why a record is set aside when another one has its key.
const SAME_KEY: &str = "another record has the same name";

type Validate<T> = Box<dyn Fn(&[T]) -> Result<(), SourceError> + Send + Sync>;
type Own<T> = Box<dyn Fn(&T) -> Option<&'static str> + Send + Sync>;
type Values<T> = Box<dyn for<'a> Fn(&'a T) -> Vec<Cow<'a, str>> + Send + Sync>;

/// A record the table read and its provider set aside: it fails a check of [`RecordChecks`], so it
/// signs nobody in, and its key is among [`Records::unreadable`](super::Records::unreadable).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SetAside<T> {
    /// The record as the table holds it. Any part of it may be wrong or another's: a provider reads
    /// it to refuse, or to keep a refusal while mending it, never to let anybody in.
    pub record: T,
    /// What is wrong with it, for a log and an administrator. A fixed text, so it holds nothing of
    /// the record.
    pub reason: &'static str,
}

/// The checks of a table's records, for [`Reloading::checked`](super::Reloading::checked): how many
/// there may be, what each must be by itself, and what no two may share.
///
/// A record that fails its own check is set aside alone. Records that share a key, or a value given
/// to [`unshared`](RecordChecks::unshared), are all set aside, whatever else is wrong with one of
/// them: nobody can say which is meant. Too many records is an error for the whole table.
///
/// ```
/// use std::borrow::Cow;
/// use std::sync::Arc;
/// use coqui_access_kit::{Keyed, MemoryTable, RecordChecks, Reloading, SourceError};
///
/// #[derive(Clone)]
/// struct Badge { name: String, number: String }
/// impl Keyed for Badge {
///     fn key(&self) -> Cow<'_, str> { Cow::Borrowed(&self.name) }
/// }
/// let badge = |name: &str, number: &str| Badge { name: name.into(), number: number.into() };
///
/// let checks = RecordChecks::new(10_000, |badge: &Badge| {
///     badge.number.is_empty().then_some("the number is missing")
/// })
/// .unshared("another record has the same number", |badge| vec![Cow::Borrowed(&*badge.number)]);
/// let table = MemoryTable::from_records([badge("ana", "1"), badge("ben", "")]);
/// let badges = Reloading::checked(Arc::new(table), checks)?;
/// badges.read(|records| {
///     assert!(records.key("ana")?.is_some());
///     assert!(matches!(records.key("ben"), Err(SourceError::Unreadable)));
///     assert_eq!(records.set_aside()[0].reason, "the number is missing");
///     Ok(())
/// })?;
/// # Ok::<(), SourceError>(())
/// ```
pub struct RecordChecks<T> {
    max: usize,
    own: Own<T>,
    unshared: Vec<(&'static str, Values<T>)>,
}

impl<T> fmt::Debug for RecordChecks<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RecordChecks")
            .field("max", &self.max)
            .field("unshared", &self.unshared.len())
            .finish_non_exhaustive()
    }
}

impl<T: Keyed> RecordChecks<T> {
    /// At most `max` records, no two with one key, each of which `own` finds nothing wrong with. It
    /// answers what is wrong, or `None`.
    pub fn new(
        max: usize,
        own: impl Fn(&T) -> Option<&'static str> + Send + Sync + 'static,
    ) -> Self {
        Self {
            max,
            own: Box::new(own),
            unshared: Vec::new(),
        }
    }

    /// Also sets aside, for `reason`, every record that has one of `values` in common with another.
    /// A value one record holds twice is its own check's to refuse.
    #[must_use]
    pub fn unshared(
        mut self,
        reason: &'static str,
        values: impl for<'a> Fn(&'a T) -> Vec<Cow<'a, str>> + Send + Sync + 'static,
    ) -> Self {
        self.unshared.push((reason, Box::new(values)));
        self
    }

    /// What is wrong with each of `records`, in their order.
    fn reasons(&self, records: &[T]) -> Result<Vec<Option<&'static str>>, SourceError> {
        if records.len() > self.max {
            return Err(SourceError::invalid("the table holds too many records"));
        }
        let mut reasons = vec![None; records.len()];
        mark_shared(records, |record| vec![record.key()], SAME_KEY, &mut reasons);
        for (record, reason) in records.iter().zip(&mut reasons) {
            if reason.is_none() {
                *reason = (self.own)(record);
            }
        }
        for (reason, values) in &self.unshared {
            mark_shared(records, values, reason, &mut reasons);
        }
        Ok(reasons)
    }
}

/// Gives `reason` to every record that has a value in common with another and none yet.
fn mark_shared<'a, T>(
    records: &'a [T],
    values: impl Fn(&'a T) -> Vec<Cow<'a, str>>,
    reason: &'static str,
    reasons: &mut [Option<&'static str>],
) {
    let mut holders = BTreeMap::new();
    for (at, record) in records.iter().enumerate() {
        for value in values(record) {
            match holders.entry(value) {
                Entry::Vacant(free) => {
                    free.insert(at);
                }
                Entry::Occupied(held) if *held.get() != at => {
                    reasons[*held.get()].get_or_insert(reason);
                    reasons[at].get_or_insert(reason);
                }
                Entry::Occupied(_) => {}
            }
        }
    }
}

/// How a [`Reloading`](super::Reloading) judges what its table holds.
pub(super) enum Checks<T> {
    /// All the records at once: one that is wrong refuses the table.
    Whole(Validate<T>),
    /// Each record apart.
    Each(RecordChecks<T>),
}

/// The records of a table as its checks leave them.
pub(super) struct Sorted<'a, T: Clone> {
    pub(super) readable: Cow<'a, [T]>,
    /// The keys the table could not read, then those set aside, each once.
    pub(super) unreadable: Vec<String>,
    pub(super) set_aside: Vec<SetAside<T>>,
}

impl<T: Keyed + Clone> Checks<T> {
    /// Judges `records`, of a table that could not read those under the keys `lost`.
    pub(super) fn sort<'a>(
        &self,
        records: Cow<'a, [T]>,
        lost: &[String],
    ) -> Result<Sorted<'a, T>, SourceError> {
        let mut sorted = Sorted {
            readable: Cow::Borrowed(&[]),
            unreadable: lost.to_vec(),
            set_aside: Vec::new(),
        };
        let reasons = match self {
            Self::Whole(validate) => {
                validate(&records)?;
                Vec::new()
            }
            Self::Each(checks) => checks.reasons(&records)?,
        };
        if reasons.iter().all(Option::is_none) {
            sorted.readable = records;
            return Ok(sorted);
        }
        let mut readable = Vec::with_capacity(records.len());
        for (record, reason) in records.into_owned().into_iter().zip(reasons) {
            let Some(reason) = reason else {
                readable.push(record);
                continue;
            };
            if !sorted.unreadable.iter().any(|held| *held == record.key()) {
                sorted.unreadable.push(record.key().into_owned());
            }
            sorted.set_aside.push(SetAside { record, reason });
        }
        sorted.readable = Cow::Owned(readable);
        Ok(sorted)
    }

    /// Whether `change` may be made to `records`: nothing is put over a key in `unreadable`, and
    /// what is put passes every check beside all the records there would be, those set aside too.
    /// A record that is wrong already and is not touched refuses nothing.
    pub(super) fn admit(
        &self,
        records: &[T],
        unreadable: &[String],
        change: &TableChange<T>,
    ) -> Result<(), SourceError> {
        let put = |key: &str| change.put.iter().any(|record| record.key() == key);
        if unreadable.iter().any(|key| put(key)) {
            return Err(SourceError::Unreadable);
        }
        let mut candidate: Vec<T> = records
            .iter()
            .filter(|record| !change.remove.iter().any(|key| *key == record.key()))
            .cloned()
            .collect();
        for record in &change.put {
            upsert(&mut candidate, record.clone());
        }
        match self {
            Self::Whole(validate) => validate(&candidate),
            Self::Each(checks) => {
                let reasons = checks.reasons(&candidate)?;
                let refused = candidate
                    .iter()
                    .zip(reasons)
                    .find_map(|(record, reason)| reason.filter(|_| put(&record.key())));
                refused.map_or(Ok(()), |reason| Err(SourceError::invalid(reason)))
            }
        }
    }

    /// Whether a record about to be written is right by itself.
    pub(super) fn written(&self, record: &T) -> Result<(), SourceError> {
        match self {
            Self::Whole(validate) => validate(core::slice::from_ref(record)),
            Self::Each(checks) => match (checks.own)(record) {
                Some(reason) => Err(SourceError::invalid(reason)),
                None => Ok(()),
            },
        }
    }

    /// Whether a record the table holds is right by itself: one set aside is held and unreadable.
    pub(super) fn held(&self, record: &T) -> Result<(), SourceError> {
        self.written(record).map_err(|refused| match self {
            Self::Whole(_) => refused,
            Self::Each(_) => SourceError::Unreadable,
        })
    }

    /// Whether one record cannot be judged without the others: it may share more than its key,
    /// which a table answers for when it is asked for one record.
    pub(super) fn needs_others(&self) -> bool {
        matches!(self, Self::Each(checks) if !checks.unshared.is_empty())
    }
}
