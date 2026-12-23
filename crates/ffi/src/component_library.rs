//! 컴포넌트 원본 캔버스 재읽기를 위한 네이티브 셸 API(ADR-0028).
//!
//! 읽기와 감시는 신뢰와 무관합니다(신뢰하지 않은 프로젝트는 프로젝트 밖 target 내용만 읽지 않음, ADR-0061 결정 8).
//! 원본 감시는 코어가 프로젝트 session마다 하나 두며 셸에 fd를 넘기지 않습니다. 감시가 예약한 재읽기
//! 결과는 요청 없는 `WINDOW_VIEW_CHANGED`와 `stellar_runtime_event_ready_fd` 신호로 돌아옵니다.
use crate::{
    decode_utf8_owned, ffi_guard, registry, window_session::StellarSelectionTarget, StellarStatus,
};
use stellar_core_types::ids::StableId;
use stellar_runtime::app::WindowSessionHandle;
use stellar_runtime::document_thread::SubmitError;

/// worker에서 원본 라이브러리를 읽고 현재 창의 캔버스 갱신을 요청합니다.
/// # Safety
/// out_request는 null 또는 u64 쓰기가 가능해야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_reload_component_canvas(
    handle: u64,
    session: u64,
    out_request: *mut u64,
) -> StellarStatus {
    ffi_guard(move || {
        if !out_request.is_null() {
            unsafe { out_request.write(0) };
        }
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let Some(app) = rt.app.as_ref() else {
            return StellarStatus::InvalidHandle;
        };
        let result = app.reload_canvas_components(WindowSessionHandle(session));
        unsafe { rt.finish_request(result, out_request) }
    })
}

/// The public properties of the selected library component as UTF-8 JSON. `NO_ERROR` when the selection changed or has
/// none. `out_len` always gets the full length. A null `buf` only asks for it. Waits for the document thread, so call it
/// from a worker thread.
/// # Safety
/// `target` must be readable, `buf` null or writable for `capacity` bytes, and `out_len` writable for one usize.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_library_properties(
    handle: u64,
    target: *const StellarSelectionTarget,
    buf: *mut u8,
    capacity: usize,
    out_len: *mut usize,
) -> StellarStatus {
    ffi_guard(move || {
        if out_len.is_null() {
            return StellarStatus::NullPointer;
        }
        unsafe { out_len.write(0) };
        let Some(target) = (unsafe { target.as_ref() }) else {
            return StellarStatus::NullPointer;
        };
        let ticket = {
            let Ok(reg) = registry().lock() else {
                return StellarStatus::Internal;
            };
            let Some(app) = reg.live.get(&handle).and_then(|rt| rt.app.as_ref()) else {
                return StellarStatus::InvalidHandle;
            };
            match app.library_properties(target.runtime_target()) {
                Ok(ticket) => ticket,
                Err(SubmitError::QueueFull { .. }) => return StellarStatus::QueueFull,
                Err(SubmitError::Stopped) => return StellarStatus::InvalidHandle,
            }
        };
        let rows = match ticket.wait() {
            Ok(Some(rows)) => rows,
            Ok(None) => return StellarStatus::NoError,
            Err(_) => return StellarStatus::Internal,
        };
        unsafe { out_len.write(rows.len()) };
        if buf.is_null() {
            return StellarStatus::Ok;
        }
        if capacity < rows.len() {
            return StellarStatus::BufferTooSmall;
        }
        unsafe { std::ptr::copy_nonoverlapping(rows.as_ptr(), buf, rows.len()) };
        StellarStatus::Ok
    })
}

/// Sets a public color of the selected library component from CSS text, or returns it to the library's value when
/// `css_len` is 0. Completion is `WINDOW_VIEW_CHANGED` or `REQUEST_FAILED`.
/// # Safety
/// `target` must be readable, `property` must cover 16 readable bytes and `css` `css_len` readable bytes. `out_request`
/// must be null or writable for one u64.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_set_library_color(
    handle: u64,
    target: *const StellarSelectionTarget,
    property: *const [u8; 16],
    css: *const u8,
    css_len: usize,
    out_request: *mut u64,
) -> StellarStatus {
    ffi_guard(move || {
        if !out_request.is_null() {
            unsafe { out_request.write(0) };
        }
        let (Some(target), Some(property)) =
            (unsafe { target.as_ref() }, unsafe { property.as_ref() })
        else {
            return StellarStatus::NullPointer;
        };
        if css_len > 256 {
            return StellarStatus::InvalidArgument;
        }
        let css = match unsafe { decode_utf8_owned(css, css_len) } {
            Ok(css) => css,
            Err(status) => return status,
        };
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let result = match rt.app() {
            Ok(app) => app.set_library_color(
                target.runtime_target(),
                StableId::from_bytes(*property),
                css,
            ),
            Err(status) => return status,
        };
        unsafe { rt.finish_request(result, out_request) }
    })
}

fn library_restore(
    handle: u64,
    session: u64,
) -> Result<stellar_runtime::app::WindowLibraryRestore, StellarStatus> {
    let reg = registry().lock().map_err(|_| StellarStatus::Internal)?;
    let app = reg
        .live
        .get(&handle)
        .and_then(|rt| rt.app.as_ref())
        .ok_or(StellarStatus::InvalidHandle)?;
    Ok(app.library_restore(WindowSessionHandle(session)))
}

fn refuse(handle: u64, reason: String) -> StellarStatus {
    if let Ok(mut reg) = registry().lock() {
        if let Some(rt) = reg.live.get_mut(&handle) {
            rt.last_error = Some((StellarStatus::InvalidArgument, reason));
        }
    }
    StellarStatus::InvalidArgument
}

/// Lists the locked libraries of a trusted project as UTF-8 JSON before anything is downloaded. Does not connect.
/// `out_len` always gets the full length. A null `buf` only asks for it. Call it from a worker thread.
/// # Safety
/// `buf` must be null or writable for `capacity` bytes, and `out_len` writable for one usize.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_library_review(
    handle: u64,
    session: u64,
    buf: *mut u8,
    capacity: usize,
    out_len: *mut usize,
) -> StellarStatus {
    ffi_guard(move || {
        if out_len.is_null() {
            return StellarStatus::NullPointer;
        }
        unsafe { out_len.write(0) };
        let text = match library_restore(handle, session).map(|libraries| libraries.review()) {
            Ok(Ok(text)) => text,
            Ok(Err(reason)) => return refuse(handle, reason),
            Err(status) => return status,
        };
        unsafe { out_len.write(text.len()) };
        if buf.is_null() {
            return StellarStatus::Ok;
        }
        if capacity < text.len() {
            return StellarStatus::BufferTooSmall;
        }
        unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), buf, text.len()) };
        StellarStatus::Ok
    })
}

/// Downloads the missing libraries of the reviewed list and checks all of them. Waits for Git and the network, so call it
/// from a worker thread.
/// # Safety
/// `revision` must cover `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_library_restore(
    handle: u64,
    session: u64,
    revision: *const u8,
    len: usize,
) -> StellarStatus {
    ffi_guard(move || {
        if len > 128 {
            return StellarStatus::InvalidArgument;
        }
        let revision = match unsafe { decode_utf8_owned(revision, len) } {
            Ok(revision) => revision,
            Err(status) => return status,
        };
        match library_restore(handle, session).map(|libraries| libraries.restore(&revision)) {
            Ok(Ok(())) => StellarStatus::Ok,
            Ok(Err(reason)) => refuse(handle, reason),
            Err(status) => status,
        }
    })
}
