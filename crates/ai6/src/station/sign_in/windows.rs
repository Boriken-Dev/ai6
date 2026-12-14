//! Standard input's echo off on a Windows console, for the secrets a sign-in asks for.

#![allow(unsafe_code)]

use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Console::{
    ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, SetConsoleMode,
};

use super::Hidden;

/// Clears `ENABLE_ECHO_INPUT` on the console standard input is, and puts the mode back when the guard drops. Standard
/// input that is no console (a pipe, a file) is left as it is.
pub(super) fn hide_echo() -> Hidden {
    // SAFETY: the handle is the process's own standard input, which `GetConsoleMode` and `SetConsoleMode` only read and
    // set the mode of; neither keeps the handle or a pointer past the call.
    unsafe {
        let handle = GetStdHandle(STD_INPUT_HANDLE);
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Hidden::shown();
        }
        let mut mode = 0;
        if GetConsoleMode(handle, &mut mode) == 0 {
            return Hidden::shown();
        }
        if SetConsoleMode(handle, mode & !ENABLE_ECHO_INPUT) == 0 {
            return Hidden::shown();
        }
        // A handle is a pointer, which is no `Send`; the standard input handle outlives this guard.
        let saved = handle as usize;
        Hidden::restoring(Box::new(move || {
            // SAFETY: as above; the mode is the one read before it was changed.
            unsafe {
                SetConsoleMode(saved as HANDLE, mode);
            }
        }))
    }
}
