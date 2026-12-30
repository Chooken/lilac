//! The compiler as a shared library for C (`include/lilac_compiler.h` says how it is used):
//! `lilac_lsp`'s [`Workspace`] behind five functions, one that reads code without any, and
//! the one that frees what they return.
//!
//! C sees a workspace as a number and never as an address. So a closed one is only
//! unknown, whoever still asks for it, and the functions with something unsafe in them are
//! those that are given text. A panic would end the program at the border, so each function
//! catches its own ([`caught`]).

#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::{c_char, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use lilac_lsp::trees::{self, Loose};
use lilac_lsp::workspace::Workspace;

/// The open workspaces by their numbers.
static OPEN: Mutex<BTreeMap<u64, Arc<Workspace>>> = Mutex::new(BTreeMap::new());

/// The last number given. None is given twice.
static LAST: AtomicU64 = AtomicU64::new(0);

/// Raised when what is in the header changes.
const VERSION: u32 = 5;

/// Has the system's allocator give back the memory that it holds and nobody uses. After a check that is as
/// much again as what is used, and it would keep that until the program ends.
fn give_back() {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct OptimizeResources {
            version: u32,
            flags: u32,
        }
        const OPTIMIZE_RESOURCES: u32 = 3;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetProcessHeap() -> *mut std::ffi::c_void;
            fn HeapSetInformation(
                heap: *mut std::ffi::c_void,
                class: u32,
                information: *const OptimizeResources,
                length: usize,
            ) -> i32;
        }
        let asked = OptimizeResources {
            version: 1,
            flags: 0,
        };
        // SAFETY: the heap lives as long as the process, and the call only reads `asked`. It changes nothing
        // that is in use.
        unsafe {
            HeapSetInformation(GetProcessHeap(), OPTIMIZE_RESOURCES, &raw const asked, 8);
        }
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        extern "C" {
            fn malloc_trim(left: usize) -> i32;
        }
        // SAFETY: it may be called at any time, from any thread.
        unsafe {
            malloc_trim(0);
        }
    }
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        // SAFETY: with no zone it is for all of them, and it may be called at any time, from any thread.
        unsafe {
            malloc_zone_pressure_relief(null_mut(), 0);
        }
    }
}

// SAFETY, of every `no_mangle` here: no other library has names that begin with
// `lilac_compiler_`.

/// The version of this interface.
#[no_mangle]
pub extern "C" fn lilac_compiler_version() -> u32 {
    VERSION
}

/// Opens a workspace: its number, or 0.
#[no_mangle]
pub extern "C" fn lilac_compiler_open() -> u64 {
    caught(0, || {
        let Ok(workspace) = Workspace::open_with(give_back) else {
            return 0;
        };
        let number = LAST.fetch_add(1, Ordering::Relaxed) + 1;
        open().insert(number, Arc::new(workspace));
        number
    })
}

/// Gives it a message.
///
/// # Safety
///
/// `message` is the address of `length` bytes that nobody changes during the call. It may
/// be null when `length` is 0.
#[no_mangle]
pub unsafe extern "C" fn lilac_compiler_send(
    workspace: u64,
    message: *const u8,
    length: usize,
) -> bool {
    // SAFETY: the caller promises it.
    let Some(bytes) = (unsafe { bytes_at(message, length) }) else {
        return false;
    };
    caught(false, || {
        let text = std::str::from_utf8(bytes).ok();
        text.zip(find(workspace))
            .is_some_and(|(text, workspace)| workspace.send(text))
    })
}

/// Takes its next message, or null.
#[no_mangle]
pub extern "C" fn lilac_compiler_receive(workspace: u64, wait: u32) -> *mut c_char {
    caught(null_mut(), || {
        find(workspace)
            .and_then(|workspace| workspace.receive(Duration::from_millis(wait.into())))
            // JSON writes a zero as `\u0000`.
            .and_then(|text| CString::new(text).ok())
            .map_or(null_mut(), CString::into_raw)
    })
}

/// Whether it still answers.
#[no_mangle]
pub extern "C" fn lilac_compiler_is_running(workspace: u64) -> bool {
    caught(false, || {
        find(workspace).is_some_and(|workspace| workspace.is_running())
    })
}

/// Reads code: its tree, or null.
///
/// # Safety
///
/// As for [`lilac_compiler_send`].
#[no_mangle]
pub unsafe extern "C" fn lilac_compiler_read(
    code: *const u8,
    length: usize,
    kind: u32,
) -> *mut c_char {
    let loose = match kind {
        0 => None,
        1 => Some(Loose::Statements),
        2 => Some(Loose::Values),
        _ => return null_mut(),
    };
    // SAFETY: the caller promises it.
    let Some(bytes) = (unsafe { bytes_at(code, length) }) else {
        return null_mut();
    };
    caught(null_mut(), || {
        std::str::from_utf8(bytes)
            .ok()
            .and_then(|text| trees::read(text, loose))
            .and_then(|text| CString::new(text).ok())
            .map_or(null_mut(), CString::into_raw)
    })
}

/// The `length` bytes at `text`. None when that can't be.
///
/// # Safety
///
/// As for [`lilac_compiler_send`].
unsafe fn bytes_at<'a>(text: *const u8, length: usize) -> Option<&'a [u8]> {
    if length == 0 {
        return Some(&[]);
    }
    if text.is_null() || isize::try_from(length).is_err() {
        return None;
    }
    // SAFETY: it isn't null and not too long, and the caller promises the rest.
    Some(unsafe { std::slice::from_raw_parts(text, length) })
}

/// Frees a message or a tree.
///
/// # Safety
///
/// `message` is null, or came from [`lilac_compiler_receive`] or [`lilac_compiler_read`], as it
/// was then, and is freed only once.
#[no_mangle]
pub unsafe extern "C" fn lilac_compiler_free(message: *mut c_char) {
    if !message.is_null() {
        // SAFETY: one of those two made it with `CString::into_raw`, and the caller
        // promises that it is still whole.
        drop(unsafe { CString::from_raw(message) });
    }
}

/// Closes it, and returns when all of its threads are gone.
#[no_mangle]
pub extern "C" fn lilac_compiler_close(workspace: u64) {
    caught((), || {
        // Taken out first, so that nobody finds it any more. Closing takes a while.
        let taken = open().remove(&workspace);
        if let Some(workspace) = taken {
            workspace.close();
        }
    });
}

/// What `work` gives, or `otherwise` when it panics.
fn caught<T>(otherwise: T, work: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or(otherwise)
}

/// The workspace with this number, kept while the caller has it, whoever closes it.
fn find(number: u64) -> Option<Arc<Workspace>> {
    open().get(&number).cloned()
}

fn open() -> MutexGuard<'static, BTreeMap<u64, Arc<Workspace>>> {
    OPEN.lock().unwrap_or_else(PoisonError::into_inner)
}
