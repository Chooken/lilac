//! Ctrl+C while `lilac` waits for a program that it started, and the one place
//! that is `unsafe` for it. Windows ends every program of a terminal then, so
//! `lilac profile` would be gone before the profiled program has told anything.
//! Elsewhere `lilac` lets that program take its place, and nothing is needed.

#![allow(unsafe_code)]

/// As long as one is there, Ctrl+C doesn't end this program on Windows. Those
/// that it starts get it as ever.
#[must_use = "Ctrl+C is only held back until this is dropped"]
#[derive(Debug)]
pub struct HeldInterrupts(());

impl HeldInterrupts {
    pub fn hold() -> Self {
        #[cfg(windows)]
        windows::set_handler(true);
        Self(())
    }
}

impl Drop for HeldInterrupts {
    fn drop(&mut self) {
        #[cfg(windows)]
        windows::set_handler(false);
    }
}

#[cfg(windows)]
mod windows {
    type Handler = extern "system" fn(u32) -> i32;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<Handler>, add: i32) -> i32;
    }

    /// Windows calls it on a thread of its own: 0 is Ctrl+C, 1 Ctrl+Break. For a
    /// closed terminal it says no, and the program ends.
    pub(super) extern "system" fn is_handled(kind: u32) -> i32 {
        i32::from(kind <= 1)
    }

    /// A handler, and not the call without one that has Ctrl+C ignored: programs
    /// that are started then would ignore it too.
    pub(super) fn set_handler(add: bool) {
        // SAFETY: the function is there as long as this program, and may be called
        // on any thread at any time: it touches nothing.
        unsafe { SetConsoleCtrlHandler(Some(is_handled), i32::from(add)) };
    }
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn it_answers_for_ctrl_c_alone() {
        let answers = [0, 1, 2, 5, 6].map(|kind| super::windows::is_handled(kind));
        assert_eq!(answers, [1, 1, 0, 0, 0]);
    }
}
