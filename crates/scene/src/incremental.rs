//! dirty subtree만 다시 만드는 증분 scene build (XI.2.5, XI.2.6, XII.3.7, ADR-0084 결정 3·4·6).
//!
//! [`IncrementalScene`]은 [`SceneSource`]와 마지막으로 만든 node(`Arc<SceneNode>`)를 key별로 기억합니다. 갱신은
//! [`SceneDirtySet`](자기 입력이 바뀐 node)과 source 편집을 받아 아래 규칙으로 tree를 다시 걷습니다.
//!
//! # node별 판정
//!
//! 부모 scope(world transform·clip·숨김·잠금)를 이번 build의 scope와 비교합니다.
//!
//! | 조건 | 결과 | 집계 |
//! |---|---|---|
//! | 자신·자손이 dirty가 아니고, preview가 아니며, scope와 시작 z-order가 같음 | 이전 node `Arc`를 그대로 씀 | `shared` |
//! | 위와 같지만 앞쪽 구조 변경으로 시작 z-order만 다름 | content·paint·clip `Arc`를 공유한 채 z만 다시 매김 | `renumbered` |
//! | 자신이 dirty·preview·[`SceneDirtyKind::Subtree`] 아래이거나 scope가 다름 | builder로 다시 평가 | `rebuilt` |
//! | 자신은 깨끗하고 scope만 다른 잎(Boolean 제외) | 위치·clip·숨김·잠금만 다시 계산하고 content·paint는 공유 | `rebuilt` |
//! | 자손만 dirty | 자기 값은 다시 평가하되 깨끗한 자식은 공유 | `copied` |
//!
//! z-order는 [`crate::builder`]와 같은 pre-order 연속 번호입니다. 그래서 전체 build와 증분 build의 결과는 같은
//! 입력에서 [`SceneSnapshot::semantic_hash`]가 같습니다. 단일 property 편집은 node 수가 바뀌지 않으므로 뒤쪽 node를
//! 모두 공유합니다. 삽입·삭제는 뒤쪽 node의 z만 다시 매기며, 이때도 paint stack·clip·content(image·text resource
//! 참조, path `Arc`)는 공유합니다.
//!
//! # Boolean
//!
//! [`SourceNode::boolean`]이 있는 Shape·Path는 host geometry와 operand로 [`evaluate_boolean`] 결과 path를 그립니다
//! (채우기 규칙 NonZero). 평가가 실패하면 host geometry를 그대로 그리고 `boolean_failures`에 셉니다.
//!
//! # transient preview (XII.3.7)
//!
//! [`IncrementalScene::set_preview`]는 상호작용 중 key별 대체 입력([`ScenePreview`])을 주입해 새 snapshot을 만듭니다.
//! document revision은 바꾸지 않고 scene revision만 올립니다(아키텍처 §9.3의 세대 번호). preview는 source와 history에
//! 들어가지 않습니다. pointer up에서 호출자가 `CommandTransaction`을 확정하고 그 결과를 source 편집으로 반영한 뒤
//! [`IncrementalScene::clear_preview`]로 preview를 지웁니다. 취소는 preview만 지웁니다.
//!
//! # trace (XI.2.6)
//!
//! 갱신마다 [`SceneBuildTrace`](정적 event 이름과 숫자만)를 돌려줍니다. 시각은 주입한 [`MonotonicClock`]으로 잽니다.
//! node 이름·text·경로는 담지 않습니다.

use std::collections::BTreeMap;
use std::fmt;
use std::fmt::Write as _;
use std::sync::Arc;

use stellar_core_types::clock::MonotonicClock;
use stellar_core_types::revision::{DocumentRevision, SceneRevision};
use stellar_core_types::value::Transform2D;

use crate::boolean::{evaluate_boolean, BooleanOperand};
use crate::builder::{PathInput, SceneBuildError, SceneBuilder, SceneScope};
use crate::dirty::{SceneDirtyKind, SceneDirtySet};
use crate::geometry::FillRule;
use crate::node::{SceneNode, SceneTreeError, ZOrder};
use crate::revision::{SceneRevisionError, SceneRevisionMap};
use crate::snapshot::SceneSnapshot;
use crate::source::{
    FastMap, FastSet, SceneKey, SceneSource, SourceEdit, SourceError, SourceKind, SourceNode,
};
use crate::stack::ClipStackRef;

/// 증분 build 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncrementalError {
    /// source tree 편집 오류.
    Source(SourceError),
    /// node 평가 오류.
    Build(SceneBuildError),
    /// z-order 불변식 오류.
    Tree(SceneTreeError),
    /// revision 오류.
    Revision(SceneRevisionError),
    /// preview가 source에 없는 node를 가리킵니다.
    UnknownPreviewNode {
        /// key.
        key: SceneKey,
    },
    /// preview 입력의 종류가 source node와 다릅니다(Frame ↔ Shape 등).
    PreviewKindMismatch {
        /// key.
        key: SceneKey,
    },
}

impl fmt::Display for IncrementalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IncrementalError::Source(error) => write!(f, "scene source 오류: {error}"),
            IncrementalError::Build(error) => write!(f, "scene build 오류: {error}"),
            IncrementalError::Tree(error) => write!(f, "scene tree 오류: {error}"),
            IncrementalError::Revision(error) => write!(f, "scene revision 오류: {error}"),
            IncrementalError::UnknownPreviewNode { key } => {
                write!(f, "preview node {}가 scene source에 없습니다", key.id())
            }
            IncrementalError::PreviewKindMismatch { key } => {
                write!(f, "preview node {}의 종류가 source와 다릅니다", key.id())
            }
        }
    }
}

impl std::error::Error for IncrementalError {}

impl From<SceneBuildError> for IncrementalError {
    fn from(error: SceneBuildError) -> IncrementalError {
        IncrementalError::Build(error)
    }
}

impl From<SceneTreeError> for IncrementalError {
    fn from(error: SceneTreeError) -> IncrementalError {
        IncrementalError::Tree(error)
    }
}

/// 상호작용 중 key별 대체 입력(XII.3.7). source와 history에 들어가지 않습니다.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScenePreview {
    nodes: BTreeMap<SceneKey, SourceKind>,
}

impl ScenePreview {
    /// 빈 preview.
    pub fn new() -> ScenePreview {
        ScenePreview::default()
    }

    /// `key`의 입력을 `kind`로 대체합니다. 종류는 source node와 같아야 합니다.
    pub fn set(&mut self, key: SceneKey, kind: SourceKind) {
        self.nodes.insert(key, kind);
    }

    /// 대체 입력.
    pub fn get(&self, key: SceneKey) -> Option<&SourceKind> {
        self.nodes.get(&key)
    }

    /// 대체한 key 수.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// 비어 있는지.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// 대체한 key.
    pub fn keys(&self) -> impl Iterator<Item = SceneKey> + '_ {
        self.nodes.keys().copied()
    }
}

/// build 한 번의 집계(scene node 기준, Fragment는 node가 아님).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SceneBuildStats {
    /// snapshot 전체 node 수.
    pub nodes: u64,
    /// 다시 평가한 node 수.
    pub rebuilt: u64,
    /// Ancestors copied along an edit path and descendants projected at a new position.
    pub copied: u64,
    /// z-order만 다시 매긴 node 수.
    pub renumbered: u64,
    /// 이전 `Arc`를 그대로 쓴 node 수.
    pub shared: u64,
    /// 그대로 쓴 subtree root 수.
    pub shared_subtrees: u64,
    /// Boolean 평가 실패로 host geometry를 그린 node 수.
    pub boolean_failures: u64,
    /// dirty 입력 종류별 개수 `[paint, geometry, subtree]`.
    pub dirty: [u64; 3],
    /// 전체 build였는지(첫 build).
    pub full: bool,
}

/// scene build trace(XI.2.6). 정적 이름과 숫자만 담습니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SceneBuildTrace {
    /// 만든 snapshot의 scene revision.
    pub scene_revision: u64,
    /// 시작 시각(ns).
    pub start_nanos: u64,
    /// 끝 시각(ns, T4 scene 쪽 후보).
    pub end_nanos: u64,
    /// 집계.
    pub stats: SceneBuildStats,
}

impl SceneBuildTrace {
    /// 정적 event 이름.
    pub const EVENT: &'static str = "scene.build";

    /// field 이름(순서 고정). diagnostics trace schema와 같은 목록입니다.
    pub const FIELDS: [&'static str; 13] = [
        "scene_revision",
        "start_ns",
        "end_ns",
        "duration_ns",
        "nodes",
        "rebuilt",
        "copied",
        "renumbered",
        "shared",
        "dirty_paint",
        "dirty_geometry",
        "dirty_subtree",
        "full",
    ];

    /// (정적 field 이름, 값) 목록.
    pub fn fields(&self) -> [(&'static str, u64); 13] {
        let values = [
            self.scene_revision,
            self.start_nanos,
            self.end_nanos,
            self.end_nanos.saturating_sub(self.start_nanos),
            self.stats.nodes,
            self.stats.rebuilt,
            self.stats.copied,
            self.stats.renumbered,
            self.stats.shared,
            self.stats.dirty[0],
            self.stats.dirty[1],
            self.stats.dirty[2],
            u64::from(self.stats.full),
        ];
        let mut out = [("", 0u64); 13];
        for (slot, (name, value)) in out.iter_mut().zip(Self::FIELDS.iter().zip(values)) {
            *slot = (name, value);
        }
        out
    }

    /// 고정 형식 한 줄(`scene.build name=value ...`).
    pub fn to_line(&self) -> String {
        let mut line = String::from(Self::EVENT);
        for (name, value) in self.fields() {
            let _ = write!(line, " {name}={value}");
        }
        line
    }
}

/// Frames and leaves have one output. Keep that reference inline, including
/// when saving a prior builder record. Only flattened fragments may need a list.
#[derive(Debug, Clone)]
enum BuiltNodes {
    One(Arc<SceneNode>),
    Many(Box<[Arc<SceneNode>]>),
}

impl BuiltNodes {
    fn from_slice(nodes: &[Arc<SceneNode>]) -> Self {
        match nodes {
            [node] => Self::One(Arc::clone(node)),
            _ => Self::Many(nodes.into()),
        }
    }

    fn as_slice(&self) -> &[Arc<SceneNode>] {
        match self {
            Self::One(node) => std::slice::from_ref(node),
            Self::Many(nodes) => nodes,
        }
    }

    fn as_mut_slice(&mut self) -> &mut [Arc<SceneNode>] {
        match self {
            Self::One(node) => std::slice::from_mut(node),
            Self::Many(nodes) => nodes,
        }
    }
}

/// 이전 build 결과.
#[derive(Debug, Clone)]
struct Built {
    /// 만든 scene node(Fragment는 펼친 자식들, 그 밖은 하나).
    output: BuiltNodes,
    /// 받은 부모 scope.
    scope: ScopeKey,
    /// 첫 node의 z-order.
    first_z: u64,
    /// 만든 scene node 수(subtree 포함).
    count: u64,
    /// source 자식마다 scene node가 꼭 하나인 Frame(Fragment 자식 없음). source 자식 위치가 scene 자식 위치와 같아
    /// 바뀐 자식만 끼워 넣을 수 있습니다(ADR-0155 결정 5).
    direct: bool,
}

/// 부모 scope 비교 값.
#[derive(Debug, Clone, PartialEq)]
struct ScopeKey {
    world: Transform2D,
    clip: ClipStackRef,
    hidden: bool,
    locked: bool,
}

impl ScopeKey {
    fn of(scope: &SceneScope) -> ScopeKey {
        ScopeKey {
            world: scope.world,
            clip: scope.clip.clone(),
            hidden: scope.hidden,
            locked: scope.locked,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BuildMode<'a> {
    Full,
    Incremental,
    Visibility,
    Projection(&'a FastSet<SceneKey>),
}

impl BuildMode<'_> {
    fn appearance_only(self, key: SceneKey) -> bool {
        match self {
            Self::Visibility => true,
            Self::Projection(keys) => keys.contains(&key),
            _ => false,
        }
    }
}

/// 한 build의 상태.
struct Pass<'a> {
    mode: BuildMode<'a>,
    dirty: &'a SceneDirtySet,
    /// dirty·preview node의 조상(자손이 바뀐 node).
    ancestors: FastSet<SceneKey>,
    /// 조상 → dirty·preview node로 가는 길의 자식.
    dirty_children: FastMap<SceneKey, Vec<SceneKey>>,
    preview: &'a ScenePreview,
    translated: Option<SceneKey>,
    stats: SceneBuildStats,
}

mod projection_swap;
use projection_swap::ProjectionSwap;

mod visibility_swap;
use visibility_swap::VisibilitySwap;

mod motion;
use motion::MotionPath;

/// dirty subtree만 다시 만드는 scene builder(모듈 문서).
#[derive(Debug)]
pub struct IncrementalScene {
    source: SceneSource,
    built: FastMap<SceneKey, Built>,
    revisions: SceneRevisionMap,
    snapshot: SceneSnapshot,
    preview: ScenePreview,
    motion: Option<MotionPath>,
    visibility_swap: Option<VisibilitySwap>,
    projection_swap: Option<ProjectionSwap>,
}

impl IncrementalScene {
    /// `source` 전체를 build합니다.
    pub fn build(
        source: SceneSource,
        document: DocumentRevision,
        clock: &dyn MonotonicClock,
    ) -> Result<(IncrementalScene, SceneBuildTrace), IncrementalError> {
        let revisions = SceneRevisionMap::new();
        // 첫 snapshot이 scene revision 1을 받도록 자리 표시 빈 snapshot은 revision을 소비하지 않습니다(0 = 아직 없음).
        let empty = SceneSnapshot::new(document, SceneRevision(0), Vec::new())?;
        let mut scene = IncrementalScene {
            source,
            built: FastMap::default(),
            revisions,
            snapshot: empty,
            preview: ScenePreview::new(),
            motion: None,
            visibility_swap: None,
            projection_swap: None,
        };
        let trace = scene.run(
            document,
            &SceneDirtySet::new(),
            BuildMode::Full,
            None,
            clock,
        )?;
        Ok((scene, trace))
    }

    /// source 편집과 dirty set을 반영해 새 snapshot을 만듭니다.
    ///
    /// 편집한(Upsert) key는 dirty set에 없으면 [`SceneDirtyKind::Geometry`]로 봅니다. 지운 key의 이전 결과는 버립니다.
    pub fn update(
        &mut self,
        document: DocumentRevision,
        edits: &[SourceEdit],
        dirty: &SceneDirtySet,
        clock: &dyn MonotonicClock,
    ) -> Result<SceneBuildTrace, IncrementalError> {
        let translated = self.translation_edit(edits);
        self.apply(document, edits, dirty, translated, clock)
    }

    // Check the old input before replacing it. A structural edit, changed
    // clip, or preview still needs the regular scene evaluation.
    fn translation_edit(&self, edits: &[SourceEdit]) -> Option<SceneKey> {
        let [SourceEdit::Upsert(key, next)] = edits else {
            return None;
        };
        let SourceKind::Frame(frame) = &next.kind else {
            return None;
        };
        // For a subtree fitting in a single chunk a query would usually
        // project the whole group. Keep these small moves on the eager path.
        if !self.preview.is_empty()
            || next.children.is_empty()
            || self.built.get(key)?.count <= crate::persistent::WIDTH as u64
        {
            return None;
        }
        let previous = self.source.get(*key)?;
        let SourceKind::Frame(old) = &previous.kind else {
            return None;
        };
        if frame.node.transform == old.node.transform
            || previous.children != next.children
            || previous.boolean.is_some()
            || next.boolean.is_some()
        {
            return None;
        }
        let mut moved = old.clone();
        moved.node.transform = frame.node.transform;
        (moved == *frame).then_some(*key)
    }

    fn apply(
        &mut self,
        document: DocumentRevision,
        edits: &[SourceEdit],
        dirty: &SceneDirtySet,
        translated: Option<SceneKey>,
        clock: &dyn MonotonicClock,
    ) -> Result<SceneBuildTrace, IncrementalError> {
        self.source.apply(edits).map_err(IncrementalError::Source)?;
        let mut dirty = dirty.clone();
        for edit in edits {
            match edit {
                SourceEdit::Upsert(key, _) => {
                    if dirty.get(key.id()).is_none() {
                        dirty.insert(key.id(), SceneDirtyKind::Geometry);
                    }
                }
                SourceEdit::Remove(key) => {
                    self.built.remove(key);
                }
                SourceEdit::SetRoots(_) => {}
            }
        }
        self.run(document, &dirty, BuildMode::Incremental, translated, clock)
    }

    /// pointer up 확정: preview를 지우고 확정한 command의 source 편집을 한 build로 반영합니다(XII.3.7).
    ///
    /// preview를 먼저 지운 snapshot을 따로 만들지 않으므로 확정 frame 사이에 원래 위치가 비치지 않습니다.
    pub fn commit(
        &mut self,
        document: DocumentRevision,
        edits: &[SourceEdit],
        dirty: &SceneDirtySet,
        clock: &dyn MonotonicClock,
    ) -> Result<SceneBuildTrace, IncrementalError> {
        let cache = self.visibility_swap.take();
        let previous_projection = self.projection_swap.take();
        if self.preview.is_empty() && document == self.snapshot.document_revision() {
            if let Some(previous) = cache.filter(|v| v.matches(self, edits, dirty)) {
                return previous.restore(self, document, clock);
            }
            if let Some(swap) = previous_projection.filter(|old| old.matches(edits, dirty)) {
                return swap.restore(self, document, clock);
            }
            if let Some(swap) = VisibilitySwap::capture(self, edits, dirty) {
                return swap.apply(self, document, clock);
            }
            if let Some(swap) = ProjectionSwap::capture(self, edits, dirty) {
                return swap.apply(self, document, clock);
            }
        }
        let mut dirty = dirty.clone();
        for key in self.preview.keys() {
            dirty.insert(key.id(), SceneDirtyKind::Geometry);
        }
        let translated = self.translation_edit(edits);
        let previous = std::mem::take(&mut self.preview);
        let result = self.apply(document, edits, &dirty, translated, clock);
        if result.is_err() {
            self.preview = previous;
        }
        result
    }

    /// transient preview를 주입한 snapshot을 만듭니다(document revision 유지).
    pub fn set_preview(
        &mut self,
        preview: ScenePreview,
        clock: &dyn MonotonicClock,
    ) -> Result<SceneBuildTrace, IncrementalError> {
        for (key, kind) in &preview.nodes {
            let node = self
                .source
                .get(*key)
                .ok_or(IncrementalError::UnknownPreviewNode { key: *key })?;
            if std::mem::discriminant(&node.kind) != std::mem::discriminant(kind) {
                return Err(IncrementalError::PreviewKindMismatch { key: *key });
            }
        }
        // 이전 preview node는 원래 입력으로 돌아가야 하므로 dirty로 봅니다.
        let mut dirty = SceneDirtySet::new();
        for key in self.preview.keys() {
            dirty.insert(key.id(), SceneDirtyKind::Geometry);
        }
        self.preview = preview;
        let document = self.snapshot.document_revision();
        self.run(document, &dirty, BuildMode::Incremental, None, clock)
    }

    /// preview를 지운 snapshot을 만듭니다(취소 또는 확정 뒤).
    pub fn clear_preview(
        &mut self,
        clock: &dyn MonotonicClock,
    ) -> Result<SceneBuildTrace, IncrementalError> {
        self.set_preview(ScenePreview::new(), clock)
    }

    /// Paint position of the current scene node for this key, including
    /// previews. Fragments have no position of their own. Use the position
    /// with the spatial index for this snapshot, never across a scene update.
    pub fn node_z(&self, key: SceneKey) -> Option<ZOrder> {
        self.source.get(key)?.kind.node_input()?;
        // A clean subtree may have been renumbered as a unit. Its individual
        // records still describe the original z range, but relative positions
        // inside that subtree are unchanged.
        let mut current = key;
        let mut offset = 0;
        while let Some((parent, position)) = self.source.position(current) {
            let built = self.built.get(&parent)?;
            if built.direct {
                let frame = built.output.as_slice().first()?;
                offset += frame.child(position)?.z().0 - frame.z().0;
            } else {
                // Fragments can contribute any number of flat children.
                let node = self.source.get(parent)?;
                offset += u64::from(node.kind.node_input().is_some());
                for sibling in &node.children[..position] {
                    offset += self.built.get(sibling)?.count;
                }
            }
            current = parent;
        }
        Some(ZOrder(self.built.get(&current)?.first_z + offset))
    }

    /// Find the current draw node for a source key, including after translation
    /// and z-order changes. A fragment with a single output (for example an
    /// instance wrapper) projects to that output. Groups of several return None.
    pub fn projected_node(&self, key: SceneKey) -> Option<&Arc<SceneNode>> {
        let count = |key: &SceneKey| Some(self.built.get(key)?.output.as_slice().len());
        if count(&key)? != 1 {
            return None;
        }
        // A clean child can still have a new world transform or z position.
        // Address it through this snapshot, not through an earlier build.
        let mut current = key;
        let mut path = Vec::new();
        let mut offset = 0;
        while let Some((parent, position)) = self.source.position(current) {
            let built = self.built.get(&parent)?;
            if built.direct {
                offset += position;
            } else {
                for sibling in &self.source.get(parent)?.children[..position] {
                    offset += count(sibling)?;
                }
            }
            if built.direct || self.source.get(parent)?.kind.node_input().is_some() {
                path.push(offset);
                offset = 0;
            }
            current = parent;
        }
        for root in self.source.roots() {
            if *root == current {
                let mut node = self.snapshot.root(offset)?;
                for slot in path.into_iter().rev() {
                    node = node.child(slot)?;
                }
                return Some(node);
            }
            offset += count(root)?;
        }
        None
    }

    /// 마지막 snapshot.
    pub const fn snapshot(&self) -> &SceneSnapshot {
        &self.snapshot
    }

    /// 현재 source tree.
    pub const fn source(&self) -> &SceneSource {
        &self.source
    }

    /// 현재 preview.
    pub const fn preview(&self) -> &ScenePreview {
        &self.preview
    }

    fn run(
        &mut self,
        document: DocumentRevision,
        dirty: &SceneDirtySet,
        mode: BuildMode<'_>,
        translated: Option<SceneKey>,
        clock: &dyn MonotonicClock,
    ) -> Result<SceneBuildTrace, IncrementalError> {
        self.visibility_swap = None;
        self.projection_swap = None;
        let start_nanos = clock.now_nanos();
        let last_motion = self.motion.take();
        let motion = translated.and_then(|key| MotionPath::capture(self, key, dirty));
        let preview = std::mem::take(&mut self.preview);
        let mut ancestors = FastSet::default();
        let mut dirty_children: FastMap<SceneKey, Vec<SceneKey>> = FastMap::default();
        let changed = dirty
            .iter()
            .map(|(id, _)| SceneKey::node(id))
            .chain(preview.keys());
        for key in changed {
            let mut child = key;
            let mut current = self.source.parent(key);
            while let Some(parent) = current {
                dirty_children.entry(parent).or_default().push(child);
                if !ancestors.insert(parent) {
                    break;
                }
                child = parent;
                current = self.source.parent(parent);
            }
        }
        let mut pass = Pass {
            mode,
            dirty,
            ancestors,
            dirty_children,
            preview: &preview,
            translated,
            stats: SceneBuildStats {
                dirty: dirty.counts(),
                full: mode == BuildMode::Full,
                ..SceneBuildStats::default()
            },
        };
        let result = self.build_roots(&mut pass);
        let stats = pass.stats;
        self.preview = preview;
        let mut roots = result?;
        let motion = motion.and_then(|path| path.finish(self, last_motion, &mut roots));
        let snapshot = self.generate(document, roots)?;
        let mut stats = stats;
        self.motion = motion;
        stats.nodes = snapshot.node_count();
        let scene_revision = snapshot.scene_revision().0;
        self.snapshot = snapshot;
        Ok(SceneBuildTrace {
            scene_revision,
            start_nanos,
            end_nanos: clock.now_nanos(),
            stats,
        })
    }

    fn generate(
        &mut self,
        document: DocumentRevision,
        roots: Vec<Arc<SceneNode>>,
    ) -> Result<SceneSnapshot, IncrementalError> {
        self.revisions
            .generate(document, roots)
            .map_err(|error| match error {
                crate::revision::SceneGenerateError::Revision(e) => IncrementalError::Revision(e),
                crate::revision::SceneGenerateError::Tree(e) => IncrementalError::Tree(e),
                crate::revision::SceneGenerateError::Edit(e) => match e {
                    crate::node::SceneEditError::Tree(t) => IncrementalError::Tree(t),
                    _ => IncrementalError::Tree(SceneTreeError::ZOrderNotIncreasing {
                        previous: crate::node::ZOrder(0),
                        next: crate::node::ZOrder(0),
                    }),
                },
            })
    }

    fn build_roots(
        &mut self,
        pass: &mut Pass<'_>,
    ) -> Result<Vec<Arc<SceneNode>>, IncrementalError> {
        let mut builder = SceneBuilder::new();
        let mut root = builder.root_scope();
        let roots: Vec<SceneKey> = self.source.roots().to_vec();
        for key in roots {
            self.visit(key, &mut root, &mut builder, false, pass)?;
        }
        Ok(builder.finish(root))
    }

    fn translated_frame(
        &mut self,
        key: SceneKey,
        scope: &ScopeKey,
        first_z: u64,
    ) -> Option<(&mut Built, Arc<SceneNode>)> {
        let previous = self.built.get_mut(&key)?;
        if previous.first_z != first_z || previous.scope != *scope {
            return None;
        }
        let [node] = previous.output.as_slice() else {
            return None;
        };
        let input = self.source.get(key)?.kind.node_input()?;
        let world = input.transform.then(&scope.world).ok()?;
        let next = node.translated(world)?;
        Some((previous, next))
    }

    /// `key` subtree를 `parent` scope에 쌓습니다.
    fn visit(
        &mut self,
        key: SceneKey,
        parent: &mut SceneScope,
        builder: &mut SceneBuilder,
        forced: bool,
        pass: &mut Pass<'_>,
    ) -> Result<(), IncrementalError> {
        let dirty = pass.dirty.get(key.id());
        let previewed = pass.preview.get(key).is_some();
        let scope = ScopeKey::of(parent);
        let first_z = builder.next_z();
        let clean = !forced && dirty.is_none() && !previewed && !pass.ancestors.contains(&key);
        if clean {
            if let Some(previous) = self.built.get(&key).filter(|b| b.scope == scope) {
                if previous.first_z == first_z {
                    parent.nodes.extend_from_slice(previous.output.as_slice());
                    builder.skip(previous.count)?;
                    pass.stats.shared += previous.count;
                    pass.stats.shared_subtrees += 1;
                    return Ok(());
                }
                let start = parent.nodes.len();
                for node in previous.output.as_slice() {
                    parent.nodes.push(renumber(node, builder)?);
                }
                let count = previous.count;
                pass.stats.renumbered += count;
                let output = BuiltNodes::from_slice(&parent.nodes[start..]);
                let direct = previous.direct;
                self.built.insert(
                    key,
                    Built {
                        output,
                        scope,
                        first_z,
                        count,
                        direct,
                    },
                );
                return Ok(());
            }
            // Only the inherited scope changed. A Boolean leaf is evaluated again, because it also reports failures.
            let leaf = self
                .source
                .get(key)
                .filter(|source| !source.kind.allows_children() && source.boolean.is_none())
                .and_then(|source| source.kind.node_input());
            if let (Some(input), Some(previous)) = (leaf, self.built.get_mut(&key)) {
                if let [node] = previous.output.as_mut_slice() {
                    *node = builder.refresh_leaf(parent, input, node)?;
                    previous.scope = scope;
                    previous.first_z = first_z;
                    pass.stats.rebuilt += 1;
                    return Ok(());
                }
            }
        }
        // A validated appearance change preserves layout, child order
        // and transforms. Nested edits still visit their shared paths.
        if dirty.is_some()
            && pass.mode.appearance_only(key)
            && !pass.ancestors.contains(&key)
            && self.refresh_appearance(key, parent, builder, pass, &scope)?
        {
            return Ok(());
        }
        let evaluated = forced
            || dirty.is_some()
            || previewed
            || self.built.get(&key).is_none_or(|b| b.scope != scope);
        if !evaluated && self.copy_path(key, parent, builder, pass, &scope, first_z)? {
            return Ok(());
        }
        let force_children = forced || dirty == Some(SceneDirtyKind::Subtree);
        if pass.translated == Some(key) && !force_children && !pass.ancestors.contains(&key) {
            if let Some((previous, next)) = self.translated_frame(key, &scope, first_z) {
                builder.skip(previous.count)?;
                parent.nodes.push(Arc::clone(&next));
                previous.output.as_mut_slice()[0] = next;
                pass.stats.rebuilt += 1;
                pass.stats.copied += previous.count - 1;
                return Ok(());
            }
        }
        let node: SourceNode = self
            .source
            .get(key)
            .cloned()
            .ok_or(IncrementalError::Source(SourceError::MissingNode { key }))?;
        let kind = pass.preview.get(key).cloned().unwrap_or(node.kind);
        let start = parent.nodes.len();
        let mut direct = true;
        match &kind {
            SourceKind::Frame(input) => {
                let mut frame = builder.begin_frame(parent, input)?;
                for child in &node.children {
                    let before = frame.scope().nodes.len();
                    self.visit(*child, frame.scope_mut(), builder, force_children, pass)?;
                    direct &= frame.scope().nodes.len() == before + 1;
                }
                builder.finish_frame(parent, frame)?;
            }
            SourceKind::Fragment(input) => {
                let mut fragment = builder.begin_fragment(parent, input);
                for child in &node.children {
                    self.visit(*child, fragment.scope_mut(), builder, force_children, pass)?;
                }
                builder.finish_fragment(parent, fragment);
            }
            SourceKind::Shape(input) => match &node.boolean {
                Some(boolean) => {
                    let host = BooleanOperand {
                        geometry: input.geometry.clone(),
                        fill_rule: FillRule::NonZero,
                        transform: Transform2D::identity(),
                    };
                    let path = boolean_path(host, boolean, &input.node, input.layout_rect, pass);
                    builder.build_path(parent, &path)?;
                }
                None => {
                    builder.build_shape(parent, input)?;
                }
            },
            SourceKind::Path(input) => match &node.boolean {
                Some(boolean) => {
                    let host = BooleanOperand {
                        geometry: input.geometry.clone(),
                        fill_rule: input.fill_rule,
                        transform: Transform2D::identity(),
                    };
                    let path = boolean_path(host, boolean, &input.node, input.layout_rect, pass);
                    builder.build_path(parent, &path)?;
                }
                None => {
                    builder.build_path(parent, input)?;
                }
            },
            SourceKind::Text(input) => {
                builder.build_text(parent, input)?;
            }
            SourceKind::Image(input) => {
                builder.build_image(parent, input)?;
            }
        }
        let count = builder.next_z() - first_z;
        // A boolean also reports evaluation failures. It must not disappear
        // from the accounting when an ancestor moves.
        if node.boolean.is_none() {
            if let Some(input) = kind.node_input() {
                if let Some(built) = parent.nodes.get_mut(start).and_then(Arc::get_mut) {
                    built.prepare_motion(input.transform);
                }
            }
        }
        if !matches!(kind, SourceKind::Fragment(_)) {
            if evaluated {
                pass.stats.rebuilt += 1;
            } else {
                pass.stats.copied += 1;
            }
        }
        let output = BuiltNodes::from_slice(&parent.nodes[start..]);
        self.built.insert(
            key,
            Built {
                output,
                scope,
                first_z,
                count,
                direct: direct && matches!(kind, SourceKind::Frame(_)),
            },
        );
        Ok(())
    }

    /// 자신은 깨끗하고 자손만 바뀐 Frame(path copying): 이전 node의 자식 목록을 공유한 채 dirty 길에 있는 자식만 다시
    /// 만들어 그 위치에 끼웁니다. 그 사이 형제는 방문하지 않고 z-order만 건너뜁니다. 다시 만든 자식의 node 수나 개수가
    /// 달라지면(뒤 형제의 z-order가 바뀜) 앞쪽 자식은 그대로 두고 그 뒤 자식부터 일반 경로로 이어 만듭니다. 결과와
    /// 집계는 일반 경로와 같습니다(ADR-0155 결정 5). 쓸 수 없는 Frame이면 `false`를 돌려주고 아무것도 바꾸지 않습니다.
    fn copy_path(
        &mut self,
        key: SceneKey,
        parent: &mut SceneScope,
        builder: &mut SceneBuilder,
        pass: &mut Pass<'_>,
        scope: &ScopeKey,
        first_z: u64,
    ) -> Result<bool, IncrementalError> {
        let Some(previous) = self.built.get(&key) else {
            return Ok(false);
        };
        if previous.first_z != first_z
            || !previous.direct
            || previous.output.as_slice().len() != 1
            || previous.scope != *scope
        {
            return Ok(false);
        }
        let Some(source) = self.source.get(key) else {
            return Ok(false);
        };
        let SourceKind::Frame(input) = &source.kind else {
            return Ok(false);
        };
        let previous_node = Arc::clone(&previous.output.as_slice()[0]);
        let previous_count = previous.count;
        let child_count = source.children.len();
        if previous_node.child_count() != child_count {
            return Ok(false);
        }
        let input = input.clone();
        let mut order: Vec<(usize, SceneKey)> = pass
            .dirty_children
            .get(&key)
            .into_iter()
            .flatten()
            .filter_map(|child| match self.source.position(*child) {
                Some((owner, index)) if owner == key => Some((index, *child)),
                _ => None,
            })
            .collect();
        order.sort_unstable();
        order.dedup();
        let mut frame = builder.begin_frame(parent, &input)?;
        let mut node = SceneNode::clone(&previous_node);
        // The builder emits consecutive z values. Their gaps count every
        // shared descendant without walking (or projecting) clean siblings.
        let mut next = 0usize;
        let mut tail: Option<usize> = None;
        let mut direct = true;
        for (index, child) in &order {
            // 자식 위치·크기는 이전 Frame node의 실제 자식에서 읽습니다. 조상이 z만 다시 매긴 subtree 안 node의 build
            // 기록은 이전 z를 가질 수 있습니다.
            let Some(old) = previous_node.child(*index) else {
                return Err(IncrementalError::Source(SourceError::MissingNode {
                    key: *child,
                }));
            };
            let (old_z, old_count) = (old.z().0, old.subtree_len());
            let shared = old_z.saturating_sub(builder.next_z());
            pass.stats.shared += shared;
            pass.stats.shared_subtrees += (index - next) as u64;
            builder.skip(shared)?;
            self.visit(*child, frame.scope_mut(), builder, false, pass)?;
            let produced = &mut frame.scope_mut().nodes;
            if produced.len() == 1
                && builder.next_z() == old_z + old_count
                && node.replace_child(*index, Arc::clone(&produced[0])).is_ok()
            {
                produced.clear();
                next = index + 1;
                continue;
            }
            // 뒤 형제의 z-order가 바뀝니다. 앞 자식과 이 자식 결과를 두고 그 뒤는 일반 경로로 만듭니다.
            direct &= produced.len() == 1;
            let mut nodes: Vec<Arc<SceneNode>> = node.children().take(*index).cloned().collect();
            nodes.append(produced);
            frame.scope_mut().nodes = nodes;
            tail = Some(index + 1);
            break;
        }
        pass.stats.copied += 1;
        match tail {
            None => {
                let shared = (first_z + previous_count).saturating_sub(builder.next_z());
                pass.stats.shared += shared;
                pass.stats.shared_subtrees += (child_count - next) as u64;
                builder.skip(shared)?;
                let node = Arc::new(node);
                parent.nodes.push(Arc::clone(&node));
                self.built.insert(
                    key,
                    Built {
                        output: BuiltNodes::One(node),
                        scope: scope.clone(),
                        first_z,
                        count: previous_count,
                        direct: true,
                    },
                );
            }
            Some(start) => {
                let rest: Vec<SceneKey> = self
                    .source
                    .get(key)
                    .map(|source| source.children[start..].to_vec())
                    .unwrap_or_default();
                for child in rest {
                    let before = frame.scope().nodes.len();
                    self.visit(child, frame.scope_mut(), builder, false, pass)?;
                    direct &= frame.scope().nodes.len() == before + 1;
                }
                let node = builder.finish_frame(parent, frame)?;
                self.built.insert(
                    key,
                    Built {
                        output: BuiltNodes::One(node),
                        scope: scope.clone(),
                        first_z,
                        count: builder.next_z() - first_z,
                        direct,
                    },
                );
            }
        }
        Ok(true)
    }
}

/// Boolean 결과 path 입력. 실패하면 host geometry를 씁니다.
fn boolean_path(
    host: BooleanOperand,
    boolean: &crate::source::BooleanSource,
    node: &crate::builder::NodeInput,
    layout_rect: stellar_core_types::value::Rect,
    pass: &mut Pass<'_>,
) -> PathInput {
    let fill_rule = host.fill_rule;
    let fallback = host.geometry.clone();
    let mut operands = Vec::with_capacity(boolean.operands.len() + 1);
    operands.push(host);
    operands.extend(boolean.operands.iter().cloned());
    let (geometry, fill_rule) = match evaluate_boolean(boolean.op, &operands) {
        Ok(geometry) => (geometry, FillRule::NonZero),
        Err(_) => {
            pass.stats.boolean_failures += 1;
            (fallback, fill_rule)
        }
    };
    PathInput {
        node: node.clone(),
        layout_rect,
        geometry,
        fill_rule,
    }
}

/// z-order만 다시 매긴 subtree. content·paint·clip은 공유합니다.
fn renumber(
    node: &Arc<SceneNode>,
    builder: &mut SceneBuilder,
) -> Result<Arc<SceneNode>, IncrementalError> {
    let mut spec = node.spec();
    spec.z = builder.allocate_z()?;
    let mut children = Vec::with_capacity(node.child_count());
    for child in node.children() {
        children.push(renumber(child, builder)?);
    }
    Ok(Arc::new(SceneNode::new(spec, children)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builder::{FrameClipInput, FrameInput, NodeInput, StrokeInput};
    use crate::node::CornerRadii;
    use crate::stack::Paint;
    use stellar_core_types::clock::ManualClock;
    use stellar_core_types::color::{Color, ColorSpace};
    use stellar_core_types::ids::StableId;
    use stellar_core_types::value::{Size2, Vec2};

    #[test]
    fn changed_parent_scope_matches_a_full_build() {
        let [parent, child] = [1, 2].map(|n| StableId::new_v7(0, 0, n));
        let kind = |id, x, visible, clip| {
            let transform = Transform2D::new(1.5, 0.5, 0.0, 1.0, x, 0.3).unwrap();
            let mut node = NodeInput::new(id, transform);
            node.visible = visible;
            node.locked = !visible;
            SourceKind::Frame(FrameInput {
                node,
                size: Size2::new(20.0, 10.0).unwrap(),
                corner_radii: CornerRadii::ZERO,
                background: None,
                border: None,
                clip,
            })
        };
        let leaf = {
            let mut node = NodeInput::new(child, Transform2D::identity());
            node.paint.strokes = vec![StrokeInput {
                paint: Paint::Solid(Color::new(ColorSpace::Srgb, 1.0, 0.0, 0.0, 1.0).unwrap()),
                width: 2.0,
            }];
            SourceKind::Path(PathInput {
                node,
                layout_rect: stellar_core_types::value::Rect::new(
                    Vec2::ZERO,
                    Size2::new(5.0, 5.0).unwrap(),
                ),
                geometry: crate::geometry::PathGeometry::new(vec![
                    crate::geometry::PathCommand::MoveTo(Vec2::ZERO),
                    crate::geometry::PathCommand::LineTo(Vec2::new(5.0, 5.0).unwrap()),
                ])
                .unwrap(),
                fill_rule: FillRule::NonZero,
            })
        };
        let [parent_key, child_key] = [parent, child].map(SceneKey::node);
        let parent_node = |kind| SourceNode::with_children(kind, vec![child_key]);
        let clock = ManualClock::new(0);
        let build = |kind| {
            let nodes = [
                (parent_key, parent_node(kind)),
                (child_key, SourceNode::leaf(leaf.clone())),
            ];
            let source = SceneSource::from_nodes(vec![parent_key], nodes).unwrap();
            IncrementalScene::build(source, DocumentRevision(1), &clock)
                .unwrap()
                .0
        };
        let mut scene = build(kind(parent, 0.1, true, FrameClipInput::None));
        for (x, visible) in [(7.7, true), (0.1, false), (3.3, true)] {
            let next = kind(parent, x, visible, FrameClipInput::Bounds);
            let edit = SourceEdit::upsert(parent_key, parent_node(next.clone()));
            scene
                .update(DocumentRevision(2), &[edit], &SceneDirtySet::new(), &clock)
                .unwrap();
            assert_eq!(
                scene.snapshot().semantic_hash(),
                build(next).snapshot().semantic_hash()
            );
        }
    }
}
