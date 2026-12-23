//! `SavePlan` (V.5.1).
//!
//! 한 번의 저장이 수행할 일을 **실행 전에** 완전히 기술합니다: base generation,
//! target generation, 기록할 dirty chunk들, 새 manifest. 동일한 문서 상태에서는
//! 항상 동일한 SavePlan이 나옵니다(결정론).

use std::fmt;

use stellar_core_types::ids::StableId;

use crate::chunk::planner::{plan_chunk_writes, LogicalChunkState, PlanError, PlannedWrite};
use crate::generation::loader::LoadedGeneration;
use crate::generation::manifest::{GenerationManifest, ManifestError};
use crate::hash::ContentHash;

/// SavePlan 생성 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SavePlanError {
    /// chunk write 계획 실패(V.3.3).
    Plan(PlanError),
    /// 새 manifest 검증 실패(V.4.1).
    Manifest(ManifestError),
}

impl fmt::Display for SavePlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SavePlanError::Plan(e) => write!(f, "chunk 계획 실패: {e}"),
            SavePlanError::Manifest(e) => write!(f, "manifest 검증 실패: {e}"),
        }
    }
}

impl std::error::Error for SavePlanError {}

impl From<PlanError> for SavePlanError {
    fn from(e: PlanError) -> SavePlanError {
        SavePlanError::Plan(e)
    }
}

impl From<ManifestError> for SavePlanError {
    fn from(e: ManifestError) -> SavePlanError {
        SavePlanError::Manifest(e)
    }
}

/// 한 번의 저장 계획.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavePlan {
    /// base generation number. 첫 저장은 `None`.
    pub base_generation: Option<u64>,
    /// base generation manifest hash. 첫 저장은 `None`.
    /// optimistic check(V.5.2)가 current pointer와 비교하는 값입니다.
    pub base_manifest_hash: Option<ContentHash>,
    /// target generation number(base+1, 첫 저장은 1).
    pub target_generation: u64,
    /// 실제로 기록해야 하는 dirty chunk들.
    pub dirty_chunks: Vec<PlannedWrite>,
    /// 새 generation manifest(검증 완료).
    pub manifest: GenerationManifest,
}

/// 문서 상태로부터 SavePlan을 만듭니다.
///
/// - `base`: 열려 있는 base generation. 첫 저장은 `None`.
/// - `current_chunks`: 저장 시점의 모든 logical chunk 상태(V.3.3).
/// - `root_document_ids`: 새 세대의 root document 목록.
///
/// schema version은 base를 따르거나 첫 저장 인자로 받습니다.
pub fn build_save_plan(
    base: Option<&LoadedGeneration>,
    project_id: StableId,
    schema_version: u32,
    current_chunks: &[LogicalChunkState],
    root_document_ids: Vec<StableId>,
) -> Result<SavePlan, SavePlanError> {
    let base_pointers = base.map_or(&[][..], |b| &b.manifest.chunk_pointers);
    let chunk_plan = plan_chunk_writes(base_pointers, current_chunks)?;

    let base_generation = base.map(|b| b.manifest.generation);
    let target_generation = base_generation.map_or(1, |g| g + 1);

    let manifest = GenerationManifest {
        generation: target_generation,
        parent_generation: base_generation,
        project_id,
        schema_version,
        chunk_pointers: chunk_plan.pointers,
        root_document_ids,
    };
    manifest.validate()?;

    Ok(SavePlan {
        base_generation,
        base_manifest_hash: base.map(|b| b.manifest_hash),
        target_generation,
        dirty_chunks: chunk_plan.writes,
        manifest,
    })
}
