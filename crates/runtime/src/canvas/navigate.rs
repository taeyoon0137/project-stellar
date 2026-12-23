//! 줌·팬 입력을 camera(viewport)에 연결 (XII.10.37, ADR-0117 결정 8.2).
//!
//! [`Navigator`]는 창 하나의 탐색 상태(Hand 드래그 위치, 관성 차단, smart magnify 이전 viewport)를 들고 입력 하나를
//! 새 [`CanvasViewport`]로 바꿉니다. 문서 geometry·history는 바꾸지 않습니다. 배율 상하한·줌 단계는 ADR-0104 값
//! (`tool_units`, `view_tabs`)입니다.
//!
//! | 입력 | 결과 |
//! |---|---|
//! | 핀치 | 커서 기준 `× (1 + magnification)` |
//! | 정밀 스크롤·관성 | 팬(새 제스처가 시작되면 남은 관성 event를 버림) |
//! | ⌘+스크롤 | 커서 기준 `× 2^(dy/100)` |
//! | 마우스 휠(정밀 아님) Shift | 세로 값을 가로 팬으로 |
//! | Hand·Space 드래그 | pointer 화면 이동만큼 팬 |
//! | Zoom 도구 클릭·Option-클릭 | 커서 기준 다음·이전 줌 단계 |
//! | Zoom 도구 영역 | 그 world 영역을 화면에 맞춤(3pt 미만은 클릭) |
//! | smart magnify | 선택 맞춤(없으면 100%)과 이전 viewport를 번갈아 |

use stellar_commands::view_tabs::CanvasViewport;

use crate::canvas::tool_units::{zoom_in_step, zoom_out_step, DRAG_THRESHOLD_PT};
use crate::input_gesture::{GesturePhase, MomentumPhase, NavigationInput};
use crate::window_session::ProjectWindowSession;

/// 맞춤 여백: 화면 짧은 변의 비율.
pub const FIT_PADDING: f64 = 0.05;
/// ⌘+스크롤 배율: `2^(dy / ZOOM_SCROLL_PT_PER_DOUBLING)`.
pub const ZOOM_SCROLL_PT_PER_DOUBLING: f64 = 100.0;

/// 창별 탐색 상태.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Navigator {
    hand: Option<[f64; 2]>,
    /// 관성 진행 중 새 제스처가 시작됨: 다음 관성 시작 전까지 관성 event를 버립니다.
    momentum_blocked: bool,
    momentum_live: bool,
    smart_previous: Option<CanvasViewport>,
}

fn anchor(location: [f64; 2], size: [f64; 2]) -> (f64, f64) {
    (location[0] - size[0] / 2.0, location[1] - size[1] / 2.0)
}

/// world 상자 `rect`(x, y, w, h)를 화면 `size`에 여백을 두고 맞춘 viewport.
pub fn fit(rect: [f64; 4], size: [f64; 2]) -> Option<CanvasViewport> {
    if !rect.iter().chain(size.iter()).all(|v| v.is_finite()) || size[0] <= 0.0 || size[1] <= 0.0 {
        return None;
    }
    let pad = FIT_PADDING * size[0].min(size[1]);
    let avail = [
        (size[0] - 2.0 * pad).max(1.0),
        (size[1] - 2.0 * pad).max(1.0),
    ];
    let zoom = match (rect[2] > 0.0, rect[3] > 0.0) {
        (true, true) => (avail[0] / rect[2]).min(avail[1] / rect[3]),
        (true, false) => avail[0] / rect[2],
        (false, true) => avail[1] / rect[3],
        (false, false) => 1.0,
    };
    CanvasViewport::new(rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0, zoom).ok()
}

/// 화면 점의 world 좌표.
pub fn screen_to_world(viewport: CanvasViewport, size: [f64; 2], p: [f64; 2]) -> [f64; 2] {
    [
        viewport.center_x() + (p[0] - size[0] / 2.0) / viewport.zoom(),
        viewport.center_y() + (p[1] - size[1] / 2.0) / viewport.zoom(),
    ]
}

impl Navigator {
    /// 새 상태.
    pub fn new() -> Navigator {
        Navigator::default()
    }

    /// 입력 하나를 적용한 viewport. 바뀌지 않으면 `None`입니다. `selection`은 smart magnify가 맞출 선택 world
    /// 경계입니다.
    pub fn apply(
        &mut self,
        viewport: CanvasViewport,
        size: [f64; 2],
        input: NavigationInput,
        selection: Option<[f64; 4]>,
    ) -> Option<CanvasViewport> {
        input.validate().ok()?;
        if !matches!(input, NavigationInput::SmartMagnify { .. }) {
            self.smart_previous = None;
        }
        let next = match input {
            NavigationInput::Magnify {
                magnification,
                location,
                ..
            } => {
                let (ax, ay) = anchor(location, size);
                viewport.zoomed(1.0 + magnification, ax, ay).ok()
            }
            NavigationInput::Scroll {
                delta,
                precise,
                phase,
                momentum,
                modifiers,
                location,
            } => {
                match momentum {
                    MomentumPhase::Began => {
                        self.momentum_blocked = false;
                        self.momentum_live = true;
                    }
                    MomentumPhase::Ended => {
                        self.momentum_live = false;
                        self.momentum_blocked = false;
                        return None;
                    }
                    MomentumPhase::Changed if self.momentum_blocked => return None,
                    _ => {}
                }
                if phase == Some(GesturePhase::Began) && self.momentum_live {
                    self.momentum_blocked = true;
                    self.momentum_live = false;
                }
                if modifiers.command {
                    let (ax, ay) = anchor(location, size);
                    let factor = 2f64.powf(delta[1] / ZOOM_SCROLL_PT_PER_DOUBLING);
                    viewport.zoomed(factor, ax, ay).ok()
                } else if modifiers.shift && !precise {
                    viewport.panned(delta[1], 0.0).ok()
                } else {
                    viewport.panned(delta[0], delta[1]).ok()
                }
            }
            NavigationInput::HandDrag { phase, location } => match phase {
                GesturePhase::Began => {
                    self.hand = Some(location);
                    None
                }
                GesturePhase::Changed => {
                    let last = self.hand.replace(location)?;
                    viewport
                        .panned(location[0] - last[0], location[1] - last[1])
                        .ok()
                }
                GesturePhase::Ended | GesturePhase::Cancelled => {
                    let last = self.hand.take()?;
                    viewport
                        .panned(location[0] - last[0], location[1] - last[1])
                        .ok()
                }
            },
            NavigationInput::ZoomClick { location, zoom_out } => {
                let zoom = viewport.zoom();
                let target = if zoom_out {
                    zoom_out_step(zoom)
                } else {
                    zoom_in_step(zoom)
                };
                let (ax, ay) = anchor(location, size);
                viewport.zoomed(target / zoom, ax, ay).ok()
            }
            NavigationInput::ZoomArea { from, to } => {
                let dragged = (to[0] - from[0]).abs().max((to[1] - from[1]).abs());
                if dragged < f64::from(DRAG_THRESHOLD_PT) {
                    return self.apply(
                        viewport,
                        size,
                        NavigationInput::ZoomClick {
                            location: to,
                            zoom_out: false,
                        },
                        selection,
                    );
                }
                let a = screen_to_world(viewport, size, from);
                let b = screen_to_world(viewport, size, to);
                fit(
                    [
                        a[0].min(b[0]),
                        a[1].min(b[1]),
                        (a[0] - b[0]).abs(),
                        (a[1] - b[1]).abs(),
                    ],
                    size,
                )
            }
            NavigationInput::SmartMagnify { location } => {
                if let Some(previous) = self.smart_previous.take() {
                    Some(previous)
                } else {
                    let target = match selection {
                        Some(rect) => fit(rect, size),
                        None => {
                            let (ax, ay) = anchor(location, size);
                            viewport.zoomed(1.0 / viewport.zoom(), ax, ay).ok()
                        }
                    };
                    if target.is_some() {
                        self.smart_previous = Some(viewport);
                    }
                    target
                }
            }
        };
        next.filter(|n| *n != viewport)
    }

    /// 창의 active 탭 viewport에 입력을 적용합니다. 문서·history는 바뀌지 않습니다. 바뀌면 새 viewport입니다.
    pub fn apply_to(
        &mut self,
        window: &mut ProjectWindowSession,
        size: [f64; 2],
        input: NavigationInput,
        selection: Option<[f64; 4]>,
    ) -> Option<CanvasViewport> {
        let current = window.tabs().active_viewport()?;
        let next = self.apply(current, size, input, selection)?;
        window.set_viewport(next).ok()?;
        Some(next)
    }
}
