//! 외부 변경 반영 상태 (XIII.3).
//!
//! 기술 아키텍처 22.5: 로컬 변경이 있는 창에 외부의 새 generation이 오면 `LoadedBase / CurrentMemory /
//! ExternalDisk` 세 snapshot을 비교해 reconciliation해야 합니다. 이 모듈은 그 비교 입력을 **보존**하는
//! 상태를 정의합니다(XIII.3.2).
//!
//! - [`DiskSnapshot`]: 디스크의 완성된 generation(V.4.4 검증 통과)과 manifest hash. generation 파일은
//!   content-addressed·불변이므로 hash와 manifest로 보존되며, GC(V.7)가 지우지 않도록
//!   [`ExternalChangePending::retained_manifests`]를 보존 목록에 넣습니다.
//! - [`MemorySnapshot`]: 창의 현재 메모리 문서 상태를 저장소 관점(logical chunk 상태)으로 캡처한
//!   불변 snapshot. hash는 이 상태를 base 위에 저장하면 만들어질 manifest의 content hash입니다(같은
//!   상태 → 같은 hash).
//! - [`ExternalChangePending`]: 세 snapshot을 함께 보존한 대기 상태. 세 hash는
//!   [`ExternalChangePending::hashes`]로 기록합니다.
//!
//! 대기 중 자동 저장 중지(XIII.3.3): Semantic Reconciliation(XIII.3.4) 전에는 대기 상태에서
//! [`WindowExternalState::autosave_gate`]가 `Suspended`이고, 저장 경로
//! ([`WindowExternalState::run_guarded_save`])는 아무 파일도 쓰지 않고 거부합니다. 셸에는 해결 선택지가
//! 없는 읽기 전용 alert([`ExternalChangeAlert`])만 한 번 돌려줍니다. 어느 쪽 버전으로도 자동 overwrite하지
//! 않으므로 대기 중 current pointer는 바뀌지 않습니다.
//!
//! 로컬 변경이 없는 창의 자동 reload(XIII.3.1)는 [`crate::window_session`]이 이 상태 위에서 실행하고
//! ([`WindowExternalState::adopt_reloaded`]), reconciliation(XIII.3.4)은 이후 연결합니다.
//!
//! agent lock(XIII.3.5): 잠금된 agent subtree와 외부 변경의 충돌 정책은 로드맵 Phase R3에서 연결합니다.
//! 초기 릴리스에는 agent lock 상태·feature가 **없으며**, 대기 상태는 위 세 snapshot만 보존하고 외부 변경
//! 판단은 agent 잠금을 참고하지 않습니다(테스트가 상태 구조와 crate 소스·feature 목록으로 확인).

/// 텍스트 원본 프로젝트의 열기·저장·외부 변경 반영과 깨진 원본 진단 (V.10.6·UX.4.4).
pub mod source;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use stellar_core_types::ids::StableId;
use stellar_storage::chunk::planner::LogicalChunkState;
use stellar_storage::generation::loader::{verify_generation, LoadError, LoadedGeneration};
use stellar_storage::generation::manifest::GenerationManifest;
use stellar_storage::hash::ContentHash;
use stellar_storage::save::cancel::{run_save, CancelToken, SaveRunError};
use stellar_storage::save::commit::SavedGenerationState;
use stellar_storage::save::plan::{build_save_plan, SavePlan, SavePlanError};

use crate::document_io::serialize::SerializeError;

/// 디스크의 완성된 generation snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskSnapshot {
    /// manifest content hash(current pointer 값).
    pub manifest_hash: ContentHash,
    /// 검증된 manifest.
    pub manifest: GenerationManifest,
}

impl DiskSnapshot {
    /// hash의 generation을 검증해 snapshot으로 만듭니다(manifest·project id·chunk 존재).
    pub fn load(
        root: &Path,
        manifest_hash: &ContentHash,
        project_id: StableId,
    ) -> Result<DiskSnapshot, LoadError> {
        Ok(DiskSnapshot::from(verify_generation(
            root,
            manifest_hash,
            project_id,
        )?))
    }

    /// generation number.
    pub fn generation(&self) -> u64 {
        self.manifest.generation
    }
}

impl From<LoadedGeneration> for DiskSnapshot {
    fn from(loaded: LoadedGeneration) -> DiskSnapshot {
        DiskSnapshot {
            manifest_hash: loaded.manifest_hash,
            manifest: loaded.manifest,
        }
    }
}

/// 창의 메모리 문서 상태 snapshot(불변).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySnapshot {
    hash: ContentHash,
    schema_version: u32,
    chunks: Arc<[LogicalChunkState]>,
    root_document_ids: Arc<[StableId]>,
}

impl MemorySnapshot {
    /// base generation 위의 메모리 상태(logical chunk 상태 전체)를 캡처합니다.
    ///
    /// hash는 이 상태로 만든 SavePlan(V.5.1)의 manifest content hash입니다. 저장 계획과 같은 규칙을
    /// 쓰므로 같은 상태는 항상 같은 hash가 됩니다.
    pub fn capture(
        base: &DiskSnapshot,
        chunks: Vec<LogicalChunkState>,
        root_document_ids: Vec<StableId>,
    ) -> Result<MemorySnapshot, SnapshotError> {
        let loaded = LoadedGeneration {
            manifest_hash: base.manifest_hash,
            manifest: base.manifest.clone(),
        };
        let plan = build_save_plan(
            Some(&loaded),
            base.manifest.project_id,
            base.manifest.schema_version,
            &chunks,
            root_document_ids.clone(),
        )
        .map_err(SnapshotError::Plan)?;
        let (_, hash) = plan
            .manifest
            .encode_with_hash()
            .map_err(|e| SnapshotError::Plan(SavePlanError::Manifest(e)))?;
        Ok(MemorySnapshot {
            hash,
            schema_version: base.manifest.schema_version,
            chunks: chunks.into(),
            root_document_ids: root_document_ids.into(),
        })
    }

    /// snapshot hash.
    pub fn hash(&self) -> ContentHash {
        self.hash
    }

    /// 문서 schema version.
    pub fn schema_version(&self) -> u32 {
        self.schema_version
    }

    /// logical chunk 상태(불변 공유).
    pub fn chunks(&self) -> &[LogicalChunkState] {
        &self.chunks
    }

    /// root document 목록.
    pub fn root_document_ids(&self) -> &[StableId] {
        &self.root_document_ids
    }
}

/// snapshot 생성 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotError {
    /// 메모리 상태로 저장 계획을 만들 수 없음.
    Plan(SavePlanError),
    /// 메모리 문서를 직렬화할 수 없음(편집 중 불변식 위반 등).
    Serialize(SerializeError),
}

impl std::fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SnapshotError::Plan(e) => write!(f, "메모리 snapshot을 만들 수 없습니다: {e}"),
            SnapshotError::Serialize(e) => {
                write!(f, "메모리 문서를 직렬화할 수 없습니다: {e}")
            }
        }
    }
}

impl std::error::Error for SnapshotError {}

/// 세 snapshot의 hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotHashes {
    /// 창이 연(또는 마지막으로 저장한) generation.
    pub loaded_base: ContentHash,
    /// 창의 메모리 상태.
    pub current_memory: ContentHash,
    /// 외부 writer가 만든 새 generation.
    pub external_disk: ContentHash,
}

/// 외부 변경 대기 상태: 세 snapshot을 보존합니다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalChangePending {
    /// 창의 base generation.
    pub loaded_base: DiskSnapshot,
    /// 창의 메모리 상태.
    pub current_memory: MemorySnapshot,
    /// 외부의 새 generation.
    pub external_disk: DiskSnapshot,
}

impl ExternalChangePending {
    /// 세 snapshot hash.
    pub fn hashes(&self) -> SnapshotHashes {
        SnapshotHashes {
            loaded_base: self.loaded_base.manifest_hash,
            current_memory: self.current_memory.hash(),
            external_disk: self.external_disk.manifest_hash,
        }
    }

    /// GC가 지우면 안 되는 디스크 generation(base, external).
    pub fn retained_manifests(&self) -> [ContentHash; 2] {
        [
            self.loaded_base.manifest_hash,
            self.external_disk.manifest_hash,
        ]
    }
}

/// 창의 디스크 동기 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowDiskState {
    /// 로컬 미저장 변경 없음.
    Clean {
        /// base generation.
        base: DiskSnapshot,
    },
    /// 로컬 미저장 변경 있음.
    Dirty {
        /// base generation.
        base: DiskSnapshot,
    },
    /// 외부 변경 대기(세 snapshot 보존).
    ExternalChangePending(Box<ExternalChangePending>),
}

/// 외부 generation을 받은 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalChangeDecision {
    /// 로컬 변경이 없음: 새 generation으로 reload할 수 있음(실행은 XIII.3.1
    /// [`crate::window_session::WindowDocumentSession::on_external_generation`]).
    CleanWindow {
        /// 외부의 새 generation.
        external: DiskSnapshot,
    },
    /// 로컬 변경이 있어 세 snapshot을 보존한 대기 상태가 됨(또는 대기 중인 외부 generation 갱신).
    Pending(SnapshotHashes),
    /// 창의 base와 같은 generation(변화 없음).
    Unchanged,
}

/// 외부 변경 처리 실패.
#[derive(Debug)]
pub enum ExternalChangeError {
    /// 외부 generation 검증 실패(미완성·손상 — 상태를 바꾸지 않음).
    Load(LoadError),
    /// 메모리 snapshot 캡처 실패(상태를 바꾸지 않음).
    Snapshot(SnapshotError),
}

impl std::fmt::Display for ExternalChangeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExternalChangeError::Load(e) => write!(f, "외부 generation을 열 수 없습니다: {e}"),
            ExternalChangeError::Snapshot(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ExternalChangeError {}

/// 창 하나의 외부 변경 상태 기계.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowExternalState {
    root: PathBuf,
    project_id: StableId,
    state: WindowDiskState,
    /// 아직 셸에 전달하지 않은 alert가 있는지.
    alert_due: bool,
}

/// 자동 저장 허용 여부.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutosaveGate {
    /// 자동 저장 가능.
    Allowed,
    /// 외부 변경 대기 중이라 자동 저장 중지.
    Suspended,
}

/// 외부 변경 대기 alert. 해결 선택지가 없는 읽기 전용 알림입니다(reconciliation은 XIII.3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExternalChangeAlert {
    /// 보존된 세 snapshot hash.
    pub hashes: SnapshotHashes,
    /// 읽기 전용 알림(항상 `true`): 셸은 저장·덮어쓰기 선택지를 제공하지 않습니다.
    pub read_only: bool,
}

/// 저장 거부·실패.
#[derive(Debug)]
pub enum GuardedSaveError {
    /// 외부 변경 대기 중이라 저장하지 않음(파일을 쓰지 않음).
    ExternalChangePending(SnapshotHashes),
    /// 저장 파이프라인 실패(V.5).
    Save(SaveRunError),
}

impl std::fmt::Display for GuardedSaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GuardedSaveError::ExternalChangePending(_) => {
                f.write_str("외부 변경 대기 중에는 저장하지 않습니다(자동 덮어쓰기 금지)")
            }
            GuardedSaveError::Save(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for GuardedSaveError {}

impl WindowExternalState {
    /// 연 generation을 base로 clean 상태에서 시작합니다.
    pub fn open(root: &Path, base: DiskSnapshot) -> WindowExternalState {
        WindowExternalState {
            root: root.to_path_buf(),
            project_id: base.manifest.project_id,
            state: WindowDiskState::Clean { base },
            alert_due: false,
        }
    }

    /// 현재 상태.
    pub fn state(&self) -> &WindowDiskState {
        &self.state
    }

    /// 대기 상태이면 그 내용.
    pub fn pending(&self) -> Option<&ExternalChangePending> {
        match &self.state {
            WindowDiskState::ExternalChangePending(pending) => Some(pending),
            _ => None,
        }
    }

    /// 창의 base generation(대기 중이면 보존된 LoadedBase).
    pub fn base(&self) -> &DiskSnapshot {
        match &self.state {
            WindowDiskState::Clean { base } | WindowDiskState::Dirty { base } => base,
            WindowDiskState::ExternalChangePending(pending) => &pending.loaded_base,
        }
    }

    /// 로컬 편집이 생겼음을 기록합니다(clean → dirty). 대기 중이면 그대로입니다.
    pub fn mark_dirty(&mut self) {
        if let WindowDiskState::Clean { base } = &self.state {
            self.state = WindowDiskState::Dirty { base: base.clone() };
        }
    }

    /// 저장 성공 뒤 새 base로 clean 상태가 됩니다. 대기 중에는 바꾸지 않습니다(대기 해소는
    /// reconciliation 몫).
    pub fn mark_saved(&mut self, base: DiskSnapshot) -> bool {
        if self.pending().is_some() {
            return false;
        }
        self.state = WindowDiskState::Clean { base };
        true
    }

    /// clean 창이 외부의 새 generation을 다시 불러온 뒤 그 generation을 base로 삼습니다(XIII.3.1).
    ///
    /// 로컬 미저장 변경이 있거나(dirty) 대기 중이면 바꾸지 않고 `false`입니다. 로컬 변경을 버리는
    /// reload는 이 경로로 할 수 없습니다.
    pub fn adopt_reloaded(&mut self, external: DiskSnapshot) -> bool {
        if !matches!(self.state, WindowDiskState::Clean { .. }) {
            return false;
        }
        self.state = WindowDiskState::Clean { base: external };
        true
    }

    /// 외부의 새 generation(XIII.2.5 `ExternalChange::Generation`)을 받습니다.
    ///
    /// - 로컬 변경이 없으면 `CleanWindow`(reload는 호출자가 XIII.3.1로 실행, 상태는 그대로).
    /// - 로컬 변경이 있으면 `capture_memory`로 현재 메모리 snapshot을 캡처해 세 snapshot을 보존한
    ///   `ExternalChangePending`으로 전환합니다. 이미 대기 중이면 ExternalDisk만 최신으로 바꾸고
    ///   LoadedBase는 유지합니다(메모리 snapshot은 새로 캡처).
    /// - 외부 generation이 검증되지 않거나 캡처가 실패하면 상태를 바꾸지 않고 오류입니다.
    pub fn on_external_generation(
        &mut self,
        manifest_hash: &ContentHash,
        capture_memory: impl FnOnce(&DiskSnapshot) -> Result<MemorySnapshot, SnapshotError>,
    ) -> Result<ExternalChangeDecision, ExternalChangeError> {
        if self.base().manifest_hash == *manifest_hash {
            return Ok(ExternalChangeDecision::Unchanged);
        }
        let external = DiskSnapshot::load(&self.root, manifest_hash, self.project_id)
            .map_err(ExternalChangeError::Load)?;
        if matches!(self.state, WindowDiskState::Clean { .. }) {
            return Ok(ExternalChangeDecision::CleanWindow { external });
        }
        let loaded_base = self.base().clone();
        let current_memory = capture_memory(&loaded_base).map_err(ExternalChangeError::Snapshot)?;
        let pending = ExternalChangePending {
            loaded_base,
            current_memory,
            external_disk: external,
        };
        let hashes = pending.hashes();
        // 새 외부 generation(새 정보)일 때만 alert를 다시 냅니다.
        let previous_external = self.pending().map(|p| p.external_disk.manifest_hash);
        if previous_external != Some(hashes.external_disk) {
            self.alert_due = true;
        }
        self.state = WindowDiskState::ExternalChangePending(Box::new(pending));
        Ok(ExternalChangeDecision::Pending(hashes))
    }

    /// 자동 저장 허용 여부. 외부 변경 대기 중이면 `Suspended`입니다.
    pub fn autosave_gate(&self) -> AutosaveGate {
        if self.pending().is_some() {
            AutosaveGate::Suspended
        } else {
            AutosaveGate::Allowed
        }
    }

    /// 셸에 보낼 읽기 전용 alert를 꺼냅니다. 같은 대기 상태에서는 한 번만 나옵니다.
    pub fn take_alert(&mut self) -> Option<ExternalChangeAlert> {
        if !self.alert_due {
            return None;
        }
        let hashes = self.pending()?.hashes();
        self.alert_due = false;
        Some(ExternalChangeAlert {
            hashes,
            read_only: true,
        })
    }

    /// 저장 경로: 대기 중이면 아무 파일도 쓰지 않고 거부하고, 아니면 저장 파이프라인(V.5)을 실행해
    /// 성공 시 새 base로 clean 상태가 됩니다.
    pub fn run_guarded_save(
        &mut self,
        plan: &SavePlan,
        memory: &mut SavedGenerationState,
        cancel: &CancelToken,
    ) -> Result<(), GuardedSaveError> {
        if let Some(pending) = self.pending() {
            return Err(GuardedSaveError::ExternalChangePending(pending.hashes()));
        }
        run_save(&self.root, plan, memory, cancel).map_err(GuardedSaveError::Save)?;
        if let Some((_, hash)) = memory.saved() {
            if let Ok(base) = DiskSnapshot::load(&self.root, &hash, self.project_id) {
                self.mark_saved(base);
            }
        }
        Ok(())
    }
}
