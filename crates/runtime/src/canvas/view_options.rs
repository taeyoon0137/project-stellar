//! 스냅·스마트 가이드·눈금자·그리드 표시 토글과 스냅 일시 해제 수식키 (XII.10.17, ADR-0117 결정 1).
//!
//! 토글은 창 session 상태입니다. 문서·Git·history에 넣지 않으므로 토글을 바꿔도 save bytes와 history가 그대로입니다.
//! 새 창의 초기값은 앱 설정이 정하고 셸이 [`CanvasViewOptions::with`]로 넘깁니다. 메뉴 명령의 공유 이름은
//! [`ViewToggle::name`]이 원본입니다(ADR-0117 결정 1 표).
//!
//! 끄는 동안 Control(⌃)을 누르면 그 update는 스냅하지 않습니다([`CanvasViewOptions::snapping`]이 `None`). 가이드·
//! 레이아웃 그리드·객체·픽셀 스냅이 모두 꺼지고 스마트 가이드도 그리지 않습니다([`CanvasViewOptions::smart_guides_now`]).

use crate::canvas::snap::SnapSettings;
use crate::canvas::tool::Modifiers;

/// 토글 하나.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ViewToggle {
    /// 부모·형제 객체 스냅.
    SnapToObjects,
    /// 정수 px 스냅.
    SnapToPixelGrid,
    /// 스마트 가이드(정렬선·거리 라벨) 표시.
    ShowSmartGuides,
    /// 눈금자 표시(⌘R).
    ShowRulers,
    /// Frame 레이아웃 그리드 표시.
    ShowLayoutGrids,
    /// 픽셀 그리드 표시(800% 이상에서만 보임).
    ShowPixelGrid,
}

impl ViewToggle {
    /// 전체 토글(표 순서).
    pub const ALL: [ViewToggle; 6] = [
        ViewToggle::SnapToObjects,
        ViewToggle::SnapToPixelGrid,
        ViewToggle::ShowSmartGuides,
        ViewToggle::ShowRulers,
        ViewToggle::ShowLayoutGrids,
        ViewToggle::ShowPixelGrid,
    ];

    /// 셸 메뉴 명령과 공유하는 이름.
    pub const fn name(self) -> &'static str {
        match self {
            ViewToggle::SnapToObjects => "view.snap_to_objects",
            ViewToggle::SnapToPixelGrid => "view.snap_to_pixel_grid",
            ViewToggle::ShowSmartGuides => "view.show_smart_guides",
            ViewToggle::ShowRulers => "view.show_rulers",
            ViewToggle::ShowLayoutGrids => "view.show_layout_grids",
            ViewToggle::ShowPixelGrid => "view.show_pixel_grid",
        }
    }

    /// 공유 이름으로 찾습니다.
    pub fn from_name(name: &str) -> Option<ViewToggle> {
        ViewToggle::ALL.into_iter().find(|t| t.name() == name)
    }
}

/// 창별 캔버스 표시·스냅 토글.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanvasViewOptions {
    snap_objects: bool,
    snap_pixels: bool,
    smart_guides: bool,
    rulers: bool,
    layout_grids: bool,
    pixel_grid: bool,
}

impl Default for CanvasViewOptions {
    fn default() -> CanvasViewOptions {
        CanvasViewOptions::DEFAULT
    }
}

impl CanvasViewOptions {
    /// 코어 기본값: 모두 켬, 눈금자만 끔.
    pub const DEFAULT: CanvasViewOptions = CanvasViewOptions {
        snap_objects: true,
        snap_pixels: true,
        smart_guides: true,
        rulers: false,
        layout_grids: true,
        pixel_grid: true,
    };

    /// `toggle` 값을 `on`으로 둔 사본(앱 설정 초기값을 넘길 때).
    pub const fn with(mut self, toggle: ViewToggle, on: bool) -> CanvasViewOptions {
        *self.slot(toggle) = on;
        self
    }

    const fn slot(&mut self, toggle: ViewToggle) -> &mut bool {
        match toggle {
            ViewToggle::SnapToObjects => &mut self.snap_objects,
            ViewToggle::SnapToPixelGrid => &mut self.snap_pixels,
            ViewToggle::ShowSmartGuides => &mut self.smart_guides,
            ViewToggle::ShowRulers => &mut self.rulers,
            ViewToggle::ShowLayoutGrids => &mut self.layout_grids,
            ViewToggle::ShowPixelGrid => &mut self.pixel_grid,
        }
    }

    /// 토글이 켜졌는지.
    pub const fn get(&self, toggle: ViewToggle) -> bool {
        match toggle {
            ViewToggle::SnapToObjects => self.snap_objects,
            ViewToggle::SnapToPixelGrid => self.snap_pixels,
            ViewToggle::ShowSmartGuides => self.smart_guides,
            ViewToggle::ShowRulers => self.rulers,
            ViewToggle::ShowLayoutGrids => self.layout_grids,
            ViewToggle::ShowPixelGrid => self.pixel_grid,
        }
    }

    /// 메뉴 명령 하나: 토글을 뒤집고 새 값을 돌려줍니다.
    pub fn toggle(&mut self, toggle: ViewToggle) -> bool {
        let slot = self.slot(toggle);
        *slot = !*slot;
        *slot
    }

    /// 공유 이름의 메뉴 명령. 알 수 없는 이름이면 `None`입니다.
    pub fn perform(&mut self, name: &str) -> Option<bool> {
        ViewToggle::from_name(name).map(|toggle| self.toggle(toggle))
    }

    /// 스냅 일시 해제 수식키(Control)가 눌렸는지.
    pub const fn suspended(modifiers: Modifiers) -> bool {
        modifiers.control
    }

    /// 지금 update에 쓸 스냅 설정과 부모 local px 허용 오차. 일시 해제 중이거나 허용 오차가 없으면 `None`이라
    /// 스냅 결과가 없습니다. 가이드·레이아웃 그리드 선은 두 토글과 무관하게 후보가 있으면 씁니다(ADR-0105 결정 3).
    pub fn snapping(
        &self,
        modifiers: Modifiers,
        tolerance: Option<f32>,
    ) -> Option<(SnapSettings, f32)> {
        if CanvasViewOptions::suspended(modifiers) {
            return None;
        }
        Some((
            SnapSettings {
                objects: self.snap_objects,
                pixels: self.snap_pixels,
            },
            tolerance?,
        ))
    }

    /// 지금 스마트 가이드를 그릴지(토글이 켜졌고 일시 해제 중이 아님).
    pub const fn smart_guides_now(&self, modifiers: Modifiers) -> bool {
        self.smart_guides && !CanvasViewOptions::suspended(modifiers)
    }

    /// 픽셀 그리드를 보일지: 토글이 켜졌고 배율이 ADR-0104 기준 이상.
    pub fn pixel_grid_now(&self, zoom: f64) -> bool {
        self.pixel_grid && crate::canvas::tool_units::pixel_grid_visible(zoom)
    }
}
