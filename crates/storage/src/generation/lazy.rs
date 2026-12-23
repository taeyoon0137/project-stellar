//! 지연 로딩 loader (V.6.6).
//!
//! 프로젝트 열기에서 **DocumentManifest chunk까지만** 먼저 읽고, ViewTree
//! subtree chunk는 **요청 시** 읽습니다. 비활성 view의 chunk 파일에는 읽기
//! I/O가 발생하지 않습니다.
//!
//! 계측: 모든 chunk payload 읽기는 이 모듈의 단일 경로
//! ([`LazyGeneration::read_chunk_payload`])를 지나며, [`ChunkReadRecorder`]가
//! 파일 읽기 직전에 호출됩니다. 테스트는 recorder로 "어떤 chunk 파일이
//! 읽혔는가"를 검증합니다.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use stellar_core_types::ids::StableId;

use crate::chunk::id::ChunkId;
use crate::chunk::kinds::KIND_DOCUMENT_MANIFEST;
use crate::chunk::pointer::ChunkPointer;
use crate::chunk::store::{ChunkStore, ChunkStoreError};

use super::loader::{load_current_generation, LoadError, LoadedGeneration};

/// chunk 파일 읽기 직전에 호출되는 계측 recorder.
pub trait ChunkReadRecorder {
    /// `pointer`의 chunk 파일을 읽기 직전 호출됩니다.
    fn on_read(&mut self, pointer: &ChunkPointer);
}

/// 계측하지 않는 기본 recorder.
#[derive(Debug, Default)]
pub struct NoopRecorder;

impl ChunkReadRecorder for NoopRecorder {
    fn on_read(&mut self, _pointer: &ChunkPointer) {}
}

/// lazy 로딩 오류.
#[derive(Debug)]
pub enum LazyLoadError {
    /// 열기(구조 검증) 실패.
    Load(LoadError),
    /// chunk 읽기 실패.
    Chunk(ChunkStoreError),
    /// 요청한 ChunkId가 manifest에 없습니다.
    UnknownChunkId {
        /// 요청 id.
        chunk_id: ChunkId,
    },
}

impl std::fmt::Display for LazyLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LazyLoadError::Load(e) => write!(f, "열기 실패: {e}"),
            LazyLoadError::Chunk(e) => write!(f, "chunk 읽기 실패: {e}"),
            LazyLoadError::UnknownChunkId { chunk_id } => {
                write!(f, "manifest에 없는 ChunkId입니다: {chunk_id}")
            }
        }
    }
}

impl std::error::Error for LazyLoadError {}

impl From<LoadError> for LazyLoadError {
    fn from(e: LoadError) -> LazyLoadError {
        LazyLoadError::Load(e)
    }
}

impl From<ChunkStoreError> for LazyLoadError {
    fn from(e: ChunkStoreError) -> LazyLoadError {
        LazyLoadError::Chunk(e)
    }
}

/// 지연 로딩된 generation.
#[derive(Debug)]
pub struct LazyGeneration {
    root: PathBuf,
    loaded: LoadedGeneration,
    by_id: BTreeMap<ChunkId, ChunkPointer>,
    /// 열기 시점에 미리 읽은 DocumentManifest payload들(chunk_id 순).
    document_manifests: Vec<(ChunkId, Vec<u8>)>,
}

impl LazyGeneration {
    /// 프로젝트를 엽니다: 구조 검증(V.4.4, 존재 확인만) 후 **DocumentManifest
    /// kind chunk만** payload를 읽습니다. 다른 kind는 읽지 않습니다.
    pub fn open(
        root: &Path,
        expected_project_id: StableId,
        recorder: &mut dyn ChunkReadRecorder,
    ) -> Result<LazyGeneration, LazyLoadError> {
        let loaded = load_current_generation(root, expected_project_id)?;
        let by_id: BTreeMap<ChunkId, ChunkPointer> = loaded
            .manifest
            .chunk_pointers
            .iter()
            .map(|p| (p.chunk_id, *p))
            .collect();

        let store = ChunkStore::new(root);
        let mut document_manifests = Vec::new();
        for pointer in loaded.manifest.chunk_pointers.iter() {
            if pointer.kind != KIND_DOCUMENT_MANIFEST {
                continue;
            }
            recorder.on_read(pointer);
            let payload = store.read_chunk(&pointer.content_hash, pointer.kind)?;
            document_manifests.push((pointer.chunk_id, payload));
        }

        Ok(LazyGeneration {
            root: root.to_path_buf(),
            loaded,
            by_id,
            document_manifests,
        })
    }

    /// 열기 시점에 읽은 DocumentManifest payload들.
    pub fn document_manifests(&self) -> &[(ChunkId, Vec<u8>)] {
        &self.document_manifests
    }

    /// document payload와 그 encoding을 지정하는 저장 pointer를 함께 읽습니다.
    pub fn document_manifest_records(&self) -> impl Iterator<Item = (ChunkPointer, &[u8])> {
        self.document_manifests
            .iter()
            .map(|(id, bytes)| (self.by_id[id], bytes.as_slice()))
    }

    /// 열린 manifest.
    pub fn manifest(&self) -> &crate::generation::manifest::GenerationManifest {
        &self.loaded.manifest
    }

    /// 지연 읽기를 마친 호출자에게 검증된 manifest와 그 hash의 소유권을 넘깁니다.
    pub fn into_loaded(self) -> LoadedGeneration {
        self.loaded
    }

    /// 요청 시 chunk payload를 읽습니다(전체 검증, V.2.6).
    ///
    /// 모든 lazy 읽기는 이 경로를 지나므로 recorder가 실제 파일 읽기와 1:1로
    /// 대응합니다.
    pub fn read_chunk_payload(
        &self,
        chunk_id: ChunkId,
        recorder: &mut dyn ChunkReadRecorder,
    ) -> Result<Vec<u8>, LazyLoadError> {
        let pointer = self
            .by_id
            .get(&chunk_id)
            .ok_or(LazyLoadError::UnknownChunkId { chunk_id })?;
        recorder.on_read(pointer);
        let store = ChunkStore::new(&self.root);
        Ok(store.read_chunk(&pointer.content_hash, pointer.kind)?)
    }
}
