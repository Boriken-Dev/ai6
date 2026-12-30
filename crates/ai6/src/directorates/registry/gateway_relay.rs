//! What the gateways that share one Registry send each other: mail, and the frames of streams
//! one gateway ingests and another shows.
//!
//! A gateway never talks to another. It puts a row here and each gateway asks, at an interval, for
//! the rows newer than the revision it last saw, so what the Registry is asked is fixed by the
//! interval, not by the traffic. The SQL Registry stamps each row with the revision of the write
//! that made it, and writes are serialized, so revision order is commit order and a read of
//! `revision > since` misses nothing. The file Registry stamps rows from a counter under its
//! directory lock; its delta reads scan the directory, so it serves gateways on one host.
//!
//! Mail is a row that exactly one taker deletes, oldest first for one addressee, so what is sent
//! to an addressee arrives in order and never twice. A frame row is not taken: it stays, to a
//! bound, for every watcher to read.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::controls::ControlStore;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::factors::{FactorStore, validate_factor_key};
use super::newer::{self, Kind};
use super::store::{FileRegistry, hex_digest, invalid_data};

/// The most bytes in a mail's kind.
const KIND_BYTES: usize = 64;

/// A piece of mail: what one gateway leaves for whoever takes the addressee's post.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct GatewayMail {
    /// Identity of the mail; no two pieces share one.
    pub mail_id: String,
    /// Whose post it is: a taker names the addressee it takes for.
    pub addressee: String,
    /// What the body is, as a short word a reader can filter on without parsing the body.
    pub kind: String,
    /// The body, text its sender and taker agree on.
    pub body: String,
    /// When it stops being worth delivering, in Unix seconds.
    pub expires: f64,
}

impl GatewayMail {
    /// A piece of mail to `addressee`.
    #[must_use]
    pub fn new(
        mail_id: impl Into<String>,
        addressee: impl Into<String>,
        kind: impl Into<String>,
        body: impl Into<String>,
        expires: f64,
    ) -> Self {
        Self {
            mail_id: mail_id.into(),
            addressee: addressee.into(),
            kind: kind.into(),
            body: body.into(),
            expires,
        }
    }

    fn validate(&self) -> io::Result<()> {
        validate_factor_key(&self.mail_id)?;
        validate_factor_key(&self.addressee)?;
        if self.kind.is_empty()
            || self.kind.len() > KIND_BYTES
            || self.kind.chars().any(char::is_control)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a mail kind must be 1 to 64 bytes with no control characters",
            ));
        }
        if !self.expires.is_finite() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a mail needs a finite expiry",
            ));
        }
        Ok(())
    }
}

/// A piece of mail without its body: enough to know who to wake.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MailHead {
    /// Identity of the mail.
    pub mail_id: String,
    /// Whose post it is in.
    pub addressee: String,
    /// What the body is.
    pub kind: String,
    /// The revision of the write that put it there.
    pub revision: u64,
}

impl MailHead {
    /// The head of a piece of mail put at `revision`.
    #[must_use]
    pub fn new(mail: &GatewayMail, revision: u64) -> Self {
        Self {
            mail_id: mail.mail_id.clone(),
            addressee: mail.addressee.clone(),
            kind: mail.kind.clone(),
            revision,
        }
    }
}

/// The newest revision the Registry holds of what a gateway's poller reads by revision: a poller
/// that has read up to it has nothing to ask for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RelayHeads {
    /// The newest piece of mail in the post.
    pub mail: u64,
    /// The newest write of a control.
    pub controls: u64,
    /// The newest write of a document of [`RUN_FAMILY`].
    pub runs: u64,
    /// The newest write of a document of [`BRIEF_FAMILY`].
    pub briefs: u64,
}

/// The factor family holding one document for each Run a gateway registered, which every gateway
/// mirrors; its newest write is [`RelayHeads::runs`].
pub const RUN_FAMILY: &str = "gateway-run";

/// The factor family holding the launch brief of each Mission, which every gateway mirrors; its
/// newest write is [`RelayHeads::briefs`].
pub const BRIEF_FAMILY: &str = "gateway-brief";

/// One frame of a stream, as the Registry keeps it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct FrameRow {
    /// The stream it belongs to.
    pub stream: String,
    /// Its place in the stream: rows of one stream are read in this order.
    pub seq: u64,
    /// The frame's bytes.
    pub frame: Vec<u8>,
    /// When it was written, in Unix seconds.
    pub at: f64,
    /// The revision of the write that put it there.
    pub revision: u64,
}

/// Mail and frames the gateways of one Registry exchange.
pub trait GatewayRelayStore {
    /// Puts `mail` in its addressee's post and returns the revision it carries.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an identity, addressee, kind or expiry that cannot be kept,
    /// `AlreadyExists` when the identity is in use, `QuotaExceeded` when the addressee already
    /// holds `per_addressee` pieces, `InvalidData` for a body past `[registry.limits.mail] body_bytes`; the
    /// store's own errors.
    fn mail_put(&self, mail: &GatewayMail, per_addressee: u64) -> io::Result<u64>;

    /// The heads of up to `limit` pieces newer than `since` (the revision of the last one seen; 0
    /// for the first), oldest first. Reads without a write.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn mail_since(&self, since: u64, limit: usize) -> io::Result<Vec<MailHead>>;

    /// Deletes and returns the oldest piece in `addressee`'s post of one of `kinds`, as one step: of
    /// any number of callers, each piece goes to exactly one. A piece of another kind stays where it
    /// is for a taker that knows it, and no kinds take nothing. Finding no piece to take writes
    /// nothing.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn mail_take_next(&self, addressee: &str, kinds: &[&str]) -> io::Result<Option<GatewayMail>>;

    /// Deletes and returns the piece `mail_id`, when it is still there.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn mail_take(&self, mail_id: &str) -> io::Result<Option<GatewayMail>>;

    /// Deletes the pieces that expired before `now` (Unix seconds) and returns how many. Finding
    /// none writes nothing.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn mail_sweep(&self, now: f64) -> io::Result<usize>;
    /// The newest revisions of the mail and of the controls, in one statement that reads an index and
    /// no row: what the poller asks first, so it reads a table only when something there is newer than
    /// what it has read.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn relay_heads(&self) -> io::Result<RelayHeads>;

    /// The store's own clock in Unix seconds: the time [`frames_append_if`](Self::frames_append_if)
    /// hands its callback. A moment that other gateways compare with that clock (when a watch
    /// lapses) is stamped with this one, so a gateway whose clock is off is not judged by it.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn store_now(&self) -> io::Result<f64>;

    /// Appends `frames` (sequence number and bytes) to `stream` in one write, then drops the
    /// oldest rows of the stream past `keep_rows` rows or `keep_bytes` bytes, and returns how many
    /// it dropped. A frame written under a sequence number the stream holds replaces the one there, with the
    /// revision of this write, so the latest write of a sequence number is the one a reader ends
    /// with and a reader that asks again may be given a sequence number twice.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a stream name that cannot be kept; the store's own errors.
    fn frames_append(
        &self,
        stream: &str,
        frames: &[(u64, Vec<u8>)],
        keep_rows: u64,
        keep_bytes: u64,
    ) -> io::Result<usize>;

    /// Appends one batch while its factor document still authorizes the write. `admit` is given
    /// the document and the store's current Unix time and says whether the document lets a batch
    /// be written; a SQL store asks it on a read first and opens a write transaction only when it
    /// said yes, so a refused append costs a read (it is asked again under the write, on what is
    /// then held, and `admit` must answer the same for the same document and time). `build` is
    /// given the document, the next sequence for this stream and the same time, under the same
    /// write lock, and returning `None` refuses the append. A batch that alone passes the bounds
    /// is kept whole, and the next append trims the stream back to them.
    ///
    /// # Errors
    ///
    /// The callback's errors and the store's own errors.
    fn frames_append_if(
        &self,
        stream: &str,
        factor: (&str, &str),
        keep_rows: u64,
        keep_bytes: u64,
        admit: &mut FrameAdmit<'_>,
        build: &mut FrameBatch<'_>,
    ) -> io::Result<bool>;

    /// The frames of `streams` written after `since`, in the order they were written and by
    /// sequence number within a write. It stops after `limit` rows, but never inside a write: the
    /// last write it reaches is whole, so the greatest `revision` answered is a cursor that
    /// loses no frame.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn frames_since(&self, streams: &[&str], since: u64, limit: usize)
    -> io::Result<Vec<FrameRow>>;

    /// Deletes every frame of `stream` and returns how many.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn frames_forget(&self, stream: &str) -> io::Result<usize>;

    /// Deletes the frames of every stream whose newest frame was written before `older_than` (Unix
    /// seconds) and returns how many: what a stream that ended without being forgotten leaves.
    /// A stream with a document in the factor family `spare` is left alone: its reader is still
    /// there, and a sequence number is never reused on a stream that has one. Finding none to
    /// delete writes nothing.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn frames_sweep(&self, older_than: f64, spare: &str) -> io::Result<usize>;
}

/// Says whether a factor document, at the store's current Unix seconds, lets a batch be written.
pub type FrameAdmit<'a> = dyn FnMut(&str, f64) -> io::Result<bool> + 'a;

/// Builds a batch from a factor document, the next sequence number of the stream, and the store's
/// current Unix seconds.
pub type FrameBatch<'a> = dyn FnMut(&str, u64, f64) -> io::Result<Option<Vec<(u64, Vec<u8>)>>> + 'a;

/// The bounds a batch is trimmed to as it is appended: the stream's, or the batch's own size
/// where that is the greater, so a batch is kept whole and a reader is never given half of one.
/// The next append trims the stream back to its bounds.
pub(super) fn batch_bounds(rows: &[(u64, Vec<u8>)], keep_rows: u64, keep_bytes: u64) -> (u64, u64) {
    let bytes = rows.iter().fold(0_u64, |sum, (_, frame)| {
        sum.saturating_add(frame.len() as u64)
    });
    (keep_rows.max(rows.len() as u64), keep_bytes.max(bytes))
}

/// Trims `rows` (sequence number and size, newest first) to the bounds and returns the sequence
/// number below which everything goes, if anything does.
pub(super) fn trim_below(rows: &[(u64, u64)], keep_rows: u64, keep_bytes: u64) -> Option<u64> {
    let mut bytes = 0u64;
    for (index, (seq, size)) in rows.iter().enumerate() {
        bytes = bytes.saturating_add(*size);
        if index as u64 >= keep_rows || bytes > keep_bytes {
            return Some(seq.saturating_add(1));
        }
    }
    None
}

/// Wall-clock Unix seconds.
pub(super) fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

fn digest16(text: &str) -> String {
    let mut digest = hex_digest(&Sha256::digest(text.as_bytes()));
    digest.truncate(16);
    digest
}

fn validate_stream(stream: &str) -> io::Result<()> {
    validate_factor_key(stream)
}

fn seq_of(seq: u64) -> io::Result<i64> {
    i64::try_from(seq).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "a frame's sequence number is out of range",
        )
    })
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(super) fn revision_of(revision: i64) -> u64 {
    u64::try_from(revision).unwrap_or(0)
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(super) fn check_seq(seq: u64) -> io::Result<i64> {
    seq_of(seq)
}

pub(super) fn check_mail(mail: &GatewayMail, limit: crate::bounds::Limit) -> io::Result<()> {
    mail.validate()?;
    if !limit.allows(mail.body.len()) {
        return Err(invalid_data("a mail body exceeds the size limit"));
    }
    Ok(())
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(super) fn check_stream(stream: &str) -> io::Result<()> {
    validate_stream(stream)
}

pub(super) fn quota_error() -> io::Error {
    io::Error::new(io::ErrorKind::QuotaExceeded, "the addressee's post is full")
}

pub(super) fn exists_error() -> io::Error {
    io::Error::new(io::ErrorKind::AlreadyExists, "this mail identity is in use")
}

/// The rows a read of `limit` stopped at, made whole: when `rows` is a full page, every row of
/// the last revision it reached comes with it.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(super) fn whole_revisions(
    mut rows: Vec<FrameRow>,
    limit: usize,
    mut last_revision: impl FnMut(u64) -> io::Result<Vec<FrameRow>>,
) -> io::Result<Vec<FrameRow>> {
    if rows.len() < limit.max(1) {
        return Ok(rows);
    }
    let Some(reached) = rows.last().map(|row| row.revision) else {
        return Ok(rows);
    };
    rows.retain(|row| row.revision != reached);
    rows.extend(last_revision(reached)?);
    Ok(rows)
}

impl FileRegistry {
    fn relay_root(&self) -> PathBuf {
        self.root().join("relay")
    }

    fn mail_dir(&self) -> PathBuf {
        self.relay_root().join("mail")
    }

    fn frames_dir(&self, stream: &str) -> PathBuf {
        self.relay_root()
            .join("frames")
            .join(hex_digest(&Sha256::digest(stream.as_bytes())))
    }

    /// The next revision for a mail, frame or document, from a counter every process sharing the
    /// directory advances under the directory lock. The caller holds that lock.
    pub(super) fn next_revision(&self) -> io::Result<u64> {
        let path = self.relay_root().join("clock");
        let held = match fs::read_to_string(&path) {
            Ok(text) => text.trim().parse::<u64>().unwrap_or(0),
            Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
            Err(error) => return Err(error),
        };
        let next = held.saturating_add(1);
        fs::create_dir_all(self.relay_root())?;
        self.write_atomic(&path, next.to_string().as_bytes())?;
        Ok(next)
    }

    /// The files of `dir` as name, parsed in revision order; a missing directory has none.
    fn names(dir: &Path) -> io::Result<Vec<String>> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut names = Vec::new();
        for entry in entries {
            if let Some(name) = entry?.file_name().to_str()
                && name.ends_with(".json")
                && !name.starts_with('.')
            {
                names.push(name.to_owned());
            }
        }
        names.sort();
        Ok(names)
    }

    fn read_mail(path: &Path) -> io::Result<Option<GatewayMail>> {
        match fs::read(path) {
            Ok(bytes) => Ok(newer::listed_as(
                Kind::Mail,
                &newer::key_of(path),
                serde_json::from_slice(&bytes).map_err(io::Error::other),
            )),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The mail files named for `addressee_digest` and `id_digest` (either `None` matches all), in
    /// revision order, with their parsed content.
    fn mail_matching(
        &self,
        addressee: Option<&str>,
        id: Option<&str>,
    ) -> io::Result<Vec<(PathBuf, u64, GatewayMail)>> {
        let (addressee_part, id_part) = (addressee.map(digest16), id.map(digest16));
        let dir = self.mail_dir();
        let mut found = Vec::new();
        for name in Self::names(&dir)? {
            let mut parts = name.trim_end_matches(".json").splitn(3, '-');
            let (Some(revision), Some(to), Some(this)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            if addressee_part.as_deref().is_some_and(|want| want != to)
                || id_part.as_deref().is_some_and(|want| want != this)
            {
                continue;
            }
            let path = dir.join(&name);
            let (Ok(revision), Some(mail)) = (revision.parse::<u64>(), Self::read_mail(&path)?)
            else {
                continue;
            };
            if addressee.is_some_and(|want| want != mail.addressee)
                || id.is_some_and(|want| want != mail.mail_id)
            {
                continue;
            }
            found.push((path, revision, mail));
        }
        Ok(found)
    }

    fn remove_file(path: &Path) -> io::Result<()> {
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// The frames of one stream as sequence number, revision and file, oldest first.
    fn frame_files(&self, stream: &str) -> io::Result<Vec<(u64, u64, PathBuf)>> {
        let dir = self.frames_dir(stream);
        let mut files = Vec::new();
        for name in Self::names(&dir)? {
            let mut parts = name.trim_end_matches(".json").splitn(2, '-');
            if let (Some(revision), Some(seq)) = (parts.next(), parts.next())
                && let (Ok(revision), Ok(seq)) = (revision.parse::<u64>(), seq.parse::<u64>())
            {
                files.push((seq, revision, dir.join(name)));
            }
        }
        files.sort_unstable();
        Ok(files)
    }

    fn read_frame(path: &Path) -> io::Result<Option<(f64, Vec<u8>)>> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let Some((at, frame)) = bytes.split_first_chunk::<8>() else {
            return Ok(None);
        };
        Ok(Some((f64::from_be_bytes(*at), frame.to_vec())))
    }
}

impl FileRegistry {
    /// The caller holds the Registry lock.
    fn append_frame_files(
        &self,
        stream: &str,
        frames: &[(u64, Vec<u8>)],
        keep_rows: u64,
        keep_bytes: u64,
    ) -> io::Result<usize> {
        let held = self.frame_files(stream)?;
        let revision = self.next_revision()?;
        let dir = self.frames_dir(stream);
        fs::create_dir_all(&dir)?;
        let at = now();
        for (seq, frame) in frames {
            for (_, _, old) in held.iter().filter(|(held, _, _)| held == seq) {
                Self::remove_file(old)?;
            }
            let mut bytes = at.to_be_bytes().to_vec();
            bytes.extend_from_slice(frame);
            self.write_atomic(&dir.join(format!("{revision:020}-{seq:020}.json")), &bytes)?;
        }
        let mut rows = Vec::new();
        for (seq, _, path) in self.frame_files(stream)? {
            let size = fs::metadata(&path).map_or(0, |meta| meta.len().saturating_sub(8));
            rows.push((seq, size, path));
        }
        let newest_first: Vec<(u64, u64)> = rows
            .iter()
            .rev()
            .map(|(seq, size, _)| (*seq, *size))
            .collect();
        let Some(below) = trim_below(&newest_first, keep_rows, keep_bytes) else {
            return Ok(0);
        };
        let mut dropped = 0;
        for (seq, _, path) in rows {
            if seq < below {
                Self::remove_file(&path)?;
                dropped += 1;
            }
        }
        Ok(dropped)
    }
}

impl GatewayRelayStore for FileRegistry {
    fn mail_put(&self, mail: &GatewayMail, per_addressee: u64) -> io::Result<u64> {
        check_mail(mail, self.current_limits().mail.body_bytes)?;
        let _lock = self.lock()?;
        if !self.mail_matching(None, Some(&mail.mail_id))?.is_empty() {
            return Err(exists_error());
        }
        // Mail past its expiry waits for a sweep and is no part of what the post holds.
        let at = now();
        let held = self
            .mail_matching(Some(&mail.addressee), None)?
            .iter()
            .filter(|(_, _, held)| held.expires > at)
            .count() as u64;
        if held >= per_addressee {
            return Err(quota_error());
        }
        let revision = self.next_revision()?;
        let name = format!(
            "{revision:020}-{}-{}.json",
            digest16(&mail.addressee),
            digest16(&mail.mail_id)
        );
        fs::create_dir_all(self.mail_dir())?;
        self.write_atomic(
            &self.mail_dir().join(name),
            &serde_json::to_vec(mail).map_err(io::Error::other)?,
        )?;
        Ok(revision)
    }

    fn mail_since(&self, since: u64, limit: usize) -> io::Result<Vec<MailHead>> {
        let mut heads = Vec::new();
        for name in Self::names(&self.mail_dir())? {
            let Some(Ok(revision)) = name.split('-').next().map(str::parse::<u64>) else {
                continue;
            };
            if revision <= since {
                continue;
            }
            if let Some(mail) = Self::read_mail(&self.mail_dir().join(&name))? {
                heads.push(MailHead::new(&mail, revision));
                if heads.len() >= limit {
                    break;
                }
            }
        }
        Ok(heads)
    }

    fn mail_take_next(&self, addressee: &str, kinds: &[&str]) -> io::Result<Option<GatewayMail>> {
        validate_factor_key(addressee)?;
        let _lock = self.lock()?;
        match self
            .mail_matching(Some(addressee), None)?
            .into_iter()
            .find(|(_, _, mail)| kinds.contains(&mail.kind.as_str()))
        {
            Some((path, _, mail)) => {
                Self::remove_file(&path)?;
                Ok(Some(mail))
            }
            None => Ok(None),
        }
    }

    fn mail_take(&self, mail_id: &str) -> io::Result<Option<GatewayMail>> {
        validate_factor_key(mail_id)?;
        let _lock = self.lock()?;
        match self.mail_matching(None, Some(mail_id))?.into_iter().next() {
            Some((path, _, mail)) => {
                Self::remove_file(&path)?;
                Ok(Some(mail))
            }
            None => Ok(None),
        }
    }

    fn relay_heads(&self) -> io::Result<RelayHeads> {
        // Revisions are in the names of the mail files, and in the records of the controls.
        let mail = Self::names(&self.mail_dir())?
            .iter()
            .filter_map(|name| name.split('-').next()?.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        let controls = ControlStore::controls_since(self, 0, usize::MAX)?
            .into_iter()
            .map(|(_, revision)| revision)
            .max()
            .unwrap_or(0);
        let newest = |family: &str| -> io::Result<u64> {
            Ok(FactorStore::factor_since(self, family, 0, usize::MAX)?
                .into_iter()
                .map(|(_, _, revision)| revision)
                .max()
                .unwrap_or(0))
        };
        Ok(RelayHeads {
            mail,
            controls,
            runs: newest(RUN_FAMILY)?,
            briefs: newest(BRIEF_FAMILY)?,
        })
    }

    fn store_now(&self) -> io::Result<f64> {
        Ok(now())
    }

    fn mail_sweep(&self, now: f64) -> io::Result<usize> {
        let _lock = self.lock()?;
        let mut swept = 0;
        for (path, _, mail) in self.mail_matching(None, None)? {
            if mail.expires < now {
                Self::remove_file(&path)?;
                swept += 1;
            }
        }
        Ok(swept)
    }

    fn frames_append(
        &self,
        stream: &str,
        frames: &[(u64, Vec<u8>)],
        keep_rows: u64,
        keep_bytes: u64,
    ) -> io::Result<usize> {
        validate_stream(stream)?;
        for (seq, _) in frames {
            seq_of(*seq)?;
        }
        let _lock = self.lock()?;
        self.append_frame_files(stream, frames, keep_rows, keep_bytes)
    }

    fn frames_append_if(
        &self,
        stream: &str,
        (family, key): (&str, &str),
        keep_rows: u64,
        keep_bytes: u64,
        admit: &mut FrameAdmit<'_>,
        build: &mut FrameBatch<'_>,
    ) -> io::Result<bool> {
        validate_stream(stream)?;
        let _lock = self.lock()?;
        let Some(document) = self.factor_get(family, key)? else {
            return Ok(false);
        };
        if !admit(&document, now())? {
            return Ok(false);
        }
        let first = self
            .frame_files(stream)?
            .last()
            .map_or(1, |(seq, _, _)| seq + 1);
        let Some(rows) = build(&document, first, now())? else {
            return Ok(false);
        };
        let (keep_rows, keep_bytes) = batch_bounds(&rows, keep_rows, keep_bytes);
        for (seq, _) in &rows {
            seq_of(*seq)?;
        }
        self.append_frame_files(stream, &rows, keep_rows, keep_bytes)?;
        Ok(true)
    }

    fn frames_since(
        &self,
        streams: &[&str],
        since: u64,
        limit: usize,
    ) -> io::Result<Vec<FrameRow>> {
        // A write of several frames is several files: under the lock a read sees all of one or none.
        let _lock = self.lock()?;
        let mut candidates = Vec::new();
        for stream in streams {
            validate_stream(stream)?;
            for (seq, revision, path) in self.frame_files(stream)? {
                if revision > since {
                    candidates.push((revision, seq, (*stream).to_owned(), path));
                }
            }
        }
        candidates.sort();
        let mut rows = Vec::new();
        let mut reached = 0;
        for (revision, seq, stream, path) in candidates {
            if rows.len() >= limit.max(1) && revision != reached {
                break;
            }
            // A frame forgotten between the listing and the read is gone.
            if let Some((at, frame)) = Self::read_frame(&path)? {
                rows.push(FrameRow {
                    stream,
                    seq,
                    frame,
                    at,
                    revision,
                });
                reached = revision;
            }
        }
        Ok(rows)
    }

    fn frames_forget(&self, stream: &str) -> io::Result<usize> {
        validate_stream(stream)?;
        let _lock = self.lock()?;
        let files = self.frame_files(stream)?;
        for (_, _, path) in &files {
            Self::remove_file(path)?;
        }
        Ok(files.len())
    }

    fn frames_sweep(&self, older_than: f64, spare: &str) -> io::Result<usize> {
        let _lock = self.lock()?;
        let streams = match fs::read_dir(self.relay_root().join("frames")) {
            Ok(streams) => streams,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error),
        };
        // Read under the directory lock, so a watch recorded before the sweep is spared.
        let spared: Vec<PathBuf> = self
            .factor_keys(spare)?
            .iter()
            .map(|key| self.frames_dir(key))
            .collect();
        let mut swept = 0;
        for stream in streams {
            let dir = stream?.path();
            if spared.contains(&dir) {
                continue;
            }
            let mut files: Vec<(u64, u64, PathBuf)> = Vec::new();
            for name in Self::names(&dir)? {
                let mut parts = name.trim_end_matches(".json").splitn(2, '-');
                if let (Some(revision), Some(seq)) = (parts.next(), parts.next())
                    && let (Ok(revision), Ok(seq)) = (revision.parse::<u64>(), seq.parse::<u64>())
                {
                    files.push((revision, seq, dir.join(name)));
                }
            }
            // The newest write says when the stream was last written to.
            files.sort_unstable();
            let newest = files
                .last()
                .map(|(_, _, path)| Self::read_frame(path))
                .transpose()?
                .flatten();
            if newest.is_some_and(|(at, _)| at < older_than) {
                for (_, _, path) in &files {
                    Self::remove_file(path)?;
                    swept += 1;
                }
            }
        }
        Ok(swept)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::registry::factors::FactorChange;
    use crate::directorates::registry::suite::{Store, backend_tests};
    use std::collections::BTreeSet;
    use std::sync::Arc;

    backend_tests!(
        two_handles_take_two_hundred_mails_between_them_with_none_twice,
        mail_is_taken_oldest_first_and_only_by_its_addressee,
        mail_is_bounded_per_addressee_and_ids_are_unique,
        the_heads_say_the_newest_revision_of_the_mail_and_of_the_controls,
        the_heads_say_the_newest_revision_of_the_run_and_brief_documents,
        a_mission_names_its_own_run_records_and_no_others,
        mail_past_its_expiry_is_no_part_of_what_a_post_holds,
        mail_since_answers_only_what_is_newer_and_a_sweep_removes_what_expired,
        frames_past_the_bounds_drop_the_oldest,
        frames_since_answers_whole_writes_in_order,
        a_reader_never_sees_part_of_a_write_and_loses_no_frame,
        mail_of_a_kind_the_taker_does_not_know_stays_in_the_post,
        a_piece_of_mail_may_be_as_large_as_the_mail_limit_says_and_no_larger,
        a_frame_written_again_replaces_the_one_held_and_reaches_a_reader_again,
        a_sweep_removes_the_streams_nothing_wrote_to_since,
        a_sweep_spares_a_stream_whose_watch_is_held_so_its_sequence_never_restarts,
        a_batch_past_the_bounds_is_kept_whole_and_the_next_append_trims_the_stream,
        factor_since_answers_only_what_was_written_after,
        frames_append_if_holds_write_lock_until_remove_completes_then_refuses_later_append
    );

    fn mail(id: &str, addressee: &str) -> GatewayMail {
        GatewayMail::new(id, addressee, "note", format!("body {id}"), 1.0e12)
    }

    fn two_handles_take_two_hundred_mails_between_them_with_none_twice(store: &dyn Store) {
        let sender = store.handle();
        for number in 0..200 {
            sender
                .mail_put(&mail(&format!("m{number:03}"), "station:worker"), 256)
                .unwrap();
        }
        let (a, b) = (store.handle(), store.handle());
        let take = |registry: Arc<dyn crate::directorates::registry::suite::TestRegistry>| {
            std::thread::spawn(move || {
                let mut got = Vec::new();
                while let Some(taken) = registry
                    .mail_take_next("station:worker", &["note"])
                    .unwrap()
                {
                    got.push(taken.mail_id);
                    std::thread::yield_now();
                }
                got
            })
        };
        let (first, second) = (take(a), take(b));
        let (first, second) = (first.join().unwrap(), second.join().unwrap());
        let union: BTreeSet<&String> = first.iter().chain(second.iter()).collect();
        assert_eq!(first.len() + second.len(), 200, "no mail taken twice");
        assert_eq!(union.len(), 200, "and none lost");
        for taken in [&first, &second] {
            assert!(
                taken.windows(2).all(|pair| pair[0] < pair[1]),
                "each taker sees revision order"
            );
        }
        assert_eq!(
            sender.mail_take_next("station:worker", &["note"]).unwrap(),
            None
        );
    }

    fn mail_is_taken_oldest_first_and_only_by_its_addressee(store: &dyn Store) {
        let registry = store.handle();
        for (id, to) in [("m1", "a"), ("m2", "b"), ("m3", "a")] {
            registry.mail_put(&mail(id, to), 8).unwrap();
        }
        let other = store.handle();
        assert_eq!(
            other
                .mail_take_next("a", &["note"])
                .unwrap()
                .unwrap()
                .mail_id,
            "m1"
        );
        assert_eq!(
            other.mail_take("m3").unwrap().map(|taken| taken.body),
            Some("body m3".to_owned())
        );
        assert_eq!(registry.mail_take("m3").unwrap(), None, "once");
        assert_eq!(registry.mail_take_next("a", &["note"]).unwrap(), None);
        assert_eq!(
            registry
                .mail_take_next("b", &["note"])
                .unwrap()
                .unwrap()
                .mail_id,
            "m2"
        );
        assert!(registry.mail_take_next("", &["note"]).is_err());
    }

    fn mail_past_its_expiry_is_no_part_of_what_a_post_holds(store: &dyn Store) {
        let registry = store.handle();
        // Two pieces that expired long ago and are still in the post, awaiting a sweep.
        for id in ["e1", "e2"] {
            registry
                .mail_put(&GatewayMail::new(id, "c", "note", "x", 1.0), 2)
                .unwrap();
        }
        registry.mail_put(&mail("fresh1", "c"), 2).unwrap();
        registry.mail_put(&mail("fresh2", "c"), 2).unwrap();
        // The live pieces fill the post, and the expired ones are not counted with them.
        assert_eq!(
            registry
                .mail_put(&mail("fresh3", "c"), 2)
                .unwrap_err()
                .kind(),
            io::ErrorKind::QuotaExceeded
        );
    }

    fn the_heads_say_the_newest_revision_of_the_mail_and_of_the_controls(store: &dyn Store) {
        use crate::directorates::registry::controls::ControlRecord;
        let registry = store.handle();
        assert_eq!(registry.relay_heads().unwrap(), RelayHeads::default());
        let first = registry.mail_put(&mail("m1", "a"), 4).unwrap();
        let heads = registry.relay_heads().unwrap();
        assert_eq!((heads.mail, heads.controls), (first, 0));
        let record = ControlRecord {
            control_id: "c1".to_owned(),
            operation: "G".to_owned(),
            mission: "m-1".to_owned(),
            run: None,
            asked_run: None,
            action: "cancel".to_owned(),
            agent: None,
            message: None,
            station: "worker".to_owned(),
            status: "queued".to_owned(),
            state: None,
            reason: None,
            requested_by: "ada".to_owned(),
            requested_at: 1.0,
            finished_at: None,
            delivered_at: None,
            applied_at: None,
            idempotency_key: "k".to_owned(),
            actor: "person:ada".to_owned(),
        };
        registry.put_control(&record).unwrap();
        let heads = registry.relay_heads().unwrap();
        assert_eq!(heads.mail, first);
        assert!(heads.controls > first, "a control written after the mail");
        let second = registry.mail_put(&mail("m2", "a"), 4).unwrap();
        let heads = registry.relay_heads().unwrap();
        assert!(second > heads.controls && heads.mail == second);
        // A mail taken leaves the head behind what a poller read, which is no reason to read.
        registry.mail_take_next("a", &["note"]).unwrap();
        registry.mail_take_next("a", &["note"]).unwrap();
        assert!(registry.relay_heads().unwrap().mail <= second);
    }

    fn the_heads_say_the_newest_revision_of_the_run_and_brief_documents(store: &dyn Store) {
        use crate::directorates::registry::factors::FactorChange;
        let registry = store.handle();
        let put = |family: &str, key: &str| {
            registry
                .factor_update(family, key, &mut |_| Ok(FactorChange::Put("{}".to_owned())))
                .unwrap();
        };
        assert_eq!(registry.relay_heads().unwrap(), RelayHeads::default());
        put(super::RUN_FAMILY, "run-1");
        let heads = registry.relay_heads().unwrap();
        assert!(heads.runs > 0 && heads.briefs == 0, "{heads:?}");
        put("another-family", "x");
        put(super::BRIEF_FAMILY, "g~m");
        let after = registry.relay_heads().unwrap();
        assert_eq!(
            after.runs, heads.runs,
            "a document of another family moves no head"
        );
        assert!(after.briefs > after.runs);
        put(super::RUN_FAMILY, "run-1");
        assert!(registry.relay_heads().unwrap().runs > after.briefs);
    }

    fn a_mission_names_its_own_run_records_and_no_others(store: &dyn Store) {
        use crate::directorates::registry::runs::NewRun;
        let registry = store.handle();
        for (id, mission, provider) in [
            ("r-1", "mission-1", "p-1"),
            ("r-2", "mission-2", "p-2"),
            ("r-3", "mission-1", "p-3"),
        ] {
            registry
                .open_run(
                    NewRun::builder(id, mission, "s-1")
                        .provider_id(provider)
                        .number(if id == "r-3" { 2 } else { 1 }, None)
                        .build(),
                    std::time::Duration::from_secs(60),
                )
                .unwrap();
        }
        let ids = |mission: &str| -> Vec<String> {
            registry
                .mission_runs(mission)
                .unwrap()
                .into_iter()
                .map(|record| record.id)
                .collect()
        };
        assert_eq!(ids("mission-1"), ["r-1", "r-3"]);
        assert_eq!(ids("mission-2"), ["r-2"]);
        assert!(ids("mission-3").is_empty());
    }

    fn mail_is_bounded_per_addressee_and_ids_are_unique(store: &dyn Store) {
        let registry = store.handle();
        registry.mail_put(&mail("m1", "a"), 2).unwrap();
        registry.mail_put(&mail("m2", "a"), 2).unwrap();
        let full = registry.mail_put(&mail("m3", "a"), 2).unwrap_err();
        assert_eq!(full.kind(), io::ErrorKind::QuotaExceeded);
        registry.mail_put(&mail("m3", "b"), 2).unwrap();
        let again = registry.mail_put(&mail("m1", "b"), 2).unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
        for bad in [
            GatewayMail::new("", "a", "note", "x", 1.0),
            GatewayMail::new("x", "a\nb", "note", "x", 1.0),
            GatewayMail::new("x", "a", "", "x", 1.0),
            GatewayMail::new("x", "a", "note", "x", f64::NAN),
        ] {
            assert_eq!(
                registry.mail_put(&bad, 2).unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{bad:?}"
            );
        }
    }

    fn mail_since_answers_only_what_is_newer_and_a_sweep_removes_what_expired(store: &dyn Store) {
        let registry = store.handle();
        let first = registry.mail_put(&mail("m1", "a"), 8).unwrap();
        let second = registry
            .mail_put(&GatewayMail::new("m2", "a", "note", "x", 10.0), 8)
            .unwrap();
        assert!(second > first);
        let all = registry.mail_since(0, 10).unwrap();
        assert_eq!(
            all.iter()
                .map(|head| head.mail_id.as_str())
                .collect::<Vec<_>>(),
            ["m1", "m2"]
        );
        assert_eq!((all[0].revision, all[1].revision), (first, second));
        let newer = registry.mail_since(first, 10).unwrap();
        assert_eq!(newer.len(), 1);
        assert_eq!(newer[0].mail_id, "m2");
        assert_eq!(registry.mail_since(second, 10).unwrap(), []);
        assert_eq!(registry.mail_since(0, 1).unwrap().len(), 1, "a page");
        assert_eq!(registry.mail_sweep(5.0).unwrap(), 0, "nothing expired");
        assert_eq!(registry.mail_sweep(11.0).unwrap(), 1);
        assert_eq!(registry.mail_since(0, 10).unwrap().len(), 1);
    }

    fn frames(range: std::ops::Range<u64>, size: usize) -> Vec<(u64, Vec<u8>)> {
        range.map(|seq| (seq, vec![seq as u8; size])).collect()
    }

    fn frames_past_the_bounds_drop_the_oldest(store: &dyn Store) {
        let registry = store.handle();
        assert_eq!(
            registry
                .frames_append("run:1", &frames(1..6, 4), 10, 1_000)
                .unwrap(),
            0
        );
        let dropped = registry
            .frames_append("run:1", &frames(6..9, 4), 4, 1_000)
            .unwrap();
        assert_eq!(dropped, 4, "eight rows kept to four");
        let kept = registry.frames_since(&["run:1"], 0, 100).unwrap();
        assert_eq!(
            kept.iter().map(|row| row.seq).collect::<Vec<_>>(),
            [5, 6, 7, 8]
        );
        assert_eq!(kept[0].frame, vec![5; 4]);
        let dropped = registry
            .frames_append("run:1", &frames(9..10, 4), 100, 12)
            .unwrap();
        assert_eq!(dropped, 2, "three rows of four bytes fit twelve");
        let kept = registry.frames_since(&["run:1"], 0, 100).unwrap();
        assert_eq!(
            kept.iter().map(|row| row.seq).collect::<Vec<_>>(),
            [7, 8, 9]
        );
        registry
            .frames_append("run:2", &frames(1..3, 4), 10, 100)
            .unwrap();
        assert_eq!(registry.frames_since(&["run:1"], 0, 100).unwrap().len(), 3);
        assert_eq!(registry.frames_forget("run:1").unwrap(), 3);
        assert_eq!(registry.frames_since(&["run:1"], 0, 100).unwrap(), []);
        assert_eq!(registry.frames_since(&["run:2"], 0, 100).unwrap().len(), 2);
    }

    fn frames_since_answers_whole_writes_in_order(store: &dyn Store) {
        let registry = store.handle();
        registry
            .frames_append("s", &frames(1..4, 1), 100, 100)
            .unwrap();
        registry
            .frames_append("s", &frames(4..7, 1), 100, 100)
            .unwrap();
        registry
            .frames_append("t", &frames(1..3, 1), 100, 100)
            .unwrap();
        // A seq the stream holds is written again, by the later write.
        registry
            .frames_append("s", &frames(6..8, 1), 100, 100)
            .unwrap();
        let all = registry.frames_since(&["s", "t"], 0, 1_000).unwrap();
        assert_eq!(all.len(), 9);
        assert!(
            all.windows(2)
                .all(|pair| (pair[0].revision, pair[0].seq) <= (pair[1].revision, pair[1].seq)),
            "write order, then sequence"
        );
        let page = registry.frames_since(&["s", "t"], 0, 2).unwrap();
        assert_eq!(page.len(), 3, "a write is never cut: {page:?}");
        assert!(page.iter().all(|row| row.stream == "s"));
        let cursor = page.last().unwrap().revision;
        let rest = registry.frames_since(&["s", "t"], cursor, 1_000).unwrap();
        assert_eq!(rest.len(), 6);
        assert_eq!(rest[0].seq, 4);
        assert_eq!(
            registry.frames_since(&["t"], 0, 100).unwrap().len(),
            2,
            "a stream of its own"
        );
        assert!(
            registry
                .frames_since(&["s"], u64::MAX - 1, 100)
                .unwrap()
                .is_empty()
        );
    }

    fn a_reader_never_sees_part_of_a_write_and_loses_no_frame(store: &dyn Store) {
        const BATCHES: u64 = 40;
        const PER: u64 = 25;
        let writer = store.handle();
        let reader = store.handle();
        let writing = std::thread::spawn(move || {
            for batch in 0..BATCHES {
                writer
                    .frames_append(
                        "s",
                        &frames(batch * PER + 1..(batch + 1) * PER + 1, 8),
                        10_000,
                        1 << 30,
                    )
                    .unwrap();
            }
        });
        let mut seen: Vec<u64> = Vec::new();
        let mut cursor = 0;
        // A count of empty looks would run out before a writer slowed by a busy disk.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while (seen.len() as u64) < BATCHES * PER && std::time::Instant::now() < until {
            let rows = reader.frames_since(&["s"], cursor, 7).unwrap();
            if rows.is_empty() {
                std::thread::yield_now();
                continue;
            }
            let last = rows.last().unwrap().revision;
            let whole = rows.iter().filter(|row| row.revision == last).count() as u64;
            assert_eq!(whole, PER, "the last write of a page is whole: {rows:?}");
            seen.extend(rows.iter().map(|row| row.seq));
            cursor = last;
        }
        writing.join().unwrap();
        assert_eq!(
            seen,
            (1..=BATCHES * PER).collect::<Vec<u64>>(),
            "every frame once, in order"
        );
    }

    fn a_piece_of_mail_may_be_as_large_as_the_mail_limit_says_and_no_larger(store: &dyn Store) {
        let registry = store.handle();
        // Far past the 16 KiB an access token record may be: an answer a Station gives.
        let large = "x".repeat(1_500_000);
        registry
            .mail_put(&GatewayMail::new("big", "a", "note", large, 1.0e12), 8)
            .unwrap();
        let mut limits = crate::directorates::registry::limits::RegistryLimits::default();
        limits.mail.body_bytes = crate::bounds::Limit::at(1_000);
        registry.set_limits(limits);
        let refused = registry
            .mail_put(
                &GatewayMail::new("bigger", "a", "note", "y".repeat(1_001), 1.0e12),
                8,
            )
            .unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData);
        registry
            .mail_put(
                &GatewayMail::new("fits", "a", "note", "y".repeat(1_000), 1.0e12),
                8,
            )
            .unwrap();
    }

    fn mail_of_a_kind_the_taker_does_not_know_stays_in_the_post(store: &dyn Store) {
        let registry = store.handle();
        registry
            .mail_put(&GatewayMail::new("m1", "a", "later", "x", 1.0e12), 8)
            .unwrap();
        registry.mail_put(&mail("m2", "a"), 8).unwrap();
        let other = store.handle();
        assert_eq!(
            other.mail_take_next("a", &[]).unwrap(),
            None,
            "no kinds, no mail"
        );
        let taken = other.mail_take_next("a", &["note"]).unwrap().unwrap();
        assert_eq!(taken.mail_id, "m2", "the newer piece of a kind it knows");
        assert_eq!(other.mail_take_next("a", &["note"]).unwrap(), None);
        assert_eq!(
            registry.mail_since(0, 10).unwrap().len(),
            1,
            "the piece of the unknown kind is still there"
        );
        let later = registry.mail_take_next("a", &["note", "later"]).unwrap();
        assert_eq!(later.unwrap().mail_id, "m1", "for a taker that knows it");
    }

    fn a_frame_written_again_replaces_the_one_held_and_reaches_a_reader_again(store: &dyn Store) {
        let registry = store.handle();
        registry
            .frames_append(
                "s",
                &[(1, b"forged".to_vec()), (2, b"two".to_vec())],
                10,
                100,
            )
            .unwrap();
        let first = registry.frames_since(&["s"], 0, 10).unwrap();
        let cursor = first.iter().map(|row| row.revision).max().unwrap();
        registry
            .frames_append("s", &[(1, b"real".to_vec())], 10, 100)
            .unwrap();
        let now = registry.frames_since(&["s"], 0, 10).unwrap();
        assert_eq!(now.len(), 2, "one row per sequence number");
        assert_eq!(
            now.iter().find(|row| row.seq == 1).unwrap().frame,
            b"real".to_vec(),
            "the later write wins"
        );
        let again = registry.frames_since(&["s"], cursor, 10).unwrap();
        assert_eq!(
            again.len(),
            1,
            "and a reader that had the first is given the second"
        );
        assert_eq!((again[0].seq, again[0].frame.as_slice()), (1, &b"real"[..]));
    }

    fn a_sweep_removes_the_streams_nothing_wrote_to_since(store: &dyn Store) {
        let registry = store.handle();
        assert_eq!(
            registry.frames_sweep(1.0e15, "watch").unwrap(),
            0,
            "nothing to sweep"
        );
        registry
            .frames_append("old", &frames(1..4, 2), 10, 100)
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(150));
        let middle = now();
        std::thread::sleep(std::time::Duration::from_millis(150));
        registry
            .frames_append("new", &frames(1..3, 2), 10, 100)
            .unwrap();
        assert_eq!(
            registry.frames_sweep(0.0, "watch").unwrap(),
            0,
            "nothing is that old"
        );
        assert_eq!(
            registry.frames_sweep(middle, "watch").unwrap(),
            3,
            "the old stream goes"
        );
        assert!(registry.frames_since(&["old"], 0, 10).unwrap().is_empty());
        assert_eq!(registry.frames_since(&["new"], 0, 10).unwrap().len(), 2);
        assert_eq!(registry.frames_sweep(1.0e15, "watch").unwrap(), 2);
    }

    fn a_sweep_spares_a_stream_whose_watch_is_held_so_its_sequence_never_restarts(
        store: &dyn Store,
    ) {
        let registry = store.handle();
        registry
            .factor_update("watch", "attach:c1", &mut |_| {
                Ok(FactorChange::Put("v".to_owned()))
            })
            .unwrap();
        let next = |registry: &Arc<dyn crate::directorates::registry::suite::TestRegistry>,
                    text: &[u8]| {
            let mut first = 0;
            let appended = registry
                .frames_append_if(
                    "attach:c1",
                    ("watch", "attach:c1"),
                    10,
                    1024,
                    &mut |_, _| Ok(true),
                    &mut |_, seq, _| {
                        first = seq;
                        Ok(Some(vec![(seq, text.to_vec())]))
                    },
                )
                .unwrap();
            assert!(appended);
            first
        };
        assert_eq!(next(&registry, b"one"), 1);
        assert_eq!(next(&registry, b"two"), 2);
        registry
            .frames_append("attach:idle", &frames(1..3, 2), 10, 100)
            .unwrap();
        assert_eq!(
            registry.frames_sweep(1.0e15, "watch").unwrap(),
            2,
            "the idle stream goes and the watched one stays"
        );
        assert_eq!(
            registry.frames_since(&["attach:c1"], 0, 10).unwrap().len(),
            2
        );
        assert_eq!(next(&registry, b"three"), 3, "the sequence goes on");
        registry
            .factor_update("watch", "attach:c1", &mut |_| Ok(FactorChange::Remove))
            .unwrap();
        assert_eq!(
            registry.frames_sweep(1.0e15, "watch").unwrap(),
            3,
            "with its watch gone, a stream nothing wrote to is swept"
        );
    }

    fn a_batch_past_the_bounds_is_kept_whole_and_the_next_append_trims_the_stream(
        store: &dyn Store,
    ) {
        let registry = store.handle();
        registry
            .factor_update("watch", "w", &mut |_| Ok(FactorChange::Put("v".to_owned())))
            .unwrap();
        let append = |keep_rows: u64, keep_bytes: u64, count: u64, size: usize| {
            registry
                .frames_append_if(
                    "attach:w",
                    ("watch", "w"),
                    keep_rows,
                    keep_bytes,
                    &mut |_, _| Ok(true),
                    &mut |_, first, _| {
                        Ok(Some(
                            (first..first + count)
                                .map(|seq| (seq, vec![0; size]))
                                .collect(),
                        ))
                    },
                )
                .unwrap()
        };
        let held = || -> Vec<u64> {
            let mut seqs: Vec<u64> = registry
                .frames_since(&["attach:w"], 0, 100)
                .unwrap()
                .iter()
                .map(|row| row.seq)
                .collect();
            seqs.sort_unstable();
            seqs
        };
        assert!(append(4, 1_000, 10, 3), "ten rows pass a bound of four");
        assert_eq!(held(), (1..=10).collect::<Vec<_>>(), "and are all kept");
        assert!(append(4, 1_000, 1, 3));
        assert_eq!(
            held(),
            vec![8, 9, 10, 11],
            "the next append trims to the bound"
        );
        assert!(
            append(100, 250, 5, 100),
            "five hundred bytes pass a bound of 250"
        );
        assert_eq!(held(), vec![12, 13, 14, 15, 16], "and are all kept");
        assert!(append(100, 250, 1, 100));
        assert_eq!(held(), vec![16, 17], "the next trims to the bytes");
    }

    fn factor_since_answers_only_what_was_written_after(store: &dyn Store) {
        let registry = store.handle();
        let put = |key: &str, text: &str| {
            registry
                .factor_update("watch", key, &mut |_| {
                    Ok(FactorChange::Put(text.to_owned()))
                })
                .unwrap();
        };
        put("a", "one");
        put("b", "two");
        let all = registry.factor_since("watch", 0, 10).unwrap();
        assert_eq!(all.len(), 2);
        let cursor = all.iter().map(|(_, _, revision)| *revision).max().unwrap();
        assert_eq!(registry.factor_since("watch", cursor, 10).unwrap(), []);
        put("a", "three");
        let moved = registry.factor_since("watch", cursor, 10).unwrap();
        assert_eq!(moved.len(), 1);
        assert_eq!((moved[0].0.as_str(), moved[0].1.as_str()), ("a", "three"));
        assert!(moved[0].2 > cursor);
        registry
            .factor_update("elsewhere", "other", &mut |_| {
                Ok(FactorChange::Put("x".to_owned()))
            })
            .unwrap();
        assert_eq!(
            registry.factor_since("watch", cursor, 10).unwrap().len(),
            1,
            "its own family"
        );
        assert_eq!(
            registry.factor_since("watch", 0, 1).unwrap().len(),
            1,
            "a page"
        );
    }

    fn frames_append_if_holds_write_lock_until_remove_completes_then_refuses_later_append(
        store: &dyn Store,
    ) {
        let writer = store.handle();
        let remover = store.handle();
        writer
            .factor_update("watch", "c1", &mut |_| {
                Ok(FactorChange::Put("v".to_owned()))
            })
            .unwrap();

        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let writer_handle = {
            let writer = Arc::clone(&writer);
            std::thread::spawn(move || {
                let mut released = None;
                let appended = writer
                    .frames_append_if(
                        "attach:c1",
                        ("watch", "c1"),
                        10,
                        1024,
                        &mut |_, _| Ok(true),
                        &mut |_, seq, _| {
                            entered_tx.send(()).unwrap();
                            std::thread::sleep(std::time::Duration::from_millis(120));
                            released = Some(std::time::Instant::now());
                            Ok(Some(vec![(seq, b"frame".to_vec())]))
                        },
                    )
                    .unwrap();
                (appended, released.unwrap())
            })
        };

        entered_rx.recv().unwrap();
        let remove_started = std::time::Instant::now();
        remover
            .factor_update("watch", "c1", &mut |_| Ok(FactorChange::Remove))
            .unwrap();
        let remove_finished = std::time::Instant::now();

        let (appended, append_released) = writer_handle.join().unwrap();
        assert!(appended, "in-flight append sees the watch and writes");
        assert!(
            remove_finished >= append_released
                && remove_finished.duration_since(remove_started)
                    >= std::time::Duration::from_millis(80),
            "remove must wait for the in-flight append transaction"
        );
        let rows = writer.frames_since(&["attach:c1"], 0, 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].frame, b"frame");

        assert!(
            !writer
                .frames_append_if(
                    "attach:c1",
                    ("watch", "c1"),
                    10,
                    1024,
                    &mut |_, _| Ok(true),
                    &mut |_, seq, _| { Ok(Some(vec![(seq, b"late".to_vec())])) }
                )
                .unwrap(),
            "after Remove, a later append sees no watch and writes nothing"
        );
        assert_eq!(writer.frames_since(&["attach:c1"], 0, 10).unwrap().len(), 1);
    }
}
