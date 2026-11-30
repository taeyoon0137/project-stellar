//! clip stack → scissor / stencil / offscreen mask 계획 (XI.4.3).
//!
//! scene node의 clip stack(XI.1.2)을 backend 중립 [`ClipPlan`] 하나로 바꿉니다. 판정은 두 단계입니다.
//!
//! 1. **분석**([`analyze_clip`], device capability와 무관): clip마다 world → device 변환 결과를 봅니다.
//!    모서리 없는 사각형이 축을 보존하는 변환(이동·축척·반전·90° 회전)으로 놓이고 네 변이 device
//!    pixel 경계에 정확히 있으면 **scissor 가능**입니다. 그 밖(모서리 radius, 축이 아닌 회전, 소수 pixel
//!    가장자리, path)은 가장자리 coverage가 필요한 **복합 clip**입니다. 모든 clip의 device AABB
//!    교집합이 scissor bounds가 됩니다.
//! 2. **결정**([`decide_clip`], decision table):
//!
//! | 조건 | 결과 |
//! |---|---|
//! | 고려할 clip 없음 | [`ClipPlan::None`] |
//! | bounds 교집합이 비었거나 surface 밖 | [`ClipPlan::Culled`] |
//! | 복합 clip 없음(모두 scissor 가능) | [`ClipPlan::Scissor`]: 교집합 그대로(정확) |
//! | 복합 clip 있음, 4x MSAA, stencil bit > 0, 복합 clip 수 ≤ 2^bit − 1 | [`ClipPlan::Stencil`]: 복합 clip을 stencil에 차례로 증가 기록, scissor로 범위 제한 |
//! | 그 밖의 복합 clip | [`ClipPlan::Mask`]: 복합 clip coverage를 offscreen mask(R8)에 그려 곱함 |
//!
//! stencil은 sample 단위 coverage라 MSAA가 있어야 가장자리 AA가 생깁니다. MSAA가 없거나 stencil 깊이가
//! 모자라면 AA mask로 갑니다. 단순 축 정렬 사각형 clip은 항상 scissor입니다.
//!
//! `from_depth`는 clip stack에서 고려를 시작할 위치(바깥 → 안 index)입니다. offscreen layer 안 draw는
//! layer 경계 node 바깥 clip을 layer 합성 단계에서 적용하므로 경계 안쪽 clip만 봅니다(blur 등 효과
//! 뒤에 바깥 clip을 적용해야 하기 때문).

use std::sync::Arc;

use stellar_scene::bounds::{path_control_bounds, Aabb};
use stellar_scene::stack::{ClipShape, ClipStackRef};
#[cfg(test)]
use stellar_scene::visibility::clip_shape_world_bounds;
use stellar_scene::visibility::Viewport;
use stellar_scene::{Transform2D, Vec2};

use crate::backend::{DeviceCapabilities, ScissorRect};
use crate::render_graph::SampleCount;

/// pixel 경계 판정 허용 오차(device pixel).
pub const PIXEL_EPSILON: f32 = 1.0 / 256.0;

/// clip 결정에 쓰는 device capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClipCapabilities {
    /// main target stencil bit 수.
    pub stencil_bits: u8,
    /// main target multisample 수.
    pub samples: SampleCount,
}

impl ClipCapabilities {
    /// device capability와 사용할 sample 수로 만듭니다(4x는 device가 지원할 때만).
    pub const fn from_device(caps: &DeviceCapabilities, samples: SampleCount) -> ClipCapabilities {
        let samples = match samples {
            SampleCount::X4 if caps.msaa_x4 => SampleCount::X4,
            _ => SampleCount::X1,
        };
        ClipCapabilities {
            stencil_bits: caps.stencil_bits,
            samples,
        }
    }

    /// stencil로 중첩할 수 있는 복합 clip 최대 수.
    pub const fn max_stencil_depth(&self) -> u32 {
        if self.stencil_bits >= 8 {
            255
        } else {
            (1u32 << self.stencil_bits) - 1
        }
    }
}

/// device pixel 좌표 사각형(좌상단 원점, 실수).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeviceRect {
    /// 왼쪽.
    pub min_x: f32,
    /// 위.
    pub min_y: f32,
    /// 오른쪽.
    pub max_x: f32,
    /// 아래.
    pub max_y: f32,
}

fn near_integer(value: f32) -> bool {
    (value - value.round()).abs() <= PIXEL_EPSILON
}

impl DeviceRect {
    fn from_aabb(aabb: &Aabb) -> DeviceRect {
        DeviceRect {
            min_x: aabb.min_x(),
            min_y: aabb.min_y(),
            max_x: aabb.max_x(),
            max_y: aabb.max_y(),
        }
    }

    /// 네 변이 pixel 경계에 있으면 참입니다.
    pub fn is_pixel_aligned(&self) -> bool {
        [self.min_x, self.min_y, self.max_x, self.max_y]
            .into_iter()
            .all(near_integer)
    }

    /// 교집합. 비면 `None`.
    pub fn intersection(&self, other: &DeviceRect) -> Option<DeviceRect> {
        let rect = DeviceRect {
            min_x: self.min_x.max(other.min_x),
            min_y: self.min_y.max(other.min_y),
            max_x: self.max_x.min(other.max_x),
            max_y: self.max_y.min(other.max_y),
        };
        (rect.min_x < rect.max_x && rect.min_y < rect.max_y).then_some(rect)
    }

    /// 바깥쪽으로 정수화하고 surface(`width × height`)로 자른 scissor. 비면 `None`.
    pub fn to_scissor(&self, width: u32, height: u32) -> Option<ScissorRect> {
        let clamp = |value: f32, limit: u32| -> u32 {
            if value <= 0.0 {
                0
            } else if value >= limit as f32 {
                limit
            } else {
                value as u32
            }
        };
        let snap_down = |value: f32| {
            if near_integer(value) {
                value.round()
            } else {
                value.floor()
            }
        };
        let snap_up = |value: f32| {
            if near_integer(value) {
                value.round()
            } else {
                value.ceil()
            }
        };
        let x0 = clamp(snap_down(self.min_x), width);
        let y0 = clamp(snap_down(self.min_y), height);
        let x1 = clamp(snap_up(self.max_x), width);
        let y1 = clamp(snap_up(self.max_y), height);
        (x0 < x1 && y0 < y1).then_some(ScissorRect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        })
    }
}

/// 사각형 `(x, y, w, h)`를 변환 성분 `(a, b, c, d, tx, ty)`로 옮긴 결과가 축 정렬 사각형이면 그
/// device 사각형. 축을 보존하지 않거나(임의 회전·기울임) 비유한이면 `None`.
pub fn axis_aligned_rect(
    (x, y, width, height): (f32, f32, f32, f32),
    (a, b, c, d, tx, ty): (f32, f32, f32, f32, f32, f32),
) -> Option<DeviceRect> {
    let preserves_axes = (b == 0.0 && c == 0.0) || (a == 0.0 && d == 0.0);
    if !preserves_axes {
        return None;
    }
    let corners = [
        (x, y),
        (x + width, y),
        (x, y + height),
        (x + width, y + height),
    ]
    .map(|(px, py)| (a * px + c * py + tx, b * px + d * py + ty));
    let min_x = corners.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let max_x = corners
        .iter()
        .map(|p| p.0)
        .fold(f32::NEG_INFINITY, f32::max);
    let min_y = corners.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let max_y = corners
        .iter()
        .map(|p| p.1)
        .fold(f32::NEG_INFINITY, f32::max);
    [min_x, min_y, max_x, max_y]
        .iter()
        .all(|v| v.is_finite())
        .then_some(DeviceRect {
            min_x,
            min_y,
            max_x,
            max_y,
        })
}

/// 복합 clip인 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ComplexReason {
    /// 모서리 radius.
    RoundedCorners,
    /// 축을 보존하지 않는 변환(임의 회전·기울임).
    NotAxisAligned,
    /// 가장자리가 pixel 경계에 있지 않음.
    FractionalEdges,
    /// path clip.
    Path,
}

/// scissor로 표현할 수 없는 clip 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ComplexClip {
    /// clip stack 바깥 → 안 index.
    pub index: usize,
    /// 이유.
    pub reason: ComplexReason,
}

/// [`ComplexClips`]가 할당 없이 담는 복합 clip 수.
const INLINE_COMPLEX: usize = 4;

/// 복합 clip 목록(바깥 → 안). [`INLINE_COMPLEX`]개까지는 할당 없이 담습니다. clip 분석은 frame마다 clip stack
/// 수만큼 바깥 prefix 분석을 복제해 이어 가므로 할당을 피합니다(ADR-0156). 값은 slice로 봅니다.
#[derive(Clone)]
pub struct ComplexClips {
    inline: [ComplexClip; INLINE_COMPLEX],
    /// `inline`에 담은 수(넘치면 0).
    len: usize,
    /// 넘치면 전체 목록.
    spill: Vec<ComplexClip>,
}

impl ComplexClips {
    /// 빈 목록.
    pub const fn new() -> ComplexClips {
        const UNUSED: ComplexClip = ComplexClip {
            index: 0,
            reason: ComplexReason::Path,
        };
        ComplexClips {
            inline: [UNUSED; INLINE_COMPLEX],
            len: 0,
            spill: Vec::new(),
        }
    }

    /// 끝에 하나를 더합니다.
    pub fn push(&mut self, clip: ComplexClip) {
        if self.spill.is_empty() {
            if let Some(slot) = self.inline.get_mut(self.len) {
                *slot = clip;
                self.len += 1;
                return;
            }
            self.spill.extend_from_slice(&self.inline[..self.len]);
            self.len = 0;
        }
        self.spill.push(clip);
    }

    /// 목록.
    pub fn as_slice(&self) -> &[ComplexClip] {
        if self.spill.is_empty() {
            &self.inline[..self.len]
        } else {
            &self.spill
        }
    }
}

impl Default for ComplexClips {
    fn default() -> ComplexClips {
        ComplexClips::new()
    }
}

impl std::ops::Deref for ComplexClips {
    type Target = [ComplexClip];

    fn deref(&self) -> &[ComplexClip] {
        self.as_slice()
    }
}

impl PartialEq for ComplexClips {
    fn eq(&self, other: &ComplexClips) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Eq for ComplexClips {}

impl std::fmt::Debug for ComplexClips {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.as_slice()).finish()
    }
}

/// capability와 무관한 clip 분석.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipAnalysis {
    /// 고려한 clip 수.
    pub considered: usize,
    /// 모든 clip device AABB의 교집합(보수적). 교집합이 비면 `None`.
    pub bounds: Option<DeviceRect>,
    /// 복합 clip(바깥 → 안).
    pub complex: ComplexClips,
}

impl ClipAnalysis {
    /// clip이 없거나 모두 scissor로 정확히 표현되면 참입니다.
    pub fn is_scissor_exact(&self) -> bool {
        self.complex.is_empty() && (self.considered == 0 || self.bounds.is_some())
    }
}

/// clip 결정 결과.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ClipPlan {
    /// clip 없음.
    None,
    /// 보이는 영역이 없어 그리지 않음.
    Culled,
    /// scissor만으로 정확함.
    Scissor(ScissorRect),
    /// scissor로 범위를 줄이고 복합 clip을 stencil에 차례로 증가 기록한 뒤 `reference`와 같은
    /// stencil에서만 그림.
    Stencil {
        /// 범위 제한 scissor.
        scissor: ScissorRect,
        /// stencil에 기록할 clip(바깥 → 안 index).
        clips: Arc<[usize]>,
        /// 그리기 stencil reference(= 복합 clip 수).
        reference: u8,
    },
    /// scissor로 범위를 줄이고 복합 clip coverage를 offscreen mask에 그려 곱함.
    Mask {
        /// 범위 제한 scissor.
        scissor: ScissorRect,
        /// mask에 그릴 clip(바깥 → 안 index).
        clips: Arc<[usize]>,
    },
}

impl ClipPlan {
    /// scissor rect(있으면).
    pub fn scissor(&self) -> Option<ScissorRect> {
        match self {
            ClipPlan::None | ClipPlan::Culled => None,
            ClipPlan::Scissor(scissor)
            | ClipPlan::Stencil { scissor, .. }
            | ClipPlan::Mask { scissor, .. } => Some(*scissor),
        }
    }
}

impl ClipAnalysis {
    /// 고려한 clip이 없는 분석.
    const fn empty() -> ClipAnalysis {
        ClipAnalysis {
            considered: 0,
            bounds: None,
            complex: ComplexClips::new(),
        }
    }

    /// 바깥 → 안 index `index`의 clip 하나를 더 고려합니다. [`analyze_clip`]은 이 단계를 바깥부터 차례로
    /// 적용한 결과입니다.
    fn push_clip(&mut self, index: usize, clip: &ClipShape, viewport: &Viewport) {
        let view = &viewport.view();
        let device_bounds = shape_world_bounds(clip)
            .and_then(|world| transformed_bounds(&world, view))
            .map(|aabb| DeviceRect::from_aabb(&aabb));
        let reason = match clip {
            ClipShape::Rect {
                rect,
                radii,
                transform,
            } => {
                let device = transform.then(view).ok().and_then(|to_device| {
                    let components = to_device.components();
                    axis_aligned_rect(
                        (
                            rect.origin().x(),
                            rect.origin().y(),
                            rect.size().width(),
                            rect.size().height(),
                        ),
                        components,
                    )
                });
                match device {
                    _ if !radii.is_zero() => Some(ComplexReason::RoundedCorners),
                    None => Some(ComplexReason::NotAxisAligned),
                    Some(rect) if !rect.is_pixel_aligned() => Some(ComplexReason::FractionalEdges),
                    Some(_) => None,
                }
            }
            ClipShape::Path { .. } => Some(ComplexReason::Path),
        };
        if let Some(reason) = reason {
            self.complex.push(ComplexClip { index, reason });
        }
        // 첫 clip은 그 bounds, 이후는 교집합. 한 번 비거나(교집합 없음) 비유한이면 끝까지 비어 있습니다.
        self.bounds = match (self.considered, self.bounds, device_bounds) {
            (0, _, bounds) => bounds,
            (_, Some(acc), Some(rect)) => acc.intersection(&rect),
            _ => None,
        };
        self.considered += 1;
    }
}

/// [`Aabb::transformed`]와 같은 계산(같은 꼭짓점 순서·변환·합집합)을 목록 할당 없이 합니다. clip 분석은 frame마다
/// clip stack 수만큼 부르므로 할당을 피합니다(ADR-0156).
fn transformed_bounds(aabb: &Aabb, transform: &Transform2D) -> Option<Aabb> {
    let corners = [
        (aabb.min_x(), aabb.min_y()),
        (aabb.max_x(), aabb.min_y()),
        (aabb.min_x(), aabb.max_y()),
        (aabb.max_x(), aabb.max_y()),
    ];
    let mut points = [Vec2::ZERO; 4];
    for (point, (x, y)) in points.iter_mut().zip(corners) {
        *point = transform.apply(Vec2::new(x, y).ok()?).ok()?;
    }
    Aabb::from_points(points)
}

/// [`clip_shape_world_bounds`]와 같은 결과를 목록 할당 없이 계산합니다.
fn shape_world_bounds(clip: &ClipShape) -> Option<Aabb> {
    match clip {
        ClipShape::Rect {
            rect, transform, ..
        } => transformed_bounds(&Aabb::from_rect(*rect), transform),
        ClipShape::Path {
            geometry,
            transform,
            ..
        } => transformed_bounds(&path_control_bounds(geometry)?, transform),
    }
}

/// clip stack의 `from_depth`(바깥 → 안 index)부터를 분석합니다.
pub fn analyze_clip(stack: &ClipStackRef, from_depth: usize, viewport: &Viewport) -> ClipAnalysis {
    let mut analysis = ClipAnalysis::empty();
    for (index, clip) in stack
        .to_outer_first()
        .into_iter()
        .enumerate()
        .skip(from_depth)
    {
        analysis.push_clip(index, clip, viewport);
    }
    analysis
}

/// prefix memo를 쓰는 clip stack 최대 깊이. 더 깊으면 [`analyze_clip`]으로 바로 분석합니다(prefix마다 복합 clip
/// 목록을 복제하므로 깊이 제곱 비용을 막음).
const MEMO_MAX_DEPTH: usize = 32;

/// 동시에 기억하는 clip 시작 depth 수(main target과 layer target이 번갈아 물음).
const MEMO_PATHS: usize = 4;

/// 한 clip 시작 depth에서 가장 최근에 분석한 stack의 바깥 → 안 prefix 분석.
#[derive(Debug, Default)]
struct ClipPath {
    from_depth: usize,
    /// `levels[i]`는 depth `from_depth + i + 1` prefix의 (저장소 주소, 분석).
    levels: Vec<(usize, ClipAnalysis)>,
}

/// 한 viewport에서 clip stack 분석을 다시 쓰는 memo.
///
/// clip stack은 구조 공유 목록이라 형제 node는 같은 stack을, 자식은 부모 stack에 clip 하나를 더한 stack을
/// 가집니다. compile은 node를 paint 순서(pre-order)로 물으므로, 가장 최근에 물은 stack의 prefix 분석 경로를
/// 남겨 두면 새 stack은 공통 prefix 뒤의 clip만 더 분석합니다. 같은 depth의 저장소 주소가 같으면 그 바깥 prefix도
/// 모두 같습니다. 순서가 어긋난 조회는 공통 prefix가 짧아 더 분석할 뿐 결과는 같습니다. 그래서 표 조회·삽입
/// 없이 [`analyze_clip`]·[`plan_clip`]과 같은 결과를 냅니다(ADR-0156).
///
/// 주소는 stack이 살아 있는 동안만 식별자이므로 memo는 snapshot 하나를 compile하는 동안만 씁니다. 바로 앞 결정과
/// 같은 복합 clip 목록은 같은 할당을 씁니다(목록 값이 같으므로 결정 값도 같음).
#[derive(Debug, Default)]
pub(crate) struct ClipAnalysisMemo {
    /// clip 시작 depth별 경로(최근 것이 앞).
    paths: Vec<ClipPath>,
    /// 마지막으로 만든 복합 clip index 목록.
    last_clips: Option<Arc<[usize]>>,
}

impl ClipAnalysisMemo {
    /// [`analyze_clip`]과 같은 분석.
    #[cfg(test)]
    pub(crate) fn analyze(
        &mut self,
        stack: &ClipStackRef,
        from_depth: usize,
        viewport: &Viewport,
    ) -> ClipAnalysis {
        if stack.depth() <= from_depth {
            return ClipAnalysis::empty();
        }
        if stack.depth() > MEMO_MAX_DEPTH {
            return analyze_clip(stack, from_depth, viewport);
        }
        self.path_analysis(stack, from_depth, viewport).clone()
    }

    /// [`plan_clip`]과 같은 결정과 scissor 정확 여부([`ClipAnalysis::is_scissor_exact`]).
    pub(crate) fn plan(
        &mut self,
        stack: &ClipStackRef,
        from_depth: usize,
        viewport: &Viewport,
        surface: (u32, u32),
        caps: ClipCapabilities,
    ) -> (ClipPlan, bool) {
        let decide = |analysis: &ClipAnalysis, last_clips: &mut Option<Arc<[usize]>>| {
            (
                decide_with(analysis, surface.0, surface.1, caps, last_clips),
                analysis.is_scissor_exact(),
            )
        };
        if stack.depth() <= from_depth {
            return decide(&ClipAnalysis::empty(), &mut self.last_clips);
        }
        if stack.depth() > MEMO_MAX_DEPTH {
            return decide(
                &analyze_clip(stack, from_depth, viewport),
                &mut self.last_clips,
            );
        }
        let mut last_clips = self.last_clips.take();
        let plan = decide(
            self.path_analysis(stack, from_depth, viewport),
            &mut last_clips,
        );
        self.last_clips = last_clips;
        plan
    }

    /// `from_depth < stack.depth() ≤ MEMO_MAX_DEPTH`인 `stack`의 분석. 그 시작 depth 경로에서 공통 prefix를 찾고
    /// 나머지 clip만 분석해 경로를 `stack`으로 바꿉니다.
    fn path_analysis(
        &mut self,
        stack: &ClipStackRef,
        from_depth: usize,
        viewport: &Viewport,
    ) -> &ClipAnalysis {
        // 이 시작 depth의 경로를 맨 앞으로 가져옵니다.
        match self
            .paths
            .iter()
            .position(|path| path.from_depth == from_depth)
        {
            Some(at) => self.paths[..=at].rotate_right(1),
            None => {
                if self.paths.len() == MEMO_PATHS {
                    self.paths.pop();
                }
                self.paths.insert(
                    0,
                    ClipPath {
                        from_depth,
                        levels: Vec::new(),
                    },
                );
            }
        }
        let path = &mut self.paths[0];
        // chain[i]는 depth `from_depth + i + 1` prefix입니다.
        let count = stack.depth() - from_depth;
        let mut chain: [Option<&ClipStackRef>; MEMO_MAX_DEPTH] = [None; MEMO_MAX_DEPTH];
        let mut current = Some(stack);
        for slot in chain[..count].iter_mut().rev() {
            *slot = current;
            current = current.and_then(ClipStackRef::outer);
        }
        // 같은 depth의 저장소가 같으면 그 바깥도 모두 같습니다. 가장 깊은 공통 prefix를 찾습니다.
        let shared = (0..count.min(path.levels.len()))
            .rev()
            .find(|&at| chain[at].is_some_and(|level| level.storage_addr() == path.levels[at].0))
            .map_or(0, |at| at + 1);
        path.levels.truncate(shared);
        for level in chain[shared..count].iter().flatten() {
            let mut analysis = path
                .levels
                .last()
                .map_or_else(ClipAnalysis::empty, |(_, outer)| outer.clone());
            if let Some(clip) = level.innermost() {
                analysis.push_clip(level.depth() - 1, clip, viewport);
            }
            path.levels.push((level.storage_addr(), analysis));
        }
        match path.levels.last() {
            Some((_, analysis)) => analysis,
            // count ≥ 1이라 도달하지 않습니다.
            None => &EMPTY_ANALYSIS,
        }
    }
}

/// 고려한 clip이 없는 분석.
static EMPTY_ANALYSIS: ClipAnalysis = ClipAnalysis::empty();

/// 분석 결과를 decision table(모듈 문서)로 결정합니다.
pub fn decide_clip(
    analysis: &ClipAnalysis,
    surface_width: u32,
    surface_height: u32,
    caps: ClipCapabilities,
) -> ClipPlan {
    decide_with(analysis, surface_width, surface_height, caps, &mut None)
}

/// [`decide_clip`]. 복합 clip index 목록이 `last_clips`와 같으면 그 할당을 쓰고, 아니면 새 목록을 남깁니다.
fn decide_with(
    analysis: &ClipAnalysis,
    surface_width: u32,
    surface_height: u32,
    caps: ClipCapabilities,
    last_clips: &mut Option<Arc<[usize]>>,
) -> ClipPlan {
    if analysis.considered == 0 {
        return ClipPlan::None;
    }
    let Some(scissor) = analysis
        .bounds
        .and_then(|bounds| bounds.to_scissor(surface_width, surface_height))
    else {
        return ClipPlan::Culled;
    };
    if analysis.complex.is_empty() {
        return ClipPlan::Scissor(scissor);
    }
    let same = last_clips.as_ref().filter(|last| {
        last.len() == analysis.complex.len()
            && last
                .iter()
                .zip(analysis.complex.iter())
                .all(|(index, clip)| *index == clip.index)
    });
    let clips: Arc<[usize]> = match same {
        Some(last) => Arc::clone(last),
        None => {
            let clips: Arc<[usize]> = analysis.complex.iter().map(|clip| clip.index).collect();
            *last_clips = Some(Arc::clone(&clips));
            clips
        }
    };
    let stencil_ok = caps.samples == SampleCount::X4
        && caps.stencil_bits > 0
        && (clips.len() as u64) <= u64::from(caps.max_stencil_depth());
    if stencil_ok {
        ClipPlan::Stencil {
            reference: clips.len() as u8,
            scissor,
            clips,
        }
    } else {
        ClipPlan::Mask { scissor, clips }
    }
}

/// surface 크기(viewport size, 반올림).
pub fn surface_extent(viewport: &Viewport) -> (u32, u32) {
    let size = viewport.size();
    let to_pixels = |value: f32| {
        if value <= 0.0 {
            0
        } else if value >= u32::MAX as f32 {
            u32::MAX
        } else {
            value.round() as u32
        }
    };
    (to_pixels(size.width()), to_pixels(size.height()))
}

/// clip stack을 분석·결정합니다.
pub fn plan_clip(
    stack: &ClipStackRef,
    from_depth: usize,
    viewport: &Viewport,
    caps: ClipCapabilities,
) -> ClipPlan {
    let (width, height) = surface_extent(viewport);
    decide_clip(
        &analyze_clip(stack, from_depth, viewport),
        width,
        height,
        caps,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pass_compiler::tests::viewport_with;
    use crate::test_scene::{
        nodes, opaque, path_clip, rect, rect_clip, snapshot, ClipFx, IDENTITY,
    };

    const MSAA: ClipCapabilities = ClipCapabilities {
        stencil_bits: 8,
        samples: SampleCount::X4,
    };
    const NO_MSAA: ClipCapabilities = ClipCapabilities {
        stencil_bits: 8,
        samples: SampleCount::X1,
    };

    /// clip을 가진 node 하나를 만들고 그 clip stack을 계획합니다.
    fn plan(clips: Vec<ClipFx>, view: [f32; 6], caps: ClipCapabilities) -> ClipPlan {
        let mut node = rect(1, [0.0, 0.0, 4.0, 4.0], opaque(1.0, 0.0, 0.0));
        node.clips = clips;
        let scene = snapshot(&[node]);
        let viewport = viewport_with(100.0, 100.0, view);
        plan_clip(nodes(&scene)[0].clip(), 0, &viewport, caps)
    }

    fn scissor(x: u32, y: u32, width: u32, height: u32) -> ScissorRect {
        ScissorRect {
            x,
            y,
            width,
            height,
        }
    }

    fn rotated(mut clip: ClipFx, transform: [f32; 6]) -> ClipFx {
        clip.transform = transform;
        clip
    }

    fn rounded(mut clip: ClipFx) -> ClipFx {
        clip.radii = [2.0; 4];
        clip
    }

    #[test]
    fn simple_rect_clip_selects_scissor() {
        // 검증 기준(XI.4.3): simple rect clip은 scissor 선택.
        let simple = plan(vec![rect_clip([10.0, 20.0, 30.0, 40.0])], IDENTITY, MSAA);
        assert_eq!(simple, ClipPlan::Scissor(scissor(10, 20, 30, 40)));
        // capability와 무관합니다.
        assert_eq!(
            plan(vec![rect_clip([10.0, 20.0, 30.0, 40.0])], IDENTITY, NO_MSAA),
            simple
        );
        // 중첩 사각형은 교집합 scissor.
        assert_eq!(
            plan(
                vec![
                    rect_clip([0.0, 0.0, 50.0, 50.0]),
                    rect_clip([25.0, 10.0, 50.0, 20.0])
                ],
                IDENTITY,
                MSAA
            ),
            ClipPlan::Scissor(scissor(25, 10, 25, 20))
        );
        // zoom·pan·90° 회전도 축을 보존하면 scissor입니다.
        assert_eq!(
            plan(
                vec![rect_clip([1.0, 2.0, 3.0, 4.0])],
                [2.0, 0.0, 0.0, 2.0, 10.0, 0.0],
                MSAA
            ),
            ClipPlan::Scissor(scissor(12, 4, 6, 8))
        );
        assert_eq!(
            plan(
                vec![rotated(
                    rect_clip([0.0, 0.0, 10.0, 20.0]),
                    [0.0, 1.0, -1.0, 0.0, 50.0, 0.0]
                )],
                IDENTITY,
                MSAA
            ),
            ClipPlan::Scissor(scissor(30, 0, 20, 10))
        );
        // clip 없음.
        assert_eq!(plan(Vec::new(), IDENTITY, MSAA), ClipPlan::None);
    }

    #[test]
    fn empty_or_offscreen_clips_cull() {
        assert_eq!(
            plan(
                vec![
                    rect_clip([0.0, 0.0, 10.0, 10.0]),
                    rect_clip([20.0, 20.0, 10.0, 10.0])
                ],
                IDENTITY,
                MSAA
            ),
            ClipPlan::Culled
        );
        assert_eq!(
            plan(vec![rect_clip([200.0, 0.0, 10.0, 10.0])], IDENTITY, MSAA),
            ClipPlan::Culled
        );
        // surface 밖으로 나간 부분은 잘립니다.
        assert_eq!(
            plan(vec![rect_clip([90.0, -5.0, 20.0, 10.0])], IDENTITY, MSAA),
            ClipPlan::Scissor(scissor(90, 0, 10, 5))
        );
    }

    #[test]
    fn complex_clips_use_stencil_with_msaa_and_mask_otherwise() {
        let cases = [
            (
                rounded(rect_clip([10.0, 10.0, 20.0, 20.0])),
                ComplexReason::RoundedCorners,
            ),
            (
                rect_clip([10.5, 10.0, 20.0, 20.0]),
                ComplexReason::FractionalEdges,
            ),
            (
                rotated(
                    rect_clip([0.0, 0.0, 10.0, 10.0]),
                    [0.866, 0.5, -0.5, 0.866, 50.0, 50.0],
                ),
                ComplexReason::NotAxisAligned,
            ),
            (
                path_clip(&[[10.0, 10.0], [30.0, 10.0], [20.0, 30.0]]),
                ComplexReason::Path,
            ),
        ];
        for (clip, reason) in cases {
            let mut node = rect(1, [0.0, 0.0, 4.0, 4.0], opaque(1.0, 0.0, 0.0));
            node.clips = vec![clip.clone()];
            let scene = snapshot(&[node]);
            let viewport = viewport_with(100.0, 100.0, IDENTITY);
            let analysis = analyze_clip(nodes(&scene)[0].clip(), 0, &viewport);
            assert_eq!(analysis.complex[..], [ComplexClip { index: 0, reason }]);
            assert!(!analysis.is_scissor_exact());

            let stencil = plan(vec![clip.clone()], IDENTITY, MSAA);
            let ClipPlan::Stencil {
                scissor: bound,
                clips,
                reference,
            } = stencil
            else {
                panic!("{reason:?}: MSAA에서는 stencil이어야 합니다: {stencil:?}");
            };
            assert_eq!((&*clips, reference), (&[0][..], 1));
            // scissor는 clip을 보수적으로 감쌉니다.
            assert!(bound.width > 0 && bound.height > 0);
            assert_eq!(
                plan(vec![clip], IDENTITY, NO_MSAA),
                ClipPlan::Mask {
                    scissor: bound,
                    clips: vec![0].into()
                }
            );
        }
    }

    #[test]
    fn scissor_and_complex_clips_combine() {
        // 바깥 정렬 사각형 + 안쪽 둥근 사각형: 둥근 것만 stencil, 범위는 교집합.
        let combined = plan(
            vec![
                rect_clip([0.0, 0.0, 20.0, 100.0]),
                rounded(rect_clip([10.0, 10.0, 30.0, 30.0])),
            ],
            IDENTITY,
            MSAA,
        );
        assert_eq!(
            combined,
            ClipPlan::Stencil {
                scissor: scissor(10, 10, 10, 30),
                clips: vec![1].into(),
                reference: 1
            }
        );
        // 소수 가장자리 bound는 바깥쪽으로 정수화합니다.
        assert_eq!(
            plan(vec![rect_clip([10.25, 10.0, 5.5, 5.0])], IDENTITY, MSAA).scissor(),
            Some(scissor(10, 10, 6, 5))
        );
        // stencil 깊이가 모자라면 mask.
        let shallow = ClipCapabilities {
            stencil_bits: 1,
            samples: SampleCount::X4,
        };
        assert_eq!(shallow.max_stencil_depth(), 1);
        let two_rounded = vec![
            rounded(rect_clip([0.0, 0.0, 50.0, 50.0])),
            rounded(rect_clip([10.0, 10.0, 50.0, 50.0])),
        ];
        assert!(matches!(
            plan(two_rounded.clone(), IDENTITY, shallow),
            ClipPlan::Mask { ref clips, .. } if **clips == [0, 1]
        ));
        assert!(matches!(
            plan(two_rounded, IDENTITY, MSAA),
            ClipPlan::Stencil { reference: 2, .. }
        ));
        let no_stencil = ClipCapabilities {
            stencil_bits: 0,
            samples: SampleCount::X4,
        };
        assert!(matches!(
            plan(
                vec![rounded(rect_clip([0.0, 0.0, 9.0, 9.0]))],
                IDENTITY,
                no_stencil
            ),
            ClipPlan::Mask { .. }
        ));
    }

    #[test]
    fn from_depth_skips_outer_clips() {
        let mut node = rect(1, [0.0, 0.0, 4.0, 4.0], opaque(1.0, 0.0, 0.0));
        node.clips = vec![
            rounded(rect_clip([0.0, 0.0, 50.0, 50.0])),
            rect_clip([5.0, 5.0, 10.0, 10.0]),
        ];
        let scene = snapshot(&[node]);
        let viewport = viewport_with(100.0, 100.0, IDENTITY);
        let stack = nodes(&scene)[0].clip().clone();
        assert!(matches!(
            plan_clip(&stack, 0, &viewport, MSAA),
            ClipPlan::Stencil { .. }
        ));
        // layer 안쪽(바깥 clip 1개 건너뜀)에서는 정렬 사각형만 남아 scissor입니다.
        assert_eq!(
            plan_clip(&stack, 1, &viewport, MSAA),
            ClipPlan::Scissor(scissor(5, 5, 10, 10))
        );
        assert_eq!(plan_clip(&stack, 2, &viewport, MSAA), ClipPlan::None);
        assert_eq!(plan_clip(&stack, 9, &viewport, MSAA), ClipPlan::None);
    }

    #[test]
    fn capabilities_follow_device() {
        let mut device = crate::backend::DeviceCapabilities {
            backend: crate::backend::BackendKind::Mock,
            max_texture_dimension: 4096,
            display_p3_surface: false,
            timestamp_query: false,
            msaa_x4: false,
            stencil_bits: 8,
        };
        assert_eq!(
            ClipCapabilities::from_device(&device, SampleCount::X4).samples,
            SampleCount::X1
        );
        device.msaa_x4 = true;
        assert_eq!(
            ClipCapabilities::from_device(&device, SampleCount::X4),
            MSAA
        );
        assert_eq!(MSAA.max_stencil_depth(), 255);
    }

    #[test]
    fn compiled_draws_carry_clip_plans() {
        use crate::pass_compiler::tests::{id_of, input};
        use crate::pass_compiler::{compile_frame, DrawSource, EffectBoundaries};
        use crate::test_scene::group;

        let scene = snapshot(&[
            // 단순 사각형 clip → scissor.
            rect(1, [0.0, 0.0, 50.0, 50.0], opaque(1.0, 0.0, 0.0))
                .with_clip(rect_clip([0.0, 0.0, 20.0, 20.0])),
            // 서로 겹치지 않는 clip → 그리지 않음.
            rect(2, [0.0, 0.0, 50.0, 50.0], opaque(0.0, 1.0, 0.0))
                .with_clip(rect_clip([0.0, 0.0, 5.0, 5.0]))
                .with_clip(rect_clip([10.0, 10.0, 5.0, 5.0])),
            // 바깥 둥근 clip에 잘린 effect group과, 그 안쪽 정렬 clip을 가진 자식.
            group(
                3,
                [0.0, 0.0, 60.0, 60.0],
                vec![rect(4, [0.0, 0.0, 30.0, 30.0], opaque(0.0, 0.0, 1.0))
                    .with_clip(rounded(rect_clip([0.0, 0.0, 60.0, 60.0])))
                    .with_clip(rect_clip([5.0, 5.0, 10.0, 10.0]))],
            )
            .with_clip(rounded(rect_clip([0.0, 0.0, 60.0, 60.0])))
            .with_opacity(0.5),
            // clip이 비어 합성이 culled인 effect group은 layer를 만들지 않습니다.
            group(
                5,
                [0.0, 0.0, 10.0, 10.0],
                vec![rect(6, [0.0, 0.0, 5.0, 5.0], opaque(1.0, 1.0, 1.0))
                    .with_clip(rect_clip([500.0, 0.0, 5.0, 5.0]))],
            )
            .with_clip(rect_clip([500.0, 0.0, 5.0, 5.0]))
            .with_opacity(0.5),
        ]);
        let viewport = viewport_with(100.0, 100.0, IDENTITY);
        let plan =
            compile_frame(&input(&scene, &viewport, EffectBoundaries::Conservative)).unwrap();
        let draws: Vec<(u8, bool, ClipPlan)> = plan
            .passes_in_order()
            .flat_map(|pass| {
                pass.draws.iter().map(|draw| {
                    (
                        id_of(draw.source.node()),
                        matches!(draw.source, DrawSource::Layer { .. }),
                        draw.clip.clone(),
                    )
                })
            })
            .collect();
        assert_eq!(
            draws,
            vec![
                // layer(3) 안 자식 4: 바깥 둥근 clip(depth 0)은 빼고 안쪽 정렬 clip만 → scissor.
                (4, false, ClipPlan::Scissor(scissor(5, 5, 10, 10))),
                // opaque: node 1.
                (1, false, ClipPlan::Scissor(scissor(0, 0, 20, 20))),
                // transparent: layer 3 합성에 바깥 둥근 clip(stencil).
                (
                    3,
                    true,
                    ClipPlan::Stencil {
                        scissor: scissor(0, 0, 60, 60),
                        clips: vec![0].into(),
                        reference: 1
                    }
                ),
            ]
        );
        assert_eq!(plan.layers.len(), 1);
        assert_eq!(id_of(&plan.layers[0].node), 3);
    }

    #[test]
    fn transformed_bounds_match_scene_bounds_without_allocation() {
        // clip 분석이 쓰는 할당 없는 bounds 계산은 scene 함수와 bit 단위로 같습니다(ADR-0156).
        let shapes = [
            rect_clip([0.0, 0.0, 80.0, 80.0]),
            rotated(
                rect_clip([4.25, 4.0, 40.0, 40.5]),
                [0.866, 0.5, -0.5, 0.866, 3.0, 1.0],
            ),
            rounded(rect_clip([-3.5, 8.0, 20.0, 20.0])),
            path_clip(&[[0.0, 0.0], [30.0, 0.0], [0.0, 30.0]]),
            path_clip(&[[1.5, -2.0], [7.25, 3.0], [-4.0, 9.5], [2.0, 2.0]]),
        ];
        let views = [
            IDENTITY,
            [2.0, 0.0, 0.0, 2.0, 0.5, 0.0],
            [0.0, 1.0, -1.0, 0.0, 90.0, 0.0],
            [1.37, 0.2, -0.4, 0.93, -12.125, 7.75],
        ];
        for clip in shapes {
            let mut node = rect(1, [0.0, 0.0, 4.0, 4.0], opaque(1.0, 0.0, 0.0));
            node.clips = vec![clip];
            let scene = snapshot(&[node]);
            let shape = nodes(&scene)[0].clip().innermost().unwrap().clone();
            let world = shape_world_bounds(&shape);
            assert_eq!(world, clip_shape_world_bounds(&shape));
            for view in views {
                let viewport = viewport_with(100.0, 100.0, view);
                let view = viewport.view();
                assert_eq!(
                    world.and_then(|bounds| transformed_bounds(&bounds, &view)),
                    world.and_then(|bounds| bounds.transformed(&view))
                );
            }
        }
    }

    #[test]
    fn complex_clips_spill_past_inline_capacity() {
        let mut list = ComplexClips::new();
        let mut expected = Vec::new();
        for index in 0..(INLINE_COMPLEX + 3) {
            let clip = ComplexClip {
                index,
                reason: ComplexReason::RoundedCorners,
            };
            list.push(clip);
            expected.push(clip);
            assert_eq!(list.as_slice(), expected.as_slice());
            assert_eq!(list.clone(), list);
        }
        assert_eq!(format!("{list:?}"), format!("{expected:?}"));
        assert_ne!(list, ComplexClips::default());
    }

    #[test]
    fn memo_plans_match_direct_plans_in_any_query_order() {
        // 경로 memo는 묻는 순서·clip 시작 depth가 섞여도 plan_clip과 같은 결정을 냅니다(ADR-0156).
        let shapes: Vec<ClipShape> = [
            rect_clip([0.0, 0.0, 80.0, 80.0]),
            rounded(rect_clip([4.0, 4.0, 40.0, 40.0])),
            rect_clip([10.25, 8.0, 20.0, 20.0]),
            path_clip(&[[0.0, 0.0], [30.0, 0.0], [0.0, 30.0]]),
            rect_clip([200.0, 200.0, 5.0, 5.0]),
        ]
        .into_iter()
        .map(|clip| {
            let mut node = rect(1, [0.0, 0.0, 4.0, 4.0], opaque(1.0, 0.0, 0.0));
            node.clips = vec![clip];
            let scene = snapshot(&[node]);
            nodes(&scene)[0].clip().innermost().unwrap().clone()
        })
        .collect();
        // 공유 prefix에서 여러 갈래로 자라는 stack과, 깊이 상한을 넘는 stack.
        let mut stacks = vec![ClipStackRef::none()];
        for round in 0..3 {
            for (index, shape) in shapes.iter().enumerate() {
                let base = stacks[(index * 7 + round * 3) % stacks.len()].clone();
                stacks.push(base.push(shape.clone()));
            }
        }
        let mut deep = stacks.last().unwrap().clone();
        for index in 0..(MEMO_MAX_DEPTH + 3) {
            deep = deep.push(shapes[index % shapes.len()].clone());
        }
        stacks.push(deep);
        let mut rng = 0x0156_c11f_u64;
        for view in [
            IDENTITY,
            [2.0, 0.0, 0.0, 2.0, 0.5, 0.0],
            [0.0, 1.0, -1.0, 0.0, 90.0, 0.0],
        ] {
            let viewport = viewport_with(100.0, 100.0, view);
            for caps in [MSAA, NO_MSAA] {
                let mut memo = ClipAnalysisMemo::default();
                for _ in 0..400 {
                    rng ^= rng << 13;
                    rng ^= rng >> 7;
                    rng ^= rng << 17;
                    let stack = &stacks[(rng % stacks.len() as u64) as usize];
                    let from = ((rng >> 20) % (stack.depth() as u64 + 2)) as usize;
                    let direct = analyze_clip(stack, from, &viewport);
                    assert_eq!(
                        memo.plan(stack, from, &viewport, (100, 100), caps),
                        (
                            plan_clip(stack, from, &viewport, caps),
                            direct.is_scissor_exact()
                        ),
                        "depth {} from {from}",
                        stack.depth()
                    );
                }
            }
        }
    }

    #[test]
    fn prefix_memo_matches_direct_analysis_on_shared_stacks() {
        // 구조 공유 stack(형제는 같은 stack, 자식은 부모 stack + clip 하나)에서 memo 분석이 직접 분석과 같습니다.
        let shapes: Vec<ClipShape> = [
            rect_clip([0.0, 0.0, 80.0, 80.0]),
            rounded(rect_clip([4.0, 4.0, 40.0, 40.0])),
            rect_clip([10.25, 8.0, 20.0, 20.0]),
            path_clip(&[[0.0, 0.0], [30.0, 0.0], [0.0, 30.0]]),
            rect_clip([200.0, 200.0, 5.0, 5.0]),
        ]
        .into_iter()
        .map(|clip| {
            let mut node = rect(1, [0.0, 0.0, 4.0, 4.0], opaque(1.0, 0.0, 0.0));
            node.clips = vec![clip];
            let scene = snapshot(&[node]);
            nodes(&scene)[0].clip().innermost().unwrap().clone()
        })
        .collect();
        let mut stacks = vec![ClipStackRef::none()];
        for (index, shape) in shapes.iter().enumerate() {
            // 같은 바깥 stack에서 두 갈래(마지막 stack과 그 바깥 stack)로 자랍니다.
            let last = stacks.last().unwrap().clone();
            stacks.push(last.push(shape.clone()));
            if index > 0 {
                let outer = last.outer().unwrap().clone();
                stacks.push(outer.push(shape.clone()));
            }
        }
        // 깊이 상한을 넘는 stack은 직접 분석 경로를 탑니다.
        let mut deep = stacks.last().unwrap().clone();
        for index in 0..(MEMO_MAX_DEPTH + 3) {
            deep = deep.push(shapes[index % shapes.len()].clone());
        }
        stacks.push(deep);
        for view in [
            IDENTITY,
            [2.0, 0.0, 0.0, 2.0, 0.5, 0.0],
            [0.0, 1.0, -1.0, 0.0, 90.0, 0.0],
        ] {
            let viewport = viewport_with(100.0, 100.0, view);
            let mut memo = ClipAnalysisMemo::default();
            // 깊은 stack부터 물어도, 얕은 stack부터 물어도 같습니다.
            for stack in stacks.iter().rev().chain(stacks.iter()) {
                for from in 0..=stack.depth() + 1 {
                    assert_eq!(
                        memo.analyze(stack, from, &viewport),
                        analyze_clip(stack, from, &viewport),
                        "depth {} from {from}",
                        stack.depth()
                    );
                }
            }
        }
    }
}
