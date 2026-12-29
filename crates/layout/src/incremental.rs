//! 증분 레이아웃 (X.7.3, ADR-0076).
//!
//! [`IncrementalLayout`]은 레이아웃 입력과 마지막 결과를 node 단위로 보관하고, node 입력 edit([`LayoutEdit`])가
//! 오면 **바뀐 영향 범위만** 다시 배치합니다. 결과는 같은 입력의 전체 계산([`crate::engine::compute_layout_with`])과
//! bytes까지 같습니다.
//!
//! # 원리
//!
//! node 배치는 subtree 입력과 요청의 순수 함수이고(엔진 모듈 문서), 세션은 계산 간 cache([`MeasureCache`])를 subtree
//! input hash로 유지합니다. 그래서 다시 배치하는 node의 자식 중 subtree가 그대로이고 요청도 같은 자식은 이전 결과를
//! 그대로 씁니다(자손을 방문하지 않음). 다시 배치를 시작할 node(**relayout root**)는 다음 규칙으로 정합니다.
//!
//! 1. edit마다 node 입력 차이([`changed_properties`])로 dirty class를 구합니다(X.7.1 규칙과 같음). 레이아웃에 영향이
//!    없는 class(PaintOnly, 예: transform)만 바뀐 node는 다시 배치하지 않습니다. transform은 subtree hash에도 없습니다.
//! 2. dirty node `D`의 크기·부모 안 참여가 바뀔 수 있으면(SelfSize·ParentFlow) 부모부터, 아니면(자식에게 주는 제약만,
//!    DescendantConstraint) `D`부터 시작합니다. 표시되는 `D`가 부모의 이전 배치에 자리가 없으면(새로 넣었거나 다른
//!    부모에서 옮겨 옴, 숨긴 subtree를 거친 node 포함) 부모부터 시작합니다. 시작 node에 이전 배치가 없으면(한 번도
//!    배치되지 않음) 이전 배치가 있는 가장 가까운 조상부터 시작합니다.
//!    inset이 정해진 absolute node는 부모 안 자리만 다시 구합니다(부모의 이전 배치에 자리가 있을 때). 그 node가 자식
//!    변경으로 relayout root가 되어 이전 자리에 다시 배치됐으면 그 뒤 자리를 다시 구합니다.
//! 3. 시작 node에서 위로 올라가며 처음 만나는 **배치 경계**나 root를 relayout root로 씁니다. 배치 경계는 부모 배치가 그
//!    node에서 border-box 크기만 읽는 node입니다: `width`·`height`가 모두 `<length>`이고(`min-*`·`max-*`에 콘텐츠
//!    keyword 없음) `position: absolute`이거나 부모가 `display: block`입니다. 이때 크기와 min-content·max-content 기여가
//!    콘텐츠와 무관합니다. flex·grid 부모의 item은 자동 최소 크기·track 크기가 콘텐츠를 읽으므로 경계가 아닙니다.
//! 4. relayout root는 마지막 요청으로 다시 배치합니다. 첫 baseline이 바뀌면(부모 block이 읽음) 부모에서 3을 다시 합니다.
//!    root가 아니면 조상 overflow bounds만 다시 합칩니다.
//!
//! 숨긴(`display: none`, 조상 포함) node 안의 변경은 배치하지 않습니다. subtree hash가 바뀌었으므로 다시 보일 때 cache가
//! 맞지 않아 새로 계산합니다.
//!
//! # 구조 edit와 검증
//!
//! edit batch는 적용 전에 검증합니다(값 범위, 부분집합 규칙, 자식 참조·부모 하나·순환·도달성·깊이). 검증은 바뀐 node·자식
//! 관계와 옮겨진 subtree에 비례하며, 실패하면 상태를 바꾸지 않고 오류를 돌려줍니다. 계산 중 오류(수치 범위 초과 등)는
//! edit를 반영한 채 결과를 무효로 두고([`LayoutError::LayoutUnavailable`]), 다음 edit가 전체 계산으로 복구합니다.
//!
//! # 전체 레이아웃 fallback (X.7.6)
//!
//! cache 없이 root부터 전부 배치하는 경로는 정해진 이유([`FullLayoutReason`])에서만 씁니다: 세션 시작, 측정기 revision
//! 변경, 계산 실패 뒤 복구, 테스트·진단용 명시 호출. 일반 edit 처리 중 relayout root의 이전 배치가 없어 전체 레이아웃으로
//! 대신하는 것([`FullLayoutReason::UnexpectedFallback`])은 증분 불변식이 깨졌다는 뜻이라 metric을 남기고 debug build에서는
//! assertion으로 실패합니다(release는 결과 정확성을 위해 전체 레이아웃으로 계속).

use std::collections::BTreeSet;
use std::sync::Arc;

use stellar_core_types::ids::StableId;

use crate::cache::LayoutInputHash;
use crate::dirty::{changed_properties, node_dirty_classes, ALL_LAYOUT_CLASSES};
use crate::engine::{
    at, content_rect, prepare, prepare_all, size_of, with_layout_stack, Engine, LayoutStats,
    LengthP, NodeLayout, Placement, Prepared, Request, SizeP, INLINE_LAYOUT_DEPTH,
};
use crate::error::LayoutError;
use crate::fast_hash::{FastMap, FastSet};
use crate::geometry::LayoutRect;
use crate::input::{
    validate_in_parent, validate_node_values, LayoutInput, LayoutNode, TreeIndex, MAX_LAYOUT_DEPTH,
};
use crate::intrinsic::ContentMeasurer;
use crate::measure::{combine_subtree, node_hasher, subtree_hashes_from, MeasureCache};
use crate::output::{LayoutBox, LayoutResult};
use crate::position::{place_absolute, StaticAlign, StaticRect};
use crate::property::{DirtyClass, DirtyClassSet};
use crate::rounding::LayoutUnit;
use crate::style::{Display, Position};

/// node 입력 edit 하나 (X.7.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutEdit {
    /// 같은 id의 node 입력을 바꾸거나, 없으면 새 node를 추가합니다.
    Upsert(Box<LayoutNode>),
    /// node를 제거합니다. 그 node를 자식으로 가진 부모도 같은 batch에서 자식 목록을 고쳐야 합니다. 같은 id의
    /// edit가 여러 개면 마지막 edit가 이깁니다. 적용 전 입력에 없는 node를 지우면 [`LayoutError::UnknownNode`]
    /// 입니다.
    Remove(StableId),
}

impl LayoutEdit {
    /// node 입력을 바꾸거나 추가하는 edit.
    pub fn upsert(node: LayoutNode) -> LayoutEdit {
        LayoutEdit::Upsert(Box::new(node))
    }
}

/// edit 한 번의 집계 (X.7.3). 값은 포화 증가합니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UpdateStats {
    /// 레이아웃 class가 바뀐 node 수(삽입 포함).
    pub layout_dirty: u64,
    /// PaintOnly class만 바뀐 node 수(레이아웃 queue에 넣지 않음).
    pub paint_only: u64,
    /// 배치를 다시 계산한(방문한) node 수.
    pub arranged: u64,
    /// 이전 배치를 그대로 재사용한 자식 subtree 수.
    pub reused: u64,
    /// 다시 배치를 시작한 relayout root 수.
    pub relayout_roots: u64,
    /// overflow bounds만 다시 합친 조상 수.
    pub overflow_updates: u64,
    /// 다시 계산한 subtree hash 수.
    pub hashed: u64,
    /// 실제로 계산한 node 배치 수(intrinsic 측정 요청 포함, X.7.2).
    pub measured: u64,
    /// 같은 계산 안 memo hit 수.
    pub memo_hits: u64,
    /// 계산 간 cache hit 수.
    pub cache_hits: u64,
    /// 측정기 호출 수.
    pub measurer_calls: u64,
    /// 전체 레이아웃 횟수.
    pub full_layouts: u64,
    /// 전체 레이아웃을 했다면 그 이유(X.7.6).
    pub full_layout_reason: Option<FullLayoutReason>,
}

/// 전체 레이아웃(cache 없는 root부터의 배치)을 한 이유 (X.7.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FullLayoutReason {
    /// 세션 시작.
    Initial,
    /// 측정기 revision이 바뀜(폰트 로드 등, 모든 측정 무효).
    MeasurerChanged,
    /// 직전 계산 실패 뒤 복구.
    Recovery,
    /// 테스트·진단용 명시 호출.
    Diagnostic,
    /// 일반 edit 처리 중 증분 경로가 대신함. 정상 경로에서는 일어나면 안 됩니다(debug assertion).
    UnexpectedFallback,
}

/// 세션 누적 metric (X.7.6). 값은 포화 증가합니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LayoutMetrics {
    /// 적용한 edit batch 수(검증 실패 제외).
    pub updates: u64,
    /// 전체 레이아웃 총 횟수.
    pub full_layouts: u64,
    /// 세션 시작 전체 레이아웃.
    pub initial: u64,
    /// 측정기 revision 변경 전체 레이아웃.
    pub measurer_changed: u64,
    /// 실패 뒤 복구 전체 레이아웃.
    pub recovery: u64,
    /// 테스트·진단용 전체 레이아웃.
    pub diagnostic: u64,
    /// 일반 edit 중 예상치 못한 전체 레이아웃 대체(0이어야 함).
    pub unexpected_fallback: u64,
    /// 전용 깊은 stack thread에서 계산한 횟수([`crate::engine::INLINE_LAYOUT_DEPTH`]보다 깊은 재귀가 필요한 계산).
    pub deep_stack_runs: u64,
}

impl LayoutMetrics {
    fn record(&mut self, reason: FullLayoutReason) {
        self.full_layouts = self.full_layouts.saturating_add(1);
        let counter = match reason {
            FullLayoutReason::Initial => &mut self.initial,
            FullLayoutReason::MeasurerChanged => &mut self.measurer_changed,
            FullLayoutReason::Recovery => &mut self.recovery,
            FullLayoutReason::Diagnostic => &mut self.diagnostic,
            FullLayoutReason::UnexpectedFallback => &mut self.unexpected_fallback,
        };
        *counter = counter.saturating_add(1);
    }
}

impl UpdateStats {
    fn absorb(&mut self, engine: &LayoutStats) {
        self.measured = self.measured.saturating_add(engine.measured);
        self.memo_hits = self.memo_hits.saturating_add(engine.memo_hits);
        self.cache_hits = self.cache_hits.saturating_add(engine.cache_hits);
        self.measurer_calls = self.measurer_calls.saturating_add(engine.measurer_calls);
    }
}

/// node 하나의 마지막 최종 배치.
#[derive(Debug, Clone)]
struct Final {
    /// 부모 local 좌표 원점.
    x: LayoutUnit,
    y: LayoutUnit,
    /// 부모가 준 요청(root는 root 요청).
    request: Request,
    /// 배치 결과(자식 배치 포함).
    layout: Arc<NodeLayout>,
    /// 자신의 local 좌표 overflow bounds.
    overflow: LayoutRect,
    /// 이 최종 배치를 쓴 뒤 자손을 따로 다시 배치했는지(relayout root, inset이 정해진 absolute 빠른 경로). 참이면 같은
    /// 입력의 cache 배치가 이 `layout`과 같아도 자손 최종 배치가 그 배치와 맞는다고 볼 수 없어 내려가 다시 씁니다
    /// (ADR-0168 결정 1). 이 node를 다시 쓰면 거짓이 됩니다.
    rewritten_below: bool,
}

/// 검증을 통과한 edit batch.
#[derive(Debug, Default)]
struct Staged {
    hidden: Vec<usize>,
    changed: Vec<(usize, LayoutNode, Prepared)>,
    inserted: Vec<(LayoutNode, Prepared)>,
    removed: Vec<usize>,
    structural: bool,
    depths: Vec<(StableId, usize)>,
}

/// Only the last display transition is reversible. Inset absolute siblings do not
/// rearrange each other. Their subtrees and the shared path to the root contain
/// every placement, overflow bound and hash that can change.
#[derive(Debug, Clone)]
struct DisplaySwap {
    inputs: Vec<(usize, Display, LayoutInputHash)>,
    outputs: Vec<(usize, LayoutInputHash, Option<Final>)>,
}

impl DisplaySwap {
    fn capture(layout: &IncrementalLayout, staged: &mut Staged) -> Option<Self> {
        if staged.structural {
            return None;
        }
        let indices = staged.changed.iter_mut().map(|(index, node, _)| {
            let before = &layout.input.nodes[*index];
            let toggled =
                (node.style.display == Display::None) != (before.style.display == Display::None);
            (toggled && same_except_display(node, before)).then_some(*index)
        });
        Self::siblings(layout, indices)
    }

    fn siblings(
        layout: &IncrementalLayout,
        indices: impl ExactSizeIterator<Item = Option<usize>>,
    ) -> Option<Self> {
        // Bound the extra final positions and retained NodeLayout references.
        const MAX_SAVED: usize = 4096;
        if !layout.valid || indices.len() > MAX_SAVED {
            return None;
        }
        let mut inputs = Vec::with_capacity(indices.len());
        let mut parent = None;
        for index in indices {
            let index = index?;
            let host = layout.tree.parent[index]?;
            if !fixed_absolute(&layout.prepared[index])
                || parent.replace(host).is_some_and(|p| p != host)
            {
                return None;
            }
            let display = layout.input.nodes[index].style.display;
            inputs.push((index, display, layout.own_hash[index]));
        }
        let parent = parent?;
        layout.finals[parent].as_ref()?;
        if !displayed(&layout.input, &layout.tree, parent) {
            return None;
        }
        let save = |index: usize| (index, layout.subtree[index], layout.finals[index].clone());
        let mut outputs = Vec::new();
        let mut pending: Vec<_> = inputs.iter().map(|&(index, ..)| index).collect();
        while let Some(index) = pending.pop() {
            outputs.push(save(index));
            let children = &layout.tree.children[index];
            if outputs.len() + pending.len() + children.len() >= MAX_SAVED {
                return None;
            }
            pending.extend_from_slice(children);
        }
        let mut ancestor = Some(parent);
        while let Some(index) = ancestor {
            if outputs.len() >= MAX_SAVED {
                return None;
            }
            outputs.push(save(index));
            ancestor = layout.tree.parent[index];
        }
        Some(Self { inputs, outputs })
    }

    fn matches(&self, input: &LayoutInput, edits: &mut [LayoutEdit]) -> bool {
        self.inputs.len() == edits.len()
            && self
                .inputs
                .iter()
                .zip(edits)
                .all(|(&(index, display, _), edit)| {
                    let LayoutEdit::Upsert(node) = edit else {
                        return false;
                    };
                    node.style.display == display && same_except_display(node, &input.nodes[index])
                })
    }

    fn swap(&mut self, layout: &mut IncrementalLayout) -> UpdateStats {
        layout.last_arranged.clear();
        layout.last_overflow.clear();
        for (index, display, hash) in &mut self.inputs {
            layout.prepared[*index].display = *display;
            std::mem::swap(&mut layout.input.nodes[*index].style.display, display);
            std::mem::swap(&mut layout.own_hash[*index], hash);
        }
        for (index, hash, output) in &mut self.outputs {
            let before = &mut layout.finals[*index];
            if let (Some(a), Some(b)) = (before.as_ref(), output.as_ref()) {
                if a.overflow != b.overflow {
                    layout.last_overflow.push(layout.input.nodes[*index].id);
                }
            }
            std::mem::swap(&mut layout.subtree[*index], hash);
            std::mem::swap(before, output);
        }
        UpdateStats {
            layout_dirty: self.inputs.len() as u64,
            reused: self.inputs.len() as u64,
            ..UpdateStats::default()
        }
    }
}

fn same_except_display(node: &mut LayoutNode, before: &LayoutNode) -> bool {
    let display = std::mem::replace(&mut node.style.display, before.style.display);
    let same = node == before;
    node.style.display = display;
    same
}

/// node별 root로부터의 깊이와 깊이별 node 수.
#[derive(Debug, Clone)]
struct DepthIndex {
    of: Vec<Option<usize>>,
    count: Vec<usize>,
}

impl DepthIndex {
    fn new(tree: &TreeIndex) -> DepthIndex {
        let mut depths = DepthIndex {
            of: vec![None; tree.parent.len()],
            count: vec![0; MAX_LAYOUT_DEPTH + 1],
        };
        let mut stack = vec![(tree.root, 0usize)];
        while let Some((index, depth)) = stack.pop() {
            depths.set(index, depth);
            stack.extend(tree.children[index].iter().map(|&child| (child, depth + 1)));
        }
        depths
    }

    fn set(&mut self, index: usize, depth: usize) {
        self.forget(index);
        self.of[index] = Some(depth);
        self.count[depth] += 1;
    }

    fn forget(&mut self, index: usize) {
        if let Some(old) = self.of[index].take() {
            self.count[old] -= 1;
        }
    }

    fn max(&self) -> usize {
        self.count.iter().rposition(|&n| n > 0).unwrap_or(0)
    }
}

mod transition;
use transition::Transition;

/// 증분 레이아웃 상태 (X.7.3).
#[derive(Debug, Clone)]
pub struct IncrementalLayout {
    input: LayoutInput,
    tree: TreeIndex,
    depths: DepthIndex,
    prepared: Vec<Prepared>,
    own_hash: Vec<LayoutInputHash>,
    subtree: Vec<LayoutInputHash>,
    cache: MeasureCache,
    measurer_revision: u64,
    valid: bool,
    finals: Vec<Option<Final>>,
    last_arranged: Vec<StableId>,
    /// 마지막 edit에서 다시 배치하지 않고 overflow bounds만 다시 합쳐 값이 바뀐 node(조상 방향 순서).
    last_overflow: Vec<StableId>,
    metrics: LayoutMetrics,
    /// 이번 edit 앞뒤 모두 inset이 정해진 absolute node(표시 상태 유지). 부모를 다시 배치하지 않는 대상입니다.
    stable_absolute: FastSet<StableId>,
    /// 이번 edit 앞뒤 모두 inset이 정해진 absolute node 가운데 `display: none`을 켜거나 끈 node(부모는 그대로).
    /// 부모 배치에서 그 자리만 넣거나 뺍니다(ADR-0168 결정 2).
    toggled_absolute: FastSet<StableId>,
    // Only a hint. A different parent or child order must revalidate the id.
    placement_hint: usize,
    transition: Option<Transition>,
    display_swap: Option<DisplaySwap>,
}

impl IncrementalLayout {
    /// 입력을 검증하고 전체 레이아웃으로 시작합니다.
    pub fn new(
        input: LayoutInput,
        measurer: &dyn ContentMeasurer,
    ) -> Result<(IncrementalLayout, UpdateStats), LayoutError> {
        let tree = input.tree()?;
        let depths = DepthIndex::new(&tree);
        let prepared = prepare_all(&input)?;
        let own_hash: Vec<LayoutInputHash> = input.nodes.iter().map(node_hasher()).collect();
        let subtree = subtree_hashes_from(&own_hash, &tree);
        let count = input.nodes.len();
        let mut session = IncrementalLayout {
            input,
            tree,
            depths,
            prepared,
            own_hash,
            subtree,
            cache: MeasureCache::new(),
            measurer_revision: measurer.revision(),
            valid: false,
            finals: vec![None; count],
            last_arranged: Vec::new(),
            last_overflow: Vec::new(),
            metrics: LayoutMetrics::default(),
            stable_absolute: FastSet::default(),
            toggled_absolute: FastSet::default(),
            placement_hint: 0,
            transition: None,
            display_swap: None,
        };
        let stats =
            session.relayout_all(measurer, UpdateStats::default(), FullLayoutReason::Initial)?;
        Ok((session, stats))
    }

    /// 세션 누적 metric(X.7.6).
    pub const fn metrics(&self) -> LayoutMetrics {
        self.metrics
    }

    /// 테스트·진단용 전체 레이아웃(cache 없이 root부터 다시 배치, X.7.6).
    pub fn full_layout_for_diagnostics(
        &mut self,
        measurer: &dyn ContentMeasurer,
    ) -> Result<UpdateStats, LayoutError> {
        self.relayout_all(
            measurer,
            UpdateStats::default(),
            FullLayoutReason::Diagnostic,
        )
    }

    /// id의 현재 node 입력.
    pub fn node(&self, id: StableId) -> Option<&LayoutNode> {
        self.tree
            .index
            .get(&id)
            .map(|&index| &self.input.nodes[index])
    }

    /// 현재 레이아웃 입력(node 순서는 edit에 따라 바뀔 수 있음).
    pub fn input(&self) -> &LayoutInput {
        &self.input
    }

    /// 마지막 edit에서 배치를 다시 계산한 node(배치 순서).
    pub fn last_arranged(&self) -> &[StableId] {
        &self.last_arranged
    }

    /// 마지막 edit에서 다시 배치하지 않았지만 overflow bounds가 바뀐 node(ADR-0168 결정 1). 자손이 다시 배치되어 넘친
    /// 범위가 달라진 조상입니다. 상자를 따로 보관하는 호출자는 [`Self::last_arranged`]와 그 자식, 그리고 이 node의
    /// 상자를 다시 읽으면 전체 계산과 같아집니다.
    pub fn last_overflow_changed(&self) -> &[StableId] {
        &self.last_overflow
    }

    /// 현재 결과를 만듭니다(node 수에 선형). 직전 계산이 실패했으면 [`LayoutError::LayoutUnavailable`].
    pub fn result(&self) -> Result<LayoutResult, LayoutError> {
        if !self.valid {
            return Err(LayoutError::LayoutUnavailable);
        }
        let mut boxes = Vec::with_capacity(self.input.nodes.len());
        let mut diagnostics = Vec::new();
        let mut stack = vec![self.tree.root];
        while let Some(index) = stack.pop() {
            let layout_box = self.box_of(index)?;
            boxes.push(layout_box);
            let fin = self.finals[index]
                .as_ref()
                .ok_or(LayoutError::LayoutUnavailable)?;
            diagnostics.extend(fin.layout.diagnostics.iter().copied());
            for placement in fin.layout.placements.iter().rev() {
                let child = *self
                    .tree
                    .index
                    .get(&placement.child)
                    .ok_or(LayoutError::LayoutUnavailable)?;
                stack.push(child);
            }
        }
        LayoutResult::with_diagnostics(boxes, diagnostics)
    }

    fn box_of(&self, index: usize) -> Result<LayoutBox, LayoutError> {
        let fin = self.finals[index]
            .as_ref()
            .ok_or(LayoutError::LayoutUnavailable)?;
        let id = self.input.nodes[index].id;
        let size = size_of(id, fin.layout.size)?;
        let rect = LayoutRect::from_origin_size(fin.x, fin.y, size);
        let content = content_rect(id, &self.prepared[index].padding, size)?;
        LayoutBox::new(id, rect, content, fin.layout.baseline, fin.overflow)
    }

    /// 표시되는 node의 현재 box. 숨겨졌거나 없는 node는 `None`입니다.
    pub fn layout_box(&self, id: StableId) -> Option<LayoutBox> {
        if !self.valid {
            return None;
        }
        let index = *self.tree.index.get(&id)?;
        if !displayed(&self.input, &self.tree, index) {
            return None;
        }
        self.box_of(index).ok()
    }

    /// Reverse the last display-only edit on absolute siblings, if available.
    /// The owner must establish that the previous inputs are wanted again.
    pub fn reverse_display(&mut self, measurer: &dyn ContentMeasurer) -> Option<UpdateStats> {
        if !self.valid || measurer.revision() != self.measurer_revision {
            return None;
        }
        let mut swap = self.display_swap.take()?;
        let stats = swap.swap(self);
        self.display_swap = Some(swap);
        self.metrics.updates = self.metrics.updates.saturating_add(1);
        Some(stats)
    }

    /// Hide existing boxes without duplicating their child lists. For
    /// inset absolute siblings only the display field can change. None is
    /// valid on any non-root node and adds no parent or child constraints.
    /// Other batches follow the regular edit path.
    pub fn hide(
        &mut self,
        ids: &BTreeSet<StableId>,
        measurer: &dyn ContentMeasurer,
    ) -> Result<UpdateStats, LayoutError> {
        let indices = ids.iter().map(|id| {
            let &index = self.tree.index.get(id)?;
            (self.prepared[index].display != Display::None).then_some(index)
        });
        let Some(swap) = DisplaySwap::siblings(self, indices)
            .filter(|_| measurer.revision() == self.measurer_revision)
        else {
            let edits = ids
                .iter()
                .map(|&id| {
                    let mut node = self
                        .node(id)
                        .ok_or(LayoutError::UnknownNode { node: id })?
                        .clone();
                    node.style.display = Display::None;
                    Ok(LayoutEdit::upsert(node))
                })
                .collect::<Result<_, LayoutError>>()?;
            return self.apply(edits, measurer);
        };

        self.stable_absolute.clear();
        self.toggled_absolute.clear();
        let mut stats = UpdateStats::default();
        let mut dirty = Vec::with_capacity(ids.len());
        let mut parent = self.tree.parent[swap.inputs[0].0];
        let mut node_hash = node_hasher();
        for &(index, ..) in &swap.inputs {
            let node = &mut self.input.nodes[index];
            node.style.display = Display::None;
            self.prepared[index].display = Display::None;
            dirty.push((node.id, ALL_LAYOUT_CLASSES));
            self.toggled_absolute.insert(node.id);
            self.own_hash[index] = node_hash(node);
            self.rehash(index, &mut stats);
        }
        while let Some(index) = parent {
            self.rehash(index, &mut stats);
            parent = self.tree.parent[index];
        }
        self.transition = None;
        self.display_swap = Some(swap);
        self.metrics.updates = self.metrics.updates.saturating_add(1);
        self.relayout_dirty(&dirty, measurer, stats)
    }

    /// edit batch를 적용하고 영향 범위만 다시 배치합니다.
    pub fn apply(
        &mut self,
        edits: Vec<LayoutEdit>,
        measurer: &dyn ContentMeasurer,
    ) -> Result<UpdateStats, LayoutError> {
        self.apply_resolved(edits, measurer, &[], &[])
    }

    /// Apply a batch while invalidating measurements read outside the layout
    /// input (for example a new string with identical style and constraints).
    /// Hide the listed boxes after the edits. A removed node stays absent.
    /// A changed global revision still invalidates the whole layout.
    pub fn apply_resolved(
        &mut self,
        mut edits: Vec<LayoutEdit>,
        measurer: &dyn ContentMeasurer,
        remeasure: &[StableId],
        hidden: &[StableId],
    ) -> Result<UpdateStats, LayoutError> {
        if hidden.is_empty()
            && remeasure.is_empty()
            && self
                .transition
                .as_ref()
                .is_some_and(|swap| swap.matches(&edits))
        {
            if let Some(stats) = self.reverse_values(measurer) {
                return Ok(stats);
            }
        }
        if hidden.is_empty() && remeasure.is_empty() {
            if let Some(swap) = &self.display_swap {
                if swap.matches(&self.input, &mut edits) {
                    if let Some(stats) = self.reverse_display(measurer) {
                        return Ok(stats);
                    }
                }
            }
        }
        let mut staged = self.stage(edits, hidden)?;
        self.display_swap = if hidden.is_empty() && remeasure.is_empty() {
            DisplaySwap::capture(self, &mut staged)
        } else {
            None
        };
        self.transition = if self.display_swap.is_none() {
            Transition::capture(self, &staged, remeasure)
        } else {
            None
        };
        let mut stats = UpdateStats::default();
        // A move can leave a cached measurement under the old parent too.
        if staged.structural && !remeasure.is_empty() {
            self.evict_measurements(remeasure);
        }
        let mut dirty = self.commit(staged, &mut stats);
        if !remeasure.is_empty() {
            self.evict_measurements(remeasure);
            let mut pending: FastSet<_> = remeasure.iter().copied().collect();
            for (id, classes) in &mut dirty {
                if pending.remove(id) {
                    *classes = ALL_LAYOUT_CLASSES;
                }
            }
            for &id in remeasure {
                if pending.remove(&id) && self.tree.index.contains_key(&id) {
                    dirty.push((id, ALL_LAYOUT_CLASSES));
                }
            }
        }
        self.metrics.updates = self.metrics.updates.saturating_add(1);
        if !self.valid {
            return self.relayout_all(measurer, stats, FullLayoutReason::Recovery);
        }
        if measurer.revision() != self.measurer_revision {
            return self.relayout_all(measurer, stats, FullLayoutReason::MeasurerChanged);
        }
        let result = self.relayout_dirty(&dirty, measurer, stats);
        // A baseline or size change may have propagated above the isolated
        // branches. Discard the snapshot if the root had to be placed again.
        if self.transition.is_some()
            && (result.is_err()
                || self
                    .last_arranged
                    .contains(&self.input.nodes[self.tree.root].id))
        {
            self.transition = None;
        }
        result
    }

    // --- 검증 ---

    fn stage(&self, edits: Vec<LayoutEdit>, hidden: &[StableId]) -> Result<Staged, LayoutError> {
        let mut order: Vec<StableId> = Vec::new();
        let mut last: FastMap<StableId, Option<LayoutNode>> = FastMap::default();
        for edit in edits {
            let (id, value) = match edit {
                LayoutEdit::Upsert(node) => (node.id, Some(*node)),
                LayoutEdit::Remove(id) => (id, None),
            };
            if last.insert(id, value).is_none() {
                order.push(id);
            }
        }
        let root = self.tree.root;
        let root_id = self.input.nodes[root].id;
        let mut staged = Staged::default();
        // Independently placed siblings can change display without changing
        // their parent's inputs or cloning every child's order key.
        let simple = !hidden.is_empty()
            && hidden.windows(2).all(|pair| pair[0] < pair[1])
            && !last.contains_key(&root_id)
            && last.iter().all(|(id, node)| {
                node.as_ref().is_some_and(|next| {
                    self.node(*id)
                        .is_some_and(|old| old.children == next.children)
                })
            });
        for &id in hidden {
            if let Some(value) = last.get_mut(&id) {
                if let Some(node) = value {
                    node.style.display = Display::None;
                }
                continue;
            }
            let &index = self
                .tree
                .index
                .get(&id)
                .ok_or(LayoutError::UnknownNode { node: id })?;
            let before = &self.input.nodes[index];
            if before.style.display == Display::None {
                continue;
            }
            if simple
                && self.tree.parent[index] == Some(root)
                && fixed_absolute(&self.prepared[index])
                && before
                    .children
                    .iter()
                    .all(|child| !last.contains_key(&child.id))
            {
                staged.hidden.push(index);
            } else {
                let mut node = before.clone();
                node.style.display = Display::None;
                last.insert(id, Some(node));
                order.push(id);
            }
        }
        let mut overrides: FastMap<StableId, Option<&LayoutNode>> = FastMap::default();
        for id in &order {
            let value = &last[id];
            match (self.tree.index.get(id), value) {
                (Some(&index), Some(node)) => {
                    if node.children != self.input.nodes[index].children {
                        staged.structural = true;
                    }
                    overrides.insert(*id, Some(node));
                }
                (None, Some(node)) => {
                    staged.structural = true;
                    overrides.insert(*id, Some(node));
                }
                (Some(&index), None) => {
                    if index == root {
                        return Err(LayoutError::MissingRoot { root: root_id });
                    }
                    staged.structural = true;
                    overrides.insert(*id, None);
                }
                (None, None) => return Err(LayoutError::UnknownNode { node: *id }),
            }
        }
        let mut child_of: FastMap<StableId, StableId> = FastMap::default();
        for (id, value) in &overrides {
            if let Some(node) = value {
                for child in &node.children {
                    child_of.insert(child.id, *id);
                }
            }
        }
        let view = FinalView {
            session: self,
            overrides: &overrides,
            child_of: &child_of,
        };
        if staged.structural {
            staged.depths = self.validate_structure(&view, &order)?;
        }
        for id in &order {
            let Some(Some(node)) = overrides.get(id) else {
                continue;
            };
            if !node.children.is_empty() && node.content.is_leaf() {
                return Err(LayoutError::ChildrenOnContentLeaf { node: node.id });
            }
            validate_node_values(node, *id == root_id)?;
            if let Some(parent) = view.parent(*id) {
                if let Some(parent_node) = view.node(parent) {
                    validate_in_parent(node, parent_node)?;
                }
            }
            for child in &node.children {
                if let Some(child_node) = view.node(child.id) {
                    validate_in_parent(child_node, node)?;
                }
            }
        }
        for id in order {
            match last.remove(&id) {
                Some(Some(node)) => {
                    let prepared = prepare(&node)?;
                    match self.tree.index.get(&id) {
                        Some(&index) => staged.changed.push((index, node, prepared)),
                        None => staged.inserted.push((node, prepared)),
                    }
                }
                Some(None) => {
                    if let Some(&index) = self.tree.index.get(&id) {
                        staged.removed.push(index);
                    }
                }
                None => {}
            }
        }
        Ok(staged)
    }

    fn validate_structure(
        &self,
        view: &FinalView<'_>,
        order: &[StableId],
    ) -> Result<Vec<(StableId, usize)>, LayoutError> {
        let root_id = self.input.nodes[self.tree.root].id;
        let mut detached: FastSet<StableId> = FastSet::default();
        let mut attached: FastMap<StableId, StableId> = FastMap::default();
        let mut attach_order: Vec<(StableId, StableId)> = Vec::new();
        let mut inserted: Vec<StableId> = Vec::new();
        for id in order {
            let old: Option<&LayoutNode> = self
                .tree
                .index
                .get(id)
                .map(|&index| &self.input.nodes[index]);
            let new = view.node(*id);
            let old_children: FastSet<StableId> = old
                .map(|node| node.children.iter().map(|c| c.id).collect())
                .unwrap_or_default();
            let mut new_children: FastSet<StableId> = FastSet::default();
            if let Some(node) = new {
                if old.is_none() {
                    inserted.push(*id);
                }
                for child in &node.children {
                    if !new_children.insert(child.id) {
                        return Err(LayoutError::MultipleParents { node: child.id });
                    }
                }
            }
            for child in &old_children {
                if !new_children.contains(child) {
                    detached.insert(*child);
                }
            }
            if let Some(node) = new {
                for child in &node.children {
                    if !old_children.contains(&child.id) {
                        attach_order.push((child.id, *id));
                    }
                }
            }
        }
        for &(child, parent) in &attach_order {
            if child == root_id {
                return Err(LayoutError::Cycle { node: child });
            }
            if view.node(child).is_none() {
                return Err(LayoutError::MissingChild { parent, child });
            }
            if attached.insert(child, parent).is_some() {
                return Err(LayoutError::MultipleParents { node: child });
            }
            if let Some(&index) = self.tree.index.get(&child) {
                if let Some(old_parent) = self.tree.parent[index] {
                    let old_parent_id = self.input.nodes[old_parent].id;
                    if old_parent_id != parent && !detached.contains(&child) {
                        return Err(LayoutError::MultipleParents { node: child });
                    }
                }
            }
        }
        for id in order {
            if view.node(*id).is_some() {
                continue;
            }
            let Some(&index) = self.tree.index.get(id) else {
                continue;
            };
            if let Some(parent) = self.tree.parent[index] {
                let parent_id = self.input.nodes[parent].id;
                if let Some(parent_node) = view.node(parent_id) {
                    if parent_node.children.iter().any(|c| c.id == *id) {
                        return Err(LayoutError::MissingChild {
                            parent: parent_id,
                            child: *id,
                        });
                    }
                }
            }
        }
        let final_parent = |node: StableId| -> Option<StableId> {
            if let Some(parent) = attached.get(&node) {
                return Some(*parent);
            }
            if detached.contains(&node) {
                return None;
            }
            let index = *self.tree.index.get(&node)?;
            self.tree.parent[index].map(|parent| self.input.nodes[parent].id)
        };
        let mut orphans: Vec<StableId> = detached
            .iter()
            .chain(inserted.iter())
            .copied()
            .filter(|node| *node != root_id && view.node(*node).is_some())
            .filter(|node| final_parent(*node).is_none())
            .collect();
        orphans.sort();
        if let Some(node) = orphans.first() {
            return Err(LayoutError::Unreachable { node: *node });
        }
        let limit = view.len().saturating_add(1);
        let mut outermost: Vec<(StableId, usize)> = Vec::new();
        for &(child, parent) in &attach_order {
            let mut current = parent;
            let mut steps = 0usize;
            let mut nested = false;
            loop {
                if current == child {
                    return Err(LayoutError::Cycle { node: child });
                }
                if attached.contains_key(&current) {
                    nested = true;
                }
                if current == root_id {
                    break;
                }
                match final_parent(current) {
                    Some(next) => current = next,
                    None => return Err(LayoutError::Unreachable { node: child }),
                }
                steps += 1;
                if steps > limit {
                    return Err(LayoutError::Cycle { node: child });
                }
            }
            if !nested {
                outermost.push((child, steps + 1));
            }
        }
        let mut depths: Vec<(StableId, usize)> = Vec::new();
        for (child, depth) in outermost {
            let mut stack = vec![(child, depth)];
            while let Some((node, depth)) = stack.pop() {
                if depth > MAX_LAYOUT_DEPTH {
                    return Err(LayoutError::DepthLimitExceeded {
                        node,
                        limit: MAX_LAYOUT_DEPTH,
                    });
                }
                depths.push((node, depth));
                if let Some(node) = view.node(node) {
                    stack.extend(node.children.iter().map(|c| (c.id, depth + 1)));
                }
            }
        }
        Ok(depths)
    }

    // --- 반영 ---

    fn commit(
        &mut self,
        staged: Staged,
        stats: &mut UpdateStats,
    ) -> Vec<(StableId, DirtyClassSet)> {
        let mut dirty: Vec<(StableId, DirtyClassSet)> = Vec::new();
        let mut rehash: Vec<StableId> = Vec::new();
        let mut relinked: Vec<usize> = Vec::new();
        let mut released: Vec<usize> = Vec::new();
        self.stable_absolute.clear();
        self.toggled_absolute.clear();
        let mut node_hash = node_hasher();
        for index in staged.hidden {
            let node = &mut self.input.nodes[index];
            node.style.display = Display::None;
            self.prepared[index].display = Display::None;
            self.toggled_absolute.insert(node.id);
            self.own_hash[index] = node_hash(node);
            dirty.push((node.id, ALL_LAYOUT_CLASSES));
            // The fast path only admits children of the document root.
            self.rehash(index, stats);
        }
        for (index, node, prepared) in staged.changed {
            let old = &self.input.nodes[index];
            if fixed_absolute(&self.prepared[index]) && fixed_absolute(&prepared) {
                let (before, after) = (self.prepared[index].display, prepared.display);
                if before == after {
                    self.stable_absolute.insert(node.id);
                } else if (before == Display::None) != (after == Display::None) {
                    self.toggled_absolute.insert(node.id);
                }
            }
            let properties = changed_properties(old, &node);
            if old.children != node.children {
                released.extend(
                    old.children
                        .iter()
                        .filter_map(|c| self.tree.index.get(&c.id)),
                );
                relinked.push(index);
            }
            let classes = node_dirty_classes(properties, Some(old), Some(&node));
            if !properties.is_empty() || old.children != node.children {
                dirty.push((node.id, classes));
            }
            rehash.push(node.id);
            let hash = std::mem::replace(&mut self.own_hash[index], node_hash(&node));
            let before = std::mem::replace(&mut self.prepared[index], prepared);
            let old = std::mem::replace(&mut self.input.nodes[index], node);
            if let Some(batch) = &mut self.transition {
                batch.save_input(index, old, before, hash);
            }
        }
        for (node, prepared) in staged.inserted {
            let index = self.input.nodes.len();
            self.tree.index.insert(node.id, index);
            self.tree.parent.push(None);
            self.tree.children.push(Vec::new());
            self.own_hash.push(node_hash(&node));
            self.subtree.push(LayoutInputHash::from_parts(0, 0));
            self.prepared.push(prepared);
            self.depths.of.push(None);
            self.finals.push(None);
            dirty.push((node.id, ALL_LAYOUT_CLASSES));
            rehash.push(node.id);
            relinked.push(index);
            self.input.nodes.push(node);
        }
        for &index in &staged.removed {
            released.extend(
                self.input.nodes[index]
                    .children
                    .iter()
                    .filter_map(|c| self.tree.index.get(&c.id)),
            );
        }
        // 떼어 낸 자식의 이전 부모. 다른 부모로 옮겨진 node는 아래에서 최종 배치를 지웁니다.
        let mut detached: Vec<(usize, usize)> = Vec::with_capacity(released.len());
        for index in released {
            if let Some(parent) = self.tree.parent[index].take() {
                detached.push((index, parent));
            }
        }
        for &index in &relinked {
            let mut ordered: Vec<_> = self.input.nodes[index]
                .children
                .iter()
                .filter_map(|c| {
                    self.tree
                        .index
                        .get(&c.id)
                        .map(|&child| (c.order_key.clone(), c.id, child))
                })
                .collect();
            ordered.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            for &(_, _, child) in &ordered {
                self.tree.parent[child] = Some(index);
            }
            self.tree.children[index] = ordered.into_iter().map(|(_, _, child)| child).collect();
        }
        // 다른 부모로 옮겨진 node의 subtree 최종 배치를 지웁니다(ADR-0168 결정 1). 옛 부모는 이 node를 새 부모가 쓴다고 보고
        // 지우지 않는데, 새 부모가 숨겨졌으면 배치하지 않아 옛 최종 배치가 남습니다. 그 뒤 subtree 입력이 그 배치 때와
        // 같아지면(되돌리기) cache가 같은 배치를 돌려주고, `write_subtree`는 이전 최종 배치와 같다고 보고 내려가지 않아
        // 그 사이 지웠다 다시 넣은 자손의 최종 배치가 빠졌습니다. 지우면 새 부모(또는 이전 배치가 있는 가장 가까운
        // 조상)가 처음 배치하듯 씁니다. 비용은 옮긴 subtree 크기에 비례합니다.
        for (index, parent) in detached {
            if self.tree.parent[index] != Some(parent) {
                clear_subtree(&self.tree, &mut self.finals, index);
                // 옮긴 node는 새 부모가 처음 배치합니다(표시 전환 빠른 경로 밖).
                self.toggled_absolute.remove(&self.input.nodes[index].id);
            }
        }
        if staged.structural {
            for &index in &staged.removed {
                self.depths.forget(index);
            }
            for (id, depth) in staged.depths {
                if let Some(&index) = self.tree.index.get(&id) {
                    self.depths.set(index, depth);
                }
            }
            self.tree.depth = self.depths.max();
        }
        let mut removed = staged.removed;
        removed.sort_unstable_by(|a, b| b.cmp(a));
        for index in removed {
            self.remove_index(index);
        }
        // DepthIndex already reflects the new tree. Stop at a shared
        // ancestor instead of constructing a separate path per edit.
        let mut pending = FastSet::default();
        let mut order = Vec::with_capacity(rehash.len());
        for id in rehash {
            let mut current = self.tree.index.get(&id).copied();
            while let Some(index) = current {
                if index == self.tree.root || !pending.insert(index) {
                    break;
                }
                let depth = self.depths.of[index].unwrap_or_else(|| depth_of(&self.tree, index));
                order.push((depth, index));
                current = self.tree.parent[index];
            }
        }
        order.sort_unstable_by(|a, b| b.cmp(a));
        for (_, index) in order {
            self.rehash(index, stats);
        }
        dirty
    }

    fn rehash(&mut self, index: usize, stats: &mut UpdateStats) {
        // A document root has no parent that needs its cache key. Defer
        // folding all siblings until a request actually reaches the root.
        if index != self.tree.root {
            update_hash(
                &self.tree,
                &mut self.subtree,
                index,
                self.own_hash[index],
                stats,
            );
        }
    }

    fn evict_measurements(&mut self, nodes: &[StableId]) {
        let mut visited = FastSet::default();
        for id in nodes {
            let mut current = self.tree.index.get(id).copied();
            while let Some(index) = current {
                if !visited.insert(index) {
                    break;
                }
                self.cache.remove_node(self.input.nodes[index].id);
                current = self.tree.parent[index];
            }
        }
    }

    fn remove_index(&mut self, index: usize) {
        let id = self.input.nodes[index].id;
        self.cache.remove_node(id);
        self.tree.index.remove(&id);
        let last = self.input.nodes.len() - 1;
        self.input.nodes.swap_remove(index);
        self.prepared.swap_remove(index);
        self.own_hash.swap_remove(index);
        self.subtree.swap_remove(index);
        self.tree.parent.swap_remove(index);
        self.tree.children.swap_remove(index);
        self.depths.of.swap_remove(index);
        self.finals.swap_remove(index);
        if index == last {
            return;
        }
        let moved = self.input.nodes[index].id;
        self.tree.index.insert(moved, index);
        for &child in &self.tree.children[index] {
            self.tree.parent[child] = Some(index);
        }
        if let Some(parent) = self.tree.parent[index] {
            for child in &mut self.tree.children[parent] {
                if *child == last {
                    *child = index;
                }
            }
        }
        if self.tree.root == last {
            self.tree.root = index;
        }
    }

    // --- 배치 ---

    /// cache 없이 root부터 전부 다시 배치합니다.
    fn relayout_all(
        &mut self,
        measurer: &dyn ContentMeasurer,
        mut stats: UpdateStats,
        reason: FullLayoutReason,
    ) -> Result<UpdateStats, LayoutError> {
        self.display_swap = None;
        self.transition = None;
        if reason != FullLayoutReason::Initial {
            let root = self.tree.root;
            update_hash(
                &self.tree,
                &mut self.subtree,
                root,
                self.own_hash[root],
                &mut stats,
            );
        }
        self.metrics.record(reason);
        stats.full_layout_reason = Some(reason);
        stats.full_layouts = stats.full_layouts.saturating_add(1);
        self.measurer_revision = measurer.revision();
        self.cache.clear();
        self.valid = false;
        self.last_arranged.clear();
        self.last_overflow.clear();
        for fin in &mut self.finals {
            *fin = None;
        }
        let IncrementalLayout {
            input,
            tree,
            prepared,
            subtree,
            cache,
            finals,
            last_arranged,
            ..
        } = self;
        let depth = tree.depth;
        if depth > INLINE_LAYOUT_DEPTH {
            self.metrics.deep_stack_runs = self.metrics.deep_stack_runs.saturating_add(1);
        }
        let stats = with_layout_stack(depth, move || {
            let mut engine = Engine::new(input, tree, prepared, subtree, measurer, Some(cache));
            let root = tree.root;
            let request = Request::root();
            let layout = engine.layout(root, request)?;
            write_subtree(
                &mut engine,
                finals,
                last_arranged,
                &mut stats,
                root,
                (LayoutUnit::ZERO, LayoutUnit::ZERO),
                request,
                layout,
            )?;
            stats.absorb(&engine.stats);
            Ok(stats)
        })?;
        self.valid = true;
        Ok(stats)
    }

    /// dirty node에서 relayout root를 정해 그 범위만 다시 배치합니다.
    fn relayout_dirty(
        &mut self,
        dirty: &[(StableId, DirtyClassSet)],
        measurer: &dyn ContentMeasurer,
        mut stats: UpdateStats,
    ) -> Result<UpdateStats, LayoutError> {
        self.last_arranged.clear();
        self.last_overflow.clear();
        let mut starts: BTreeSet<(usize, usize)> = BTreeSet::new();
        // inset이 정해진 absolute node: 부모 배치는 그 node의 위치만 읽으므로 부모를 다시 배치하지 않습니다.
        let mut absolutes: Vec<(usize, bool)> = Vec::new();
        let mut single_slot = None;
        // 부모 index → 이전 배치에 자리가 있는 자식(이전 배치가 없으면 `None`).
        let mut placed_in: FastMap<usize, Option<FastSet<StableId>>> = FastMap::default();
        for &(id, classes) in dirty {
            if !classes.affects_layout() {
                if classes.contains(DirtyClass::PaintOnly) {
                    stats.paint_only = stats.paint_only.saturating_add(1);
                }
                continue;
            }
            stats.layout_dirty = stats.layout_dirty.saturating_add(1);
            let Some(&index) = self.tree.index.get(&id) else {
                continue;
            };
            // display만 켜고 끈 inset absolute node: 부모 배치에서 그 자리만 넣거나 뺍니다(ADR-0168 결정 2). 부모가
            // 표시되고 이전 배치가 있어야 합니다.
            if let Some(parent) = self.tree.parent[index] {
                if self.toggled_absolute.contains(&id)
                    && self.finals[parent].is_some()
                    && displayed(&self.input, &self.tree, parent)
                {
                    absolutes.push((index, true));
                    continue;
                }
            }
            // 부모의 이전 배치에 이 node 자리가 있는지. 표시되는 node인데 자리가 없으면 새로 넣었거나 다른 부모에서
            // 옮겨 온 node입니다(숨긴 subtree를 거쳐 옛 배치가 남은 node 포함). 그 node는 부모가 처음 배치해야 하므로
            // 부모부터 다시 배치하고, inset이 정해진 absolute라도 부모 안 자리만 고치는 빠른 경로를 쓰지 않습니다.
            // 부모마다 자리 집합을 한 번만 만듭니다(같은 부모의 자식 여럿이 바뀌어도 형제 수 × 바뀐 수가 되지 않음).
            let placed = match self.tree.parent[index] {
                None => true,
                Some(parent) if dirty.len() == 1 => {
                    single_slot = self.finals[parent].as_ref().and_then(|fin| {
                        let slots = &fin.layout.placements;
                        if slots
                            .get(self.placement_hint)
                            .is_some_and(|p| p.child == id)
                        {
                            Some(self.placement_hint)
                        } else {
                            slots.iter().position(|p| p.child == id)
                        }
                    });
                    if let Some(slot) = single_slot {
                        self.placement_hint = slot;
                    }
                    single_slot.is_some()
                }
                Some(parent) => placed_in
                    .entry(parent)
                    .or_insert_with(|| {
                        self.finals[parent]
                            .as_ref()
                            .map(|fin| fin.layout.placements.iter().map(|p| p.child).collect())
                    })
                    .as_ref()
                    .is_some_and(|set| set.contains(&id)),
            };
            let arrived = !placed && displayed(&self.input, &self.tree, index);
            if let Some(parent) = self.tree.parent[index] {
                if self.stable_absolute.contains(&id)
                    && self.finals[index].is_some()
                    && self.finals[parent].is_some()
                    && !arrived
                {
                    absolutes.push((index, false));
                    continue;
                }
            }
            let outer = classes.contains(DirtyClass::SelfSize)
                || classes.contains(DirtyClass::ParentFlow)
                || arrived;
            let mut start = match (outer, self.tree.parent[index]) {
                (true, Some(parent)) => parent,
                _ => index,
            };
            // 표시되는데 이전 배치가 없는 node(숨긴 subtree에서 옮겨 와 처음 보이는 node 등)에서는 relayout root를 찾을
            // 수 없습니다. 이전 배치가 있는 가장 가까운 조상부터 다시 배치하면 그 배치가 이 node subtree를 처음 씁니다.
            // 부모가 inset이 정해진 absolute node면 그 부모는 아래 `absolutes`로 가므로 다른 start가 먼저 처리되면서
            // 이 node를 만나 전체 레이아웃으로 대신하던 경우입니다(X.7.6).
            if displayed(&self.input, &self.tree, start) {
                while self.finals[start].is_none() {
                    match self.tree.parent[start] {
                        Some(parent) => start = parent,
                        None => break,
                    }
                }
            }
            starts.insert((depth_of(&self.tree, start), start));
        }
        if starts.is_empty() && absolutes.is_empty() {
            return Ok(stats);
        }
        self.valid = false;
        let IncrementalLayout {
            input,
            tree,
            prepared,
            subtree,
            cache,
            finals,
            last_arranged,
            metrics,
            ..
        } = self;
        let depth = tree.depth;
        let mut engine = Engine::new_partial(input, tree, prepared, subtree, measurer, Some(cache));
        let initial = stats;
        let mut work = DirtyWork {
            root_input: self.own_hash[tree.root],
            single_slot,
            starts,
            absolutes,
            next_absolute: 0,
            patches: std::collections::BTreeMap::new(),
            done: FastSet::default(),
            written: FastSet::default(),
            refreshed: Vec::new(),
            stats,
        };
        // 재귀 깊이는 다시 배치하는 subtree의 높이를 넘지 않습니다. 그 높이가 호출 thread 한도 안인 relayout root는
        // 여기서 처리하고, 더 깊은 계산이 필요한 root를 만나면 남은 일만 전용 stack thread로 넘깁니다(P25).
        let outcome = match work.drain(
            &mut engine,
            finals,
            last_arranged,
            Some(INLINE_LAYOUT_DEPTH),
        )? {
            Drain::Finished(outcome) => outcome,
            Drain::NeedsDeepStack => {
                metrics.deep_stack_runs = metrics.deep_stack_runs.saturating_add(1);
                with_layout_stack(depth, || {
                    match work.drain(&mut engine, finals, last_arranged, None)? {
                        Drain::Finished(outcome) => Ok(outcome),
                        Drain::NeedsDeepStack => Err(LayoutError::LayoutUnavailable),
                    }
                })?
            }
        };
        self.last_overflow = work.refreshed;
        match outcome {
            Some(stats) => {
                self.valid = true;
                Ok(stats)
            }
            None => {
                let stats =
                    self.relayout_all(measurer, initial, FullLayoutReason::UnexpectedFallback)?;
                if cfg!(debug_assertions) {
                    panic!("증분 레이아웃이 일반 edit에서 전체 레이아웃으로 대체되었습니다(X.7.6)");
                }
                Ok(stats)
            }
        }
    }
}

fn update_hash(
    tree: &TreeIndex,
    subtree: &mut [LayoutInputHash],
    index: usize,
    own: LayoutInputHash,
    stats: &mut UpdateStats,
) {
    subtree[index] = combine_subtree(
        own,
        tree.children[index].iter().map(|&child| subtree[child]),
    );
    stats.hashed = stats.hashed.saturating_add(1);
}

/// [`DirtyWork::drain`] 결과.
enum Drain {
    /// 모든 일을 마쳤습니다. `None`이면 증분 불변식이 깨져 전체 레이아웃으로 대신해야 합니다.
    Finished(Option<UpdateStats>),
    /// 다음 relayout root는 호출 thread 한도보다 깊은 재귀가 필요합니다. 그 root부터 남은 일이 그대로 있습니다.
    NeedsDeepStack,
}

/// relayout_dirty의 남은 일(시작 node, 고정 inset absolute node)과 진행 상태. 호출 thread에서 일부를 처리한 뒤 남은
/// 일을 전용 stack thread에서 이어 처리할 수 있게 상태를 한곳에 둡니다(P25).
struct DirtyWork {
    root_input: LayoutInputHash,
    single_slot: Option<usize>,
    starts: BTreeSet<(usize, usize)>,
    /// inset이 정해진 absolute node와 표시를 켜고 끈 node인지.
    absolutes: Vec<(usize, bool)>,
    next_absolute: usize,
    /// 부모 index → 그 부모 배치에서 바꿀 자리(자식, 새 자리 또는 뺌, 없으면 넣을지). 부모 순서로 적용합니다.
    patches: std::collections::BTreeMap<usize, Vec<(StableId, Option<Placement>, bool)>>,
    done: FastSet<usize>,
    written: FastSet<StableId>,
    /// overflow bounds만 다시 합쳐 값이 바뀐 node([`IncrementalLayout::last_overflow_changed`]).
    refreshed: Vec<StableId>,
    stats: UpdateStats,
}

impl DirtyWork {
    /// 얕은 시작 node부터 다시 배치합니다. 앞선 relayout이 이미 다시 배치한 node는 건너뜁니다. `limit`이 있으면 그보다
    /// 깊은 재귀가 필요한 root를 만났을 때 그 root를 처리하지 않고 [`Drain::NeedsDeepStack`]을 돌려줍니다. 재귀 깊이는
    /// root subtree의 높이를 넘지 않으므로 `tree.depth - root 깊이`로 위를 잡습니다.
    fn drain(
        &mut self,
        engine: &mut Engine<'_>,
        finals: &mut Vec<Option<Final>>,
        last_arranged: &mut Vec<StableId>,
        limit: Option<usize>,
    ) -> Result<Drain, LayoutError> {
        let tree = engine.tree;
        let input = engine.input;
        let prepared = engine.nodes;
        let too_deep = |index: usize| {
            limit.is_some_and(|limit| tree.depth.saturating_sub(depth_of(tree, index)) > limit)
        };
        while let Some(entry) = self.starts.pop_first() {
            let start = entry.1;
            if !displayed(input, tree, start) || self.written.contains(&input.nodes[start].id) {
                continue;
            }
            let Some(root) = relayout_root(tree, prepared, finals, start) else {
                return Ok(Drain::Finished(None));
            };
            if self.done.contains(&root) {
                continue;
            }
            if too_deep(root) {
                self.starts.insert(entry);
                return Ok(Drain::NeedsDeepStack);
            }
            self.done.insert(root);
            let Some(previous) = finals[root].clone() else {
                return Ok(Drain::Finished(None));
            };
            self.stats.relayout_roots = self.stats.relayout_roots.saturating_add(1);
            let first = last_arranged.len();
            if root == tree.root {
                update_hash(tree, engine.subtree, root, self.root_input, &mut self.stats);
            }
            let layout = engine.layout(root, previous.request)?;
            let overflow = write_subtree(
                engine,
                finals,
                last_arranged,
                &mut self.stats,
                root,
                (previous.x, previous.y),
                previous.request,
                layout.clone(),
            )?;
            self.written.extend(last_arranged[first..].iter().copied());
            let Some(parent) = tree.parent[root] else {
                continue;
            };
            mark_rewritten_below(tree, finals, parent);
            if layout.size != previous.layout.size || layout.baseline != previous.layout.baseline {
                // 부모가 읽는 값이 바뀌었습니다. 부모에서 다시 relayout root를 찾습니다.
                self.done.remove(&root);
                self.written.remove(&input.nodes[parent].id);
                self.starts.insert((depth_of(tree, parent), parent));
                continue;
            }
            // The root stayed at its previous origin. A reflow that did not
            // change its full bounds cannot affect the parent's overflow.
            if overflow == previous.overflow {
                continue;
            }
            // A parent's own border already contributes its entire area.
            // If both extents fit, no descendant in this flow can change
            // the parent union, even when a line wrapped inside the flow.
            if let Some(parent_layout) = finals[parent].as_ref() {
                let id = input.nodes[parent].id;
                let own = LayoutRect::at_origin(size_of(id, parent_layout.layout.size)?);
                let fits = |bounds: LayoutRect| {
                    bounds
                        .translated(previous.x, previous.y)
                        .is_ok_and(|placed| own.contains_rect(&placed))
                };
                if fits(previous.overflow) && fits(overflow) {
                    continue;
                }
            }
            refresh_overflow(
                input,
                tree,
                finals,
                &mut self.stats,
                &mut self.refreshed,
                parent,
            )?;
        }
        while let Some(&(index, toggled)) = self.absolutes.get(self.next_absolute) {
            let id = input.nodes[index].id;
            let Some(parent) = tree.parent[index] else {
                return Ok(Drain::Finished(None));
            };
            if !displayed(input, tree, index) {
                // 표시를 끈 node: 부모가 보이고 이번에 다시 배치되지 않았으면 부모 배치에서 자리를 뺍니다. 부모가 다시
                // 배치되었으면 그 배치가 이미 자리를 빼고 최종 배치를 지웠습니다.
                self.next_absolute += 1;
                if displayed(input, tree, parent) && !self.written.contains(&input.nodes[parent].id)
                {
                    clear_subtree(tree, finals, index);
                    self.patches
                        .entry(parent)
                        .or_default()
                        .push((id, None, false));
                }
                continue;
            }
            // 조상 배치가 이미 이 node를 새 자리에 썼으면 건너뜁니다. 이 node 자신이 relayout root였으면(자식 변경) 이전
            // 자리에 썼으므로 자기 inset 변경을 반영하도록 자리를 다시 구합니다.
            let placed_by_ancestor = self.written.contains(&id) && !self.done.contains(&index);
            if placed_by_ancestor {
                self.next_absolute += 1;
                continue;
            }
            if too_deep(index) {
                return Ok(Drain::NeedsDeepStack);
            }
            self.next_absolute += 1;
            let Some(previous) = finals[parent].as_ref() else {
                return Ok(Drain::Finished(None));
            };
            // 부모가 쓰는 containing block은 자기 border-box 크기입니다(block·flex·grid 모두). inset이 정해진 축은
            // static position을 읽지 않습니다.
            let rect = StaticRect {
                start: [LayoutUnit::ZERO; 2],
                size: [LayoutUnit::ZERO; 2],
                align: [StaticAlign::Start; 2],
            };
            let size = previous.layout.size;
            let placement = place_absolute(engine, index, size, rect)?;
            self.stats.relayout_roots = self.stats.relayout_roots.saturating_add(1);
            let layout = engine.layout(index, placement.request)?;
            let first = last_arranged.len();
            let before = self.single_slot.and_then(|_| {
                let child = finals[index].as_ref()?;
                child.overflow.translated(child.x, child.y).ok()
            });
            let overflow = write_subtree(
                engine,
                finals,
                last_arranged,
                &mut self.stats,
                index,
                (placement.x, placement.y),
                placement.request,
                layout,
            )?;
            self.written.extend(last_arranged[first..].iter().copied());
            // An isolated, already placed absolute child cannot reflow any
            // sibling. Keep the cached layout immutable when it is shared.
            if let (Some(slot), Some(before)) = (self.single_slot, before) {
                let Some(fin) = finals[parent].as_mut() else {
                    return Ok(Drain::Finished(None));
                };
                let slots = &fin.layout.placements;
                if slots.get(slot).is_some_and(|p| p.child == id) {
                    if slots[slot] != placement {
                        Arc::make_mut(&mut fin.layout).placements[slot] = placement;
                    }
                    let parent_id = input.nodes[parent].id;
                    let own = LayoutRect::at_origin(size_of(parent_id, size)?);
                    let after = overflow
                        .translated(placement.x, placement.y)
                        .map_err(at(parent_id))?;
                    mark_rewritten_below(tree, finals, parent);
                    // The parent's own box participates in every union. A
                    // child entirely inside it can neither grow nor shrink it.
                    if !own.contains_rect(&before) || !own.contains_rect(&after) {
                        refresh_overflow(
                            input,
                            tree,
                            finals,
                            &mut self.stats,
                            &mut self.refreshed,
                            parent,
                        )?;
                    }
                    continue;
                }
            }
            // 표시를 켠 node는 부모 배치에 자리가 없어 새로 넣습니다.
            self.patches
                .entry(parent)
                .or_default()
                .push((id, Some(placement), toggled));
        }
        // 부모마다 배치를 한 번만 복제해 자리를 바꾸고 overflow를 다시 합칩니다(ADR-0168 결정 2). 전에는 node마다 부모
        // 배치 전체를 복제했습니다.
        for (parent, patches) in std::mem::take(&mut self.patches) {
            if !patch_placements(tree, input, finals, parent, patches) {
                return Ok(Drain::Finished(None));
            }
            mark_rewritten_below(tree, finals, parent);
            refresh_overflow(
                input,
                tree,
                finals,
                &mut self.stats,
                &mut self.refreshed,
                parent,
            )?;
        }
        self.stats.absorb(&engine.stats);
        Ok(Drain::Finished(Some(self.stats)))
    }
}

/// 부모 `parent` 최종 배치의 자식 자리를 바꿉니다(ADR-0168 결정 2). `Some`은 그 자식 자리를 바꾸고, 자리가 없으면
/// 넣어도 되는 경우(표시를 켠 node)에만 넣습니다. `None`은 자리를 뺍니다. 넣은 자리는 배치 함수와 같은 순서(표시되는
/// 자식의 tree 순서)로 정렬합니다. 바꿀 자리가 없는데 넣을 수도 없으면 증분 불변식이 깨진 것이라 `false`입니다.
fn patch_placements(
    tree: &TreeIndex,
    input: &LayoutInput,
    finals: &mut [Option<Final>],
    parent: usize,
    patches: Vec<(StableId, Option<Placement>, bool)>,
) -> bool {
    let Some(fin) = finals[parent].as_mut() else {
        return false;
    };
    let mut changes: FastMap<StableId, (Option<Placement>, bool)> = patches
        .into_iter()
        .map(|(child, placement, insert)| (child, (placement, insert)))
        .collect();
    let mut layout = (*fin.layout).clone();
    layout
        .placements
        .retain_mut(|placement| match changes.remove(&placement.child) {
            Some((Some(next), _)) => {
                *placement = next;
                true
            }
            Some((None, _)) => false,
            None => true,
        });
    let mut inserted = false;
    for (placement, insert) in changes.into_values() {
        match placement {
            Some(placement) if insert => {
                layout.placements.push(placement);
                inserted = true;
            }
            Some(_) => return false,
            None => {}
        }
    }
    if inserted {
        let order: FastMap<StableId, usize> = tree.children[parent]
            .iter()
            .enumerate()
            .map(|(position, &child)| (input.nodes[child].id, position))
            .collect();
        layout
            .placements
            .sort_by_key(|placement| order.get(&placement.child).copied().unwrap_or(usize::MAX));
    }
    fin.layout = Arc::new(layout);
    true
}

/// `start`에서 위로 올라가 처음 만나는 배치 경계나 root(모듈 문서 규칙 3).
///
/// 지나는 node는 모두 표시되는 node라 이전 최종 배치가 있어야 합니다. 없으면 증분 불변식이 깨진 것이라 `None`입니다.
fn relayout_root(
    tree: &TreeIndex,
    prepared: &[Prepared],
    finals: &[Option<Final>],
    start: usize,
) -> Option<usize> {
    let mut current = start;
    loop {
        finals[current].as_ref()?;
        let Some(parent) = tree.parent[current] else {
            return Some(current);
        };
        if is_boundary(prepared, parent, current) {
            return Some(current);
        }
        current = parent;
    }
}

/// 두 축 모두 시작·끝 inset 중 하나가 정해진 absolute node인지 여부. 부모 배치는 이런 node의 크기·baseline을 읽지 않고
/// static position도 쓰지 않으므로, node가 바뀌어도 부모 안의 그 node 위치만 다시 구하면 됩니다(ADR-0084 결정 1).
fn fixed_absolute(node: &Prepared) -> bool {
    use crate::engine::InsetP;
    node.position == Position::Absolute
        && node
            .inset
            .iter()
            .all(|axis| axis.iter().any(|inset| matches!(inset, InsetP::Length(_))))
}

/// 부모 배치가 `index`에서 border-box 크기·baseline만 읽는지 여부.
fn is_boundary(prepared: &[Prepared], parent: usize, index: usize) -> bool {
    let node = &prepared[index];
    let parent_block = prepared[parent].display == Display::Block;
    let absolute = node.position == Position::Absolute;
    let px = |size: SizeP| matches!(size, SizeP::Length(LengthP::Unit(_)));
    let not_keyword = |size: SizeP| {
        !matches!(
            size,
            SizeP::MinContent | SizeP::MaxContent | SizeP::FitContent
        )
    };
    let max_not_keyword = |max: crate::engine::MaxP| {
        matches!(
            max,
            crate::engine::MaxP::None | crate::engine::MaxP::Length(_)
        )
    };
    (absolute || parent_block)
        && px(node.size[0])
        && px(node.size[1])
        && not_keyword(node.min[0])
        && not_keyword(node.min[1])
        && max_not_keyword(node.max[0])
        && max_not_keyword(node.max[1])
}

/// 새 배치를 `index` subtree의 최종 배치로 씁니다. 같은 요청·같은 결과(cache 재사용)인 subtree는 방문하지 않습니다.
#[allow(clippy::too_many_arguments)]
fn write_subtree(
    engine: &mut Engine<'_>,
    finals: &mut Vec<Option<Final>>,
    arranged: &mut Vec<StableId>,
    stats: &mut UpdateStats,
    index: usize,
    origin: (LayoutUnit, LayoutUnit),
    request: Request,
    layout: Arc<NodeLayout>,
) -> Result<LayoutRect, LayoutError> {
    let id = engine.nodes[index].id;
    if let Some(previous) = finals[index].as_mut() {
        // 같은 배치(cache 재사용)라도 그 뒤 자손을 따로 다시 배치했으면 내려갑니다. 입력이 되돌아오면(지웠다 다시 넣기
        // 등) cache가 예전 배치를 돌려주는데, 자손 최종 배치는 그 사이의 것입니다.
        if Arc::ptr_eq(&previous.layout, &layout) && !previous.rewritten_below {
            previous.request = request;
            previous.x = origin.0;
            previous.y = origin.1;
            stats.reused = stats.reused.saturating_add(1);
            return Ok(previous.overflow);
        }
    }
    stats.arranged = stats.arranged.saturating_add(1);
    arranged.push(id);
    let size = size_of(id, layout.size)?;
    let mut overflow = LayoutRect::at_origin(size);
    let mut placed: FastSet<StableId> =
        FastSet::with_capacity_and_hasher(layout.placements.len(), Default::default());
    for placement in &layout.placements {
        let child = engine.index_of(placement.child)?;
        placed.insert(placement.child);
        let child_layout = engine.layout(child, placement.request)?;
        let child_overflow = write_subtree(
            engine,
            finals,
            arranged,
            stats,
            child,
            (placement.x, placement.y),
            placement.request,
            child_layout,
        )?;
        overflow = overflow
            .union(
                &child_overflow
                    .translated(placement.x, placement.y)
                    .map_err(at(id))?,
            )
            .map_err(at(id))?;
    }
    // 이전에 놓였지만 이제 놓이지 않는 자식(숨김)은 최종 배치를 지웁니다. 다른 부모로 옮겨진 자식은 새 부모가 씁니다.
    if let Some(previous) = finals[index].take() {
        for placement in &previous.layout.placements {
            if placed.contains(&placement.child) {
                continue;
            }
            if let Some(&child) = engine.tree.index.get(&placement.child) {
                if engine.tree.parent[child] == Some(index) {
                    clear_subtree(engine.tree, finals, child);
                }
            }
        }
    }
    finals[index] = Some(Final {
        x: origin.0,
        y: origin.1,
        request,
        layout,
        overflow,
        rewritten_below: false,
    });
    Ok(overflow)
}

/// `start`와 그 조상의 최종 배치에 자손을 따로 다시 배치했다고 표시합니다([`Final::rewritten_below`]). 이미 표시된
/// node에서 멈춥니다. 표시된 node의 조상은 모두 표시되어 있기 때문입니다. node를 다시 쓰면 그 표시가 지워지는데,
/// 표시된 node는 재사용하지 않고 내려가므로 그 subtree 안의 표시된 node도 모두 함께 다시 씁니다.
fn mark_rewritten_below(tree: &TreeIndex, finals: &mut [Option<Final>], start: usize) {
    let mut current = Some(start);
    while let Some(index) = current {
        if let Some(fin) = finals[index].as_mut() {
            if fin.rewritten_below {
                return;
            }
            fin.rewritten_below = true;
        }
        current = tree.parent[index];
    }
}

/// node subtree의 최종 배치를 지웁니다(반복).
fn clear_subtree(tree: &TreeIndex, finals: &mut [Option<Final>], start: usize) {
    let mut stack = vec![start];
    while let Some(index) = stack.pop() {
        if let Some(fin) = finals[index].take() {
            for placement in &fin.layout.placements {
                if let Some(&child) = tree.index.get(&placement.child) {
                    if tree.parent[child] == Some(index) {
                        stack.push(child);
                    }
                }
            }
        }
    }
}

/// `start`부터 root까지 overflow bounds만 다시 합칩니다(값이 같아지면 멈춤). 값이 바뀐 node를 `refreshed`에 더합니다.
fn refresh_overflow(
    input: &LayoutInput,
    tree: &TreeIndex,
    finals: &mut [Option<Final>],
    stats: &mut UpdateStats,
    refreshed: &mut Vec<StableId>,
    start: usize,
) -> Result<(), LayoutError> {
    let mut current = Some(start);
    while let Some(index) = current {
        let id = input.nodes[index].id;
        let Some(fin) = finals[index].as_ref() else {
            return Ok(());
        };
        let size = size_of(id, fin.layout.size)?;
        let mut overflow = LayoutRect::at_origin(size);
        for placement in &fin.layout.placements {
            let Some(&child) = tree.index.get(&placement.child) else {
                continue;
            };
            if let Some(child_fin) = finals[child].as_ref() {
                overflow = overflow
                    .union(
                        &child_fin
                            .overflow
                            .translated(child_fin.x, child_fin.y)
                            .map_err(at(id))?,
                    )
                    .map_err(at(id))?;
            }
        }
        stats.overflow_updates = stats.overflow_updates.saturating_add(1);
        let fin = finals[index].as_mut().expect("위에서 확인");
        if fin.overflow == overflow {
            return Ok(());
        }
        fin.overflow = overflow;
        refreshed.push(id);
        current = tree.parent[index];
    }
    Ok(())
}

/// 검증 중 최종 상태 조회(기존 입력 + batch override).
struct FinalView<'s> {
    session: &'s IncrementalLayout,
    overrides: &'s FastMap<StableId, Option<&'s LayoutNode>>,
    child_of: &'s FastMap<StableId, StableId>,
}

impl FinalView<'_> {
    fn node(&self, id: StableId) -> Option<&LayoutNode> {
        match self.overrides.get(&id) {
            Some(value) => *value,
            None => self
                .session
                .tree
                .index
                .get(&id)
                .map(|&index| &self.session.input.nodes[index]),
        }
    }

    fn parent(&self, id: StableId) -> Option<StableId> {
        if let Some(parent) = self.child_of.get(&id) {
            return Some(*parent);
        }
        let index = *self.session.tree.index.get(&id)?;
        let parent = self.session.tree.parent[index]?;
        let parent_id = self.session.input.nodes[parent].id;
        if self.overrides.contains_key(&parent_id) {
            return None;
        }
        Some(parent_id)
    }

    fn len(&self) -> usize {
        self.session.input.nodes.len() + self.overrides.len()
    }
}

/// root에서 node까지 깊이.
fn depth_of(tree: &TreeIndex, index: usize) -> usize {
    let mut depth = 0;
    let mut current = index;
    while let Some(parent) = tree.parent[current] {
        depth += 1;
        current = parent;
    }
    depth
}

/// node가 결과에 나타나는지(root가 아닌 자신·조상이 모두 `display: none`이 아님).
fn displayed(input: &LayoutInput, tree: &TreeIndex, index: usize) -> bool {
    let mut current = index;
    loop {
        if current == tree.root {
            return true;
        }
        if input.nodes[current].style.display == Display::None {
            return false;
        }
        match tree.parent[current] {
            Some(parent) => current = parent,
            None => return false,
        }
    }
}

#[cfg(test)]
mod tests;
