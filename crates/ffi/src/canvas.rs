//! 창 캔버스 C ABI(ADR-0028): 저장된 Free Frame scene과 같은 게시 snapshot의 카메라를 macOS 창으로 복사하고,
//! 창 하나를 대상으로 셸 입력을 받아 코어가 해석합니다.

use stellar_core_types::clock::MonotonicClock;
use stellar_core_types::color::{Color, ColorSpace};
use stellar_core_types::ids::StableId;
use stellar_core_types::revision::DocumentRevision;
use stellar_core_types::value::{Transform2D, Vec2};
use stellar_runtime::app::text_input::MAX_CONFIRMED_TEXT_BYTES;
use stellar_runtime::app::{ScreenContent, WindowSessionHandle};
use stellar_runtime::canvas::CanvasFrame;

use crate::input::{InputEvent, InputEventKind, Modifiers, WheelDeltaUnit};
use crate::input_macos::StellarMacEvent;
use crate::{convert_received, ffi_guard, queue_input, registry, InstantClock, StellarStatus};

/// 일반 wheel 한 줄(notch)을 화면 point로 환산하는 값입니다. precise scrolling(trackpad)은 point 그대로 씁니다.
pub const WHEEL_LINE_POINTS: f64 = 10.0;

/// 수식키 없는(또는 Shift만 누른) wheel·trackpad 스크롤이면 창 팬 양(화면 point, 내용 이동 방향)을 돌려줍니다.
///
/// 공통 wheel delta는 scroll 양(x 오른쪽·y 아래쪽 양수, AppKit 시스템 스크롤 방향 적용 뒤)이고 팬은 내용
/// 이동이라 부호가 반대입니다. Shift+휠은 시스템이 가로 delta로 바꿔 주므로 그대로 가로 팬입니다(UX 명세 5.1,
/// ADR-0071 UX.3.1). Control·Option·Command가 눌린 스크롤은 팬이 아닙니다(⌘ 스크롤 줌은 셸이 `zoom_by`로 보냄,
/// Caps Lock은 상태라 보지 않습니다).
pub(crate) fn wheel_pan_points(input: &InputEvent) -> Option<(f64, f64)> {
    let InputEventKind::Wheel(wheel) = input.kind() else {
        return None;
    };
    let held = [Modifiers::CONTROL, Modifiers::ALT, Modifiers::META];
    if held
        .iter()
        .any(|modifier| wheel.modifiers.contains(*modifier))
    {
        return None;
    }
    let scale = match wheel.unit {
        WheelDeltaUnit::Point => 1.0,
        WheelDeltaUnit::Line => WHEEL_LINE_POINTS,
    };
    Some((
        -f64::from(wheel.delta.x()) * scale,
        -f64::from(wheel.delta.y()) * scale,
    ))
}

/// 창 session 하나를 대상으로 macOS 입력 이벤트를 제출합니다. 해석은 코어가 합니다.
///
/// - 변환·시간 domain 규칙은 `stellar_runtime_submit_mac_event`와 같습니다.
/// - 수식키 없는 wheel·trackpad 스크롤은 그 창의 팬입니다([`wheel_pan_points`]). 새 팬 요청을 접수하면
///   `out_request`에 request id를 쓰고 완료는 `WINDOW_VIEW_CHANGED` 또는 `REQUEST_FAILED`입니다. 아직 반영되지
///   않은 팬에 더했거나 이동량이 0이면 `out_request`는 0입니다. 접수가 거부되면(`STELLAR_QUEUE_FULL`) 이동량은
///   버리지 않고 다음 스크롤과 함께 제출합니다.
/// - 그 밖의 이벤트는 runtime 입력 대기열에 넣고 `out_request`는 0입니다.
///
/// # Safety
/// `event`는 `StellarMacEvent` 읽기가 유효한 포인터, `out_request`는 null이거나 `u64` 쓰기가 유효해야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_session_submit_mac_event(
    handle: u64,
    session: u64,
    event: *const StellarMacEvent,
    out_request: *mut u64,
) -> StellarStatus {
    ffi_guard(move || {
        let received = InstantClock.now_nanos();
        if !out_request.is_null() {
            unsafe { out_request.write(0) };
        }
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
        let input = match convert_received(rt, &raw) {
            Ok(Some(input)) => input,
            Ok(None) => return StellarStatus::Ok,
            Err(status) => return status,
        };
        let Some((dx, dy)) = wheel_pan_points(&input) else {
            return queue_input(rt, input, received);
        };
        if dx == 0.0 && dy == 0.0 {
            return StellarStatus::Ok;
        }
        let result = match rt.app() {
            Ok(app) => app.wheel_pan(WindowSessionHandle(session), dx, dy),
            Err(status) => return status,
        };
        match result {
            Ok(Some(request)) => unsafe { rt.finish_request(Ok(request), out_request) },
            Ok(None) => StellarStatus::Ok,
            Err(error) => unsafe { rt.finish_request(Err(error), out_request) },
        }
    })
}

/// C ABI의 선택적 비연관 RGBA. 색공간 tag 0은 색 없음입니다.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct StellarCanvasColor {
    space: u32,
    rgba: [f32; 4],
}

impl From<Option<Color>> for StellarCanvasColor {
    fn from(color: Option<Color>) -> Self {
        color.map_or_else(Self::default, |c| Self {
            space: u32::from(c.space().tag()),
            rgba: [c.r(), c.g(), c.b(), c.alpha()],
        })
    }
}

impl StellarCanvasColor {
    pub(crate) fn decode(self) -> Result<Option<Color>, StellarStatus> {
        if self.space == 0 {
            return Ok(None);
        }
        let space = u8::try_from(self.space)
            .ok()
            .and_then(ColorSpace::from_tag)
            .ok_or(StellarStatus::InvalidArgument)?;
        let [r, g, b, a] = self.rgba;
        Color::new(space, r, g, b, a)
            .map(Some)
            .map_err(|_| StellarStatus::InvalidArgument)
    }
}

/// 한 Frame의 그리기 정보. C 레이아웃은 stellar_ffi.h와 공유합니다.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct StellarCanvasFrame {
    id: [u8; 16],
    parent: u32,
    flags: u32,
    world: [f32; 6],
    size: [f32; 2],
    radii: [f32; 4],
    fill: StellarCanvasColor,
    border: StellarCanvasColor,
    border_width: f32,
    fit: u8,
}

fn affine(t: Transform2D) -> [f32; 6] {
    let (a, b, c, d, x, y) = t.components();
    [a, b, c, d, x, y]
}

impl From<&CanvasFrame> for StellarCanvasFrame {
    fn from(frame: &CanvasFrame) -> Self {
        let size = frame.geometry.rect.size();
        let (tl, tr, br, bl) = frame.geometry.radii.components();
        Self {
            id: frame.id.to_bytes(),
            parent: frame.parent.unwrap_or(u32::MAX),
            flags: u32::from(frame.clip_children)
                | (u32::from(frame.hit_target) << 1)
                | (u32::from(frame.rectangle_shape) << 2)
                | (u32::from(frame.instance_frame) << 3)
                | (u32::from(frame.text_node) << 4)
                | (u32::from(frame.image_asset.is_some()) << 5)
                | (u32::from(frame.path_shape) << 6),
            world: affine(frame.world),
            size: [size.width(), size.height()],
            radii: [tl, tr, br, bl],
            fill: frame.background.into(),
            border: frame.border.map(|b| b.color).into(),
            border_width: frame.border.map_or(0.0, |b| b.thickness()),
            fit: frame.image_fit.map_or(0, |fit| fit as u8),
        }
    }
}

/// 한 조회에서 사용한 View, revision, 카메라 및 목록 길이.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct StellarCanvasInfo {
    revision: u64,
    view: [u8; 16],
    primary: [u8; 16],
    camera: [f32; 6],
    count: u32,
    skipped: u32,
}

/// 현재 창의 active view에 대해 같은 snapshot의 metadata와 선택적 painter 목록을 돌려줍니다.
///
/// # Safety
/// `info`는 쓰기 가능한 포인터이고 `rows`는 null이거나 `capacity`개 항목의 정렬된 쓰기 버퍼여야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_canvas(
    handle: u64,
    session: u64,
    width: f32,
    height: f32,
    info: *mut StellarCanvasInfo,
    rows: *mut StellarCanvasFrame,
    capacity: usize,
) -> StellarStatus {
    ffi_guard(move || {
        if info.is_null() {
            return StellarStatus::NullPointer;
        }
        unsafe { info.write(StellarCanvasInfo::default()) };
        if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
            return StellarStatus::InvalidArgument;
        }
        let state = {
            let Ok(reg) = registry().lock() else {
                return StellarStatus::Internal;
            };
            let Some(runtime) = reg.live.get(&handle) else {
                return StellarStatus::InvalidHandle;
            };
            let Some(app) = &runtime.app else {
                return StellarStatus::InvalidArgument;
            };
            app.state()
        };
        let Some(window) = state.window(WindowSessionHandle(session)) else {
            return StellarStatus::InvalidArgument;
        };
        let (Some(scene), Some(view), Some(viewport)) =
            (&window.canvas, window.active_view, window.viewport)
        else {
            return StellarStatus::NoError;
        };
        let Some(camera) = viewport.world_to_view(width, height) else {
            return StellarStatus::InvalidArgument;
        };
        let Ok(count) = u32::try_from(scene.frames.len()) else {
            return StellarStatus::Internal;
        };
        unsafe {
            info.write(StellarCanvasInfo {
                revision: window.revision.0,
                view: view.to_bytes(),
                primary: window.primary_selection.map_or([0; 16], |id| id.to_bytes()),
                camera: affine(camera),
                count,
                skipped: scene.skipped,
            })
        };
        if rows.is_null() {
            return StellarStatus::Ok;
        }
        if capacity < scene.frames.len() {
            return StellarStatus::BufferTooSmall;
        }
        for (index, frame) in scene.frames.iter().enumerate() {
            unsafe {
                rows.add(index).write(frame.into());
            }
        }
        StellarStatus::Ok
    })
}

/// Writes the loaded components that the canvas can draw as UTF-8 JSON `[{"id", "name"}]`. `out_len` always gets the full
/// length. A null `buf` only asks for it. Reads the published state without waiting for the document thread.
/// # Safety
/// `buf` must be null or writable for `capacity` bytes, and `out_len` writable for one usize.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_canvas_components(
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
        let state = {
            let Ok(reg) = registry().lock() else {
                return StellarStatus::Internal;
            };
            let Some(runtime) = reg.live.get(&handle) else {
                return StellarStatus::InvalidHandle;
            };
            let Some(app) = &runtime.app else {
                return StellarStatus::InvalidArgument;
            };
            app.state()
        };
        let Some(rows) = state.canvas_components(WindowSessionHandle(session)) else {
            return StellarStatus::InvalidArgument;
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

/// Places one component or one text at `(x, y)` in the root Frame of the active screen and selects it with one Undo entry.
/// Give either `component` or a nonempty `text`. Completion is `WINDOW_VIEW_CHANGED` or `REQUEST_FAILED`.
/// # Safety
/// `view` must cover 16 readable bytes, `component` must be null or cover 16, and `text` must cover `text_len` readable
/// bytes. `out_request` must be null or writable for one u64.
#[no_mangle]
pub unsafe extern "C" fn stellar_window_add_content(
    handle: u64,
    session: u64,
    view: *const [u8; 16],
    revision: u64,
    x: f32,
    y: f32,
    component: *const [u8; 16],
    text: *const u8,
    text_len: usize,
    out_request: *mut u64,
) -> StellarStatus {
    ffi_guard(move || {
        if !out_request.is_null() {
            unsafe { out_request.write(0) };
        }
        if view.is_null() {
            return StellarStatus::NullPointer;
        }
        let Ok(origin) = Vec2::new(x, y) else {
            return StellarStatus::InvalidArgument;
        };
        let content = match (unsafe { component.as_ref() }, text_len) {
            (Some(id), 0) => ScreenContent::Component(StableId::from_bytes(*id)),
            (None, 1..=MAX_CONFIRMED_TEXT_BYTES) => {
                match unsafe { crate::decode_utf8_owned(text, text_len) } {
                    Ok(text) => ScreenContent::Text(text),
                    Err(status) => return status,
                }
            }
            _ => return StellarStatus::InvalidArgument,
        };
        let view = StableId::from_bytes(unsafe { *view });
        let Ok(mut reg) = registry().lock() else {
            return StellarStatus::Internal;
        };
        let Some(rt) = reg.live.get_mut(&handle) else {
            return StellarStatus::InvalidHandle;
        };
        let result = match rt.app() {
            Ok(app) => app.add_screen_content(
                WindowSessionHandle(session),
                view,
                DocumentRevision(revision),
                origin,
                content,
            ),
            Err(status) => return status,
        };
        unsafe { rt.finish_request(result, out_request) }
    })
}

/// 이미지 행의 object-fit 배치를 계산합니다(`ImageFit::place`). 셸은 디코드한 원본 픽셀 크기만 넘기고 결과 사각형에
/// 그리기만 합니다. `fit`은 표시 행의 tag, `bounds`는 행의 local 상자(x, y, width, height)입니다.
/// # Safety
/// `bounds`는 float 4개를 읽을 수 있어야 하고 `out_rect`는 float 4개, `out_clip`은 u8 하나를 쓸 수 있어야 합니다.
#[no_mangle]
pub unsafe extern "C" fn stellar_image_fit_place(
    fit: u8,
    bounds: *const f32,
    intrinsic_width: f32,
    intrinsic_height: f32,
    out_rect: *mut f32,
    out_clip: *mut u8,
) -> StellarStatus {
    ffi_guard(|| {
        if bounds.is_null() || out_rect.is_null() || out_clip.is_null() {
            return StellarStatus::NullPointer;
        }
        let input = unsafe { std::slice::from_raw_parts(bounds, 4) };
        let Some((rect, clip)) = stellar_runtime::canvas::image_placement(
            fit,
            [input[0], input[1], input[2], input[3]],
            [intrinsic_width, intrinsic_height],
        ) else {
            return StellarStatus::InvalidArgument;
        };
        unsafe {
            std::ptr::copy_nonoverlapping(rect.as_ptr(), out_rect, 4);
            *out_clip = u8::from(clip);
        }
        StellarStatus::Ok
    })
}
