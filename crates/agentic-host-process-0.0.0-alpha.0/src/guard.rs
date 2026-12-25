// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Ending a started program's process group when the host dies without ending it (Unix).
//!
//! A host that is killed cannot run any cleanup, and the kernel ends only what it is told to: a parent-death signal
//! (`PR_SET_PDEATHSIG`, `PROC_PDEATHSIG_CTL`) reaches the one child it was set on, never that child's descendants,
//! and macOS has none; a terminal's hangup reaches only the foreground group of a shell. So every program has a
//! guardian: a process that blocks reading a pipe only the host holds the write end of. When the host ends, the
//! kernel closes the write end, the guardian reads end-of-file and signals the program's process group. The
//! mechanism is the same on Linux, FreeBSD and macOS.
//!
//! The guardian is made between the fork and the exec of the program, so there is no moment in which the program
//! runs without one. It is a process forked from a process that has other threads, so it calls only system calls
//! and never allocates. It is a grandchild, so a program that waits for all its children never waits for it, and it
//! closes every descriptor but its pipe, so it holds no socket or pipe of the host. A process that left the group
//! is out of reach: it is ended only when the host ends the tree itself.
//!
//! The guardian is a member of the group, so the group's id is given to nobody while it is there, and it blocks
//! every signal, so one sent to the group that the program outlives does not end it.
//!
//! It ends when nothing is left to guard, which is not when the program ends: what the program started may go on in
//! the group. It sleeps until the program has ended (a pidfd on Linux, `EVFILT_PROC` on FreeBSD and macOS), then
//! looks at the group, at growing intervals while something is left. A signal to a group counts the sender, so for
//! one look it steps into a group of its own, asks whether the old one still exists, and steps back when it does:
//! see [`nothing_left`].

use core::ffi::c_void;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::OnceLock;

use libc::c_int;

use crate::words::OnHostDeath;

/// The name a guardian gives itself (`PR_SET_NAME`), by which a host that adopts it as process 1 recognises it when
/// it ends: nothing else is collected there. At most 15 bytes.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) const NAME: &str = "agentic-guard";
#[cfg(any(target_os = "linux", target_os = "android"))]
const NAME_C: &core::ffi::CStr = c"agentic-guard";

/// The pipe whose write end the host alone holds, and the read end each program's guardian waits on. Both ends
/// close on `exec`, so no program holds either.
struct Lifeline {
    read: OwnedFd,
    /// Held for the life of the process, so the kernel closes it when the process ends.
    _write: OwnedFd,
}

fn lifeline() -> io::Result<&'static Lifeline> {
    static LIFELINE: OnceLock<Lifeline> = OnceLock::new();
    if let Some(lifeline) = LIFELINE.get() {
        return Ok(lifeline);
    }
    let (read, write) = pipe()?;
    Ok(LIFELINE.get_or_init(|| Lifeline {
        read,
        _write: write,
    }))
}

/// A pipe whose ends close on `exec`. Apple's systems have no atomic way to ask for that, so a program started by
/// another thread between the two calls could keep an end open.
fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut ends: [c_int; 2] = [-1, -1];
    #[cfg(not(target_vendor = "apple"))]
    // SAFETY: `ends` has room for the two descriptors `pipe2` writes.
    let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) };
    #[cfg(target_vendor = "apple")]
    // SAFETY: `ends` has room for the two descriptors `pipe` writes.
    let made = unsafe { libc::pipe(ends.as_mut_ptr()) };
    if made != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call above made two open descriptors that nothing else owns.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    #[cfg(target_vendor = "apple")]
    for end in [&read, &write] {
        // SAFETY: `end` is an open descriptor.
        if unsafe { libc::fcntl(end.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok((read, write))
}

/// A function that makes a process as `fork` does.
///
/// # Safety
///
/// A caller is in a process that may fork: see `fork_guardian`.
type ForkFn = unsafe extern "C" fn() -> c_int;

/// `_Fork` where the C library has it (glibc 2.34, a dynamically linked musl 1.2.5, FreeBSD 13.1), else `fork`.
///
/// `_Fork` makes the process without running the `pthread_atfork` handlers, which POSIX does not allow in a process
/// forked from a multithreaded one to rely on: a handler of any linked library may wait on a lock that another
/// thread held at the fork. It is looked up here, before any fork, because a guardian's first fork happens where
/// nothing may be looked up.
fn fork_function() -> ForkFn {
    static FORK: OnceLock<ForkFn> = OnceLock::new();
    *FORK.get_or_init(|| {
        // SAFETY: a NUL-terminated name looked up in the running program and what it loaded.
        let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"_Fork".as_ptr()) };
        if found.is_null() {
            return libc::fork;
        }
        // SAFETY: a symbol named `_Fork` is `pid_t _Fork(void)`.
        unsafe { core::mem::transmute::<*mut c_void, ForkFn>(found) }
    })
}

/// How long a guardian waits, in milliseconds, between its first two looks at a group whose program has ended; each
/// wait after that is twice as long, up to [`LONGEST_PAUSE`].
const FIRST_PAUSE: c_int = 1;
/// The longest wait between two looks: how long a guardian may outlive the last process of its group.
const LONGEST_PAUSE: c_int = 1000;

/// What a guardian needs that is looked up before any fork.
#[derive(Clone, Copy)]
struct Calls {
    fork: ForkFn,
    #[cfg(target_os = "android")]
    pidfd_open: Option<PidfdOpenFn>,
}

impl Calls {
    fn look_up() -> Self {
        Self {
            fork: fork_function(),
            #[cfg(target_os = "android")]
            pidfd_open: pidfd_open_function(),
        }
    }
}

/// `pidfd_open` as Android's C library declares it.
#[cfg(target_os = "android")]
type PidfdOpenFn = unsafe extern "C" fn(libc::pid_t, libc::c_uint) -> c_int;

/// `pidfd_open` where Android's C library has it. The filter an app runs under kills a process that makes a system
/// call unknown to that C library, so the bare call cannot be tried.
#[cfg(target_os = "android")]
fn pidfd_open_function() -> Option<PidfdOpenFn> {
    static OPEN: OnceLock<Option<PidfdOpenFn>> = OnceLock::new();
    *OPEN.get_or_init(|| {
        // SAFETY: a NUL-terminated name looked up in the running program and what it loaded.
        let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"pidfd_open".as_ptr()) };
        if found.is_null() {
            return None;
        }
        // SAFETY: a symbol named `pidfd_open` is `int pidfd_open(pid_t, unsigned int)`.
        Some(unsafe { core::mem::transmute::<*mut c_void, PidfdOpenFn>(found) })
    })
}

/// The signal a guardian sends, or `None` for a host that leaves its programs running.
fn signal(on_death: OnHostDeath) -> Option<c_int> {
    match on_death {
        OnHostDeath::Kill => Some(libc::SIGKILL),
        OnHostDeath::Term => Some(libc::SIGTERM),
        OnHostDeath::Leave => None,
    }
}

/// Makes `command`'s child lead a process group of its own and, unless `on_death` is [`OnHostDeath::Leave`], gives
/// it a guardian that signals that group when this process dies, and that ends once no process of the group is left.
///
/// Call it once, before the program is started; it adds to what `pre_exec` and `process_group` already did on the
/// command.
///
/// # Errors
///
/// When the guardian's pipe cannot be made; a guardian that cannot be forked makes the start itself fail.
pub fn on_host_death(command: &mut Command, on_death: OnHostDeath) -> io::Result<()> {
    command.process_group(0);
    let Some(signal) = signal(on_death) else {
        return Ok(());
    };
    let read = lifeline()?.read.as_raw_fd();
    let calls = Calls::look_up();
    // SAFETY: the closure runs in the forked child before `exec` and calls only functions that are safe there:
    // system calls, and no allocation or lock (see `fork_guardian`).
    unsafe {
        command.pre_exec(move || {
            lead_own_group()?;
            fork_guardian(calls, read, signal)
        });
    }
    Ok(())
}

/// Makes `command`'s child start with `SIGINT`, `SIGQUIT` and `SIGHUP` at their default action: a host started with
/// `&` or `nohup` has them ignored, and an ignored signal stays ignored across `exec`, so a program would never see
/// an `interrupt` or a `quit`. Runs between the fork and the exec, so it calls only `signal`.
pub fn reset_signals(command: &mut Command) {
    // SAFETY: the closure runs in the forked child before `exec` and calls only `signal`, which is safe there.
    unsafe {
        command.pre_exec(|| {
            for number in [libc::SIGINT, libc::SIGQUIT, libc::SIGHUP] {
                if libc::signal(number, libc::SIG_DFL) == libc::SIG_ERR {
                    return Err(io::Error::from_raw_os_error(libc::EINVAL));
                }
            }
            Ok(())
        });
    }
}

/// An error unless this process leads a process group of its own: the guardian would signal the host's group
/// otherwise.
fn lead_own_group() -> io::Result<()> {
    // SAFETY: both calls take no arguments and cannot fail.
    if unsafe { libc::getpgrp() != libc::getpid() } {
        return Err(io::Error::from_raw_os_error(libc::EINVAL));
    }
    Ok(())
}

/// Starts a guardian with every signal blocked, and leaves this process's own signal mask as it was.
///
/// Runs in the child between `fork` and `exec`. The mask is set before the forks: a signal to the group could end a
/// guardian that had yet to set its own.
fn fork_guardian(calls: Calls, read: c_int, signal: c_int) -> io::Result<()> {
    // SAFETY: a signal set is plain data, which `sigfillset` and `sigprocmask` fill; both may be called here, and
    // this process has one thread.
    let before = unsafe {
        let mut every: libc::sigset_t = core::mem::zeroed();
        let mut before: libc::sigset_t = core::mem::zeroed();
        libc::sigfillset(&raw mut every);
        if libc::sigprocmask(libc::SIG_SETMASK, &raw const every, &raw mut before) != 0 {
            return Err(io::Error::last_os_error());
        }
        before
    };
    let made = fork_twice(calls, read, signal);
    // SAFETY: `before` is the mask the call above filled in.
    if unsafe { libc::sigprocmask(libc::SIG_SETMASK, &raw const before, core::ptr::null_mut()) }
        != 0
    {
        return Err(io::Error::last_os_error());
    }
    made
}

/// Starts a guardian as a grandchild of this process and waits for the process in between.
fn fork_twice(calls: Calls, read: c_int, signal: c_int) -> io::Result<()> {
    // SAFETY: a fork in a process that may have other threads: the new process calls only system calls
    // (`guardian`), never the allocator or a lock another thread may have held.
    let first = unsafe { (calls.fork)() };
    if first < 0 {
        return Err(io::Error::last_os_error());
    }
    if first == 0 {
        // SAFETY: as above; the intermediate process only forks and exits.
        let second = unsafe { (calls.fork)() };
        if second == 0 {
            // SAFETY: `read` is a pipe read end open in this process, which was forked from the process whose
            // group the guardian signals.
            unsafe { guardian(calls, read, signal) }
        }
        // SAFETY: `_exit` ends the intermediate process without running the parent's exit code.
        unsafe { libc::_exit(i32::from(second < 0)) }
    }
    let mut status: c_int = 0;
    loop {
        // SAFETY: `first` is this process's child and `status` is a valid place for the result.
        let waited = unsafe { libc::waitpid(first, &raw mut status, 0) };
        if waited == first {
            break;
        }
        match io::Error::last_os_error().raw_os_error() {
            Some(libc::EINTR) => {}
            // `SIGCHLD` is ignored in this process: the child is gone and its status with it.
            Some(libc::ECHILD) => return Ok(()),
            error => return Err(io::Error::from_raw_os_error(error.unwrap_or(libc::EIO))),
        }
    }
    if libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(libc::EAGAIN))
    }
}

/// What a guardian's wait ended with.
enum Woke {
    /// The pipe's write end closed: the host ended.
    HostEnded,
    /// The program, the group's leader, ended.
    LeaderEnded,
    /// The time is up, or the wait was interrupted.
    Look,
}

/// The guardian: closes everything but `read`, then waits for the end of `read`, upon which it signals its process
/// group, or for the group to have no other process, upon which it just ends.
///
/// # Safety
///
/// Called only in a process forked from the one whose process group is to be signalled, with `read` open, and never
/// returns. It makes only system calls.
unsafe fn guardian(calls: Calls, read: c_int, signal: c_int) -> ! {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    // SAFETY: `NAME_C` is a NUL-terminated string that outlives the call; the remaining arguments are unused.
    unsafe {
        libc::prctl(libc::PR_SET_NAME, NAME_C.as_ptr(), 0, 0, 0);
    }
    // SAFETY: this process ends with `_exit` below and uses no descriptor opened before but `read` until then.
    unsafe { close_all_but(read) };
    // SAFETY: `getpgrp` takes no arguments and cannot fail.
    let group = unsafe { libc::getpgrp() };
    // `None` also when the program has already ended and been collected.
    let mut leader = watch_exit(calls, group);
    let mut pause = FIRST_PAUSE;
    loop {
        if leader.is_none() && nothing_left(group) {
            break;
        }
        match wait(read, leader, if leader.is_some() { -1 } else { pause }) {
            Woke::HostEnded => {
                // SAFETY: `kill` takes two integers; a negative id names a process group, whose id is still this
                // one's: this process is in it.
                unsafe { libc::kill(-group, signal) };
                break;
            }
            Woke::LeaderEnded => {
                if let Some(watch) = leader.take() {
                    // SAFETY: `watch` is a descriptor this process opened and no longer uses.
                    unsafe { libc::close(watch) };
                }
            }
            Woke::Look if leader.is_none() => pause = (pause * 2).min(LONGEST_PAUSE),
            Woke::Look => {}
        }
    }
    // SAFETY: `_exit` takes a status and never returns.
    unsafe { libc::_exit(0) }
}

/// Waits up to `timeout` milliseconds (-1: for as long as it takes) for the end of `read` or for `leader`, a
/// descriptor of [`watch_exit`], to say that its process ended.
fn wait(read: c_int, leader: Option<c_int>, timeout: c_int) -> Woke {
    let entry = |fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let mut waits = [entry(read), entry(leader.unwrap_or(-1))];
    // SAFETY: `waits` holds the two entries it is said to hold.
    let ready = unsafe { libc::poll(waits.as_mut_ptr(), 2, timeout) };
    let interrupted = || io::Error::last_os_error().raw_os_error() == Some(libc::EINTR);
    if ready < 0 && interrupted() {
        return Woke::Look;
    }
    // Where `poll` itself fails, the pipe alone is waited for.
    if ready < 0 || waits[0].revents != 0 {
        let mut byte = 0_u8;
        // SAFETY: `byte` is one valid byte and `read` is open. Nothing is ever written: the read ends with the host.
        while unsafe { libc::read(read, (&raw mut byte).cast(), 1) } < 0 && interrupted() {}
        return Woke::HostEnded;
    }
    if waits[1].revents != 0 {
        return Woke::LeaderEnded;
    }
    Woke::Look
}

/// A descriptor that `poll` finds readable once the process `pid` has ended, or `None` when it is gone or the system
/// has no such descriptor.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn watch_exit(calls: Calls, pid: libc::pid_t) -> Option<c_int> {
    #[cfg(target_os = "android")]
    // SAFETY: `pidfd_open` takes a process ID and a flag word.
    let watch = unsafe { calls.pidfd_open?(pid, 0) };
    #[cfg(not(target_os = "android"))]
    let watch = {
        let _ = calls;
        // SAFETY: as above.
        c_int::try_from(unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) }).unwrap_or(-1)
    };
    (watch >= 0).then_some(watch)
}

/// As on Linux, but a kernel queue with one event: the end of `pid`.
#[cfg(any(target_os = "freebsd", target_vendor = "apple"))]
fn watch_exit(_: Calls, pid: libc::pid_t) -> Option<c_int> {
    // SAFETY: `kqueue` takes no arguments.
    let queue = unsafe { libc::kqueue() };
    if queue < 0 {
        return None;
    }
    // SAFETY: a `kevent` is plain data.
    let mut event: libc::kevent = unsafe { core::mem::zeroed() };
    event.ident = libc::uintptr_t::try_from(pid).unwrap_or(0);
    event.filter = libc::EVFILT_PROC;
    event.flags = libc::EV_ADD;
    event.fflags = libc::NOTE_EXIT;
    // SAFETY: one event is read from `event`, none is written, and there is no time limit to read.
    let added = unsafe {
        libc::kevent(
            queue,
            &raw const event,
            1,
            core::ptr::null_mut(),
            0,
            core::ptr::null(),
        )
    };
    if added == 0 {
        return Some(queue);
    }
    // SAFETY: `queue` was opened above.
    unsafe { libc::close(queue) };
    None
}

/// A system with neither: the guardian looks at the group from the start.
#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "freebsd",
    target_vendor = "apple"
)))]
fn watch_exit(_: Calls, _: libc::pid_t) -> Option<c_int> {
    None
}

/// Whether a process, or for a negative `id` a process group, exists; one this process may not signal does.
fn exists(id: libc::pid_t) -> bool {
    // SAFETY: `kill` takes two integers; signal 0 is sent to nobody.
    let sent = unsafe { libc::kill(id, 0) };
    sent == 0 || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// Whether this process is alone in `group`, whose id is that of the program that led it. Once it is, nothing can
/// join the group, and this process has left it.
///
/// The program counts until its parent has collected it, and any other process of the group until its own has. The
/// system answers for the whole group at once, so a process that is starting another cannot hide it.
///
/// For the time of two system calls nothing but the processes that are left keeps the group's id from being given
/// to another process. If the last of them ends just then and a new process gets the id and leads a group, that
/// process exists while the program does not: the group is not the program's, and there is nothing left to guard.
fn nothing_left(group: libc::pid_t) -> bool {
    if exists(group) {
        return false;
    }
    // SAFETY: `setpgid` takes two integers; 0 is this process and its own id.
    if unsafe { libc::setpgid(0, 0) } != 0 {
        return false;
    }
    if !exists(-group) {
        return true;
    }
    // This fails only when the group has just ended, which the next look finds, or is in another session, which the
    // program's group is not. Until then the group is signalled by its id as before.
    // SAFETY: as above.
    unsafe { libc::setpgid(0, group) };
    exists(group)
}

/// Closes every descriptor but `keep`, so the guardian holds no pipe, socket or file of the host: a connection the
/// guardian held would not close when the host closed it.
///
/// # Safety
///
/// Only in a process that ends with `_exit` and uses no descriptor but `keep` afterwards: every descriptor of the
/// process is closed, including those an `OwnedFd` elsewhere owns.
unsafe fn close_all_but(keep: c_int) {
    let below = u32::try_from(keep).unwrap_or(0);
    let mut closed = true;
    if below > 0 {
        // SAFETY: the caller's contract.
        closed &= unsafe { close_range(0, below - 1) };
    }
    // SAFETY: the caller's contract.
    closed &= unsafe { close_range(below + 1, u32::MAX) };
    if closed {
        return;
    }
    // The system has no `close_range`: close one by one up to the descriptor limit.
    // SAFETY: `rlimit` is plain data and `getrlimit` fills it.
    let limit = unsafe {
        let mut limit: libc::rlimit = core::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) == 0 {
            limit.rlim_cur
        } else {
            1024
        }
    };
    // An unlimited soft limit is the kernel's own per-process maximum.
    let top = if limit == libc::RLIM_INFINITY {
        1 << 20
    } else {
        i64::try_from(limit).unwrap_or(1 << 20)
    };
    for fd in 0..top {
        if fd != i64::from(keep) {
            // SAFETY: closing a descriptor that may not be open is harmless here: nothing else in this process
            // uses one.
            unsafe { libc::close(c_int::try_from(fd).unwrap_or(c_int::MAX)) };
        }
    }
}

/// Closes the descriptors `first` to `last`; whether the system call exists and worked.
///
/// # Safety
///
/// As [`close_all_but`]: no descriptor in the range is used afterwards.
unsafe fn close_range(first: u32, last: u32) -> bool {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    // SAFETY: `close_range` takes two numbers and a flag word and touches only this process's descriptors.
    let result = unsafe { libc::syscall(libc::SYS_close_range, first, last, 0) };
    #[cfg(target_os = "freebsd")]
    // SAFETY: as above.
    let result = i64::from(unsafe { libc::close_range(first, last, 0) });
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd")))]
    let result = {
        let _ = (first, last);
        -1_i64
    };
    result == 0
}

/// Collects `pid`, a child of this process, if it has ended; whether it did.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) fn collect_ended(pid: i32) -> bool {
    let mut status: c_int = 0;
    // SAFETY: `status` is a valid place for the result; `WNOHANG` makes the call return at once.
    unsafe { libc::waitpid(pid, &raw mut status, libc::WNOHANG) == pid }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use core::cell::Cell;
    use core::sync::atomic::{AtomicI32, Ordering};
    use core::time::Duration;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::process::Command;
    use std::sync::Once;
    use std::time::Instant;

    use super::*;
    use crate::reap::{ended_guardians, sweep};
    use crate::unix::ProcessTree;

    /// A process that adopts orphans, as process 1 does, collects the guardians that ended and nothing else.
    #[test]
    fn an_adopted_guardian_that_ended_is_collected_by_the_sweep() {
        // SAFETY: `prctl` with `PR_SET_CHILD_SUBREAPER` takes one integer and no pointer.
        let set = unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) };
        assert_eq!(set, 0, "this process cannot adopt orphans");
        let me = std::process::id();
        let mut command = Command::new("sleep");
        command.arg("30");
        on_host_death(&mut command, OnHostDeath::Kill).expect("a guardian");
        let mut child = command.spawn().expect("sleep starts");
        ProcessTree::of(Some(child.id()), 3)
            .expect("a tree")
            .kill(true)
            .expect("the program ends");
        child.wait().expect("it is collected");
        let until = Instant::now() + Duration::from_secs(10);
        while ended_guardians(me).is_empty() {
            assert!(
                Instant::now() < until,
                "the ended guardian never became this process's zombie"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(sweep(me) >= 1);
        assert!(ended_guardians(me).is_empty());
    }

    thread_local! {
        /// Whether forks made by this thread are counted.
        static COUNTING: Cell<bool> = const { Cell::new(false) };
    }
    static COUNT_FD: AtomicI32 = AtomicI32::new(-1);

    /// Runs in the child of every fork: one byte down the pipe when this thread was counting.
    extern "C" fn in_child() {
        if COUNTING.with(Cell::get) {
            // SAFETY: a write of one byte to an open descriptor, which is allowed in a forked child.
            unsafe { libc::write(COUNT_FD.load(Ordering::Relaxed), b"x".as_ptr().cast(), 1) };
        }
    }

    /// How many times a child handler ran for one start of a program through `pre_exec`, with a guardian or with a
    /// closure that does nothing.
    fn handlers_for(guardian: bool) -> usize {
        let mut ends: [c_int; 2] = [-1, -1];
        // SAFETY: `ends` has room for the two descriptors the call writes.
        let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) };
        assert_eq!(made, 0, "a pipe");
        // SAFETY: the call made two open descriptors that nothing else owns.
        let (read, write) = unsafe {
            (
                std::fs::File::from_raw_fd(ends[0]),
                std::fs::File::from_raw_fd(ends[1]),
            )
        };
        COUNT_FD.store(write.as_raw_fd(), Ordering::Relaxed);
        static REGISTER: Once = Once::new();
        REGISTER.call_once(|| {
            // SAFETY: the handler only writes to a descriptor.
            assert_eq!(
                unsafe { libc::pthread_atfork(None, None, Some(in_child)) },
                0
            );
        });
        let mut command = Command::new("true");
        if guardian {
            on_host_death(&mut command, OnHostDeath::Kill).expect("a guardian");
        } else {
            command.process_group(0);
            // SAFETY: a closure that makes no call.
            unsafe { command.pre_exec(|| Ok(())) };
        }
        COUNTING.with(|counting| counting.set(true));
        let started = command.spawn();
        COUNTING.with(|counting| counting.set(false));
        started
            .expect("the program starts")
            .wait()
            .expect("it ends");
        // The guardian's own process may still be starting.
        std::thread::sleep(Duration::from_millis(300));
        let mut count = 0;
        let mut byte = [0_u8; 1];
        while std::io::Read::read(&mut &read, &mut byte).is_ok_and(|read| read > 0) {
            count += 1;
        }
        COUNT_FD.store(-1, Ordering::Relaxed);
        drop(write);
        count
    }

    #[test]
    fn a_guardian_is_made_without_running_the_fork_handlers_again() {
        if fork_function() as usize == libc::fork as ForkFn as usize {
            eprintln!("SKIPPED: this C library has no _Fork");
            return;
        }
        let plain = handlers_for(false);
        assert!(plain > 0, "the handler was not seen on the start itself");
        assert_eq!(
            handlers_for(true),
            plain,
            "the guardian's two forks ran the handlers of the process"
        );
    }
}
