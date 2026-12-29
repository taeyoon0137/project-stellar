//! 증분 frame compile 상태 (ADR-0090, ADR-0156).
//!
//! [`FrameCompiler`]는 frame마다 [`compile_frame`](super::compile_frame)과 같은 [`FramePlan`]을 만들되, 앞 frame에서
//! 이미 계산한 결과를 다시 씁니다. scene 증분 build(ADR-0084 결정 3)는 바뀌지 않은 subtree를 같은 `Arc`로
//! 공유하므로, 같은 `Arc`는 같은 내용이라는 사실만으로 재사용을 판단합니다.
//!
//! ## 재사용하는 것
//!
//! - **frame plan**: scene 최상위 node(같은 `Arc`), viewport, 가시 후보, 경계 방식, clip capability, surface
//!   format, clear 색이 모두 직전 compile과 같으면 직전 plan을 그대로 돌려줍니다(복제 없이 `Arc`).
//! - **구간([`Piece`])**: 효과 node(합성 효과가 있는 표시 node)가 없는 subtree는 draw가 한 target에만 연속으로
//!   쌓입니다. 그 subtree의 draw 후보([`Slot`](super::Slot))와 target 문맥(target 안 clip 시작 depth, 바깥 효과를
//!   접은 opacity·blend)을 `(subtree root 주소, 문맥)` key의 구간으로 남깁니다. 다음 frame에서 같은 key를 만나면
//!   subtree를 내려가지 않고 구간을 붙입니다. 자식이 없는 node는 구간을 남기지 않습니다(다시 계산하는 비용이 같음).
//! - **효과 경계 결정**: 효과 node의 결정(XI.4.4)은 그 subtree만 보므로, 바깥 효과 node의 subtree 결정 목록을
//!   root 주소로 남깁니다.
//! - **render graph compile**: 새로 만든 graph가 직전 plan의 graph와 같으면 검증·실행 순서·수명을 다시 계산하지 않습니다
//!   (Pan처럼 그리는 draw의 pass·resource 구성이 그대로인 frame, ADR-0169).
//!
//! ## 구간 저장
//!
//! 구간은 arena에 둡니다. 구간은 자기 draw 후보와 안쪽 구간 index를 paint 순서로 담습니다. subtree가 끝날 때 target
//! 항목을 구간으로 옮기므로(복사 없음) draw 후보 하나는 가장 안쪽 구간 하나에만 있습니다. 바깥 subtree가 바뀌어도
//! 안쪽 구간은 index로 다시 가리킬 뿐 draw를 복사하지 않습니다.
//!
//! ## viewport
//!
//! draw 후보의 viewport와 무관한 값(node, 접은 효과, opaque 모양)과 viewport에 따른 값(clip 계획, opaque 분류, 가시
//! 후보 포함 여부)을 나눠 둡니다. viewport 크기·world → device 변환이나 가시 후보 목록이 바뀌면 세대(`epoch`)가
//! 올라갑니다. 재사용한 구간이 이전 세대에서 정해졌으면 그 안 draw 후보의 viewport 값만 다시 정합니다
//! ([`resolve_slot`](super::resolve_slot), 처음 compile과 같은 함수). 그래서 Pan·Zoom도 node를 다시 걷지 않습니다.
//! 가시 후보 목록이 구간 subtree의 z 범위 안 node를 하나도 담지 않으면 그 구간은 draw 후보를 하나씩 보지 않고
//! 그리는 것 0으로 정합니다(화면 밖 구간). 구간은 그 세대에서 그리는 것이 있는 항목 범위를 남기고, 펼칠 때 그 범위만
//! 봅니다(그리지 않는 후보를 두 번 훑지 않음, ADR-0169).
//!
//! ## 무효화
//!
//! 효과 경계 방식이나 clip capability가 바뀌면 모든 재사용 상태를 버리고 전체 compile합니다. 효과 경계 결정은
//! viewport와 가시 후보에 따라 달라지므로 세대가 바뀌면 버립니다.
//!
//! 가시 후보 목록 없이 viewport가 바뀐 frame에서, 직전에 모든 draw 후보의 viewport 값을 정한 frame(문맥이나 viewport가
//! 바뀐 frame, scene을 걸은 frame 포함)이 그린 draw의 2배보다 많은 후보를 정했으면(화면 밖 후보가 대부분) 구간을 쓰지
//! 않고 scene을 한 번짜리 compile처럼 걷습니다. 걷는 frame도 이 비율을 다시 정하므로, 축소해 화면 밖 후보가 줄면 다음
//! frame부터 다시 구간을 씁니다. 남은 구간은 그대로 두고(세대만 지남), 다시 구간을 쓰는 frame이 다시 정해 씁니다
//! (ADR-0169).
//!
//! 구간 arena는 이번 frame 결과가 가리키는 구간(과 그 안쪽 구간)만 남깁니다. 구간은 subtree `Arc`를 붙잡고 있어
//! 주소가 다른 node에 다시 쓰이지 않습니다. 그래서 frame이 이어져도 계속 늘지 않고, 상태는 draw 후보 수에
//! 비례합니다.

mod patch;

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

use stellar_scene::spatial::VisibleOrder;
use stellar_scene::stack::{Opacity, SceneBlendMode};
use stellar_scene::visibility::Viewport;
use stellar_scene::{SceneNode, ZOrder};

use super::{
    compile_with, emit_slot, resolve_slot, ClipMemo, CompileInput, DrawSink, EffectBoundaries,
    FrameCompileError, FrameEnv, FramePlan, Item,
};
use crate::batching::{PassBatches, TargetInfo};
use crate::clip_plan::ClipCapabilities;
use crate::offscreen::{plan_subtree_boundaries, EffectDecision};
use crate::render_graph::{ClearColor, CompiledRenderGraph, TextureFormat};

/// 주소·작은 정수 key용 hasher(곱셈·회전). 외부 입력이 key가 아니므로 충돌 공격을 고려하지 않습니다.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct AddrHasher(u64);

impl Hasher for AddrHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_u64(u64::from(*byte));
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }

    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }

    fn write_u32(&mut self, value: u32) {
        self.write_u64(u64::from(value));
    }

    fn write_u8(&mut self, value: u8) {
        self.write_u64(u64::from(value));
    }
}

/// [`AddrHasher`] builder.
pub(crate) type AddrBuild = BuildHasherDefault<AddrHasher>;

/// 구간 key: subtree root 주소와 target 문맥.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SegmentKey {
    node: usize,
    clip_depth: usize,
    opacity_bits: u32,
    blend: SceneBlendMode,
}

impl SegmentKey {
    /// `node` subtree를 `clip_depth`부터의 clip, 접힌 `opacity`·`blend` 문맥에서 모은 구간의 key.
    pub(crate) fn new(
        node: &Arc<SceneNode>,
        clip_depth: usize,
        opacity: Opacity,
        blend: SceneBlendMode,
    ) -> SegmentKey {
        SegmentKey {
            node: Arc::as_ptr(node) as usize,
            clip_depth,
            opacity_bits: opacity.get().to_bits(),
            blend,
        }
    }
}

/// 구간 arena index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PieceId(u32);

/// 효과 node가 없는 subtree 하나의 draw 후보 구간.
#[derive(Debug)]
pub(crate) struct Piece {
    /// 주소 재사용을 막는 참조.
    node: Arc<SceneNode>,
    key: SegmentKey,
    /// paint 순서 항목([`Item::Slot`]·[`Item::Piece`]만).
    items: Vec<Item>,
    /// `items` 안 구간(cache 정리용).
    children: Vec<PieceId>,
    /// draw 후보의 viewport 값을 정한 세대.
    epoch: u64,
    /// 그 세대에서 그리는 draw 수(안쪽 구간 포함).
    drawn: usize,
    /// 그 세대에서 그리는 것이 있는 항목의 index 범위(처음, 끝 다음). 펼칠 때 이 범위만 봅니다. 화면 밖 후보가 많은
    /// 구간(가시 후보 목록 없이 Pan)에서 그리지 않는 후보를 다시 훑지 않습니다(ADR-0169). `drawn`이 0이면 쓰지
    /// 않습니다.
    span: (u32, u32),
    /// 마지막 정리에서 결과가 가리킨 것으로 표시한 정리 번호(0은 표시 없음).
    mark: u64,
}

/// `items` 안에서 이번 세대에 그리는 것이 있는 항목의 index 범위(처음, 끝 다음). 안쪽 구간은 이미 이번 세대 값입니다.
fn drawn_span(items: &[Item], pieces: &Pieces) -> (u32, u32) {
    let drawn = |item: &Item| match item {
        Item::Slot(slot) => slot.drawn.is_some(),
        Item::Piece(id) => pieces.get(*id).is_some_and(|piece| piece.drawn > 0),
        Item::Composite(_) => true,
    };
    let first = items.iter().position(drawn).unwrap_or(0);
    let end = items.iter().rposition(drawn).map_or(0, |last| last + 1);
    (first as u32, end as u32)
}

/// 구간 arena와 key 색인.
#[derive(Debug, Default)]
struct Pieces {
    slots: Vec<Option<Piece>>,
    free: Vec<u32>,
    index: HashMap<SegmentKey, PieceId, AddrBuild>,
    /// 정리 번호(정리할 때마다 1씩 올라감).
    sweeps: u64,
}

impl Pieces {
    fn get(&self, id: PieceId) -> Option<&Piece> {
        self.slots.get(id.0 as usize).and_then(Option::as_ref)
    }

    fn get_mut(&mut self, id: PieceId) -> Option<&mut Piece> {
        self.slots.get_mut(id.0 as usize).and_then(Option::as_mut)
    }

    fn clear(&mut self) {
        self.slots.clear();
        self.free.clear();
        self.index.clear();
    }

    /// `roots`와 그 안쪽 구간만 남기고 나머지를 버립니다.
    fn retain_reachable(&mut self, roots: &[PieceId]) {
        self.sweeps += 1;
        let sweep = self.sweeps;
        let mut stack: Vec<PieceId> = roots.to_vec();
        while let Some(id) = stack.pop() {
            if let Some(piece) = self.get_mut(id) {
                if piece.mark != sweep {
                    piece.mark = sweep;
                    stack.extend_from_slice(&piece.children);
                }
            }
        }
        let Pieces {
            slots, free, index, ..
        } = self;
        for (at, slot) in slots.iter_mut().enumerate() {
            if slot.as_ref().is_some_and(|piece| piece.mark != sweep) {
                if let Some(piece) = slot.take() {
                    if index.get(&piece.key) == Some(&PieceId(at as u32)) {
                        index.remove(&piece.key);
                    }
                    free.push(at as u32);
                }
            }
        }
        // 끝의 빈 자리는 줄입니다(큰 scene 뒤 작은 scene이 와도 정리 비용이 남은 구간 수에 비례).
        while slots.last().is_some_and(Option::is_none) {
            slots.pop();
        }
        let len = slots.len() as u32;
        free.retain(|at| *at < len);
    }
}

/// 바깥 효과 node subtree의 경계 결정.
#[derive(Debug, Clone)]
struct SubtreeBoundaries {
    /// 주소 재사용을 막는 참조.
    node: Arc<SceneNode>,
    decisions: Arc<[(ZOrder, EffectDecision)]>,
    /// 마지막으로 쓰거나 만든 frame 번호.
    frame: u64,
}

/// 모든 재사용 상태가 기대는 문맥(bit 단위 비교). 바뀌면 전체 compile입니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FrameContext {
    boundaries: EffectBoundaries,
    clip_caps: ClipCapabilities,
}

impl FrameContext {
    fn of(input: &CompileInput<'_>) -> FrameContext {
        FrameContext {
            boundaries: input.boundaries,
            clip_caps: input.clip_caps,
        }
    }
}

/// draw 후보의 viewport 값이 기대는 상태(bit 단위 비교). 바뀌면 세대가 올라갑니다.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ViewState {
    size: [u32; 2],
    view: [u32; 6],
    visible: Option<Vec<ZOrder>>,
    order: Option<VisibleOrder>,
}

impl ViewState {
    fn of(input: &CompileInput<'_>) -> ViewState {
        ViewState {
            size: viewport_size_bits(input.viewport),
            view: view_bits(input.viewport),
            visible: input.visible.map(|list| list.z_orders()),
            order: None,
        }
    }

    /// `input`의 보기 상태와 같으면 참입니다(목록을 복사하지 않고 비교).
    fn matches(&self, input: &CompileInput<'_>, order: Option<&VisibleOrder>) -> bool {
        self.size == viewport_size_bits(input.viewport)
            && self.view == view_bits(input.viewport)
            && match (&self.visible, input.visible) {
                (None, None) => true,
                (Some(_), Some(_)) if order.is_some() && self.order.as_ref() == order => true,
                (Some(z), Some(list)) => {
                    z.len() == list.items.len()
                        && z.iter().zip(&list.items).all(|(z, item)| *z == item.z)
                }
                _ => false,
            }
    }

    /// `input`의 보기 상태로 바꿉니다(목록 저장소는 다시 씀).
    fn assign(&mut self, input: &CompileInput<'_>) {
        self.size = viewport_size_bits(input.viewport);
        self.view = view_bits(input.viewport);
        match (&mut self.visible, input.visible) {
            (Some(z), Some(list)) => {
                z.clear();
                z.extend(list.items.iter().map(|item| item.z));
            }
            (visible, list) => *visible = list.map(|list| list.z_orders()),
        }
    }
}

fn viewport_size_bits(viewport: &Viewport) -> [u32; 2] {
    let size = viewport.size();
    [size.width().to_bits(), size.height().to_bits()]
}

fn view_bits(viewport: &Viewport) -> [u32; 6] {
    let (a, b, c, d, tx, ty) = viewport.view().components();
    [a, b, c, d, tx, ty].map(f32::to_bits)
}

/// 직전 compile 결과와 그 입력 중 [`FrameContext`]·[`ViewState`] 밖의 것.
#[derive(Debug)]
struct LastPlan {
    /// scene 최상위 node(주소 재사용을 막는 참조).
    roots: Vec<Arc<SceneNode>>,
    surface_format: TextureFormat,
    clear: ClearColor,
    plan: Arc<FramePlan>,
    // Only a successful transparent-only refresh establishes this invariant.
    plain_effects: bool,
    /// 이 plan의 batch(graph trace가 남김).
    batches: Option<(TargetInfo, Arc<[PassBatches]>)>,
}

impl LastPlan {
    fn same_input(&self, input: &CompileInput<'_>) -> bool {
        self.surface_format == input.surface_format
            && self.clear == input.clear
            && self.roots.len() == input.snapshot.root_count()
            && self
                .roots
                .iter()
                .zip(input.snapshot.roots())
                .all(|(last, root)| Arc::ptr_eq(last, root))
    }
}

/// 마지막 compile의 재사용 집계.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct CompileReuse {
    /// 들어가 처리한 node 수(재사용한 subtree의 root 포함, 그 자손 제외).
    pub visited_nodes: u64,
    /// 이전 frame 구간을 그대로 쓴 subtree 수.
    pub reused_subtrees: u64,
    /// 재사용한 subtree가 이번 frame에 그리는 draw 수.
    pub reused_draws: u64,
    /// 재사용한 구간에서 viewport·가시 후보가 바뀌어 clip·분류를 다시 정한 draw 후보 수(ADR-0156).
    pub refreshed_draws: u64,
    /// 이전 frame 경계 결정을 그대로 쓴 효과 subtree 수.
    pub reused_boundary_plans: u64,
    /// 효과 경계 방식이나 clip capability가 직전 compile과 달라(또는 첫 compile이라) 재사용 없이 compile했으면 참.
    pub context_changed: bool,
    /// viewport(크기·world → device 변환)나 가시 후보가 직전 compile과 달랐으면 참. 재사용은 계속하고 draw 후보의
    /// viewport 값만 다시 정합니다.
    pub view_changed: bool,
    /// An exact input match returned an already compiled plan.
    pub reused_plan: bool,
    /// render graph가 직전 plan의 graph와 같아 검증·실행 순서·수명을 다시 계산하지 않았으면 참(ADR-0169).
    pub reused_graph: bool,
    /// 가시 후보 목록 없이 viewport가 바뀐 frame에서 구간을 쓰지 않고 scene을 한 번짜리 compile처럼 걸었으면 참.
    /// 직전에 모든 draw 후보의 viewport 값을 정한 frame이 그린 draw보다 훨씬 많은 후보(화면 밖 후보)를 정했을
    /// 때입니다(ADR-0169).
    pub full_walk: bool,
}

/// frame 하나를 compile하는 동안의 재사용 상태.
pub(crate) struct FrameWork<'c> {
    pieces: &'c mut Pieces,
    boundaries: &'c mut HashMap<usize, SubtreeBoundaries, AddrBuild>,
    epoch: u64,
    frame: u64,
    record: bool,
    /// 이번 frame에 새 구간을 만들었는지.
    stored: bool,
    /// 이번 frame 결과가 가리키는 최상위 구간(cache 정리 기준).
    pub(crate) roots: Vec<PieceId>,
    pub(crate) reuse: CompileReuse,
    /// 직전 compile의 plan(graph compile 재사용 기준).
    previous: Option<Arc<FramePlan>>,
    pub(super) recycled: Vec<super::effects::DrawEffects>,
    pub(super) plain_effects: bool,
    /// main target 항목 저장소(frame 사이에 다시 씀).
    scratch_items: Vec<Item>,
    /// 이번 frame에 viewport 값을 정한 draw 후보 수(새로 만난 후보와 구간에서 다시 정한 후보). 화면 밖 후보 비율
    /// 판정에 씁니다([`FrameCompiler`]의 `sparse`).
    pub(crate) resolved: u64,
    pub(super) capture: Option<super::viewport::Candidates>,
}

impl FrameWork<'_> {
    /// main target 항목 저장소(비어 있고 직전 frame의 용량을 가짐).
    pub(crate) fn take_scratch_items(&mut self) -> Vec<Item> {
        std::mem::take(&mut self.scratch_items)
    }

    /// 다 쓴 main target 항목 저장소를 돌려줍니다(다음 frame이 다시 씀).
    pub(crate) fn put_scratch_items(&mut self, mut items: Vec<Item>) {
        items.clear();
        self.scratch_items = items;
    }

    /// 직전 compile의 graph. graph가 같으면 compile 결과를 다시 씁니다(ADR-0169).
    pub(crate) fn previous_graph(&self) -> Option<&CompiledRenderGraph> {
        self.previous.as_ref().map(|plan| &plan.graph)
    }

    /// 다음 frame용 구간을 남기는지.
    pub(crate) fn records(&self) -> bool {
        self.record
    }

    /// 이전 frame의 같은 subtree·문맥 구간.
    pub(crate) fn reuse_piece(
        &mut self,
        key: &SegmentKey,
        node: &Arc<SceneNode>,
    ) -> Option<PieceId> {
        let id = *self.pieces.index.get(key)?;
        let piece = self.pieces.get(id)?;
        if !Arc::ptr_eq(&piece.node, node) {
            return None;
        }
        self.reuse.reused_subtrees += 1;
        Some(id)
    }

    /// 구간이 이번 세대에서 그리는 draw 수. 이전 세대에서 정한 구간이면 그 안 draw 후보의 viewport 값을 다시
    /// 정합니다(안쪽 구간 포함, 처음 compile과 같은 [`resolve_slot`]).
    ///
    /// 가시 후보 목록이 구간 subtree의 z 범위 안 node를 하나도 담지 않으면 그 안 draw 후보를 하나씩 보지 않고
    /// 그리는 것 0으로 정합니다([`resolve_slot`]도 모두 그리지 않음). 이때 그 안 draw 후보와 안쪽 구간의 값은
    /// 이전 세대 그대로 남지만, 그리는 것이 0인 구간은 펼치지 않고([`emit_piece`](Self::emit_piece)) 다음
    /// 세대에서는 다시 정하므로 읽히지 않습니다.
    pub(crate) fn resolve_piece(
        &mut self,
        id: PieceId,
        env: &FrameEnv<'_>,
        memo: &mut ClipMemo,
    ) -> usize {
        /// 다시 정하는 중인 구간. 항목은 구간에서 잠시 꺼내 둡니다(항목마다 arena를 다시 찾지 않음).
        struct Pending {
            id: PieceId,
            items: Vec<Item>,
            clip_depth: usize,
            next: usize,
            drawn: usize,
            /// 그리는 것이 있는 항목 index 범위(처음, 끝 다음).
            span: Option<(u32, u32)>,
        }
        impl Pending {
            fn new(id: PieceId, piece: &mut Piece) -> Pending {
                Pending {
                    id,
                    items: std::mem::take(&mut piece.items),
                    clip_depth: piece.key.clip_depth,
                    next: 0,
                    drawn: 0,
                    span: None,
                }
            }

            /// `at` 항목이 그리는 것이 있음을 범위에 넣습니다.
            fn mark(&mut self, at: usize) {
                let at = at as u32;
                self.span = Some(self.span.map_or((at, at + 1), |(first, _)| (first, at + 1)));
            }
        }
        let epoch = self.epoch;
        let mut stack: Vec<Pending> = Vec::new();
        match self.pieces.get_mut(id) {
            Some(piece) if piece.epoch == epoch => {
                self.capture = None;
                self.reuse.reused_draws += piece.drawn as u64;
                return piece.drawn;
            }
            Some(piece) if !env.lists_any_in(&piece.node) => {
                piece.epoch = epoch;
                piece.drawn = 0;
                return 0;
            }
            Some(piece) => stack.push(Pending::new(id, piece)),
            None => return 0,
        }
        let mut refreshed = 0u64;
        let mut total = 0usize;
        while let Some(top) = stack.last_mut() {
            let mut descend: Option<Pending> = None;
            while top.next < top.items.len() {
                let at = top.next;
                top.next += 1;
                let child = match &mut top.items[at] {
                    Item::Slot(slot) => {
                        if let Some(candidates) = &mut self.capture {
                            if env.listed(slot.node.z()) {
                                candidates.push(&slot.node, slot.opaque_shape);
                            }
                        }
                        refreshed += 1;
                        if resolve_slot(slot, env, memo, top.clip_depth) {
                            top.drawn += 1;
                            top.mark(at);
                        }
                        continue;
                    }
                    Item::Piece(child) => *child,
                    // 합성 draw는 구간에 들어가지 않습니다.
                    Item::Composite(_) => continue,
                };
                match self.pieces.get_mut(child) {
                    Some(inner) if inner.epoch == epoch => {
                        self.capture = None;
                        if inner.drawn > 0 {
                            top.drawn += inner.drawn;
                            top.mark(at);
                        }
                    }
                    Some(inner) if !env.lists_any_in(&inner.node) => {
                        inner.epoch = epoch;
                        inner.drawn = 0;
                    }
                    Some(inner) => {
                        descend = Some(Pending::new(child, inner));
                        break;
                    }
                    None => {}
                }
            }
            if let Some(inner) = descend {
                stack.push(inner);
                continue;
            }
            // 구간 끝: 항목을 돌려놓고 이 세대의 draw 수·범위를 남긴 뒤 바깥 구간에 더합니다.
            let Some(done) = stack.pop() else {
                break;
            };
            if let Some(piece) = self.pieces.get_mut(done.id) {
                piece.items = done.items;
                piece.epoch = epoch;
                piece.drawn = done.drawn;
                piece.span = done.span.unwrap_or((0, 0));
            }
            match stack.last_mut() {
                Some(parent) => {
                    if done.drawn > 0 {
                        parent.drawn += done.drawn;
                        // 바깥 구간은 이 구간 항목을 지나 `next`를 하나 올린 상태입니다.
                        let at = parent.next - 1;
                        parent.mark(at);
                    }
                }
                None => total = done.drawn,
            }
        }
        self.reuse.refreshed_draws += refreshed;
        self.resolved += refreshed;
        self.reuse.reused_draws += total as u64;
        total
    }

    /// 효과 node가 없던 subtree의 항목을 다음 frame용 구간으로 남기고 그 index를 돌려줍니다. `drawn`은 항목이 이번
    /// 세대에서 그리는 draw 수입니다.
    pub(crate) fn store_piece(
        &mut self,
        key: SegmentKey,
        node: &Arc<SceneNode>,
        items: Vec<Item>,
        drawn: usize,
    ) -> PieceId {
        let children = items
            .iter()
            .filter_map(|item| match item {
                Item::Piece(id) => Some(*id),
                _ => None,
            })
            .collect();
        let span = drawn_span(&items, self.pieces);
        let piece = Piece {
            node: Arc::clone(node),
            key,
            items,
            children,
            epoch: self.epoch,
            drawn,
            span,
            mark: 0,
        };
        let id = match self.pieces.free.pop() {
            Some(at) => {
                self.pieces.slots[at as usize] = Some(piece);
                PieceId(at)
            }
            None => {
                self.pieces.slots.push(Some(piece));
                PieceId((self.pieces.slots.len() - 1) as u32)
            }
        };
        self.pieces.index.insert(key, id);
        self.stored = true;
        id
    }

    /// 구간 안 draw를 paint 순서로 `out`에 펼칩니다(그리는 것이 없는 안쪽 구간은 건너뜀).
    pub(super) fn emit_piece(
        &self,
        id: PieceId,
        out: &mut impl DrawSink,
    ) -> Result<(), FrameCompileError> {
        // (구간 항목, 다음 index, 끝 index). 그리는 것이 있는 항목 범위만 봅니다.
        let mut stack: Vec<(&[Item], usize, usize)> = Vec::new();
        let range = |piece: &Piece| (piece.span.0 as usize, piece.span.1 as usize);
        if let Some(piece) = self.pieces.get(id).filter(|piece| piece.drawn > 0) {
            let (first, end) = range(piece);
            stack.push((&piece.items, first, end));
        }
        while let Some(top) = stack.last_mut() {
            let (items, next, end) = *top;
            let Some(item) = items.get(next).filter(|_| next < end) else {
                stack.pop();
                continue;
            };
            top.1 += 1;
            match item {
                Item::Slot(slot) => emit_slot(slot, out)?,
                Item::Piece(child) => {
                    if let Some(piece) = self.pieces.get(*child).filter(|piece| piece.drawn > 0) {
                        let (first, end) = range(piece);
                        stack.push((&piece.items, first, end));
                    }
                }
                Item::Composite(_) => {}
            }
        }
        Ok(())
    }

    /// 바깥 효과 node `node` subtree의 경계 결정(이전 frame과 같은 subtree면 재사용).
    pub(crate) fn subtree_boundaries(
        &mut self,
        node: &Arc<SceneNode>,
        viewport: &Viewport,
        drawn: &dyn Fn(&SceneNode) -> bool,
    ) -> Arc<[(ZOrder, EffectDecision)]> {
        let key = Arc::as_ptr(node) as usize;
        if let Some(previous) = self.boundaries.get_mut(&key) {
            if Arc::ptr_eq(&previous.node, node) {
                previous.frame = self.frame;
                self.reuse.reused_boundary_plans += 1;
                return Arc::clone(&previous.decisions);
            }
        }
        let decisions: Arc<[(ZOrder, EffectDecision)]> =
            plan_subtree_boundaries(node, viewport, drawn).into();
        if self.record {
            self.boundaries.insert(
                key,
                SubtreeBoundaries {
                    node: Arc::clone(node),
                    decisions: Arc::clone(&decisions),
                    frame: self.frame,
                },
            );
        }
        decisions
    }
}

/// Optional background release of an evicted CPU plan. The value contains
/// only owned scene and command data, never handles requiring backend calls.
/// A queue that cannot accept the value should drop it immediately.
pub trait FrameReclaimer: std::fmt::Debug + Send + Sync {
    /// Transfer ownership without waiting for an available worker.
    fn retire(&self, frame: Box<dyn Send>);
}

/// frame마다 바뀐 scene 부분만 다시 compile하는 compiler (ADR-0090, ADR-0156).
///
/// 결과는 같은 입력의 [`compile_frame`](super::compile_frame)과 항상 같습니다. 재사용은 계산을 줄일 뿐 plan을 바꾸지
/// 않습니다.
///
/// 첫 compile(또는 효과 경계 방식·clip capability가 바뀐 뒤 첫 compile)은 전체 compile이고 다음 frame용 구간을
/// 남깁니다. 그다음 frame부터 바뀌지 않은 subtree를 재사용합니다. Pan·Zoom처럼 viewport만 바뀌는 frame도
/// 재사용하고, 구간 안 draw 후보의 clip·분류만 다시 정합니다. 다만 가시 후보 목록 없이 화면 밖 후보가 대부분인
/// Pan frame은 구간 대신 scene을 걷습니다(모듈 문서 "무효화", ADR-0169).
#[derive(Debug, Default)]
pub struct FrameCompiler {
    context: Option<FrameContext>,
    view: Option<ViewState>,
    /// viewport 세대. [`ViewState`]가 바뀔 때마다 올라갑니다.
    epoch: u64,
    pieces: Pieces,
    /// 직전 frame 결과가 가리킨 최상위 구간.
    roots: Vec<PieceId>,
    boundaries: HashMap<usize, SubtreeBoundaries, AddrBuild>,
    last: Option<LastPlan>,
    alternate: Option<(ViewState, LastPlan)>,
    reclaimer: Option<Arc<dyn FrameReclaimer>>,
    retirement: Arc<()>,
    candidates: Option<super::viewport::Candidates>,
    frame: u64,
    record: bool,
    reuse: CompileReuse,
    /// main target 항목 저장소(frame 사이에 다시 씀).
    scratch_items: Vec<Item>,
    /// 직전에 모든 draw 후보의 viewport 값을 정한 frame(문맥이나 viewport가 바뀐 frame)이 가시 후보 목록 없이 그린
    /// draw의 [`SPARSE_RATIO`]배보다 많은 후보를 정했으면 참. 참이면 목록 없이 viewport가 바뀐 frame은 구간을 쓰지
    /// 않고 scene을 걷습니다. scene을 걷는 frame도 모든 후보를 정하므로 이 값을 다시 정합니다.
    sparse: bool,
}

/// 정한 후보가 그린 draw의 이 배수를 넘으면, 목록 없는 viewport 변경 frame은 구간 대신 scene을 걷습니다. 구간을
/// 다시 정하는 일은 그리지 않는 후보까지 저장한 배열을 읽고 쓰므로, 화면 밖 후보가 대부분이면 scene을 한 번 걷는
/// 것보다 느립니다(ADR-0169 Performance).
const SPARSE_RATIO: u64 = 2;

impl FrameCompiler {
    /// 빈 compiler. 첫 compile은 전체 compile입니다.
    pub fn new() -> FrameCompiler {
        FrameCompiler {
            record: true,
            ..FrameCompiler::default()
        }
    }

    /// Keep at most one evicted plan in the background. This is optional
    /// and does not affect which frames can be reused.
    pub fn set_reclaimer(&mut self, reclaimer: Arc<dyn FrameReclaimer>) {
        self.reclaimer = Some(reclaimer);
    }

    fn retire(&self, last: LastPlan) {
        if last.plan.draw_count() >= 1024 && Arc::strong_count(&self.retirement) == 1 {
            if let Some(worker) = &self.reclaimer {
                // Fields drop in order. Keep the second reference until the
                // old snapshot, plan and batches are all released.
                worker.retire(Box::new((last, Arc::clone(&self.retirement))));
            }
        }
    }

    /// 다음 frame용 상태를 남기지 않는 compiler(한 번짜리 compile).
    pub(crate) fn one_shot() -> FrameCompiler {
        FrameCompiler::default()
    }

    /// frame을 compile합니다. 실패하면 재사용 상태를 비웁니다.
    ///
    /// plan은 `Arc`로 돌려줍니다. scene과 입력이 직전 compile과 같으면 직전 plan을 복제 없이 다시 돌려줍니다.
    pub fn compile(
        &mut self,
        input: &CompileInput<'_>,
    ) -> Result<Arc<FramePlan>, FrameCompileError> {
        self.compile_with_index(input, None)
    }

    /// Reuse ordered, effect-free draws if the spatial index proves they
    /// come from exactly this snapshot. Other inputs take the regular walk.
    pub fn compile_with_index(
        &mut self,
        input: &CompileInput<'_>,
        index: Option<&stellar_scene::spatial::IndexedVisibility<'_>>,
    ) -> Result<Arc<FramePlan>, FrameCompileError> {
        if !self.record {
            return self.compile_owned(input).map(Arc::new);
        }
        let context = FrameContext::of(input);
        let context_changed = self.context != Some(context);
        let order = index.and_then(|i| i.order_for(input.visible?));
        let view_changed = !self
            .view
            .as_ref()
            .is_some_and(|view| view.matches(input, order.as_ref()));
        if !context_changed && !view_changed {
            if let Some(last) = self.last.as_ref().filter(|last| last.same_input(input)) {
                self.reuse = CompileReuse {
                    reused_plan: true,
                    ..CompileReuse::default()
                };
                return Ok(Arc::clone(&last.plan));
            }
        }
        if context_changed
            || !self
                .last
                .as_ref()
                .is_some_and(|last| last.same_input(input))
        {
            self.candidates = None;
        }
        if context_changed {
            self.pieces.clear();
            self.roots.clear();
            self.boundaries.clear();
        }
        if view_changed {
            self.epoch = self.epoch.wrapping_add(1);
            // 효과 경계 결정은 viewport·가시 후보에 따라 달라집니다.
            self.boundaries.clear();
        }
        // A fixed camera can alternate between two immutable roots during
        // undo. Keep only small main-pass plans. Never use a revision number
        // as evidence of equality: require the root Arcs and visible z keys.
        let alternate = !context_changed
            && input.visible.is_some()
            && self.view.as_ref().is_some_and(|view| {
                view.size == viewport_size_bits(input.viewport)
                    && view.view == view_bits(input.viewport)
                    && view.visible.as_ref().is_some_and(|z| z.len() <= 65_536)
            })
            && self.last.as_ref().is_some_and(|last| {
                last.plan.passes.len() <= 2
                    && last.plan.draw_count() <= 32_768
                    && last.roots.len() <= 4_096
                    && !last.same_input(input)
            });
        if !context_changed && !view_changed {
            if let Some(last) = &mut self.last {
                if let Some(reuse) = last.patch(input, order.is_some()) {
                    // The previous layout of the draw passes can still be
                    // useful if an edit adds or removes a fill again.
                    self.reuse = reuse;
                    return Ok(Arc::clone(&last.plan));
                }
            }
        }
        let mut recycled = Vec::new();
        if let Some((view, mut last)) = self.alternate.take() {
            if alternate && view.matches(input, order.as_ref()) {
                let reuse = if last.same_input(input) {
                    Some(CompileReuse {
                        reused_plan: true,
                        view_changed,
                        ..CompileReuse::default()
                    })
                } else if !view_changed {
                    last.patch(input, order.is_some())
                } else {
                    None
                };
                if let Some(reuse) = reuse {
                    let result = Arc::clone(&last.plan);
                    self.alternate = self.view.replace(view).zip(self.last.replace(last));
                    self.reuse = reuse;
                    return Ok(result);
                }
            }
            // Consecutive neutral effects depend only on the pass ID and
            // depth. Recover them only after an undo cache miss, and only
            // if no consumer is holding this plan.
            if alternate && last.plain_effects {
                if let Some(plan) = Arc::get_mut(&mut last.plan) {
                    recycled = std::mem::take(&mut plan.draw_effects);
                }
            }
            self.retire(last);
        }
        self.frame = self.frame.wrapping_add(1);
        // 가시 후보 목록 없이 viewport가 바뀌었고 화면 밖 후보가 대부분이면 구간을 쓰지 않고 scene을 한 번 걷습니다.
        // 남은 구간은 건드리지 않으므로(세대만 지남) 다음에 viewport가 그대로인 frame이 다시 씁니다.
        let walk = !context_changed && view_changed && input.visible.is_none() && self.sparse;
        let mut ready = self.candidates.as_ref().and_then(|c| {
            // A pan already has a cheap clip translation. Recycle draws
            // for scaled views where clip resolution costs more.
            if crate::clip_plan::exact_pan(input.viewport).is_some() {
                return c.resolve::<false>(input, None);
            }
            let prior = self
                .last
                .as_mut()
                .filter(|last| last.plain_effects)
                .and_then(|last| Arc::get_mut(&mut last.plan));
            c.resolve::<true>(input, prior)
        });
        if let (Some(resolved), Some(view), Some(last)) =
            (&mut ready, &mut self.view, &mut self.last)
        {
            if view.size == viewport_size_bits(input.viewport)
                && Arc::get_mut(&mut last.plan)
                    .is_some_and(|plan| resolved.refresh(plan, last.plain_effects))
            {
                view.assign(input);
                view.order = order;
                last.plain_effects = true;
                last.batches = None;
                self.reuse = CompileReuse {
                    refreshed_draws: resolved.count,
                    reused_graph: true,
                    view_changed,
                    ..CompileReuse::default()
                };
                return Ok(Arc::clone(&last.plan));
            }
        }
        let reuse_candidates = ready.is_some();
        // When a pose or the set of visible nodes changes, the index
        // already holds every draw in order. Keep the ordinary piece
        // cache when the edit preserves visibility and previous pieces
        // still exist. The first move back to the base pose has none.
        let flat = input.visible.filter(|list| {
            index.is_some_and(|i| {
                (i.has_translations() || (alternate && (view_changed || self.roots.is_empty())))
                    && i.is_flat_for(input.snapshot, list)
            })
        });
        let mut walk_pieces = Pieces::default();
        let mut walk_boundaries = HashMap::default();
        let (pieces, boundaries) = if walk {
            (&mut walk_pieces, &mut walk_boundaries)
        } else {
            (&mut self.pieces, &mut self.boundaries)
        };
        let mut work = FrameWork {
            pieces,
            boundaries,
            epoch: self.epoch,
            frame: self.frame,
            record: !walk,
            stored: false,
            roots: Vec::new(),
            reuse: CompileReuse {
                context_changed,
                view_changed,
                full_walk: walk,
                ..CompileReuse::default()
            },
            recycled,
            plain_effects: false,
            previous: self.last.as_ref().map(|last| Arc::clone(&last.plan)),
            capture: if flat.is_none() && (context_changed || (view_changed && !reuse_candidates)) {
                input.visible.map(super::viewport::Candidates::new)
            } else {
                None
            },
            scratch_items: std::mem::take(&mut self.scratch_items),
            resolved: 0,
        };
        let result = if let Some(list) = flat {
            // With the same camera and context, an immutable node has
            // the same clip and class if neither frame has layer boundaries.
            let prior = self
                .last
                .as_ref()
                .filter(|last| {
                    alternate
                        && last.plan.effect_passes.is_empty()
                        && matches!(last.roots.as_slice(), [root] if root.known_effect_free())
                })
                .and_then(|last| last.plan.passes.last())
                .filter(|pass| pass.class == super::PassClass::Transparent)
                .map_or(&[][..], |pass| &pass.draws[..]);
            super::compile_visible(
                input,
                &mut work,
                list,
                prior,
                index.and_then(|i| i.paint_indices()),
            )
        } else if let Some(resolved) = ready {
            let draws = resolved.draws;
            work.reuse.refreshed_draws = resolved.count;
            super::assemble(
                input,
                &mut work,
                Vec::new(),
                super::MainTarget::Ready(draws),
            )
        } else {
            compile_with(input, &mut work)
        };
        let FrameWork {
            capture,
            reuse,
            roots,
            stored,
            scratch_items,
            resolved,
            plain_effects,
            ..
        } = work;
        self.reuse = reuse;
        self.scratch_items = scratch_items;
        match result {
            Ok(plan) => {
                if let Some(candidates) = capture {
                    self.candidates = Some(candidates);
                }
                if !walk && !reuse_candidates {
                    // 이번 frame 결과가 가리키는 구간만 남깁니다. 새 구간이 없고 가리키는 구간도 같으면 남은 구간도
                    // 같습니다.
                    if stored || roots != self.roots {
                        self.pieces.retain_reachable(&roots);
                    }
                    self.roots = roots;
                    let frame = self.frame;
                    self.boundaries.retain(|_, plan| plan.frame == frame);
                }
                if context_changed || view_changed {
                    // 이 frame은 모든 draw 후보의 viewport 값을 정했습니다(새로 만났거나, 구간에서 다시 정했거나, scene을
                    // 걸음). 그래서 그 수와 그린 draw 수로 화면 밖 후보 비율을 다시 정합니다. scene만 바뀐 frame은 일부만
                    // 정하므로 비율을 그대로 둡니다.
                    self.sparse = input.visible.is_none()
                        && resolved > SPARSE_RATIO.saturating_mul(plan.draw_count() as u64);
                }
                self.context = Some(context);
                if alternate {
                    self.alternate = self.view.take().zip(self.last.take());
                }
                if view_changed || alternate {
                    match &mut self.view {
                        Some(view) => view.assign(input),
                        None => self.view = Some(ViewState::of(input)),
                    }
                }
                if let Some(view) = &mut self.view {
                    view.order = order;
                }
                let plan = Arc::new(plan);
                self.last = Some(LastPlan {
                    roots: input.snapshot.roots().cloned().collect(),
                    surface_format: input.surface_format,
                    clear: input.clear,
                    plan: Arc::clone(&plan),
                    plain_effects,
                    batches: None,
                });
                Ok(plan)
            }
            Err(error) => {
                self.reset();
                Err(error)
            }
        }
    }

    /// 다음 frame용 상태 없이 compile합니다([`compile_frame`](super::compile_frame)).
    pub(crate) fn compile_owned(
        &mut self,
        input: &CompileInput<'_>,
    ) -> Result<FramePlan, FrameCompileError> {
        let mut pieces = Pieces::default();
        let mut boundaries = HashMap::default();
        let mut work = FrameWork {
            pieces: &mut pieces,
            boundaries: &mut boundaries,
            epoch: 0,
            frame: 0,
            record: false,
            stored: false,
            roots: Vec::new(),
            reuse: CompileReuse {
                context_changed: true,
                view_changed: true,
                ..CompileReuse::default()
            },
            recycled: Vec::new(),
            plain_effects: false,
            previous: None,
            capture: None,
            scratch_items: Vec::new(),
            resolved: 0,
        };
        let result = compile_with(input, &mut work);
        self.reuse = work.reuse;
        result
    }

    /// 마지막 compile의 재사용 집계.
    pub fn last_reuse(&self) -> CompileReuse {
        self.reuse
    }

    /// 마지막으로 돌려준 plan이 `plan`이고 그 batch를 `surface`로 남겼으면 그 batch.
    pub(crate) fn cached_batches(
        &self,
        plan: &Arc<FramePlan>,
        surface: TargetInfo,
    ) -> Option<Arc<[PassBatches]>> {
        let last = self.last.as_ref()?;
        let (target, batches) = last.batches.as_ref()?;
        (Arc::ptr_eq(&last.plan, plan) && *target == surface).then(|| Arc::clone(batches))
    }

    /// 마지막으로 돌려준 plan이 `plan`이면 그 batch를 남깁니다.
    pub(crate) fn store_batches(
        &mut self,
        plan: &Arc<FramePlan>,
        surface: TargetInfo,
        batches: &Arc<[PassBatches]>,
    ) {
        if let Some(last) = self
            .last
            .as_mut()
            .filter(|last| Arc::ptr_eq(&last.plan, plan))
        {
            last.batches = Some((surface, Arc::clone(batches)));
        }
    }

    /// 재사용 상태를 모두 버립니다(다음 compile은 전체 compile).
    pub fn reset(&mut self) {
        self.context = None;
        self.view = None;
        self.sparse = false;
        self.pieces.clear();
        self.roots.clear();
        self.boundaries.clear();
        self.last = None;
        self.alternate = None;
        self.candidates = None;
    }
}
