//! stellar-ffi — C ABI 경계.
//!
//! runtime handle은 opaque pointer가 아니라 정수형 registry handle로 노출합니다(0=무효).
//! 모든 작업 함수는 [`StellarStatus`]를 반환하고, 오류 세부는 전역이 아니라
//! handle별 `stellar_last_error`로 읽습니다.
//! 모든 FFI 경계는 [`ffi_guard`]로 감싸 panic이 경계를 넘지 않고 `InternalPanic`으로 변환됩니다.
//!
//! 프로젝트·문서 요청(`stellar_project_*`, `stellar_document_*`)은 `stellar-runtime`의
//! [`AppRuntime`]으로 넘깁니다. 요청은 기다리지 않고 request id를 돌려주며, 완료는
//! [`stellar_runtime_poll_event`]로 pull하는 event와 [`stellar_runtime_state`]·
//! [`stellar_document_info`]로 읽는 상태 snapshot으로만 셸에 돌아옵니다(ADR-0014). Rust 타입은
//! 경계를 넘지 않고 정수 handle·고정 POD 구조체·버전형 바이트만 씁니다. `AppRuntime`(document
//! thread)은 handle의 첫 프로젝트·문서 요청에서 시작합니다.

mod agent_connections;
pub mod canvas;
mod canvas_gesture;
mod canvas_text;
mod component_library;
/// Saved Flows of a project window.
mod flow;
/// Git work of a project window.
mod git;
/// 양 플랫폼 공통 입력 이벤트와 native timestamp 변환 (XII.3.1).
pub mod image;
pub mod input;
/// macOS `NSEvent` → 공통 입력 이벤트 adapter (XII.3.2).
pub mod input_macos;
/// 셸→코어 입력 대기열과 연속 move/wheel coalescing (XII.3.4).
pub mod input_queue;
/// 속성 패널 C ABI (UX.2.2, ADR-0070).
pub mod inspector;
mod recovery;
mod sidebar;
mod text_input;
/// 창 session C ABI (XII.2.2).
pub mod window_session;

/// 자동 저장 flush와 Debug 검사 전환 (UX.2.11, ADR-0072).
mod autosave;

use std::collections::{HashMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use stellar_core_types::clock::MonotonicClock;
use stellar_core_types::ids::StableId;
use stellar_runtime::app::{
    AppRuntime, DocumentSessionId, EventPoll, ProjectSessionId, RequestError, RequestId,
};

use crate::input::{InputTimeDomain, NativeTimestamp};
use crate::input_macos::{convert_mac_event, StellarMacEvent};
use crate::input_queue::{InputQueue, PushOutcome};
use stellar_runtime::input_trace::InputReceipt;

/// 버전 문자열(NUL 종료에 의존하지 않는 바이트 시퀀스).
const VERSION: &str = "0.0.0";

/// FFI 호출 상태 코드.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum StellarStatus {
    /// 성공.
    Ok = 0,
    /// 알 수 없는/이미 파괴된 handle.
    InvalidHandle = 1,
    /// null 포인터 인자.
    NullPointer = 2,
    /// 출력 buffer가 너무 작음.
    BufferTooSmall = 3,
    /// last error가 없음.
    NoError = 4,
    /// 내부 오류(예: 잠금 실패).
    Internal = 5,
    /// 입력 바이트가 유효한 UTF-8이 아님.
    InvalidUtf8 = 6,
    /// FFI 경계에서 잡힌 panic.
    InternalPanic = 7,
    /// 입력 값이 규칙에 맞지 않음(세부는 `stellar_last_error`).
    InvalidArgument = 8,
    /// 고정 용량 큐가 가득 참(입력은 버려지고 상태만 반환).
    QueueFull = 9,
}

/// 셸→코어 입력 이벤트 대기열 용량(이벤트 수).
///
/// 소비자(DocumentThread, XII.1.2)가 생기기 전에도 메모리가 무한히 늘지 않도록 고정합니다.
pub const INPUT_QUEUE_CAPACITY: usize = 4096;

/// 코어 단조 시계: 프로세스에서 처음 읽은 시점 이후 경과 nanoseconds(`Instant` 기반).
///
/// 모든 runtime이 같은 기준점을 공유하므로 runtime 간 입력 시각을 비교할 수 있습니다.
/// 기준점은 첫 `stellar_runtime_create`에서 고정합니다. 그래야 runtime 생성 뒤에 발생한
/// native 입력이 기준점 이전(0으로 고정)으로 눌리지 않습니다.
struct InstantClock;

impl MonotonicClock for InstantClock {
    fn now_nanos(&self) -> u64 {
        static ORIGIN: OnceLock<Instant> = OnceLock::new();
        let elapsed = ORIGIN.get_or_init(Instant::now).elapsed().as_nanos();
        u64::try_from(elapsed).unwrap_or(u64::MAX)
    }
}

/// 셸이 전달한 drawable(backing) 픽셀 크기와 backing scale.
#[derive(Debug, Clone, Copy)]
struct Drawable {
    pixel_width: u32,
    pixel_height: u32,
    scale: f64,
}

/// registry에 등록되는 runtime 인스턴스. last error는 handle별로 보관합니다.
struct Runtime {
    last_error: Option<(StellarStatus, String)>,
    label: Option<String>,
    events: VecDeque<(u32, Vec<u8>)>,
    drawable: Option<Drawable>,
    /// 셸이 제출한 입력 이벤트(FIFO, 용량 [`INPUT_QUEUE_CAPACITY`], 연속 move/wheel 병합).
    input: InputQueue,
    /// native 입력 시각 → 코어 단조 domain 변환기(검증을 통과한 첫 입력에서 기준점을 잡음).
    input_domain: Option<InputTimeDomain>,
    /// 프로젝트·문서 요청을 처리하는 앱 runtime(첫 요청에서 시작).
    app: Option<AppRuntime>,
}

impl Runtime {
    fn new() -> Runtime {
        Runtime {
            last_error: None,
            label: None,
            events: VecDeque::new(),
            drawable: None,
            input: InputQueue::new(INPUT_QUEUE_CAPACITY),
            input_domain: None,
            app: None,
        }
    }

    /// 앱 runtime을 돌려줍니다. 아직 없으면 시작합니다(실패 시 last error 설정).
    fn app(&mut self) -> Result<&AppRuntime, StellarStatus> {
        if self.app.is_none() {
            match AppRuntime::start() {
                Ok(mut app) => {
                    app.enable_recovery();
                    // 앱 runtime은 지연 자동 저장을 켭니다(ADR-0072). 예산 값이 잘못되면 Save Now로만 저장합니다.
                    if !autosave::disabled_for_native_checks() {
                        if let Err(error) = app.enable_autosave() {
                            eprintln!("Stellar autosave: {error}");
                        }
                    }
                    self.app = Some(app)
                }
                Err(error) => {
                    self.last_error = Some((
                        StellarStatus::Internal,
                        format!("코어 runtime을 시작하지 못했습니다: {error}"),
                    ));
                    return Err(StellarStatus::Internal);
                }
            }
        }
        self.app.as_ref().ok_or(StellarStatus::Internal)
    }

    /// 요청 접수 결과를 상태 코드로 바꾸고 request id를 씁니다(실패 시 0과 last error).
    ///
    /// # Safety
    /// `out_request`는 null이거나 `u64` 쓰기가 유효한 포인터여야 합니다.
    unsafe fn finish_request(
        &mut self,
        result: Result<RequestId, RequestError>,
        out_request: *mut u64,
    ) -> StellarStatus {
        let (status, request) = match result {
            Ok(request) => (StellarStatus::Ok, request.0),
            Err(error) => {
                let status = match error {
                    RequestError::QueueFull => StellarStatus::QueueFull,
                    RequestError::Stopped => StellarStatus::Internal,
                    RequestError::InvalidPath { .. } => StellarStatus::InvalidArgument,
                };
                self.last_error = Some((status, error.to_string()));
                (status, 0)
            }
        };
        if !out_request.is_null() {
            unsafe { *out_request = request };
        }
        status
    }
}

struct RegistryInner {
    next: u64,
    live: HashMap<u64, Runtime>,
}

fn registry() -> &'static Mutex<RegistryInner> {
    static REGISTRY: OnceLock<Mutex<RegistryInner>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        Mutex::new(RegistryInner {
            next: 1,
            live: HashMap::new(),
        })
    })
}

/// FFI 경계 guard: panic을 catch해 `InternalPanic`으로 변환합니다(프로세스 종료 방지).
fn ffi_guard<F: FnOnce() -> StellarStatus>(body: F) -> StellarStatus {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(status) => status,
        Err(_) => StellarStatus::InternalPanic,
    }
}

/// `out` 포인터가 null이 아니면 값을 씁니다.
///
/// # Safety
/// `out`은 null이거나 `usize` 쓰기가 유효한 포인터여야 합니다.
unsafe fn write_len(out: *mut usize, value: usize) {
    if !out.is_null() {
        unsafe { *out = value };
    }
}

/// 열린 프로젝트의 신뢰를 읽거나 사용자가 확인한 결정을 기록합니다.
/// action 0은 조회, 1은 등록, 2는 철회입니다.
///
/// # Safety
/// `out_request`는 null이거나 `u64` 쓰기가 유효해야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_project_trust(
    handle: u64,
    project: u64,
    action: u32,
    out_request: *mut u64,
) -> StellarStatus {
    ffi_guard(move || {
        if !out_request.is_null() {
            unsafe { *out_request = 0 };
        }
        let decision = match action {
            0 => None,
            1 => Some(true),
            2 => Some(false),
            _ => return StellarStatus::InvalidArgument,
        };
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let result = match rt.app() {
            Ok(app) => app.project_trust(ProjectSessionId(project), decision),
            Err(status) => return status,
        };
        unsafe { rt.finish_request(result, out_request) }
    })
}

/// 새 runtime을 생성해 handle을 `out_handle`에 씁니다.
///
/// # Safety
/// `out_handle`은 `u64` 쓰기가 유효한 포인터여야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_runtime_create(out_handle: *mut u64) -> StellarStatus {
    ffi_guard(move || {
        if out_handle.is_null() {
            return StellarStatus::NullPointer;
        }
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let handle = reg.next;
        reg.next = reg.next.wrapping_add(1);
        reg.live.insert(handle, Runtime::new());
        // 코어 단조 시계 기준점을 첫 runtime 생성 시점으로 고정합니다(입력 시각 domain).
        let _ = InstantClock.now_nanos();
        unsafe { *out_handle = handle };
        StellarStatus::Ok
    })
}

/// runtime을 파괴합니다. 알 수 없는 handle은 `InvalidHandle`(double free 방지).
#[no_mangle]
pub extern "C" fn stellar_runtime_destroy(handle: u64) -> StellarStatus {
    ffi_guard(move || {
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let removed = reg.live.remove(&handle);
        // registry lock을 놓은 뒤 파괴합니다. 앱 runtime 종료는 document thread join을 기다리므로
        // lock을 쥔 채 기다리면 다른 handle의 호출이 막힙니다.
        drop(reg);
        match removed {
            Some(runtime) => {
                drop(runtime);
                StellarStatus::Ok
            }
            None => StellarStatus::InvalidHandle,
        }
    })
}

/// 버전 문자열을 호출자 buffer에 UTF-8로 씁니다. `buf`가 null이면 필요한 길이만 보고합니다.
///
/// buffer가 작으면 해당 handle의 last error를 설정하고 `BufferTooSmall`을 반환합니다.
///
/// # Safety
/// `buf`는 null이거나 `buf_len` 바이트 쓰기가 유효해야 하고, `out_written`은 null이거나 유효해야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_runtime_version(
    handle: u64,
    buf: *mut u8,
    buf_len: usize,
    out_written: *mut usize,
) -> StellarStatus {
    ffi_guard(move || {
        let bytes = VERSION.as_bytes();
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        if buf.is_null() {
            unsafe { write_len(out_written, bytes.len()) };
            return StellarStatus::Ok;
        }
        if buf_len < bytes.len() {
            rt.last_error = Some((
                StellarStatus::BufferTooSmall,
                format!("version needs {} bytes, buffer {}", bytes.len(), buf_len),
            ));
            return StellarStatus::BufferTooSmall;
        }
        let out = unsafe { std::slice::from_raw_parts_mut(buf, buf_len) };
        out[..bytes.len()].copy_from_slice(bytes);
        unsafe { write_len(out_written, bytes.len()) };
        rt.last_error = None;
        StellarStatus::Ok
    })
}

/// 해당 handle의 마지막 오류 메시지를 호출자 buffer에 씁니다.
///
/// 오류가 없으면 `NoError`. 전역 last error는 사용하지 않습니다.
///
/// # Safety
/// `buf`는 null이거나 `buf_len` 바이트 쓰기가 유효해야 하고, `out_written`은 null이거나 유효해야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_last_error(
    handle: u64,
    buf: *mut u8,
    buf_len: usize,
    out_written: *mut usize,
) -> StellarStatus {
    ffi_guard(move || {
        let Ok(reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let Some((_code, message)) = &rt.last_error else {
            unsafe { write_len(out_written, 0) };
            return StellarStatus::NoError;
        };
        let bytes = message.as_bytes();
        if buf.is_null() {
            unsafe { write_len(out_written, bytes.len()) };
            return StellarStatus::Ok;
        }
        if buf_len < bytes.len() {
            return StellarStatus::BufferTooSmall;
        }
        let out = unsafe { std::slice::from_raw_parts_mut(buf, buf_len) };
        out[..bytes.len()].copy_from_slice(bytes);
        unsafe { write_len(out_written, bytes.len()) };
        StellarStatus::Ok
    })
}

/// FFI 입력 문자열 규칙: UTF-8 byte 포인터 + length. NUL 종료에 의존하지 않습니다.
///
/// `len`이 0이면 빈 문자열(ptr 무시). 유효하지 않은 UTF-8이면 `InvalidUtf8`,
/// `len > 0`인데 ptr이 null이면 `NullPointer`.
///
/// # Safety
/// `len > 0`이면 `ptr`은 `len` 바이트 읽기가 유효한 포인터여야 합니다.
unsafe fn decode_utf8_owned(ptr: *const u8, len: usize) -> Result<String, StellarStatus> {
    if len == 0 {
        return Ok(String::new());
    }
    if ptr.is_null() {
        return Err(StellarStatus::NullPointer);
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(text.to_string()),
        Err(_) => Err(StellarStatus::InvalidUtf8),
    }
}

/// handle에 UTF-8 label을 설정합니다(입력은 ptr+len, NUL 종료 비의존).
///
/// # Safety
/// `len > 0`이면 `ptr`은 `len` 바이트 읽기가 유효해야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_runtime_set_label(
    handle: u64,
    ptr: *const u8,
    len: usize,
) -> StellarStatus {
    ffi_guard(move || {
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        match unsafe { decode_utf8_owned(ptr, len) } {
            Ok(label) => {
                rt.label = Some(label);
                StellarStatus::Ok
            }
            Err(status) => {
                rt.last_error = Some((status, "invalid label bytes".to_string()));
                status
            }
        }
    })
}

/// handle의 label을 호출자 buffer에 UTF-8 바이트로 씁니다(출력은 caller buffer).
///
/// # Safety
/// `buf`는 null이거나 `buf_len` 바이트 쓰기가 유효해야 하고, `out_written`은 null이거나 유효해야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_runtime_label(
    handle: u64,
    buf: *mut u8,
    buf_len: usize,
    out_written: *mut usize,
) -> StellarStatus {
    ffi_guard(move || {
        let Ok(reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let bytes = rt.label.as_deref().unwrap_or("").as_bytes();
        if buf.is_null() {
            unsafe { write_len(out_written, bytes.len()) };
            return StellarStatus::Ok;
        }
        if buf_len < bytes.len() {
            return StellarStatus::BufferTooSmall;
        }
        let out = unsafe { std::slice::from_raw_parts_mut(buf, buf_len) };
        out[..bytes.len()].copy_from_slice(bytes);
        unsafe { write_len(out_written, bytes.len()) };
        StellarStatus::Ok
    })
}

/// Core→Shell 이벤트를 handle 큐에 넣습니다(코어 내부용 Rust API).
///
/// 이벤트는 pull 방식 [`stellar_runtime_poll_event`]로만 읽으며, callback이 없으므로
/// 재진입이 발생하지 않습니다.
pub fn enqueue_event(handle: u64, kind: u32, payload: &[u8]) -> StellarStatus {
    let Ok(mut reg) = registry().lock() else {
        return StellarStatus::Internal;
    };
    let Some(rt) = reg.live.get_mut(&handle) else {
        return StellarStatus::InvalidHandle;
    };
    rt.events.push_back((kind, payload.to_vec()));
    StellarStatus::Ok
}

/// 큐에서 다음 이벤트를 pull 방식으로 읽습니다(FIFO). callback을 호출하지 않습니다.
///
/// 빈 큐는 `NoError`. `buf`가 null이면 다음 이벤트의 kind·필요 길이만 보고하고 pop하지 않습니다.
/// buffer가 작으면 `BufferTooSmall`(pop하지 않음). 성공 시 이벤트를 pop합니다.
///
/// # Safety
/// `out_kind`/`out_written`은 null이거나 유효한 포인터, `buf`는 null이거나 `buf_len` 쓰기가 유효해야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_runtime_poll_event(
    handle: u64,
    out_kind: *mut u32,
    buf: *mut u8,
    buf_len: usize,
    out_written: *mut usize,
) -> StellarStatus {
    ffi_guard(move || {
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let Some((front_kind, front_payload)) = rt.events.front() else {
            // 코어 내부 event가 없으면 앱 runtime의 완료 event를 같은 규칙으로 읽습니다.
            return unsafe { poll_app_event(rt, out_kind, buf, buf_len, out_written) };
        };
        let kind = *front_kind;
        let need = front_payload.len();

        if buf.is_null() {
            if !out_kind.is_null() {
                unsafe { *out_kind = kind };
            }
            unsafe { write_len(out_written, need) };
            return StellarStatus::Ok;
        }
        if buf_len < need {
            return StellarStatus::BufferTooSmall;
        }

        let (kind, payload) = rt.events.pop_front().expect("front exists");
        if !out_kind.is_null() {
            unsafe { *out_kind = kind };
        }
        let out = unsafe { std::slice::from_raw_parts_mut(buf, buf_len) };
        out[..payload.len()].copy_from_slice(&payload);
        unsafe { write_len(out_written, payload.len()) };
        StellarStatus::Ok
    })
}

/// 요청 없는 event(request 0)가 쌓이면 읽을 수 있게 되는 비차단 신호 fd를 돌려줍니다(실패 시 -1).
///
/// 호출자가 fd를 소유하고 닫습니다. 신호는 1 byte datagram이며 "꺼낼 event가 있을 수 있음"이라는 뜻입니다.
/// 셸은 깨어나면 남은 신호를 모두 읽고 [`stellar_runtime_poll_event`]로 event를 꺼냅니다. 요청한 event의
/// 완료는 이 신호를 쓰지 않습니다(셸은 기다리는 요청이 있을 때 계속 꺼냅니다). 앱 runtime이 아직 없으면
/// 시작합니다.
#[cfg(unix)]
#[no_mangle]
pub extern "C" fn stellar_runtime_event_ready_fd(handle: u64) -> i32 {
    use std::os::fd::IntoRawFd;
    catch_unwind(AssertUnwindSafe(|| {
        let mut reg = registry().lock().ok()?;
        let rt = reg.live.get_mut(&handle)?;
        let app = rt.app().ok()?;
        match app.event_ready_fd() {
            Ok(fd) => Some(fd.into_raw_fd()),
            Err(error) => {
                rt.last_error = Some((
                    StellarStatus::Internal,
                    format!("event 준비 신호를 만들 수 없습니다: {error}"),
                ));
                None
            }
        }
    }))
    .ok()
    .flatten()
    .unwrap_or(-1)
}

/// 셸이 계산한 drawable(backing) 픽셀 크기와 backing scale을 코어에 전달합니다.
///
/// 렌더링은 하지 않고 값만 보관합니다(II.5.4 — 전달 구조만). 픽셀 크기는 셸에서
/// `point 크기 × backing scale`로 계산해 넘깁니다.
#[no_mangle]
pub extern "C" fn stellar_runtime_set_drawable_size(
    handle: u64,
    pixel_width: u32,
    pixel_height: u32,
    scale: f64,
) -> StellarStatus {
    ffi_guard(move || {
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        rt.drawable = Some(Drawable {
            pixel_width,
            pixel_height,
            scale,
        });
        StellarStatus::Ok
    })
}

/// 마지막으로 전달된 drawable 픽셀 크기와 scale을 읽습니다(검증·진단용).
///
/// 아직 설정되지 않았으면 `NoError`. 각 out 포인터는 null이면 무시합니다.
///
/// # Safety
/// `out_pixel_width`/`out_pixel_height`/`out_scale`은 null이거나 각각 유효한 쓰기 포인터여야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_runtime_drawable_size(
    handle: u64,
    out_pixel_width: *mut u32,
    out_pixel_height: *mut u32,
    out_scale: *mut f64,
) -> StellarStatus {
    ffi_guard(move || {
        let Ok(reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let Some(drawable) = rt.drawable else {
            return StellarStatus::NoError;
        };
        if !out_pixel_width.is_null() {
            unsafe { *out_pixel_width = drawable.pixel_width };
        }
        if !out_pixel_height.is_null() {
            unsafe { *out_pixel_height = drawable.pixel_height };
        }
        if !out_scale.is_null() {
            unsafe { *out_scale = drawable.scale };
        }
        StellarStatus::Ok
    })
}

/// macOS 셸이 받은 `NSEvent` 원시 필드를 공통 입력 이벤트로 변환해 입력 대기열에 넣습니다(XII.3.2).
///
/// - 검증을 통과한 첫 입력에서 `receive_uptime`(셸 수신 시각)과 코어 단조 시계로 시간 domain 기준점을
///   잡습니다. 거부된 이벤트는 기준점을 잡지 않습니다. 수신 시각보다 10초 넘게 늦은 `timestamp`는 수신
///   시각으로 자릅니다([`convert_mac_event`]).
/// - 공통 집합에 없는 이벤트(enter/exit, gesture, 표에 없는 key 등)는 넣지 않고 `out_queued = 0`.
/// - 대기열에 반영되면 `out_queued = 1`입니다. 끝 항목과 병합된 연속 move/wheel도 반영으로 셉니다(XII.3.4).
/// - 규칙 위반은 `InvalidArgument`, 대기열이 가득 차면 `QueueFull`(둘 다 last error 설정, 입력은 버림).
///
/// # Safety
/// `event`는 `StellarMacEvent` 읽기가 유효한 포인터여야 하고, `out_queued`는 null이거나 유효해야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_runtime_submit_mac_event(
    handle: u64,
    event: *const StellarMacEvent,
    out_queued: *mut u32,
) -> StellarStatus {
    ffi_guard(move || {
        // T0 후보(XII.3.5): 잠금과 변환 전에 코어 경계 수신 시각을 기록합니다.
        let received = InstantClock.now_nanos();
        if event.is_null() {
            return StellarStatus::NullPointer;
        }
        let raw = unsafe { *event };
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let write_queued = |count: u32| {
            if !out_queued.is_null() {
                unsafe { *out_queued = count };
            }
        };
        write_queued(0);
        match convert_received(rt, &raw) {
            Ok(None) => StellarStatus::Ok,
            Ok(Some(input)) => {
                let status = queue_input(rt, input, received);
                if status == StellarStatus::Ok {
                    write_queued(1);
                }
                status
            }
            Err(status) => status,
        }
    })
}

/// 셸이 넘긴 macOS 이벤트를 runtime 시간 domain의 공통 입력으로 변환합니다(공통 집합 밖이면 `None`).
///
/// 기준점이 없으면 이 이벤트의 수신 시각으로 임시 domain을 만들고, 이벤트가 검증을 통과했을 때만 runtime에
/// 남깁니다. 거부될 이벤트가 기준점을 영구히 정하지 않게 합니다. 실패는 last error를 설정합니다.
pub(crate) fn convert_received(
    rt: &mut Runtime,
    raw: &StellarMacEvent,
) -> Result<Option<crate::input::InputEvent>, StellarStatus> {
    let anchored = rt.input_domain.is_some();
    let mut domain = match rt.input_domain.take() {
        Some(domain) => domain,
        None => {
            let anchor = InputTimeDomain::new(
                NativeTimestamp::MacEventSeconds(raw.receive_uptime),
                &InstantClock,
            );
            match anchor {
                Ok(domain) => domain,
                Err(error) => {
                    rt.last_error = Some((
                        StellarStatus::InvalidArgument,
                        format!("입력 시각 기준점 오류: {error}"),
                    ));
                    return Err(StellarStatus::InvalidArgument);
                }
            }
        }
    };
    let converted = convert_mac_event(raw, &mut domain);
    if anchored || converted.is_ok() {
        rt.input_domain = Some(domain);
    }
    converted.map_err(|error| {
        rt.last_error = Some((StellarStatus::InvalidArgument, error.to_string()));
        StellarStatus::InvalidArgument
    })
}

/// 공통 입력을 runtime 입력 대기열에 넣습니다. 끝 항목 병합도 반영으로 보고, 가득 차면 `QueueFull`입니다.
pub(crate) fn queue_input(
    rt: &mut Runtime,
    input: crate::input::InputEvent,
    received: u64,
) -> StellarStatus {
    let receipt = InputReceipt::new(input.timestamp().get(), received);
    match rt.input.push_received(input, receipt) {
        PushOutcome::Queued | PushOutcome::Coalesced => StellarStatus::Ok,
        PushOutcome::Full => {
            rt.last_error = Some((
                StellarStatus::QueueFull,
                format!("입력 대기열이 가득 찼습니다({INPUT_QUEUE_CAPACITY})"),
            ));
            StellarStatus::QueueFull
        }
    }
}

/// 입력 대기열의 다음 공통 입력 이벤트를 직렬화 바이트(`InputEvent::encode`)로 읽습니다(FIFO).
///
/// 빈 대기열은 `NoError`. `buf`가 null이면 필요한 길이만 보고하고 꺼내지 않습니다.
/// buffer가 작으면 `BufferTooSmall`(꺼내지 않음). 성공 시 이벤트를 꺼냅니다.
///
/// # Safety
/// `buf`는 null이거나 `buf_len` 바이트 쓰기가 유효해야 하고, `out_written`은 null이거나 유효해야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_runtime_poll_input(
    handle: u64,
    buf: *mut u8,
    buf_len: usize,
    out_written: *mut usize,
) -> StellarStatus {
    ffi_guard(move || {
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let Some(front) = rt.input.front() else {
            unsafe { write_len(out_written, 0) };
            return StellarStatus::NoError;
        };
        let bytes = front.encode();
        if buf.is_null() {
            unsafe { write_len(out_written, bytes.len()) };
            return StellarStatus::Ok;
        }
        if buf_len < bytes.len() {
            return StellarStatus::BufferTooSmall;
        }
        rt.input.pop();
        let out = unsafe { std::slice::from_raw_parts_mut(buf, buf_len) };
        out[..bytes.len()].copy_from_slice(&bytes);
        unsafe { write_len(out_written, bytes.len()) };
        StellarStatus::Ok
    })
}

/// 앱 runtime 완료 event를 `stellar_runtime_poll_event` 규칙으로 읽습니다.
///
/// # Safety
/// [`stellar_runtime_poll_event`]와 같습니다.
unsafe fn poll_app_event(
    rt: &Runtime,
    out_kind: *mut u32,
    buf: *mut u8,
    buf_len: usize,
    out_written: *mut usize,
) -> StellarStatus {
    let Some(app) = rt.app.as_ref() else {
        unsafe { write_len(out_written, 0) };
        return StellarStatus::NoError;
    };
    let capacity = (!buf.is_null()).then_some(buf_len);
    match app.poll_event(capacity) {
        EventPoll::Empty => {
            unsafe { write_len(out_written, 0) };
            StellarStatus::NoError
        }
        EventPoll::Pending { kind, len } => {
            if !buf.is_null() {
                return StellarStatus::BufferTooSmall;
            }
            if !out_kind.is_null() {
                unsafe { *out_kind = kind };
            }
            unsafe { write_len(out_written, len) };
            StellarStatus::Ok
        }
        EventPoll::Taken { kind, payload } => {
            if !out_kind.is_null() {
                unsafe { *out_kind = kind };
            }
            let out = unsafe { std::slice::from_raw_parts_mut(buf, buf_len) };
            out[..payload.len()].copy_from_slice(&payload);
            unsafe { write_len(out_written, payload.len()) };
            StellarStatus::Ok
        }
    }
}

/// `StellarRuntimeState` 레이아웃 버전. 2: `window_session_count` 추가(XII.2.2, 48 byte).
pub const RUNTIME_STATE_VERSION: u32 = 2;

/// `StellarDocumentInfo` 레이아웃 버전.
pub const DOCUMENT_INFO_VERSION: u32 = 1;

/// 앱 runtime 상태 snapshot 요약(고정 48 byte, C ABI).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct StellarRuntimeState {
    /// [`RUNTIME_STATE_VERSION`](코어가 씀).
    pub version: u32,
    /// 0.
    pub reserved: u32,
    /// 상태 snapshot 게시 세대(성공한 요청마다 1 증가, 0 = 아직 없음).
    pub generation: u64,
    /// 열린 프로젝트 session 수.
    pub project_count: u64,
    /// 열린 문서 session 수.
    pub document_count: u64,
    /// 완료 event를 아직 꺼내지 않은 요청 수(실행 중 포함).
    pub outstanding: u64,
    /// 열린 창 session 수(XII.2.2).
    pub window_session_count: u64,
}

/// 열린 문서 session 정보(고정 56 byte, C ABI).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct StellarDocumentInfo {
    /// [`DOCUMENT_INFO_VERSION`](코어가 씀).
    pub version: u32,
    /// 0.
    pub reserved: u32,
    /// 문서 session handle.
    pub document: u64,
    /// 소속 프로젝트 session handle.
    pub project: u64,
    /// snapshot 게시 시점의 문서 revision.
    pub revision: u64,
    /// snapshot 게시 시점의 node 수.
    pub node_count: u64,
    /// 문서 StableId 16 byte(UUID 바이트 순서).
    pub document_id: [u8; 16],
}

/// 프로젝트 폴더 열기를 요청합니다(XII.6.2 코어 측). 기다리지 않고 request id를 씁니다.
///
/// 경로는 UTF-8 ptr+len 절대 경로입니다. 결과는 `STELLAR_EVENT_PROJECT_OPENED` 또는
/// `STELLAR_EVENT_REQUEST_FAILED` event로 옵니다. 빈 경로·상대 경로·NUL 포함은
/// `InvalidArgument`, 처리 대기 요청이 가득 차면 `QueueFull`입니다(요청 없음, `out_request = 0`).
///
/// # Safety
/// `path_len > 0`이면 `path`는 `path_len` 바이트 읽기가 유효해야 하고, `out_request`는 null이거나
/// 유효해야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_project_open(
    handle: u64,
    path: *const u8,
    path_len: usize,
    out_request: *mut u64,
) -> StellarStatus {
    unsafe {
        project_path_request(
            handle,
            path,
            path_len,
            out_request,
            AppRuntime::open_project,
        )
    }
}

/// 새 폴더로 프로젝트 생성 요청. 결과는 PROJECT_CREATED 또는 REQUEST_FAILED입니다.
///
/// # Safety
/// path와 out_request의 조건은 stellar_project_open과 같습니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_project_create(
    handle: u64,
    path: *const u8,
    path_len: usize,
    out_request: *mut u64,
) -> StellarStatus {
    unsafe {
        project_path_request(
            handle,
            path,
            path_len,
            out_request,
            AppRuntime::create_project,
        )
    }
}

/// 새 폴더에 복제하고 일반 프로젝트 열기를 진행합니다.
/// # Safety
/// 입력은 지정 길이만큼 읽을 수 있는 UTF-8, out_request는 쓸 수 있는 u64여야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_project_clone(
    handle: u64,
    url: *const u8,
    url_len: usize,
    target: *const u8,
    target_len: usize,
    out_request: *mut u64,
) -> StellarStatus {
    ffi_guard(move || {
        if out_request.is_null() {
            return StellarStatus::NullPointer;
        }
        unsafe {
            *out_request = 0;
        }
        if url_len > stellar_runtime::app::EVENT_TEXT_MAX
            || target_len > stellar_runtime::app::EVENT_TEXT_MAX
        {
            return StellarStatus::InvalidArgument;
        }
        let url = match unsafe { decode_utf8_owned(url, url_len) } {
            Ok(v) => v,
            Err(e) => return e,
        };
        let target = match unsafe { decode_utf8_owned(target, target_len) } {
            Ok(v) => v,
            Err(e) => return e,
        };
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let result = match rt.app() {
            Ok(app) => app.clone_project(url, std::path::Path::new(&target)),
            Err(status) => return status,
        };
        unsafe { rt.finish_request(result, out_request) }
    })
}

/// 이 runtime에서 진행 중인 동일한 복제 요청만 취소합니다.
#[no_mangle]
pub extern "C" fn stellar_project_clone_cancel(handle: u64, request: u64) -> StellarStatus {
    ffi_guard(move || {
        let Ok(reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let Some(app) = &rt.app else {
            return StellarStatus::InvalidArgument;
        };
        app.cancel_project_clone(RequestId(request));
        StellarStatus::Ok
    })
}

unsafe fn project_path_request(
    handle: u64,
    path: *const u8,
    path_len: usize,
    out_request: *mut u64,
    submit: fn(&AppRuntime, &std::path::Path) -> Result<RequestId, RequestError>,
) -> StellarStatus {
    ffi_guard(move || {
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let root = match unsafe { decode_utf8_owned(path, path_len) } {
            Ok(root) => root,
            Err(status) => {
                rt.last_error = Some((status, "invalid project path bytes".to_string()));
                return status;
            }
        };
        let result = match rt.app() {
            Ok(app) => submit(app, std::path::Path::new(&root)),
            Err(status) => return status,
        };
        unsafe { rt.finish_request(result, out_request) }
    })
}

/// 프로젝트 session 닫기를 요청합니다. 그 아래 열린 문서도 닫습니다.
///
/// 결과는 `STELLAR_EVENT_PROJECT_CLOSED` 또는 `STELLAR_EVENT_REQUEST_FAILED` event로 옵니다.
///
/// # Safety
/// `out_request`는 null이거나 유효해야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_project_close(
    handle: u64,
    project: u64,
    out_request: *mut u64,
) -> StellarStatus {
    ffi_guard(move || {
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let result = match rt.app() {
            Ok(app) => app.close_project(ProjectSessionId(project)),
            Err(status) => return status,
        };
        unsafe { rt.finish_request(result, out_request) }
    })
}

/// 프로젝트 session 아래에서 문서 열기를 요청합니다. `document_id`는 StableId 16 byte입니다.
///
/// 결과는 `STELLAR_EVENT_DOCUMENT_OPENED` 또는 `STELLAR_EVENT_REQUEST_FAILED` event로 옵니다.
///
/// # Safety
/// `document_id`는 16 byte 읽기가 유효한 포인터여야 하고, `out_request`는 null이거나 유효해야
/// 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_document_open(
    handle: u64,
    project: u64,
    document_id: *const u8,
    out_request: *mut u64,
) -> StellarStatus {
    ffi_guard(move || {
        if document_id.is_null() {
            return StellarStatus::NullPointer;
        }
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(unsafe { std::slice::from_raw_parts(document_id, 16) });
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let result = match rt.app() {
            Ok(app) => app.open_document(ProjectSessionId(project), StableId::from_bytes(bytes)),
            Err(status) => return status,
        };
        unsafe { rt.finish_request(result, out_request) }
    })
}

/// 문서 session 닫기를 요청합니다.
///
/// 결과는 `STELLAR_EVENT_DOCUMENT_CLOSED` 또는 `STELLAR_EVENT_REQUEST_FAILED` event로 옵니다.
///
/// # Safety
/// `out_request`는 null이거나 유효해야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_document_close(
    handle: u64,
    document: u64,
    out_request: *mut u64,
) -> StellarStatus {
    ffi_guard(move || {
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let result = match rt.app() {
            Ok(app) => app.close_document(DocumentSessionId(document)),
            Err(status) => return status,
        };
        unsafe { rt.finish_request(result, out_request) }
    })
}

/// 최신 상태 snapshot 요약을 씁니다. document thread를 기다리지 않습니다.
///
/// 아직 요청이 없었으면 세대 0·개수 0입니다.
///
/// # Safety
/// `out_state`는 `StellarRuntimeState` 쓰기가 유효한 포인터여야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_runtime_state(
    handle: u64,
    out_state: *mut StellarRuntimeState,
) -> StellarStatus {
    ffi_guard(move || {
        if out_state.is_null() {
            return StellarStatus::NullPointer;
        }
        let Ok(reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let mut state = StellarRuntimeState {
            version: RUNTIME_STATE_VERSION,
            ..StellarRuntimeState::default()
        };
        if let Some(app) = rt.app.as_ref() {
            let snapshot = app.state();
            state.generation = snapshot.generation;
            state.project_count = snapshot.projects.len() as u64;
            state.document_count = snapshot.documents.len() as u64;
            state.outstanding = app.outstanding() as u64;
            state.window_session_count = snapshot.windows.len() as u64;
        }
        unsafe { *out_state = state };
        StellarStatus::Ok
    })
}

/// 열린 문서 session의 최신 snapshot 정보를 씁니다. document thread를 기다리지 않습니다.
///
/// 열려 있지 않은 문서 session은 `InvalidArgument`(last error 설정)입니다.
///
/// # Safety
/// `out_info`는 `StellarDocumentInfo` 쓰기가 유효한 포인터여야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_document_info(
    handle: u64,
    document: u64,
    out_info: *mut StellarDocumentInfo,
) -> StellarStatus {
    ffi_guard(move || {
        if out_info.is_null() {
            return StellarStatus::NullPointer;
        }
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let snapshot = rt.app.as_ref().map(AppRuntime::state);
        let Some(summary) = snapshot
            .as_ref()
            .and_then(|state| state.document(DocumentSessionId(document)))
        else {
            rt.last_error = Some((
                StellarStatus::InvalidArgument,
                format!("열려 있지 않은 문서 session입니다: {document}"),
            ));
            return StellarStatus::InvalidArgument;
        };
        let info = StellarDocumentInfo {
            version: DOCUMENT_INFO_VERSION,
            reserved: 0,
            document: summary.document.0,
            project: summary.project.0,
            revision: summary.revision.0,
            node_count: summary.node_count,
            document_id: summary.document_id.to_bytes(),
        };
        unsafe { *out_info = info };
        StellarStatus::Ok
    })
}

/// 현재 살아 있는 runtime handle 수(누수 검증용 진단 helper).
#[no_mangle]
pub extern "C" fn stellar_runtime_live_count() -> u64 {
    catch_unwind(|| {
        registry()
            .lock()
            .map(|reg| reg.live.len() as u64)
            .unwrap_or(u64::MAX)
    })
    .unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create() -> u64 {
        let mut h = 0u64;
        let s = unsafe { stellar_runtime_create(&mut h) };
        assert_eq!(s, StellarStatus::Ok);
        assert!(h != 0);
        h
    }

    #[test]
    fn header_declares_session_constants_and_layouts() {
        use stellar_runtime::app::{
            event_kind, RequestFailure, EVENT_SCHEMA_VERSION, EVENT_TEXT_MAX,
        };

        let header = include_str!("../include/stellar_ffi.h");
        let define = |name: &str, value: String| {
            let line = format!("#define {name} {value}\n");
            assert!(header.contains(&line), "헤더에 {line:?} 없음");
        };
        define(
            "STELLAR_EVENT_SCHEMA_VERSION",
            EVENT_SCHEMA_VERSION.to_string(),
        );
        define("STELLAR_EVENT_TEXT_MAX", EVENT_TEXT_MAX.to_string());
        for (name, kind) in [
            ("STELLAR_EVENT_PROJECT_OPENED", event_kind::PROJECT_OPENED),
            ("STELLAR_EVENT_PROJECT_TRUST", event_kind::PROJECT_TRUST),
            ("STELLAR_EVENT_PROJECT_CREATED", event_kind::PROJECT_CREATED),
            ("STELLAR_EVENT_PROJECT_CLOSED", event_kind::PROJECT_CLOSED),
            ("STELLAR_EVENT_DOCUMENT_OPENED", event_kind::DOCUMENT_OPENED),
            ("STELLAR_EVENT_DOCUMENT_CLOSED", event_kind::DOCUMENT_CLOSED),
            ("STELLAR_EVENT_REQUEST_FAILED", event_kind::REQUEST_FAILED),
            (
                "STELLAR_EVENT_WINDOW_SESSION_OPENED",
                event_kind::WINDOW_SESSION_OPENED,
            ),
            (
                "STELLAR_EVENT_WINDOW_SESSION_CLOSED",
                event_kind::WINDOW_SESSION_CLOSED,
            ),
            (
                "STELLAR_EVENT_WINDOW_VIEW_CHANGED",
                event_kind::WINDOW_VIEW_CHANGED,
            ),
            (
                "STELLAR_EVENT_HISTORY_REPLAYED",
                event_kind::HISTORY_REPLAYED,
            ),
            (
                "STELLAR_EVENT_WINDOW_SESSION_SAVED",
                event_kind::WINDOW_SESSION_SAVED,
            ),
        ] {
            define(name, format!("{kind:#06x}"));
        }
        define(
            "STELLAR_EVENT_CAPACITY",
            AppRuntime::DEFAULT_EVENT_CAPACITY.to_string(),
        );
        let failures = [
            ("UNKNOWN_PROJECT", RequestFailure::UnknownProject),
            ("UNKNOWN_DOCUMENT", RequestFailure::UnknownDocument),
            (
                "DOCUMENT_IN_OTHER_PROJECT",
                RequestFailure::DocumentInOtherProject,
            ),
            ("NOT_A_REPOSITORY", RequestFailure::NotARepository),
            ("NOT_A_STELLAR_PROJECT", RequestFailure::NotAStellarProject),
            ("MANIFEST_UNREADABLE", RequestFailure::ManifestUnreadable),
            ("MANIFEST_CORRUPT", RequestFailure::ManifestCorrupt),
            ("MANIFEST_INVALID", RequestFailure::ManifestInvalid),
            ("INVALID_PROJECT_ID", RequestFailure::InvalidProjectId),
            ("UNTRUSTED_SYMLINK", RequestFailure::UntrustedSymlink),
            ("PATH_UNRESOLVED", RequestFailure::PathUnresolved),
            (
                "UNKNOWN_WINDOW_SESSION",
                RequestFailure::UnknownWindowSession,
            ),
            (
                "WINDOW_SESSION_LOAD_FAILED",
                RequestFailure::WindowSessionLoadFailed,
            ),
            ("UNKNOWN_VIEW", RequestFailure::UnknownView),
            ("NO_ACTIVE_VIEW", RequestFailure::NoActiveView),
            ("SAVE_STALE", RequestFailure::SaveStale),
            ("SAVE_FAILED", RequestFailure::SaveFailed),
            ("HISTORY_UNAVAILABLE", RequestFailure::HistoryUnavailable),
            ("INVALID_VIEWPORT", RequestFailure::InvalidViewport),
            ("TRUST_UNAVAILABLE", RequestFailure::TrustUnavailable),
            ("PROJECT_CREATE_FAILED", RequestFailure::ProjectCreateFailed),
            ("PROJECT_CLONE_FAILED", RequestFailure::ProjectCloneFailed),
            ("CLONE_TARGET_EXISTS", RequestFailure::CloneTargetExists),
            ("CLONE_CANCELLED", RequestFailure::CloneCancelled),
            ("NODE_LOCKED", RequestFailure::NodeLocked),
        ];
        assert_eq!(
            failures.len(),
            RequestFailure::ALL.len(),
            "모든 실패 코드 노출"
        );
        for (name, failure) in failures {
            define(
                &format!("STELLAR_FAILURE_{name}"),
                failure.code().to_string(),
            );
        }
        define(
            "STELLAR_RUNTIME_STATE_VERSION",
            RUNTIME_STATE_VERSION.to_string(),
        );
        define(
            "STELLAR_DOCUMENT_INFO_VERSION",
            DOCUMENT_INFO_VERSION.to_string(),
        );
        assert!(header.contains(&format!(
            "sizeof(StellarRuntimeState) == {}",
            std::mem::size_of::<StellarRuntimeState>()
        )));
        assert!(header.contains(&format!(
            "sizeof(StellarDocumentInfo) == {}",
            std::mem::size_of::<StellarDocumentInfo>()
        )));
        define(
            "STELLAR_WINDOW_SESSION_INFO_VERSION",
            window_session::WINDOW_SESSION_INFO_VERSION.to_string(),
        );
        define(
            "STELLAR_WINDOW_VIEW_INFO_VERSION",
            window_session::WINDOW_VIEW_INFO_VERSION.to_string(),
        );
        for (name, value) in [
            ("IDLE", window_session::autosave_state::IDLE),
            ("PENDING", window_session::autosave_state::PENDING),
            ("SAVING", window_session::autosave_state::SAVING),
            ("FAILED", window_session::autosave_state::FAILED),
            ("STALE", window_session::autosave_state::STALE),
        ] {
            define(&format!("STELLAR_AUTOSAVE_{name}"), value.to_string());
        }
        assert!(header.contains(&format!(
            "sizeof(StellarWindowViewInfo) == {}",
            std::mem::size_of::<window_session::StellarWindowViewInfo>()
        )));
        assert!(header.contains(&format!(
            "sizeof(StellarWindowSessionInfo) == {}",
            std::mem::size_of::<window_session::StellarWindowSessionInfo>()
        )));
        let commands = [
            ("UNDO", stellar_runtime::app_command::AppCommand::Undo),
            ("REDO", stellar_runtime::app_command::AppCommand::Redo),
            (
                "SAVE_NOW",
                stellar_runtime::app_command::AppCommand::SaveNow,
            ),
            ("ZOOM_IN", stellar_runtime::app_command::AppCommand::ZoomIn),
            (
                "ZOOM_OUT",
                stellar_runtime::app_command::AppCommand::ZoomOut,
            ),
            (
                "ZOOM_ACTUAL_SIZE",
                stellar_runtime::app_command::AppCommand::ZoomToActualSize,
            ),
        ];
        assert_eq!(
            commands.len(),
            stellar_runtime::app_command::AppCommand::ALL.len(),
            "모든 명령 코드 노출"
        );
        for (name, command) in commands {
            define(
                &format!("STELLAR_COMMAND_{name}"),
                command.code().to_string(),
            );
        }
        for (name, value) in [
            ("STELLAR_PICK_TOGGLE", crate::canvas_gesture::PICK_TOGGLE),
            ("STELLAR_PICK_DEEP", crate::canvas_gesture::PICK_DEEP),
            ("STELLAR_PICK_ENTER", crate::canvas_gesture::PICK_ENTER),
            ("STELLAR_PICK_PRESS", crate::canvas_gesture::PICK_PRESS),
            ("STELLAR_PICK_RELEASE", crate::canvas_gesture::PICK_RELEASE),
            ("STELLAR_AREA_CONTAIN", crate::canvas_gesture::AREA_CONTAIN),
            ("STELLAR_AREA_ADD", crate::canvas_gesture::AREA_ADD),
            (
                "STELLAR_MOVE_DUPLICATE",
                crate::canvas_gesture::MOVE_DUPLICATE,
            ),
            (
                "STELLAR_MOVE_PARENT_SPACE",
                crate::canvas_gesture::MOVE_PARENT_SPACE,
            ),
            (
                "STELLAR_CANVAS_ITEM_MOVABLE",
                crate::canvas_gesture::ITEM_MOVABLE,
            ),
            (
                "STELLAR_CANVAS_ITEM_RESIZABLE",
                crate::canvas_gesture::ITEM_RESIZABLE,
            ),
            (
                "STELLAR_CANVAS_ITEM_RADIUS",
                crate::canvas_gesture::ITEM_RADIUS,
            ),
            (
                "STELLAR_CANVAS_ITEM_RADIUS_PER_CORNER",
                crate::canvas_gesture::ITEM_RADIUS_PER_CORNER,
            ),
            (
                "STELLAR_CANVAS_ITEM_FIXED_WIDTH",
                crate::canvas_gesture::ITEM_FIXED_WIDTH,
            ),
            (
                "STELLAR_CANVAS_ITEM_FIXED_HEIGHT",
                crate::canvas_gesture::ITEM_FIXED_HEIGHT,
            ),
        ] {
            define(name, value.to_string());
        }
        for function in [
            "stellar_window_session_open",
            "stellar_window_session_close",
            "stellar_window_session_info",
            "stellar_window_session_perform",
            "stellar_window_session_select",
            "stellar_window_layer_rename",
            "stellar_window_layer_set_flag",
            "stellar_window_context_select",
            "stellar_window_view_outline",
            "stellar_window_session_open_view",
            "stellar_window_session_insert_frame",
            "stellar_window_session_insert_shape",
            "stellar_window_session_zoom_by",
            "stellar_window_canvas_pick",
            "stellar_window_canvas_pick_area",
            "stellar_window_canvas_move",
            "stellar_window_canvas_resize",
            "stellar_window_canvas_line_end",
            "stellar_window_canvas_radius",
            "stellar_window_canvas_selection",
            "stellar_window_selection_target",
            "stellar_window_edit_selection",
            "stellar_text_begin",
            "stellar_text_mark",
            "stellar_text_commit",
            "stellar_text_cancel",
            "stellar_text_replace",
            "stellar_text_content",
            "stellar_window_copy_selection",
            "stellar_window_paste_selection",
            "stellar_command_code",
            "stellar_window_view_info",
        ] {
            assert!(
                header.contains(&format!("StellarStatus {function}(")),
                "헤더에 {function} 없음"
            );
        }
    }

    mod project_session {
        use super::*;
        use std::path::PathBuf;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};

        use stellar_runtime::app::{RequestFailure, RuntimeEvent};

        struct TempDir {
            path: PathBuf,
        }

        impl TempDir {
            fn new(tag: &str) -> TempDir {
                static COUNTER: AtomicUsize = AtomicUsize::new(0);
                let n = COUNTER.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir().join(format!(
                    "stellar-ffi-session-{tag}-{}-{n}",
                    std::process::id()
                ));
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path).unwrap();
                TempDir { path }
            }
        }

        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.path);
            }
        }

        fn open_project(h: u64, path: &[u8]) -> (StellarStatus, u64) {
            let mut request = 99u64;
            let status =
                unsafe { stellar_project_open(h, path.as_ptr(), path.len(), &mut request) };
            (status, request)
        }

        /// 다음 event를 C ABI로 읽습니다(길이 조회 → buffer). 새 프로젝트 생성은 Git을 여러 번 실행하므로 상한이 넉넉합니다.
        fn next_event(h: u64) -> (u32, Vec<u8>) {
            let deadline = Instant::now() + Duration::from_secs(60);
            loop {
                let mut kind = 0u32;
                let mut need = 0usize;
                let status = unsafe {
                    stellar_runtime_poll_event(h, &mut kind, std::ptr::null_mut(), 0, &mut need)
                };
                if status == StellarStatus::Ok {
                    let mut buf = vec![0u8; need];
                    let mut written = 0usize;
                    let mut taken_kind = 0u32;
                    let status = unsafe {
                        stellar_runtime_poll_event(
                            h,
                            &mut taken_kind,
                            buf.as_mut_ptr(),
                            buf.len(),
                            &mut written,
                        )
                    };
                    assert_eq!(status, StellarStatus::Ok);
                    assert_eq!(taken_kind, kind);
                    buf.truncate(written);
                    return (kind, buf);
                }
                assert_eq!(status, StellarStatus::NoError);
                assert!(Instant::now() < deadline, "event가 오지 않았습니다");
                std::thread::yield_now();
            }
        }

        fn next_runtime_event(h: u64) -> RuntimeEvent {
            let (kind, payload) = next_event(h);
            RuntimeEvent::decode(kind, &payload).expect("event payload")
        }

        fn state(h: u64) -> StellarRuntimeState {
            let mut state = StellarRuntimeState::default();
            assert_eq!(
                unsafe { stellar_runtime_state(h, &mut state) },
                StellarStatus::Ok
            );
            state
        }

        #[test]
        fn create_via_abi_reopens_in_an_editable_window_and_preserves_existing_folder() {
            use crate::window_session::{
                stellar_window_session_open, stellar_window_view_info, StellarWindowViewInfo,
            };
            // 사용자가 Git 자체의 전역 설정 경로를 지정한 경우 해당 identity를 그대로 씁니다. 이 프로세스에서 Git을 실행하는
            // 시험은 이것 하나입니다.
            let parent = TempDir::new("new-project");
            let config = parent.path.join("my-git-config");
            std::fs::write(&config, "[user]\n name = Create Fixture\n email = create@example.invalid\n[commit]\n gpgsign = false\n[core]\n hooksPath = /dev/null\n[init]\n defaultBranch = other\n").unwrap();
            std::env::set_var("GIT_CONFIG_GLOBAL", &config);
            for key in [
                "GIT_AUTHOR_NAME",
                "GIT_AUTHOR_EMAIL",
                "GIT_COMMITTER_NAME",
                "GIT_COMMITTER_EMAIL",
                "EMAIL",
            ] {
                std::env::remove_var(key);
            }
            let path = parent.path.join("새 프로젝트");
            let bytes = path.as_os_str().as_encoded_bytes();
            let h = create();
            let mut request = 0;
            let create_at = |request: &mut u64| unsafe {
                stellar_project_create(h, bytes.as_ptr(), bytes.len(), request)
            };
            assert_eq!(create_at(&mut request), StellarStatus::Ok);
            let RuntimeEvent::ProjectCreated {
                request: done,
                git_state,
            } = next_runtime_event(h)
            else {
                panic!("create event expected");
            };
            assert_eq!(done.0, request);
            assert_eq!(git_state, 0, "Git가 선택한 신원으로 최초 커밋 생성");
            let head = std::fs::read_to_string(path.join(".git/HEAD")).unwrap();
            assert_eq!(head, "ref: refs/heads/main\n", "전역 설정과 무관하게 main");
            let log = std::fs::read_to_string(path.join(".git/logs/HEAD")).unwrap();
            assert_eq!(log.lines().count(), 1, "{log}");
            assert!(
                log.contains(" Create Fixture <create@example.invalid> "),
                "{log}"
            );
            assert_eq!(state(h).project_count, 0);
            assert_eq!(open_project(h, bytes).0, StellarStatus::Ok);
            let RuntimeEvent::ProjectOpened { project, name, .. } = next_runtime_event(h) else {
                panic!("open event expected");
            };
            assert_eq!(name, "새 프로젝트");
            assert_eq!(
                unsafe { stellar_window_session_open(h, project.0, &mut request) },
                StellarStatus::Ok
            );
            let RuntimeEvent::WindowSessionOpened {
                session,
                document_id,
                generation,
                ..
            } = next_runtime_event(h)
            else {
                panic!("window event expected");
            };
            assert_ne!(document_id, StableId::NIL);
            assert_eq!(generation, 1);
            let mut info = StellarWindowViewInfo::default();
            assert_eq!(
                unsafe { stellar_window_view_info(h, session.0, &mut info) },
                StellarStatus::Ok
            );
            assert_eq!((info.has_view, info.tab_count), (1, 1));
            assert_eq!(create_at(&mut request), StellarStatus::Ok);
            assert!(matches!(
                next_runtime_event(h),
                RuntimeEvent::RequestFailed {
                    failure: RequestFailure::ProjectCreateFailed,
                    ..
                }
            ));
            assert_eq!(stellar_runtime_destroy(h), StellarStatus::Ok);
        }
    }
}
