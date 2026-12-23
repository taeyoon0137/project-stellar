//! 정상 세대 fallback scanner (V.4.5).
//!
//! current generation이 손상되면 보존된 manifest 목록(`design/generations/`)에서
//! **완전히 검증되는**(manifest hash·구조·project id·chunk 존재) 세대 중 generation
//! number가 가장 큰 것을 찾습니다. parent chain은 manifest의 parent generation
//! number로 이어지며, 손상 세대는 건너뛰고 다음 후보로 내려갑니다.
//!
//! scanner는 읽기만 합니다 — current pointer 변경·복구는 V.4.6에서 다룹니다.

use std::fmt;
use std::path::{Path, PathBuf};

use stellar_core_types::ids::StableId;

use crate::hash::ContentHash;

use super::loader::{verify_generation, LoadedGeneration};

/// scanner 오류(디렉터리 접근 실패).
#[derive(Debug)]
pub struct ScanError {
    /// 실패한 경로.
    pub path: PathBuf,
    /// 원인.
    pub source: std::io::Error,
}

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "generation 디렉터리 읽기 실패 ({}): {}",
            self.path.display(),
            self.source
        )
    }
}

impl std::error::Error for ScanError {}

/// manifest 파일 이름(`<algo>-<hex>.starmanifest`)에서 hash를 복원합니다.
/// 형식이 아니면 `None`(무시).
fn hash_from_file_name(name: &str) -> Option<ContentHash> {
    let stem = name.strip_suffix(".starmanifest")?;
    let (algo, hex) = stem.split_once('-')?;
    format!("{algo}:{hex}").parse().ok()
}

/// 보존된 manifest 목록에서 최신 정상 세대를 찾습니다.
///
/// 반환: 완전히 검증된 세대 중 generation number 최대인 것. 정상 세대가 하나도
/// 없으면 `None`. generation number가 같은 후보가 여럿이면 manifest hash 사전식
/// 순서로 결정론적으로 선택합니다.
pub fn scan_latest_valid_generation(
    root: &Path,
    expected_project_id: StableId,
) -> Result<Option<LoadedGeneration>, ScanError> {
    let dir = crate::location::cache_dir(root).join(crate::location::GENERATIONS_DIR);
    if !dir.is_dir() {
        return Ok(None);
    }
    let entries = std::fs::read_dir(&dir).map_err(|source| ScanError {
        path: dir.clone(),
        source,
    })?;

    // 결정론을 위해 후보 hash를 정렬해 순회합니다.
    let mut candidates: Vec<ContentHash> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| ScanError {
            path: dir.clone(),
            source,
        })?;
        let name = entry.file_name();
        if let Some(hash) = hash_from_file_name(&name.to_string_lossy()) {
            candidates.push(hash);
        }
    }
    candidates.sort();

    let mut best: Option<LoadedGeneration> = None;
    for hash in candidates {
        // 검증 실패(손상·누락 chunk·잘못된 project id)는 후보에서 제외할 뿐
        // 오류가 아닙니다.
        let Ok(loaded) = verify_generation(root, &hash, expected_project_id) else {
            continue;
        };
        let better = match &best {
            None => true,
            Some(current) => loaded.manifest.generation > current.manifest.generation,
        };
        if better {
            best = Some(loaded);
        }
    }
    Ok(best)
}
