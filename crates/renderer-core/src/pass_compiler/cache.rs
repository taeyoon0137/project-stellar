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
//! 그리는 것 0으로 정합니다(화면 밖 구간).
//!
//! ## 무효화
//!
//! 효과 경계 방식이나 clip capability가 바뀌면 모든 재사용 상태를 버리고 전체 compile합니다. 효과 경계 결정은
//! viewport와 가시 후보에 따라 달라지므로 세대가 바뀌면 버립니다.
//!
//! 구간 arena는 이번 frame 결과가 가리키는 구간(과 그 안쪽 구간)만 남깁니다. 구간은 subtree `Arc`를 붙잡고 있어
//! 주소가 다른 node에 다시 쓰이지 않습니다. 그래서 frame이 이어져도 계속 늘지 않고, 상태는 draw 후보 수에
//! 비례합니다.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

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
use crate::render_graph::{ClearColor, TextureFormat};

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
    /// 마지막 정리에서 결과가 가리킨 것으로 표시한 정리 번호(0은 표시 없음).
    mark: u64,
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

    /// 남아 있는 구간 수.
    #[cfg(test)]
    fn live(&self) -> usize {
        self.slots.iter().flatten().count()
    }

    /// 남아 있는 구간이 담은 draw 후보 수(구간마다 자기 항목만 셈).
    #[cfg(test)]
    fn stored_slots(&self) -> usize {
        self.slots
            .iter()
            .flatten()
            .map(|piece| {
                piece
                    .items
                    .iter()
                    .filter(|item| matches!(item, Item::Slot(_)))
                    .count()
            })
            .sum()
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
}

impl ViewState {
    fn of(input: &CompileInput<'_>) -> ViewState {
        ViewState {
            size: viewport_size_bits(input.viewport),
            view: view_bits(input.viewport),
            visible: input.visible.map(|list| list.z_orders()),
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
    /// scene과 입력이 직전 compile과 같아 직전 plan을 그대로 돌려줬으면 참.
    pub reused_plan: bool,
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
}

impl FrameWork<'_> {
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
        /// 다시 정하는 중인 구간.
        struct Pending {
            id: PieceId,
            next: usize,
            drawn: usize,
        }
        let epoch = self.epoch;
        let mut stack: Vec<Pending> = Vec::new();
        match self.pieces.get_mut(id) {
            Some(piece) if piece.epoch == epoch => {
                self.reuse.reused_draws += piece.drawn as u64;
                return piece.drawn;
            }
            Some(piece) if !env.lists_any_in(&piece.node) => {
                piece.epoch = epoch;
                piece.drawn = 0;
                return 0;
            }
            Some(_) => stack.push(Pending {
                id,
                next: 0,
                drawn: 0,
            }),
            None => return 0,
        }
        let mut refreshed = 0u64;
        let mut total = 0usize;
        while let Some(&Pending { id, next, drawn }) = stack.last() {
            let Some(piece) = self.pieces.get_mut(id) else {
                stack.pop();
                continue;
            };
            let clip_depth = piece.key.clip_depth;
            let child = match piece.items.get_mut(next) {
                None => {
                    // 구간 끝: 이 세대의 draw 수를 남기고 바깥 구간에 더합니다.
                    piece.epoch = epoch;
                    piece.drawn = drawn;
                    stack.pop();
                    match stack.last_mut() {
                        Some(parent) => parent.drawn += drawn,
                        None => total = drawn,
                    }
                    continue;
                }
                Some(Item::Slot(slot)) => {
                    refreshed += 1;
                    let shown = resolve_slot(slot, env, memo, clip_depth);
                    if let Some(top) = stack.last_mut() {
                        top.next += 1;
                        top.drawn += usize::from(shown);
                    }
                    continue;
                }
                Some(Item::Piece(child)) => *child,
                // 합성 draw는 구간에 들어가지 않습니다.
                Some(Item::Composite(_)) => {
                    if let Some(top) = stack.last_mut() {
                        top.next += 1;
                    }
                    continue;
                }
            };
            if let Some(top) = stack.last_mut() {
                top.next += 1;
            }
            match self.pieces.get_mut(child) {
                Some(inner) if inner.epoch == epoch => {
                    if let Some(top) = stack.last_mut() {
                        top.drawn += inner.drawn;
                    }
                }
                Some(inner) if !env.lists_any_in(&inner.node) => {
                    inner.epoch = epoch;
                    inner.drawn = 0;
                }
                Some(_) => stack.push(Pending {
                    id: child,
                    next: 0,
                    drawn: 0,
                }),
                None => {}
            }
        }
        self.reuse.refreshed_draws += refreshed;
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
        let piece = Piece {
            node: Arc::clone(node),
            key,
            items,
            children,
            epoch: self.epoch,
            drawn,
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
        let mut stack: Vec<(PieceId, usize)> = vec![(id, 0)];
        while let Some(&(id, next)) = stack.last() {
            let item = self
                .pieces
                .get(id)
                .filter(|piece| piece.drawn > 0)
                .and_then(|piece| piece.items.get(next));
            let Some(item) = item else {
                stack.pop();
                continue;
            };
            if let Some(top) = stack.last_mut() {
                top.1 += 1;
            }
            match item {
                Item::Slot(slot) => emit_slot(slot, out)?,
                Item::Piece(child) => stack.push((*child, 0)),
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

/// frame마다 바뀐 scene 부분만 다시 compile하는 compiler (ADR-0090, ADR-0156).
///
/// 결과는 같은 입력의 [`compile_frame`](super::compile_frame)과 항상 같습니다. 재사용은 계산을 줄일 뿐 plan을 바꾸지
/// 않습니다.
///
/// 첫 compile(또는 효과 경계 방식·clip capability가 바뀐 뒤 첫 compile)은 전체 compile이고 다음 frame용 구간을
/// 남깁니다. 그다음 frame부터 바뀌지 않은 subtree를 재사용합니다. Pan·Zoom처럼 viewport만 바뀌는 frame도
/// 재사용하고, 구간 안 draw 후보의 clip·분류만 다시 정합니다.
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
    frame: u64,
    record: bool,
    reuse: CompileReuse,
}

impl FrameCompiler {
    /// 빈 compiler. 첫 compile은 전체 compile입니다.
    pub fn new() -> FrameCompiler {
        FrameCompiler {
            record: true,
            ..FrameCompiler::default()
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
        if !self.record {
            return self.compile_owned(input).map(Arc::new);
        }
        let context = FrameContext::of(input);
        let view = ViewState::of(input);
        let context_changed = self.context != Some(context);
        let view_changed = self.view.as_ref() != Some(&view);
        if !context_changed && !view_changed {
            if let Some(last) = self.last.as_ref().filter(|last| last.same_input(input)) {
                self.reuse = CompileReuse {
                    reused_plan: true,
                    ..CompileReuse::default()
                };
                return Ok(Arc::clone(&last.plan));
            }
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
        self.frame = self.frame.wrapping_add(1);
        let mut work = FrameWork {
            pieces: &mut self.pieces,
            boundaries: &mut self.boundaries,
            epoch: self.epoch,
            frame: self.frame,
            record: true,
            stored: false,
            roots: Vec::new(),
            reuse: CompileReuse {
                context_changed,
                view_changed,
                ..CompileReuse::default()
            },
        };
        let result = compile_with(input, &mut work);
        let FrameWork {
            reuse,
            roots,
            stored,
            ..
        } = work;
        self.reuse = reuse;
        match result {
            Ok(plan) => {
                // 이번 frame 결과가 가리키는 구간만 남깁니다. 새 구간이 없고 가리키는 구간도 같으면 남은 구간도
                // 같습니다.
                if stored || roots != self.roots {
                    self.pieces.retain_reachable(&roots);
                }
                self.roots = roots;
                let frame = self.frame;
                self.boundaries.retain(|_, plan| plan.frame == frame);
                self.context = Some(context);
                self.view = Some(view);
                let plan = Arc::new(plan);
                self.last = Some(LastPlan {
                    roots: input.snapshot.roots().cloned().collect(),
                    surface_format: input.surface_format,
                    clear: input.clear,
                    plan: Arc::clone(&plan),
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

    /// 남아 있는 구간 수(시험용).
    #[cfg(test)]
    pub(crate) fn live_pieces(&self) -> usize {
        self.pieces.live()
    }

    /// 남아 있는 구간이 담은 draw 후보 수(시험용).
    #[cfg(test)]
    pub(crate) fn stored_slots(&self) -> usize {
        self.pieces.stored_slots()
    }

    /// 재사용 상태를 모두 버립니다(다음 compile은 전체 compile).
    pub fn reset(&mut self) {
        self.context = None;
        self.view = None;
        self.pieces.clear();
        self.roots.clear();
        self.boundaries.clear();
        self.last = None;
    }
}

#[cfg(test)]
mod tests;
