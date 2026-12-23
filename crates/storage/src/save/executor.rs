//! 저장 단계 실행기 (V.5.3).
//!
//! SavePlan(V.5.1)을 고정된 단계 순서로 실행합니다:
//!
//! 1. optimistic base check(V.5.2) — 실패 시 아무 것도 쓰지 않습니다.
//! 2. dirty chunk 전부 기록(V.2.4 immutable write).
//! 3. 기록한 chunk를 **재읽기 전체 검증**(V.2.6).
//! 4. 새 manifest 파일 기록(V.4.4, content-addressed).
//!
//! current pointer 전환(V.5.4)은 [`commit`](super) 단계의 몫입니다. 여기까지의
//! 산출물은 전부 **새 파일 추가**뿐이므로, 어느 단계에서 실패해도 current
//! generation은 그대로 열립니다.

use std::fmt;
use std::path::Path;

use crate::chunk::store::{ChunkStore, ChunkStoreError};
use crate::generation::loader::LoadError;
use crate::hash::ContentHash;

use super::optimistic::{check_base_generation, BaseCheckError};
use super::plan::SavePlan;

/// 실행 단계.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveStage {
    /// optimistic base check.
    BaseCheck,
    /// index번째 dirty chunk 기록.
    ChunkWrite {
        /// dirty chunk index.
        index: usize,
    },
    /// index번째 dirty chunk 재읽기 검증.
    ChunkVerify {
        /// dirty chunk index.
        index: usize,
    },
    /// manifest 파일 기록.
    ManifestWrite,
}

impl fmt::Display for SaveStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveStage::BaseCheck => f.write_str("base-check"),
            SaveStage::ChunkWrite { index } => write!(f, "chunk-write[{index}]"),
            SaveStage::ChunkVerify { index } => write!(f, "chunk-verify[{index}]"),
            SaveStage::ManifestWrite => f.write_str("manifest-write"),
        }
    }
}

/// 각 단계 직전에 호출되는 관찰자. `Err`는 그 지점의 강제 중단을 모사합니다.
pub trait SaveObserver {
    /// `stage` 실행 직전 호출됩니다.
    fn before(&mut self, stage: &SaveStage) -> std::io::Result<()>;

    /// `op`(ChunkWrite/ManifestWrite)가 수행하는 atomic write의 내부 단계
    /// (temp 생성·기록·flush·fsync·rename·dir sync) 직전 호출됩니다(V.5.6
    /// fault matrix용). 기본 구현은 통과입니다.
    fn before_file_stage(
        &mut self,
        op: &SaveStage,
        stage: crate::atomic_file::WriteStage,
    ) -> std::io::Result<()> {
        let _ = (op, stage);
        Ok(())
    }
}

/// [`SaveObserver::before_file_stage`]를 atomic write 관찰자로 잇는 adapter.
struct FileStageAdapter<'a> {
    op: SaveStage,
    observer: &'a mut dyn SaveObserver,
}

impl crate::atomic_file::WriteObserver for FileStageAdapter<'_> {
    fn before(&mut self, stage: crate::atomic_file::WriteStage) -> std::io::Result<()> {
        self.observer.before_file_stage(&self.op, stage)
    }
}

/// 아무 것도 주입하지 않는 기본 관찰자.
#[derive(Debug, Default)]
pub struct NoopSaveObserver;

impl SaveObserver for NoopSaveObserver {
    fn before(&mut self, _stage: &SaveStage) -> std::io::Result<()> {
        Ok(())
    }
}

/// 실행기 오류.
#[derive(Debug)]
pub enum SaveExecError {
    /// optimistic check 실패(V.5.2) — 아무 것도 쓰지 않았습니다.
    BaseCheck(BaseCheckError),
    /// chunk 기록·재읽기 검증 실패.
    Chunk(ChunkStoreError),
    /// manifest 기록 실패.
    Manifest(LoadError),
    /// 주입된 중단(관찰자).
    Aborted {
        /// 중단된 단계.
        stage: SaveStage,
        /// 원인.
        source: std::io::Error,
    },
}

impl fmt::Display for SaveExecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveExecError::BaseCheck(e) => write!(f, "base check 실패: {e}"),
            SaveExecError::Chunk(e) => write!(f, "chunk 단계 실패: {e}"),
            SaveExecError::Manifest(e) => write!(f, "manifest 기록 실패: {e}"),
            SaveExecError::Aborted { stage, source } => {
                write!(f, "{stage} 단계에서 중단: {source}")
            }
        }
    }
}

impl std::error::Error for SaveExecError {}

impl From<BaseCheckError> for SaveExecError {
    fn from(e: BaseCheckError) -> SaveExecError {
        SaveExecError::BaseCheck(e)
    }
}

impl From<ChunkStoreError> for SaveExecError {
    fn from(e: ChunkStoreError) -> SaveExecError {
        SaveExecError::Chunk(e)
    }
}

/// prepare 결과: pointer 전환(V.5.4)에 필요한 새 manifest hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedSave {
    /// 기록된 새 manifest의 content hash.
    pub manifest_hash: ContentHash,
}

/// 저장을 준비합니다: base check → dirty chunk 기록 → 재읽기 검증 → manifest 기록.
///
/// current pointer는 건드리지 않습니다. 실패 시 지금까지의 산출물(새 chunk·manifest
/// 파일)은 남을 수 있으나 어떤 것도 current generation에 연결되지 않습니다 —
/// current는 계속 이전 세대로 열립니다. orphan 정리는 GC(V.7) 소관입니다.
pub fn prepare_save(
    root: &Path,
    plan: &SavePlan,
    observer: &mut dyn SaveObserver,
) -> Result<PreparedSave, SaveExecError> {
    let abort = |stage: SaveStage, source: std::io::Error| SaveExecError::Aborted { stage, source };

    observer
        .before(&SaveStage::BaseCheck)
        .map_err(|e| abort(SaveStage::BaseCheck, e))?;
    check_base_generation(root, plan)?;

    let store = ChunkStore::new(root);
    for (index, write) in plan.dirty_chunks.iter().enumerate() {
        let stage = SaveStage::ChunkWrite { index };
        observer
            .before(&stage)
            .map_err(|e| abort(stage.clone(), e))?;
        let mut adapter = FileStageAdapter {
            op: stage,
            observer,
        };
        store.write_chunk_observed(write.kind, &write.payload, &mut adapter)?;
    }

    // 기록 직후 재읽기 전체 검증(V.2.6): envelope·length·hash.
    for (index, write) in plan.dirty_chunks.iter().enumerate() {
        let stage = SaveStage::ChunkVerify { index };
        observer.before(&stage).map_err(|e| abort(stage, e))?;
        let hash = ContentHash::compute(&write.payload);
        let read_back = store.read_chunk(&hash, write.kind)?;
        debug_assert_eq!(read_back, write.payload);
    }

    observer
        .before(&SaveStage::ManifestWrite)
        .map_err(|e| abort(SaveStage::ManifestWrite, e))?;
    let mut adapter = FileStageAdapter {
        op: SaveStage::ManifestWrite,
        observer,
    };
    let manifest_hash =
        crate::generation::loader::write_manifest_file_observed(root, &plan.manifest, &mut adapter)
            .map_err(SaveExecError::Manifest)?;

    Ok(PreparedSave { manifest_hash })
}
