// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! One file of the node, open here. A read or a write at a place of its own is one ranged stream, ended before the call
//! answers. One that goes on where the last ended opens a stream that stays open for the calls after it, so a copy in
//! order costs a few streams whatever its pieces are.
//!
//! The kind has no close that could tell an error, so nothing is told early: a write answers once the node says it has
//! the bytes, on the stream that stays open as well.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use agentic_host::files::{failure, word};
use agentic_host::guatiao::Status;
use agentic_host::guatiao::library::{Object, ProviderError};
use agentic_host::model::{FileStat, OpenModel, TimeModel};
use agentic_host::{File, FileOffers};
use bohio_client::fs::{Reader, Writer};
use bohio_client::{Error, Open};
use bohio_proto::control::Call;
use bohio_proto::fs::{FileKind, ReadRequest, WriteMode, WriteRequest};
use coqui_transport::Failure;

use crate::node::error::{invalid, provider_error, unsupported};
use crate::node::files::{stat_of, timestamp_of};
use crate::node::link::{Core, lock};

/// An append goes on over its open stream only this soon after the last one: bytes sent on a stream the node has ended
/// since may or may not be in the file, and an append cannot be sent again to find out.
const APPEND_AGAIN: Duration = Duration::from_secs(1);

fn timed_out(error: &Error) -> bool {
    matches!(error, Error::Timeout | Error::Transport(Failure::Timeout))
}

/// What a handle keeps between calls.
#[derive(Debug, Default)]
struct State {
    /// How often this handle changed the file: what was read before a change is not kept after it.
    changes: u64,
    read: Option<Reading>,
    write: Option<Writing>,
}

/// The last bytes read, and the stream that brings those after them.
#[derive(Debug)]
struct Reading {
    /// Where `bytes` starts in the file.
    start: u64,
    bytes: Vec<u8>,
    stream: Option<Reader>,
    /// How many bytes of the request are still to come after `bytes`.
    left: u64,
    /// Whether the request reaches the end of the file, as long as it was when the node opened it.
    to_end: bool,
}

impl Reading {
    fn end(&self) -> u64 {
        self.start + self.bytes.len() as u64
    }

    fn reaches(&self, offset: u64) -> bool {
        (self.start..=self.end()).contains(&offset)
    }

    /// The next bytes of the stream in place of those held; `false` when there are none.
    fn advance(&mut self, timeout: Option<Duration>) -> Result<bool, Error> {
        let Some(stream) = &self.stream else {
            return Ok(false);
        };
        match stream.next_chunk(timeout) {
            Ok(Some(chunk)) => {
                self.start = self.end();
                self.left = self.left.saturating_sub(chunk.len() as u64);
                self.bytes = chunk;
                if self.left == 0 {
                    // Every byte is here: what is left is the node's closing word, right behind them.
                    let _ = stream.next_chunk(timeout);
                    self.stream = None;
                }
                Ok(true)
            }
            Ok(None) => {
                self.stream = None;
                Ok(false)
            }
            Err(error) => {
                self.stream = None;
                Err(error)
            }
        }
    }

    /// Copies what follows `offset` into `dst` after its first `filled` bytes, until `dst` is full or the request ends.
    fn fill(
        &mut self,
        offset: u64,
        dst: &mut [u8],
        filled: &mut usize,
        timeout: Option<Duration>,
    ) -> Result<(), Error> {
        loop {
            let from = usize::try_from(offset + *filled as u64 - self.start).unwrap_or(usize::MAX);
            let held = self.bytes.get(from..).unwrap_or_default();
            let count = held.len().min(dst.len() - *filled);
            dst[*filled..*filled + count].copy_from_slice(&held[..count]);
            *filled += count;
            if *filled == dst.len() || !self.advance(timeout)? {
                return Ok(());
            }
        }
    }
}

/// Where the last write ended, and the stream that goes on from there.
#[derive(Debug)]
struct Writing {
    next: u64,
    stream: Option<Stream>,
}

/// A write stream that stays open between calls. Every byte sent on it was acknowledged by the node before the call that
/// brought it answered.
struct Stream {
    writer: Writer,
    link: Arc<dyn Open>,
    /// The bytes the node said it has written over this stream.
    acknowledged: u64,
    used: Instant,
    failed: bool,
    /// How long the end of the stream waits for the node.
    close_wait: Duration,
}

impl core::fmt::Debug for Stream {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.debug_struct("Stream").finish_non_exhaustive()
    }
}

impl Stream {
    /// Sends `data` and waits until the node has written it: how many bytes it wrote.
    fn send(&mut self, data: &[u8], timeout: Option<Duration>) -> Result<u64, Error> {
        let answer = self
            .writer
            .write(data)
            .and_then(|()| self.writer.flush_remote(timeout));
        self.failed = answer.is_err();
        let total = answer?;
        let written = total.saturating_sub(self.acknowledged);
        self.acknowledged = total;
        self.used = Instant::now();
        Ok(written)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // The node has closed the file once it answers, so what the caller does next to the file comes after. Nothing
        // is lost when it does not answer: each write was acknowledged.
        if !self.failed && self.link.is_up() {
            let _ = self.writer.finish(Some(self.close_wait));
        }
    }
}

/// The handles of one environment that keep a stream open, the least recently used first. A stream takes one of the
/// node's transfers and one of the link's streams while nobody reads or writes, so there is a most of them.
#[derive(Debug, Default)]
pub(crate) struct Kept(Mutex<VecDeque<Weak<Mutex<State>>>>);

impl Kept {
    /// Notes that `state` keeps a stream and closes those of the handles past `most`.
    fn note(&self, state: &Arc<Mutex<State>>, most: u64) {
        let this = Arc::downgrade(state);
        let most = usize::try_from(most).unwrap_or(usize::MAX);
        let mut handles = lock(&self.0);
        handles.retain(|other| other.strong_count() > 0 && !other.ptr_eq(&this));
        handles.push_back(this);
        let past = handles.len().saturating_sub(most);
        let past: Vec<_> = handles.drain(..past).collect();
        drop(handles);
        for handle in past {
            close(&handle);
        }
    }

    /// Closes every stream kept: whether there was one.
    pub(crate) fn release(&self) -> bool {
        let handles: Vec<_> = lock(&self.0).drain(..).collect();
        handles.iter().filter(|handle| close(handle)).count() > 0
    }
}

/// Closes the streams a handle keeps; its next call opens another where it goes on.
fn close(handle: &Weak<Mutex<State>>) -> bool {
    let Some(state) = handle.upgrade() else {
        return false;
    };
    let mut held = lock(&state);
    let read = held.read.as_mut().and_then(|read| read.stream.take());
    let write = held.write.as_mut().and_then(|write| write.stream.take());
    // The end of a stream waits for the node, so not with the handle's state held.
    drop(held);
    read.is_some() || write.is_some()
}

/// A file on the node.
#[derive(Debug)]
pub(crate) struct Remote {
    core: Arc<Core>,
    path: String,
    read: bool,
    write: bool,
    append: bool,
    state: Arc<Mutex<State>>,
}

impl Remote {
    pub(crate) fn open(
        core: &Arc<Core>,
        path: String,
        options: &OpenModel,
    ) -> Result<Object<dyn File>, ProviderError> {
        if !options.read && !options.write && !options.append {
            return Err(invalid("a file is opened to read, to write or to append"));
        }
        let write = options.write || options.append;
        if (options.create || options.create_new || options.truncate) && !write {
            return Err(invalid(
                "creating or truncating a file needs it opened to write",
            ));
        }
        let file = Self {
            core: Arc::clone(core),
            path,
            read: options.read,
            write,
            append: options.append,
            state: Arc::default(),
        };
        if options.create_new || options.create {
            // `create` is an append of nothing, which makes the file when it is not there and keeps what is.
            let mode = if options.create_new {
                WriteMode::Create
            } else {
                WriteMode::Append
            };
            // A node whose system has no permission bits creates the file with its own defaults.
            let file_mode = options
                .mode
                .filter(|_| core.info().is_ok_and(|info| info.filesystem.unix_modes));
            file.put(mode, file_mode, &[])?;
        } else {
            let metadata = file.core.call(|fs| fs.stat(&file.path, true))?;
            if metadata.kind == FileKind::Directory {
                return Err(failure(word::IS_A_DIRECTORY, "that is a directory"));
            }
        }
        if options.truncate {
            file.set_len(0)?;
        }
        Ok(file.into_object())
    }

    fn timeout(&self) -> Option<Duration> {
        Some(self.core.settings.transfer_timeout.get())
    }

    /// Opens a file stream. A node that runs as many transfers as it allows may be running those this environment's
    /// handles keep, so they are closed and it is asked again.
    fn stream<T>(
        &self,
        attempt: impl Fn(&dyn Open) -> Result<T, Error>,
    ) -> Result<(T, Arc<dyn Open>), ProviderError> {
        let began = Instant::now();
        let mut closed = false;
        loop {
            let link = self.core.files_link()?;
            match self.core.retried(&*link, |link| attempt(link)) {
                Ok(stream) => return Ok((stream, link)),
                Err(error) if error.status == Status::GUATIAO_ERR_BUSY => {
                    closed |= self.core.kept.release();
                    if !closed || began.elapsed() >= self.core.settings.open_retry.get() {
                        return Err(error);
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn writer(
        &self,
        mode: WriteMode,
        file_mode: Option<u32>,
    ) -> Result<(Writer, Arc<dyn Open>), ProviderError> {
        let mut request = WriteRequest::replace(&self.path);
        request.mode = mode;
        request.file_mode = file_mode;
        request.hashes = Some(Vec::new());
        self.stream(|link| Writer::start(link, &request, self.timeout()))
    }

    /// One write stream of `mode`, carrying `data`, begun and ended here.
    fn put(
        &self,
        mode: WriteMode,
        file_mode: Option<u32>,
        data: &[u8],
    ) -> Result<u64, ProviderError> {
        let (writer, _) = self.writer(mode, file_mode)?;
        if !data.is_empty() {
            writer.write(data).map_err(|error| provider_error(&error))?;
        }
        let done = writer
            .finish(self.timeout())
            .map_err(|error| provider_error(&error))?;
        Ok(done.written)
    }

    const fn mode_at(&self, offset: u64) -> WriteMode {
        if self.append {
            WriteMode::Append
        } else {
            WriteMode::At { offset }
        }
    }

    /// Writes `data` at `offset`, going on from `last` when it ended there: what was written, and where that ends.
    fn write_from(
        &self,
        last: Option<Writing>,
        offset: u64,
        data: &[u8],
    ) -> Result<(u64, Writing), ProviderError> {
        let ended = |written: u64, stream| {
            let next = offset.saturating_add(written);
            (written, Writing { next, stream })
        };
        let goes_on = |last: &Writing| self.append || last.next == offset;
        let Some(last) = last.filter(goes_on).filter(|_| self.keeps_streams()) else {
            let written = self.put(self.mode_at(offset), None, data)?;
            return Ok(ended(written, None));
        };
        if let Some(mut stream) = last.stream
            && stream.link.is_up()
            && (!self.append || stream.used.elapsed() < APPEND_AGAIN)
        {
            match stream.send(data, self.timeout()) {
                Ok(written) => return Ok(ended(written, Some(stream))),
                Err(error) if self.append || timed_out(&error) => {
                    return Err(provider_error(&error));
                }
                // The node may have ended a stream nobody wrote to for long. The same bytes go to the same place, so
                // they are sent again; a failure of the file itself comes back on the new stream.
                Err(_) => {}
            }
        }
        let (writer, link) = self.writer(self.mode_at(offset), None)?;
        let mut stream = Stream {
            writer,
            link,
            acknowledged: 0,
            used: Instant::now(),
            failed: false,
            close_wait: self.core.settings.call_timeout.get(),
        };
        let written = stream
            .send(data, self.timeout())
            .map_err(|error| provider_error(&error))?;
        Ok(ended(written, Some(stream)))
    }

    fn keeps_streams(&self) -> bool {
        self.core.settings.kept_streams > 0
    }

    /// Asks for the file from `offset`: to its end over a stream that stays open when `goes_on`, else for `wanted` bytes
    /// and the read-ahead, all of which are here when this returns.
    fn read_from(
        &self,
        offset: u64,
        wanted: usize,
        goes_on: bool,
    ) -> Result<Reading, ProviderError> {
        let ahead = self.core.settings.read_ahead;
        let stays = goes_on && ahead > 0 && self.keeps_streams();
        let mut request = ReadRequest::whole(&self.path);
        request.offset = offset;
        request.length = (!stays).then(|| (wanted as u64).saturating_add(ahead));
        let (stream, _) = self.stream(|link| Reader::start(link, &request, self.timeout()))?;
        let header = stream.header();
        let to_end = offset.saturating_add(header.length) >= header.size;
        if stays && header.length > 0 {
            return Ok(Reading {
                start: offset,
                bytes: Vec::new(),
                stream: Some(stream),
                left: header.length,
                to_end,
            });
        }
        let bytes = stream
            .read_to_end(self.timeout())
            .map_err(|error| provider_error(&error))?;
        Ok(Reading {
            start: offset,
            bytes,
            stream: None,
            left: 0,
            to_end,
        })
    }

    /// Reads at `offset` until `dst` is full or the file ends, going on from `last` when it reaches there: the bytes
    /// read, and what is kept for the next read.
    fn read_through(
        &self,
        last: Option<Reading>,
        offset: u64,
        dst: &mut [u8],
    ) -> Result<(u64, Option<Reading>), ProviderError> {
        let mut last = last.filter(|last| last.reaches(offset));
        let mut filled = 0;
        let mut opened_here = false;
        loop {
            if let Some(reading) = &mut last {
                match reading.fill(offset, dst, &mut filled, self.timeout()) {
                    Ok(()) => {
                        let at_end = reading.to_end && reading.left == 0;
                        // An end seen by an earlier call may have moved since: the file is asked again.
                        if filled == dst.len() || (at_end && (filled > 0 || opened_here)) {
                            return Ok((filled as u64, last));
                        }
                    }
                    Err(error) if opened_here || timed_out(&error) => {
                        return Err(provider_error(&error));
                    }
                    // An older stream may have ended for a reason that is not this read's (the node's idle limit, a
                    // file cut shorter): the file is asked again from here.
                    Err(_) => {}
                }
            }
            let at = offset + filled as u64;
            let goes_on = last.take().is_some();
            match self.read_from(at, dst.len() - filled, goes_on) {
                Ok(reading) => last = Some(reading),
                Err(error)
                    if at > 0
                        && agentic_host::files::failure_kind(&error) == Some(word::INVALID) =>
                {
                    // The node refuses an offset past the end as a bad request: that is the end of the file here.
                    if at >= self.core.call(|fs| fs.stat(&self.path, true))?.size {
                        return Ok((filled as u64, None));
                    }
                    return Err(error);
                }
                Err(error) => return Err(error),
            }
            opened_here = true;
        }
    }

    /// Notes a change this handle made, after which nothing read before it is kept.
    fn changed(&self, state: &mut State) -> Option<Reading> {
        state.changes += 1;
        state.read.take()
    }

    fn writable(&self) -> Result<(), ProviderError> {
        if self.write {
            Ok(())
        } else {
            Err(failure(word::DENIED, "the file is not open for writing"))
        }
    }
}

impl FileOffers for Remote {}

impl File for Remote {
    fn read_at(&self, offset: u64, dst: &mut [u8]) -> Result<u64, ProviderError> {
        if !self.read {
            return Err(failure(word::DENIED, "the file is not open for reading"));
        }
        if dst.is_empty() {
            return Ok(0);
        }
        // Taken out while it is used, so threads that read different places do not wait for each other.
        let (changes, last) = {
            let mut state = lock(&self.state);
            (state.changes, state.read.take())
        };
        let (count, reading) = self.read_through(last, offset, dst)?;
        let stays = reading.as_ref().is_some_and(|read| read.stream.is_some());
        let mut state = lock(&self.state);
        let let_go = if state.changes == changes {
            std::mem::replace(&mut state.read, reading)
        } else {
            reading
        };
        drop(state);
        drop(let_go);
        if stays {
            self.core
                .kept
                .note(&self.state, self.core.settings.kept_streams);
        }
        Ok(count)
    }

    fn write_at(&self, offset: u64, data: &[u8]) -> Result<u64, ProviderError> {
        self.writable()?;
        if data.is_empty() {
            return Ok(0);
        }
        let last = lock(&self.state).write.take();
        let outcome = self.write_from(last, offset, data);
        let mut state = lock(&self.state);
        let read = self.changed(&mut state);
        let (written, writing) = match outcome {
            Ok(done) => done,
            Err(error) => {
                drop(state);
                return Err(error);
            }
        };
        let stays = writing.stream.is_some();
        let write = state.write.replace(writing);
        drop(state);
        drop((read, write));
        if stays {
            self.core
                .kept
                .note(&self.state, self.core.settings.kept_streams);
        }
        Ok(written)
    }

    fn set_len(&self, len: u64) -> Result<(), ProviderError> {
        self.writable()?;
        let path = self.path.clone();
        let done = self.core.call(|fs| {
            fs.control()
                .call(
                    Call::Truncate { path, length: len },
                    Some(self.core.settings.call_timeout.get()),
                )
                .map(drop)
        });
        let read = self.changed(&mut lock(&self.state));
        drop(read);
        done
    }

    fn sync(&self) -> Result<(), ProviderError> {
        Err(unsupported(
            "the node has no operation that flushes a file to the medium",
        ))
    }

    fn stat(&self) -> Result<FileStat, ProviderError> {
        Ok(stat_of(&self.core.call(|fs| fs.stat(&self.path, true))?))
    }

    fn set_modified(&self, time: TimeModel) -> Result<(), ProviderError> {
        self.core
            .call(|fs| fs.set_times(&self.path, None, Some(timestamp_of(time))))
    }

    fn set_mode(&self, mode: u32) -> Result<(), ProviderError> {
        self.core.call(|fs| fs.set_mode(&self.path, mode))
    }
}
