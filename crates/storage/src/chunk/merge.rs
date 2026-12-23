//! 작은 인접 chunk 병합 planner (V.6.5).
//!
//! split planner(V.6.4)는 저장 경로에서 이전 layout의 chunk root를 유지하고 병합하지
//! 않습니다. 편집으로 작아진 chunk는 이 planner가 **idle 작업에서만** 합칩니다.
//!
//! ## 병합 기준
//!
//! - **인접**: chunk tree의 부모–자식 관계입니다. chunk는 root 하나를 가진 연결된
//!   subtree라서, 같은 부모 아래 형제 chunk는 각자 부모 chunk로 흡수되는 방식으로만
//!   합쳐집니다.
//! - **작음**: 별도 수치를 두지 않고 승인 임계치(ADR-0012)로 판정합니다. 자식 chunk를
//!   부모 chunk에 흡수한 결과 payload가 `≤ threshold`일 때만 병합합니다. 결과가
//!   임계치를 넘지 않으므로 다음 저장의 split이 곧바로 다시 나누지 않습니다
//!   (split/merge 진동 없음). 임계치를 넘는 chunk는 더 커지지 않습니다.
//! - **순서(결정론)**: chunk root의 입력 역순(깊은 chunk부터)으로 순회하며, 각 chunk를
//!   그 시점의 부모 chunk에 흡수할 수 있으면 흡수합니다. 흡수가 있었으면 바뀐 layout으로
//!   다시 순회하고, 더 흡수할 것이 없으면 멈춥니다. 결과 layout에서는 어떤 자식 chunk도
//!   부모에 흡수할 수 없습니다.
//!
//! ## 의미 보존
//!
//! 병합은 chunk root 집합만 바꿉니다. 노드, 부모, 순서, 노드 payload는 입력 그대로이며
//! 소속 chunk만 바뀝니다(§21.1: 분할·병합은 저장 최적화). 흡수된 chunk의 ChunkId는
//! [`MergePlan::remap_manifest`]로 살아 있는 chunk에 재매핑합니다(V.3.4).
//!
//! ## 저장과의 배타
//!
//! 병합은 [`GcScheduler`]의 idle 유지보수 guard를 잡은 동안에만 실행합니다(V.7.4 패턴).
//!
//! - 활성 저장이 있거나, idle threshold가 지나지 않았거나, GC·다른 병합이 실행 중이면
//!   시작하지 않습니다([`IdleMergeOutcome::NotStarted`]).
//! - 실행 중 저장이 시작되면 결과를 폐기합니다([`IdleMergeOutcome::Superseded`]). 저장을
//!   막거나 기다리게 하지 않습니다.
//! - 받아들인 계획은 이후 저장이 이전 layout(`plan.layout().split_roots()`)으로 씁니다.
//!   그 전에 [`MergePlan::check_base`]로 계획의 기준 layout이 현재 layout과 같은지
//!   확인하고, 다르면 버립니다.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::time::Instant;

use stellar_core_types::ids::StableId;

use crate::gc::scheduler::{GcGuard, GcScheduler};

use super::id::ChunkId;
use super::remap::{ChunkRemapManifest, RemapInsertError};
use super::split::{materialize_layout, ChunkLayout, SplitError, SplitPolicy, SplitTree};

/// 흡수되는 chunk 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkAbsorption {
    /// 흡수되어 사라지는 chunk의 root.
    pub chunk_root: StableId,
    /// 내용을 받는 살아 있는 chunk의 root(chain을 따라간 최종 대상).
    pub into: StableId,
}

/// 병합 계획.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergePlan {
    base_roots: BTreeSet<StableId>,
    absorbed: Vec<ChunkAbsorption>,
    layout: ChunkLayout,
}

/// 계획의 기준 layout이 현재 layout과 다릅니다(그 사이 저장이 layout을 바꿈).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaleMergePlan;

impl fmt::Display for StaleMergePlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("병합 계획의 기준 chunk layout이 현재 layout과 다릅니다")
    }
}

impl std::error::Error for StaleMergePlan {}

impl MergePlan {
    /// 계획을 만든 기준 layout의 chunk root(tree root 제외).
    pub fn base_roots(&self) -> &BTreeSet<StableId> {
        &self.base_roots
    }

    /// 흡수되는 chunk 목록(chunk root의 입력 순서).
    pub fn absorbed(&self) -> &[ChunkAbsorption] {
        &self.absorbed
    }

    /// 병합 후 layout.
    pub fn layout(&self) -> &ChunkLayout {
        &self.layout
    }

    /// 병합할 것이 없는지 여부.
    pub fn is_noop(&self) -> bool {
        self.absorbed.is_empty()
    }

    /// 현재 layout이 계획의 기준 layout과 같은지 확인합니다.
    pub fn check_base(&self, current_roots: &BTreeSet<StableId>) -> Result<(), StaleMergePlan> {
        if *current_roots == self.base_roots {
            Ok(())
        } else {
            Err(StaleMergePlan)
        }
    }

    /// 흡수된 chunk의 ChunkId를 살아 있는 chunk의 ChunkId로 재매핑하는 manifest를
    /// 만듭니다. `chunk_id_of`는 chunk root에서 논리 ChunkId를 유도하는 문서 계층의
    /// 규칙입니다.
    pub fn remap_manifest(
        &self,
        chunk_id_of: impl Fn(StableId) -> ChunkId,
    ) -> Result<ChunkRemapManifest, RemapInsertError> {
        let mut manifest = ChunkRemapManifest::new();
        for absorption in &self.absorbed {
            manifest.insert(
                chunk_id_of(absorption.chunk_root),
                chunk_id_of(absorption.into),
            )?;
        }
        Ok(manifest)
    }
}

/// layout을 한 번 순회하며 흡수할 (자식 root, 직접 부모 root)를 찾습니다.
fn merge_pass(
    layout: &ChunkLayout,
    policy: &SplitPolicy,
) -> Result<Vec<(StableId, StableId)>, SplitError> {
    let chunks = layout.chunks();
    let base = policy.cost.chunk_base_bytes;
    let ref_bytes = policy.cost.child_ref_bytes;
    let pos_of: BTreeMap<StableId, usize> = chunks
        .iter()
        .enumerate()
        .map(|(i, c)| (c.root, i))
        .collect();
    let mut size: Vec<u64> = chunks.iter().map(|c| c.payload_bytes).collect();
    let mut absorbed = Vec::new();
    // 부모 chunk는 root의 입력 순서가 앞서므로 역순 순회에서 아직 살아 있습니다.
    for pos in (1..chunks.len()).rev() {
        let Some(parent) = chunks[pos]
            .parent_chunk
            .and_then(|p| pos_of.get(&p).copied())
        else {
            continue;
        };
        // 부모 payload는 이 자식 참조를 포함하고(≥ ref), 자식 payload는 base를 포함하므로
        // 뺄셈이 underflow하지 않습니다.
        let merged = (size[parent] - ref_bytes)
            .checked_add(size[pos] - base)
            .ok_or(SplitError::SizeOverflow)?;
        if merged <= policy.threshold_bytes {
            size[parent] = merged;
            absorbed.push((chunks[pos].root, chunks[parent].root));
        }
    }
    Ok(absorbed)
}

/// 작은 인접 chunk의 병합을 계획합니다.
///
/// - `roots`: 현재 layout의 chunk root(tree root 제외). tree에 있는 의미 경계여야 합니다.
///
/// 병합 기준과 순서는 모듈 문서를 따릅니다. 같은 입력은 항상 같은 계획을 만듭니다.
pub fn plan_chunk_merges(
    tree: &SplitTree,
    policy: &SplitPolicy,
    roots: &BTreeSet<StableId>,
) -> Result<MergePlan, SplitError> {
    let mut layout = materialize_layout(tree, policy, roots)?;
    let mut direct: BTreeMap<StableId, StableId> = BTreeMap::new();
    loop {
        let pass = merge_pass(&layout, policy)?;
        if pass.is_empty() {
            break;
        }
        let mut current = layout.split_roots();
        for (child, parent) in pass {
            current.remove(&child);
            direct.insert(child, parent);
        }
        layout = materialize_layout(tree, policy, &current)?;
    }

    // 흡수 chain(c → p → g)을 최종 대상으로 펼칩니다. 대상은 항상 입력 순서가 앞선
    // chunk이므로 cycle이 없습니다.
    let resolve = |mut root: StableId| {
        while let Some(next) = direct.get(&root) {
            root = *next;
        }
        root
    };
    let mut absorbed: Vec<ChunkAbsorption> = direct
        .keys()
        .map(|&chunk_root| ChunkAbsorption {
            chunk_root,
            into: resolve(chunk_root),
        })
        .collect();
    absorbed.sort_by_key(|a| tree.index_of(a.chunk_root));

    Ok(MergePlan {
        base_roots: roots.clone(),
        absorbed,
        layout,
    })
}

/// idle 병합 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdleMergeOutcome {
    /// 저장 진행 중, idle threshold 전, 또는 GC·다른 병합 실행 중이라 시작하지 않았습니다.
    NotStarted,
    /// 실행 중 저장이 시작되어 결과를 폐기했습니다.
    Superseded,
    /// 저장과 겹치지 않고 끝난 계획(병합할 것이 없을 수도 있음).
    Ready(MergePlan),
}

/// idle 병합 실행 창. scheduler의 idle 유지보수 guard를 잡고 있습니다.
#[derive(Debug)]
pub struct IdleMergeWindow<'a> {
    guard: GcGuard<'a>,
}

/// idle 병합 창을 엽니다. 활성 저장 0, idle threshold 경과, GC·다른 병합 미실행일 때만
/// `Some`입니다.
pub fn begin_idle_merge(scheduler: &GcScheduler, now: Instant) -> Option<IdleMergeWindow<'_>> {
    scheduler
        .try_begin_gc(now)
        .map(|guard| IdleMergeWindow { guard })
}

impl IdleMergeWindow<'_> {
    /// 창 안에서 병합을 계획합니다.
    pub fn plan(
        &self,
        tree: &SplitTree,
        policy: &SplitPolicy,
        roots: &BTreeSet<StableId>,
    ) -> Result<MergePlan, SplitError> {
        plan_chunk_merges(tree, policy, roots)
    }

    /// 창을 닫고 계획을 확정합니다. 창이 열린 뒤 저장이 시작됐으면 폐기합니다.
    pub fn finish(self, plan: MergePlan) -> IdleMergeOutcome {
        if self.guard.save_started_since() {
            IdleMergeOutcome::Superseded
        } else {
            IdleMergeOutcome::Ready(plan)
        }
    }
}

/// idle 병합을 한 번 실행합니다(창 열기 → 계획 → 확정).
pub fn run_idle_merge(
    scheduler: &GcScheduler,
    now: Instant,
    tree: &SplitTree,
    policy: &SplitPolicy,
    roots: &BTreeSet<StableId>,
) -> Result<IdleMergeOutcome, SplitError> {
    let Some(window) = begin_idle_merge(scheduler, now) else {
        return Ok(IdleMergeOutcome::NotStarted);
    };
    let plan = window.plan(tree, policy, roots)?;
    Ok(window.finish(plan))
}
