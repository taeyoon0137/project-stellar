//! 초기 chunk kind 정의 (V.6.1).
//!
//! kind code 숫자 값은 저장 포맷의 일부이므로 golden test로 고정합니다.
//! required bit(V.2.7)는 "이 kind를 모르는 reader가 문서를 잘못 해석하게 되는가"
//! 기준으로 부여합니다:
//!
//! - required: ProjectMetadata, DocumentManifest, ViewTree, ComponentLibrary,
//!   TokenSet, ContextSet — 문서 구조·의미 해석에 필수.
//! - optional: AssetMetadata — 없이도 문서 구조를 안전하게 열 수 있는 부가 정보.
//!
//! ContextSet(`context-set`)은 IX.12.1이 예약하고 ADR-0099가 형식을 정한 번호를 ADR-0114가 이 표에 등록했습니다.
//! 번호와 이름은 core-types 예약 상수(`reserved::context`) 그대로입니다.

use super::envelope::ChunkKindCode;
use super::kind_registry::{ChunkKindRegistry, KindRegistryError};

/// 프로젝트 메타데이터 chunk.
pub const KIND_PROJECT_METADATA: ChunkKindCode = ChunkKindCode::required(1);

/// 문서 목록/구조 manifest chunk.
pub const KIND_DOCUMENT_MANIFEST: ChunkKindCode = ChunkKindCode::required(2);

/// View subtree 트리 chunk.
pub const KIND_VIEW_TREE: ChunkKindCode = ChunkKindCode::required(3);

/// 컴포넌트 라이브러리 chunk.
pub const KIND_COMPONENT_LIBRARY: ChunkKindCode = ChunkKindCode::required(4);

/// 디자인 토큰 집합 chunk.
pub const KIND_TOKEN_SET: ChunkKindCode = ChunkKindCode::required(5);

/// asset 메타데이터 chunk(원본 파일은 `assets/`).
pub const KIND_ASSET_METADATA: ChunkKindCode = ChunkKindCode::optional(6);

/// 문서 Component Context chunk(IX.12.1 예약, ADR-0099 결정 2, ADR-0114 결정 4).
pub const KIND_CONTEXT_SET: ChunkKindCode =
    ChunkKindCode(stellar_core_types::reserved::context::CHUNK_KIND_CONTEXT_SET);

/// (code, 이름) 초기 kind 목록.
pub const INITIAL_KINDS: [(ChunkKindCode, &str); 7] = [
    (KIND_PROJECT_METADATA, "project-metadata"),
    (KIND_DOCUMENT_MANIFEST, "document-manifest"),
    (KIND_VIEW_TREE, "view-tree"),
    (KIND_COMPONENT_LIBRARY, "component-library"),
    (KIND_TOKEN_SET, "token-set"),
    (KIND_ASSET_METADATA, "asset-metadata"),
    (
        KIND_CONTEXT_SET,
        stellar_core_types::reserved::context::CHUNK_KIND_CONTEXT_SET_NAME,
    ),
];

/// 초기 kind가 전부 등록된 registry를 만듭니다.
pub fn initial_kind_registry() -> Result<ChunkKindRegistry, KindRegistryError> {
    let mut registry = ChunkKindRegistry::new();
    for (code, name) in INITIAL_KINDS {
        registry.register(code, name)?;
    }
    Ok(registry)
}
