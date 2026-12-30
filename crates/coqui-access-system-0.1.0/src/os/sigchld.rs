//! SIGCHLD around the PAM calls under way in this process.
//!
//! Linux-PAM's `pam_unix` sets the signal to its default while its helper runs and then puts back
//! what it found, so of two calls that overlap the last can put back the default the first had
//! set. The host's own disposition is noted here before the first call and put back after the
//! last.
//!
//! The only Unix file of this crate that holds `unsafe`: each block is one `sigaction` call.

use core::mem::MaybeUninit;
use core::ptr;
use std::sync::{Mutex, MutexGuard, PoisonError};

struct UnderWay {
    calls: usize,
    /// What the host had when the first of these calls came in.
    before: Option<libc::sigaction>,
}

static UNDER_WAY: Mutex<UnderWay> = Mutex::new(UnderWay {
    calls: 0,
    before: None,
});

/// Held only to count: never while PAM runs, which can take seconds.
fn under_way() -> MutexGuard<'static, UnderWay> {
    UNDER_WAY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A PAM call under way, from here to its drop.
#[derive(Debug)]
pub(super) struct Call(());

impl Call {
    pub(super) fn begin() -> Self {
        let mut under_way = under_way();
        if under_way.calls == 0 {
            under_way.before = disposition();
        }
        under_way.calls += 1;
        Self(())
    }
}

impl Drop for Call {
    /// The last to leave puts the host's disposition back when the default stands in its place.
    /// Not before: the host's handler could collect the helper of a call still under way.
    fn drop(&mut self) {
        let mut under_way = under_way();
        under_way.calls -= 1;
        if under_way.calls > 0 {
            return;
        }
        if let Some(before) = under_way.before.take()
            && !is_default(&before)
            && disposition().is_some_and(|stands| is_default(&stands))
        {
            restore(&before);
        }
    }
}

fn is_default(action: &libc::sigaction) -> bool {
    action.sa_sigaction == libc::SIG_DFL
}

fn disposition() -> Option<libc::sigaction> {
    let mut found = MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: with a null new action the call only writes the current one to `found`.
    let read = unsafe { libc::sigaction(libc::SIGCHLD, ptr::null(), found.as_mut_ptr()) };
    // SAFETY: `sigaction` is plain data, valid when zeroed, and written when the call succeeded.
    (read == 0).then(|| unsafe { found.assume_init() })
}

fn restore(action: &libc::sigaction) {
    // SAFETY: `action` is what the system gave for this signal; nothing is written back.
    unsafe { libc::sigaction(libc::SIGCHLD, action, ptr::null_mut()) };
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;
    use std::thread;

    use super::*;

    extern "C" fn on_child(_signal: libc::c_int) {}

    fn set(handler: libc::sighandler_t) {
        // SAFETY: the default, or a handler that does nothing.
        unsafe { libc::signal(libc::SIGCHLD, handler) };
    }

    fn stands() -> libc::sighandler_t {
        disposition().unwrap().sa_sigaction
    }

    /// One test for all of it, because the signal belongs to the whole process.
    #[test]
    fn the_last_call_to_leave_puts_the_hosts_handler_back() {
        let handler = on_child as extern "C" fn(libc::c_int) as libc::sighandler_t;
        set(handler);

        // What pam_unix does on two threads, in the order that loses the handler: both have
        // read and set before either puts back, and the second puts back last.
        let turn = Barrier::new(2);
        thread::scope(|scope| {
            scope.spawn(|| {
                let call = Call::begin();
                let found = stands();
                set(libc::SIG_DFL);
                turn.wait(); // the second reads the default
                turn.wait();
                set(found);
                turn.wait(); // the second puts the default back
                turn.wait();
                assert_eq!(stands(), libc::SIG_DFL);
                drop(call);
                assert_eq!(stands(), libc::SIG_DFL, "a call is still under way");
                turn.wait();
            });
            scope.spawn(|| {
                turn.wait();
                let call = Call::begin();
                let found = stands();
                set(libc::SIG_DFL);
                turn.wait();
                turn.wait();
                set(found);
                turn.wait();
                turn.wait();
                drop(call);
            });
        });
        assert_eq!(stands(), handler, "the last call put it back");

        // A handler the host sets meanwhile is the host's, and a default it had stays.
        let call = Call::begin();
        set(libc::SIG_IGN);
        drop(call);
        assert_eq!(stands(), libc::SIG_IGN);
        set(libc::SIG_DFL);
        drop(Call::begin());
        assert_eq!(stands(), libc::SIG_DFL);
    }
}
