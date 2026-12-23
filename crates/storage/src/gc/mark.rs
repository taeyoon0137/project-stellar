//! reachable content hash mark scanner (V.7.2).
//!
//! 보존 대상 manifest들(V.7.1 정책 결과)에서 도달 가능한 content hash를
//! 수집합니다. mark 집합은:
//!
//! - 보존 manifest 파일 자신의 hash.
//! - 각 manifest가 가리키는 모든 chunk pointer의 hash.
//!
//! chunk는 content-addressed로 세대 간 공유되므로, 어떤 보존 세대라도 참조하는
//! chunk는 mark됩니다 — 한 generation이 삭제 대상이어도 공유 chunk는 제거되지
//! 않습니다. sweep(V.7.3)은 mark되지 않은 파일만 다룹니다.

use std::collections::BTreeSet;
use std::path::Path;

use crate::generation::loader::{read_manifest_file, LoadError};
use crate::hash::ContentHash;

/// 보존 manifest들에서 도달 가능한 hash 집합을 만듭니다.
///
/// manifest 읽기·검증 실패는 오류입니다 — 보존 대상이 읽히지 않으면 sweep을
/// 진행하면 안 됩니다(과잉 삭제 방지).
pub fn mark_reachable(
    root: &Path,
    retained_manifests: &[ContentHash],
) -> Result<BTreeSet<ContentHash>, LoadError> {
    let mut reachable = BTreeSet::new();
    for manifest_hash in retained_manifests {
        let manifest = read_manifest_file(root, manifest_hash)?;
        reachable.insert(*manifest_hash);
        for pointer in &manifest.chunk_pointers {
            reachable.insert(pointer.content_hash);
        }
    }
    Ok(reachable)
}
