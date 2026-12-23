//! Git work of a project window. These calls block on Git and the network, so the shell must call them from a worker
//! thread. The registry lock is held only to select the window and to store a failure message.

use stellar_runtime::app::{WindowGit, WindowSessionHandle};

use crate::{ffi_guard, registry, StellarStatus};

/// Output size every call accepts before it starts, so a finished change never loses its result.
const RESULT_MAX: usize = 4096;

/// # Safety
/// `output` must be null or writable for `capacity` bytes, and `out_len` null or writable.
unsafe fn window_git(
    handle: u64,
    session: u64,
    output: *mut u8,
    capacity: usize,
    out_len: *mut usize,
    run: impl FnOnce(WindowGit) -> Result<String, String>,
) -> StellarStatus {
    if out_len.is_null() {
        return StellarStatus::NullPointer;
    }
    unsafe { out_len.write(0) };
    if output.is_null() || capacity < RESULT_MAX {
        unsafe { out_len.write(RESULT_MAX) };
        return StellarStatus::BufferTooSmall;
    }
    let window = {
        let Ok(reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(app) = reg.live.get(&handle).and_then(|rt| rt.app.as_ref()) else {
            return StellarStatus::InvalidHandle;
        };
        app.window_git(WindowSessionHandle(session))
    };
    match run(window) {
        Ok(text) => {
            unsafe { out_len.write(text.len()) };
            if text.len() > capacity {
                return StellarStatus::BufferTooSmall;
            }
            unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), output, text.len()) };
            StellarStatus::Ok
        }
        Err(message) => {
            if let Ok(mut reg) = registry().lock() {
                if let Some(rt) = reg.live.get_mut(&handle) {
                    rt.last_error = Some((StellarStatus::InvalidArgument, message));
                }
            }
            StellarStatus::InvalidArgument
        }
    }
}

/// Reads the local `origin` of the window's project as JSON. Never contacts the remote.
///
/// # Safety
/// `output` must be null or writable for `capacity` bytes. `out_len` must be null or writable.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_git_origin(
    handle: u64,
    session: u64,
    output: *mut u8,
    capacity: usize,
    out_len: *mut usize,
) -> StellarStatus {
    ffi_guard(move || unsafe {
        window_git(handle, session, output, capacity, out_len, |git| {
            git.origin()
        })
    })
}

/// Adds an empty GitHub repository as `origin`. Never replaces an existing one.
///
/// # Safety
/// `url` must be readable for `url_len` bytes. `output` must be null or writable for `capacity` bytes. `out_len` must be
/// null or writable. The ranges must not overlap.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_git_connect(
    handle: u64,
    session: u64,
    url: *const u8,
    url_len: usize,
    output: *mut u8,
    capacity: usize,
    out_len: *mut usize,
) -> StellarStatus {
    ffi_guard(move || {
        let url = match unsafe { crate::decode_utf8_owned(url, url_len) } {
            Ok(url) => url,
            Err(status) => return status,
        };
        unsafe {
            window_git(handle, session, output, capacity, out_len, |git| {
                git.connect(&url)
            })
        }
    })
}

/// Lists everything staged in the window's project as JSON.
///
/// # Safety
/// `output` must be null or writable for `capacity` bytes. `out_len` must be null or writable.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_git_commit_review(
    handle: u64,
    session: u64,
    output: *mut u8,
    capacity: usize,
    out_len: *mut usize,
) -> StellarStatus {
    ffi_guard(move || unsafe {
        window_git(handle, session, output, capacity, out_len, |git| {
            git.commit_review()
        })
    })
}

/// Commits exactly the files of the review named by `revision`. Never pushes.
///
/// # Safety
/// `revision` and `message` must be readable for their lengths. `output` must be null or writable for `capacity` bytes.
/// `out_len` must be null or writable. The ranges must not overlap.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_git_commit(
    handle: u64,
    session: u64,
    revision: *const u8,
    revision_len: usize,
    message: *const u8,
    message_len: usize,
    output: *mut u8,
    capacity: usize,
    out_len: *mut usize,
) -> StellarStatus {
    ffi_guard(move || {
        let inputs = unsafe {
            (
                crate::decode_utf8_owned(revision, revision_len),
                crate::decode_utf8_owned(message, message_len),
            )
        };
        let (revision, message) = match inputs {
            (Ok(revision), Ok(message)) => (revision, message),
            (Err(status), _) | (_, Err(status)) => return status,
        };
        unsafe {
            window_git(handle, session, output, capacity, out_len, |git| {
                git.commit(&revision, &message)
            })
        }
    })
}
