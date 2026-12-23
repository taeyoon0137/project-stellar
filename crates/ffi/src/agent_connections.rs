//! External agent connections: what waits for the user and the user's decisions (ADR-0224).
//!
//! Both calls wait for the document thread and read the trust store, so the shell calls them from a worker thread. They
//! hold the registry only long enough to reach the window's queue.
use crate::{ffi_guard, registry, StellarStatus};
use stellar_core_types::ids::StableId;
use stellar_runtime::app::agent_connections::{
    AgentConnections, ConnectionDecision, ConnectionError,
};
use stellar_runtime::app::WindowSessionHandle;

fn connections(handle: u64, session: u64) -> Result<AgentConnections, StellarStatus> {
    let reg = registry().lock().map_err(|_| StellarStatus::Internal)?;
    let rt = reg.live.get(&handle).ok_or(StellarStatus::InvalidHandle)?;
    let app = rt.app.as_ref().ok_or(StellarStatus::InvalidArgument)?;
    Ok(app.agent_connections(WindowSessionHandle(session)))
}

fn fail(handle: u64, error: ConnectionError) -> StellarStatus {
    let status = match error {
        ConnectionError::Busy => StellarStatus::QueueFull,
        ConnectionError::Stopped => StellarStatus::Internal,
        _ => StellarStatus::InvalidArgument,
    };
    if let Ok(mut reg) = registry().lock() {
        if let Some(rt) = reg.live.get_mut(&handle) {
            rt.last_error = Some((status, error.to_string()));
        }
    }
    status
}

/// Runs one JSON query and copies the text out.
///
/// # Safety
/// `out_len` must be null or writable. `buf` must be null or writable for `capacity` bytes, and must not overlap it.
unsafe fn write_text(
    (handle, session): (u64, u64),
    buf: *mut u8,
    capacity: usize,
    out_len: *mut usize,
    query: impl FnOnce(&AgentConnections) -> Result<String, ConnectionError>,
) -> StellarStatus {
    if out_len.is_null() {
        return StellarStatus::NullPointer;
    }
    unsafe { out_len.write(0) };
    let connections = match connections(handle, session) {
        Ok(connections) => connections,
        Err(status) => return status,
    };
    let text = match query(&connections) {
        Ok(text) => text,
        Err(error) => return fail(handle, error),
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
}

/// Writes the window's external agent connections as JSON
/// (`stellar_runtime::app::agent_connections::AgentConnections::list`). `out_len` always gets the full length. A null
/// `buf` only asks for it, and a small one gets BUFFER_TOO_SMALL. Changes nothing.
///
/// # Safety
/// `out_len` must be writable. `buf` must be null or writable for `capacity` bytes, and must not overlap `out_len`.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_agent_connections(
    handle: u64,
    session: u64,
    buf: *mut u8,
    capacity: usize,
    out_len: *mut usize,
) -> StellarStatus {
    ffi_guard(move || unsafe {
        write_text((handle, session), buf, capacity, out_len, |c| c.list())
    })
}

/// Applies one user decision (`STELLAR_AGENT_CONNECTION_*`) to a connection from the list. A failure leaves everything as
/// it was and sets the last error.
///
/// # Safety
/// `connection` must be readable for 16 bytes.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_agent_connection_decide(
    handle: u64,
    session: u64,
    connection: *const [u8; 16],
    decision: u32,
) -> StellarStatus {
    ffi_guard(move || {
        if connection.is_null() {
            return StellarStatus::NullPointer;
        }
        let id = StableId::from_bytes(unsafe { *connection });
        let decision = match decision {
            1 => ConnectionDecision::Approve,
            2 => ConnectionDecision::Refuse,
            3 => ConnectionDecision::AllowProposals,
            4 => ConnectionDecision::RefuseProposals,
            5 => ConnectionDecision::Revoke,
            _ => return StellarStatus::InvalidArgument,
        };
        let connections = match connections(handle, session) {
            Ok(connections) => connections,
            Err(status) => return status,
        };
        match connections.decide(id, decision) {
            Ok(()) => StellarStatus::Ok,
            Err(error) => fail(handle, error),
        }
    })
}

/// Writes the window's waiting agent requests as JSON (`AgentConnections::requests`), with the same buffer rules as
/// [`stellar_window_agent_connections`]. Changes nothing.
///
/// # Safety
/// `out_len` must be writable. `buf` must be null or writable for `capacity` bytes, and must not overlap `out_len`.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_agent_requests(
    handle: u64,
    session: u64,
    buf: *mut u8,
    capacity: usize,
    out_len: *mut usize,
) -> StellarStatus {
    ffi_guard(move || unsafe {
        write_text((handle, session), buf, capacity, out_len, |c| c.requests())
    })
}

/// Writes one request as JSON for the user to read (`AgentConnections::review`). Every call hands out a new review ID and
/// makes the earlier one useless, so call it with a buffer at once and retry with a larger one on BUFFER_TOO_SMALL.
///
/// # Safety
/// `request` must be readable for 16 bytes. `out_len` must be writable. `buf` must be null or writable for `capacity`
/// bytes, and must not overlap `out_len`.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_agent_request_review(
    handle: u64,
    session: u64,
    request: *const [u8; 16],
    buf: *mut u8,
    capacity: usize,
    out_len: *mut usize,
) -> StellarStatus {
    ffi_guard(move || {
        if request.is_null() {
            return StellarStatus::NullPointer;
        }
        let request = StableId::from_bytes(unsafe { *request });
        unsafe {
            write_text((handle, session), buf, capacity, out_len, |c| {
                c.review(request)
            })
        }
    })
}

/// Allows the request as `review` showed it, or refuses it if `review` is null (`AgentConnections::allow`, `refuse`).
///
/// # Safety
/// `request` must be readable for 16 bytes. `review` must be null or readable for 16 bytes.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_agent_request_answer(
    handle: u64,
    session: u64,
    request: *const [u8; 16],
    review: *const [u8; 16],
) -> StellarStatus {
    ffi_guard(move || {
        if request.is_null() {
            return StellarStatus::NullPointer;
        }
        let request = StableId::from_bytes(unsafe { *request });
        let connections = match connections(handle, session) {
            Ok(connections) => connections,
            Err(status) => return status,
        };
        let answered = if review.is_null() {
            connections.refuse(request)
        } else {
            connections.allow(request, StableId::from_bytes(unsafe { *review }))
        };
        match answered {
            Ok(()) => StellarStatus::Ok,
            Err(error) => fail(handle, error),
        }
    })
}
