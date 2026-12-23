//! Saved Flows of a project window. These calls wait for the disk and the document thread, so the shell must call them
//! from a worker thread. The registry lock is held only to select the window and to store a failure message.

use stellar_runtime::app::flow::{FlowSave, WindowFlows, MAX_SAVE_BYTES};
use stellar_runtime::app::WindowSessionHandle;

use crate::{ffi_guard, registry, StellarStatus};

fn window_flows(handle: u64, session: u64) -> Result<WindowFlows, StellarStatus> {
    let reg = registry().lock().map_err(|_| StellarStatus::Internal)?;
    let app = reg
        .live
        .get(&handle)
        .and_then(|rt| rt.app.as_ref())
        .ok_or(StellarStatus::InvalidHandle)?;
    Ok(app.window_flows(WindowSessionHandle(session)))
}

fn refuse(handle: u64, reason: String) -> StellarStatus {
    if let Ok(mut reg) = registry().lock() {
        if let Some(rt) = reg.live.get_mut(&handle) {
            rt.last_error = Some((StellarStatus::InvalidArgument, reason));
        }
    }
    StellarStatus::InvalidArgument
}

/// # Safety
/// `output` must be null or writable for `capacity` bytes, and `out_len` writable.
unsafe fn respond(
    handle: u64,
    output: *mut u8,
    capacity: usize,
    out_len: *mut usize,
    result: Result<String, String>,
) -> StellarStatus {
    let text = match result {
        Ok(text) => text,
        Err(reason) => return refuse(handle, reason),
    };
    unsafe { out_len.write(text.len()) };
    if output.is_null() || text.len() > capacity {
        return StellarStatus::BufferTooSmall;
    }
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), output, text.len()) };
    StellarStatus::Ok
}

/// Reads every saved Flow with the hash of its file, as JSON.
///
/// # Safety
/// `output` must be null or writable for `capacity` bytes. `out_len` must be null or writable. They must not overlap.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_flow_list(
    handle: u64,
    session: u64,
    output: *mut u8,
    capacity: usize,
    out_len: *mut usize,
) -> StellarStatus {
    ffi_guard(move || {
        if out_len.is_null() {
            return StellarStatus::NullPointer;
        }
        unsafe { out_len.write(0) };
        match window_flows(handle, session) {
            Ok(flows) => unsafe { respond(handle, output, capacity, out_len, flows.list()) },
            Err(status) => status,
        }
    })
}

/// Reads the saved Flow changes that Git sees in a trusted project, as JSON. Writes nothing.
///
/// # Safety
/// `output` must be null or writable for `capacity` bytes. `out_len` must be null or writable. They must not overlap.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_flow_changes(
    handle: u64,
    session: u64,
    output: *mut u8,
    capacity: usize,
    out_len: *mut usize,
) -> StellarStatus {
    ffi_guard(move || {
        if out_len.is_null() {
            return StellarStatus::NullPointer;
        }
        unsafe { out_len.write(0) };
        match window_flows(handle, session) {
            Ok(flows) => unsafe { respond(handle, output, capacity, out_len, flows.changes()) },
            Err(status) => status,
        }
    })
}

/// Saves several Flows, and with `with_screen` the window's document, all together or not at all.
///
/// # Safety
/// `edits` must be readable for `edits_len` bytes. `output` must be null or writable for `capacity` bytes. `out_len`
/// must be null or writable. The ranges must not overlap.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_flow_save(
    handle: u64,
    session: u64,
    edits: *const u8,
    edits_len: usize,
    with_screen: u8,
    output: *mut u8,
    capacity: usize,
    out_len: *mut usize,
) -> StellarStatus {
    ffi_guard(move || {
        if out_len.is_null() {
            return StellarStatus::NullPointer;
        }
        unsafe { out_len.write(0) };
        let flows = match window_flows(handle, session) {
            Ok(flows) => flows,
            Err(status) => return status,
        };
        if edits_len > MAX_SAVE_BYTES || with_screen > 1 {
            return refuse(handle, "The save request is too large or invalid.".into());
        }
        let edits = match unsafe { crate::decode_utf8_owned(edits, edits_len) } {
            Ok(edits) => edits,
            Err(status) => return status,
        };
        let save = match FlowSave::parse(&edits) {
            Ok(save) => save,
            Err(reason) => return refuse(handle, reason),
        };
        // A finished save must not lose its hashes, so check the room for them first.
        if output.is_null() || capacity < save.result_bytes() {
            unsafe { out_len.write(save.result_bytes()) };
            return StellarStatus::BufferTooSmall;
        }
        let result = flows.save(save, with_screen == 1);
        unsafe { respond(handle, output, capacity, out_len, result) }
    })
}
