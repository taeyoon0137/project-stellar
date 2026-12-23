//! unreferenced 파일 sweep (V.7.3).
//!
//! mark 집합(V.7.2)에 없는 chunk·manifest 파일을 **grace period가 지난 뒤에만**
//! 삭제합니다. 방금 기록됐지만 아직 current로 연결되지 않은 파일(진행 중인
//! 저장의 산출물)을 지우지 않기 위한 유예입니다.
//!
//! 파일 삭제 실패는 오류가 아니라 결과에 기록만 하고 **다음 실행으로
//! 이월**합니다 — sweep은 언제 다시 실행해도 안전합니다(idempotent).
//!
//! # 비신뢰 프로젝트 폴더 (보안 감사 STOR-2·3)
//!
//! - 수집은 고정 구조만 봅니다: `design/objects/<shard>/<algo>-<hex>.starchunk`(shard 이름은 그
//!   hash의 hex 앞 2자와 같아야 함, V.2.3)와 `design/generations/<algo>-<hex>.starmanifest`(V.4.4).
//!   항목 종류는 `DirEntry::file_type`(따라가지 않음)으로만 판정하고 symlink는 따라가지도 지우지도
//!   않습니다. 그 밖의 하위 디렉터리는 무시합니다. 그래서 commit된 symlink 순환(`objects/a -> .`)이
//!   있어도 방문 수는 실제 항목 수에 비례합니다.
//! - `design`·`design/objects`·`design/generations` 자체나 shard 이름(소문자 hex 2자) 항목이 symlink면
//!   **아무 것도 지우지 않고** 그 경로를 [`SweepOutcome::carry_over`]에 기록합니다(commit된 symlink가
//!   삭제를 프로젝트 밖으로 돌리는 것을 막음). 목록 수집이 삭제보다 먼저 끝나므로 이때 삭제된 파일은
//!   없습니다. 공개 API(반환 타입)를 바꾸지 않기 위해 오류 대신 이월로 보고합니다.
//! - 각 삭제 직전에 파일과 그 위 디렉터리들을 다시 `lstat`해 수집 때와 같은 항목(`(dev, ino)`)인지
//!   확인하고, 다르면 지우지 않고 이월합니다(crate 내부 `fs_guard`). 확인 직후와 삭제 syscall 사이의
//!   짧은 창은 남습니다(디렉터리 fd 기준 삭제가 std에 없음).

use std::collections::BTreeSet;
use std::fs::DirEntry;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::chunk::path::ChunkObjectPath;
use crate::fs_guard::{same_dir, FileIdentity};
use crate::hash::ContentHash;

use super::retention::RetentionPolicy;

/// sweep 결과.
#[derive(Debug, Default)]
pub struct SweepOutcome {
    /// 삭제된 파일 경로.
    pub deleted: Vec<PathBuf>,
    /// mark되어 보존된 파일 수.
    pub kept_reachable: usize,
    /// unmark지만 grace period 이내라 보존된 파일 수.
    pub kept_in_grace: usize,
    /// 삭제 실패 — 다음 실행으로 이월. 저장소 디렉터리가 symlink라 아무 것도 지우지 않은
    /// 경우에는 그 symlink 경로가 들어갑니다.
    pub carry_over: Vec<PathBuf>,
}

/// chunk 파일 확장자(점 포함).
const CHUNK_SUFFIX: &str = ".starchunk";

/// manifest 파일 확장자(점 포함).
const MANIFEST_SUFFIX: &str = ".starmanifest";

/// 파일 이름(`<algo>-<hex>.<ext>`)에서 hash를 복원합니다. 형식이 아니면 `None`.
fn hash_from_file_name(name: &str, extension: &str) -> Option<ContentHash> {
    let stem = name.strip_suffix(extension)?;
    let (algo, hex) = stem.split_once('-')?;
    format!("{algo}:{hex}").parse().ok()
}

/// chunk shard 디렉터리 이름인지(소문자 hex 2자, V.2.3).
fn is_shard_name(name: &str) -> bool {
    name.len() == 2
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// 수집한 삭제 후보 파일(수집 때 `lstat` identity 포함).
struct Collected {
    /// 파일 이름에서 복원한 hash.
    hash: ContentHash,
    /// 파일 경로.
    path: PathBuf,
    /// 파일 identity.
    identity: FileIdentity,
    /// 이 파일 위 디렉터리들의 [`Collection::dirs`] 색인(`design`, 영역, shard).
    parents: Vec<usize>,
}

/// 수집 결과.
#[derive(Default)]
struct Collection {
    /// 수집 때 확인한 실제 디렉터리와 identity.
    dirs: Vec<(PathBuf, FileIdentity)>,
    /// 삭제 후보 파일(경로 순).
    files: Vec<Collected>,
}

/// 정규 파일이고 이름이 content-addressed 형식이면 hash와 identity. `shard`가 있으면 hash의 정규
/// shard(V.2.3)와 같을 때만입니다.
fn candidate(
    entry: &DirEntry,
    extension: &str,
    shard: Option<&str>,
) -> Option<(ContentHash, FileIdentity)> {
    // DirEntry::file_type·metadata는 symlink를 따라가지 않습니다.
    if !entry.file_type().ok()?.is_file() {
        return None;
    }
    let name = entry.file_name();
    let hash = hash_from_file_name(name.to_str()?, extension)?;
    if shard.is_some_and(|shard| ChunkObjectPath::for_hash(&hash).prefix() != shard) {
        return None;
    }
    let metadata = entry.metadata().ok()?;
    Some((hash, FileIdentity::of(&metadata)))
}

/// 경로가 실제 디렉터리면 identity, 없거나 디렉터리가 아니면 `None`, symlink면 `Err(경로)`.
fn real_dir(path: &Path) -> Result<Option<FileIdentity>, PathBuf> {
    match FileIdentity::lstat(path) {
        Ok((metadata, _)) if metadata.file_type().is_symlink() => Err(path.to_path_buf()),
        Ok((metadata, identity)) if metadata.is_dir() => Ok(Some(identity)),
        Ok(_) | Err(_) => Ok(None),
    }
}

/// 고정 구조의 chunk·manifest 파일을 수집합니다(symlink는 따라가지 않음).
///
/// 저장소 디렉터리나 shard 이름 항목이 symlink면 `Err(그 경로)`입니다. 디렉터리를 읽지 못하면 그
/// 경로를 `outcome.carry_over`에 남기고 건너뜁니다.
fn collect(root: &Path, outcome: &mut SweepOutcome) -> Result<Collection, PathBuf> {
    let mut collection = Collection::default();
    // cache 폴더(`.stellar/cache/chunks`, ADR-0122)의 부모 구성 요소도 symlink면 아무것도 지우지 않습니다.
    let mut parent = root.to_path_buf();
    for component in &crate::location::CACHE_DIR[..crate::location::CACHE_DIR.len() - 1] {
        parent.push(component);
        if real_dir(&parent)?.is_none() {
            return Ok(collection);
        }
    }
    let design = crate::location::cache_dir(root);
    let Some(design_identity) = real_dir(&design)? else {
        return Ok(collection);
    };
    collection.dirs.push((design.clone(), design_identity));

    for (area_name, extension, sharded) in [
        ("objects", CHUNK_SUFFIX, true),
        ("generations", MANIFEST_SUFFIX, false),
    ] {
        let area = design.join(area_name);
        let Some(area_identity) = real_dir(&area)? else {
            continue;
        };
        let area_index = collection.dirs.len();
        collection.dirs.push((area.clone(), area_identity));
        let Ok(entries) = std::fs::read_dir(&area) else {
            outcome.carry_over.push(area);
            continue;
        };
        for entry in entries.flatten() {
            if !sharded {
                if let Some((hash, identity)) = candidate(&entry, extension, None) {
                    collection.files.push(Collected {
                        hash,
                        path: entry.path(),
                        identity,
                        parents: vec![0, area_index],
                    });
                }
                continue;
            }
            // shard 이름이 아닌 항목(다른 파일·디렉터리·symlink 순환 포함)은 보지 않습니다.
            let name = entry.file_name();
            let Some(shard_name) = name.to_str().filter(|n| is_shard_name(n)) else {
                continue;
            };
            let shard = entry.path();
            let Some(shard_identity) = real_dir(&shard)? else {
                continue;
            };
            let shard_index = collection.dirs.len();
            collection.dirs.push((shard.clone(), shard_identity));
            let Ok(files) = std::fs::read_dir(&shard) else {
                outcome.carry_over.push(shard);
                continue;
            };
            for file in files.flatten() {
                if let Some((hash, identity)) = candidate(&file, extension, Some(shard_name)) {
                    collection.files.push(Collected {
                        hash,
                        path: file.path(),
                        identity,
                        parents: vec![0, area_index, shard_index],
                    });
                }
            }
        }
    }
    collection.files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(collection)
}

/// unreferenced chunk·manifest를 sweep합니다.
///
/// - `reachable`: mark 집합(V.7.2). 포함된 파일은 절대 삭제하지 않습니다.
/// - `now`: 현재 시각(테스트 주입용). 파일 mtime + grace period가 `now` 이후면
///   유예 중으로 보존합니다.
///
/// 저장소 디렉터리(`design`·`design/objects`·`design/generations`·shard)가 symlink면 아무 것도
/// 삭제하지 않고 그 경로를 [`SweepOutcome::carry_over`]에 기록합니다(모듈 문서).
pub fn sweep_unreferenced(
    root: &Path,
    reachable: &BTreeSet<ContentHash>,
    policy: &RetentionPolicy,
    now: SystemTime,
) -> SweepOutcome {
    sweep_observed(root, reachable, policy, now, &mut |_| {})
}

/// [`sweep_unreferenced`]에 삭제 판정 직전 hook을 주입한 버전(교체 경합 테스트용).
fn sweep_observed(
    root: &Path,
    reachable: &BTreeSet<ContentHash>,
    policy: &RetentionPolicy,
    now: SystemTime,
    before_delete_check: &mut dyn FnMut(&Path),
) -> SweepOutcome {
    let grace = Duration::from_secs(policy.grace_period_seconds);
    let mut outcome = SweepOutcome::default();
    let collection = match collect(root, &mut outcome) {
        Ok(collection) => collection,
        Err(symlinked) => {
            // 삭제 전에 수집을 끝내므로 아직 아무 것도 지우지 않았습니다.
            outcome.carry_over.push(symlinked);
            return outcome;
        }
    };

    for file in collection.files {
        if reachable.contains(&file.hash) {
            outcome.kept_reachable += 1;
            continue;
        }
        before_delete_check(&file.path);
        // 수집 뒤 같은 이름에 다른 항목(symlink·다른 파일)이 들어왔으면 지우지 않습니다.
        let metadata = match FileIdentity::lstat(&file.path) {
            Ok((metadata, identity))
                if metadata.file_type().is_file() && identity == file.identity =>
            {
                metadata
            }
            _ => {
                outcome.carry_over.push(file.path);
                continue;
            }
        };
        // grace period 판정: mtime을 읽지 못하면 보수적으로 보존(이월).
        let old_enough = match metadata.modified() {
            Ok(mtime) => now
                .duration_since(mtime)
                .map(|age| age >= grace)
                .unwrap_or(false),
            Err(_) => {
                outcome.carry_over.push(file.path);
                continue;
            }
        };
        if !old_enough {
            outcome.kept_in_grace += 1;
            continue;
        }
        // 삭제 직전 디렉터리 확인: 위 디렉터리들이 수집 때와 같은 실제 디렉터리여야 합니다.
        let parents_unchanged = file.parents.iter().all(|&i| {
            let (path, identity) = &collection.dirs[i];
            same_dir(path, *identity)
        });
        if !parents_unchanged {
            outcome.carry_over.push(file.path);
            continue;
        }
        match std::fs::remove_file(&file.path) {
            Ok(()) => outcome.deleted.push(file.path),
            // 삭제 실패는 다음 실행으로 이월합니다.
            Err(_) => outcome.carry_over.push(file.path),
        }
    }
    outcome
}
