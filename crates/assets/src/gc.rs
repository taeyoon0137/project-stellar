//! asset content GC (XIII.5.6).
//!
//! generation/chunk GC(storage V.7)와 **별도의** mark-sweep입니다. `assets/` 아래 content
//! 파일만 다루고 `design/` 아래는 건드리지 않습니다.
//!
//! - **mark**: 현재 project가 참조하는 [`AssetRecord`]들의 content hash 집합입니다
//!   ([`mark_live_content`]). Git tracked history(과거 commit)는 고려하지 않고 **current
//!   project refs만** 다룹니다. 호출자는 열린 문서의 현재 참조와 함께, undo history가 아직
//!   되돌릴 수 있는 record(XIII.5.5 `AssetRecordUpdate::previous`)도 mark 입력에 넣어야
//!   합니다 — 그렇지 않으면 undo 후 content가 없을 수 있습니다.
//! - **sweep**: `assets/<prefix>/`의 canonical content 파일 중 mark에 없는 파일을 grace
//!   period가 지난 뒤에만 삭제합니다([`sweep_unreferenced_assets`]). 같은 content를 여러
//!   AssetId가 공유해도 hash 하나만 live이면 삭제하지 않습니다(live shared content 보호).
//!   강제 종료로 남은 temp는 writer(XIII.5.4)가 만드는 이름
//!   `.<이 shard의 canonical content 이름>.tmp-<pid>-<n>`과 **정확히** 같을 때만 grace 이후
//!   정리합니다(`.tmp-`를 포함한 다른 숨김 파일은 사용자 파일로 보고 둠). 그 밖의 파일·
//!   디렉터리·symlink는 절대 삭제하지 않습니다(사용자 파일 보호).
//! - **symlink 디렉터리**: `assets/` 자체나 shard 이름(소문자 hex 2자)의 항목이 symlink면
//!   따라가지 않고 아무 것도 삭제하지 않은 채 [`AssetGcError::SymlinkedAssetsDirectory`]를
//!   돌려줍니다(commit된 symlink가 삭제를 프로젝트 밖으로 돌리는 것을 막음). 목록 수집이
//!   삭제보다 먼저 끝나므로 오류 시 삭제된 파일은 없습니다.
//! - **시작 조건**: storage V.7.4 scheduler가 발급한 [`GcGuard`](idle + 저장 없음)를 요구합니다.
//!   import·`Update from Source` 호출자는 `GcScheduler::note_activity`(또는 저장 guard)로
//!   GC와 겹치지 않게 해야 합니다. scheduler는 한 프로세스 안만 봅니다. 다른 프로세스의 import는 grace period가
//!   보호합니다: 새로 복사한 파일은 막 기록되었고, dedup import는 재사용한 기존 파일의 수정 시각을 지금으로
//!   바꿉니다(ADR-0159 결정 5, `crate::store`). grace 판정은 삭제 직전에 다시 `lstat`한 수정 시각으로 하므로 남는
//!   창은 그 `lstat`과 삭제 사이뿐입니다.
//! - **삭제 직전 재확인**: 각 파일을 지우기 직전에 파일·shard·`assets/`를 다시 `lstat`해 목록
//!   수집 때와 같은 항목(`(dev, ino)`)인지 봅니다. 그 사이 symlink·다른 파일·다른 디렉터리로
//!   바뀌었으면 지우지 않고 이월합니다(경로 기반 검사의 경합 완화, crate 내부 `fs_guard` 모듈).
//! - 삭제 실패는 오류가 아니라 결과에 기록하고 다음 실행으로 이월합니다(idempotent).
//! - **미리 보기**: [`preview_unreferenced_assets`]는 같은 분류로 지울 파일을 돌려주고 아무것도 지우지 않습니다. 지우지
//!   않으므로 GC guard가 필요 없습니다. 진단(참조 없는 에셋 파일)과 `stellar assets gc --dry-run`이 씁니다
//!   (ADR-0159 결정 5).

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use stellar_storage::gc::scheduler::GcGuard;
use stellar_storage::hash::ContentHash;

use crate::fs_guard::FileIdentity;
use crate::path::{AssetObjectPath, ASSETS_DIR};
use crate::record::AssetRecord;
use crate::store::parse_temp_file_name;

/// 현재 project 참조에서 live content hash 집합을 만듭니다(mark).
pub fn mark_live_content<'a>(
    records: impl IntoIterator<Item = &'a AssetRecord>,
) -> BTreeSet<ContentHash> {
    records.into_iter().map(|r| r.content_hash).collect()
}

/// sweep 결과.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AssetSweepOutcome {
    /// 삭제된 unreferenced content 파일.
    pub deleted: Vec<PathBuf>,
    /// 삭제된 stale temp 파일(강제 종료 잔여).
    pub deleted_temp: Vec<PathBuf>,
    /// mark되어 보존된 content 파일 수.
    pub kept_live: usize,
    /// unmark 또는 temp지만 grace period 이내라 보존된 파일 수.
    pub kept_in_grace: usize,
    /// content·temp 규칙에 맞지 않아 건드리지 않은 항목 수(사용자 파일·symlink 등).
    pub ignored: usize,
    /// 삭제·mtime 조회 실패 — 다음 실행으로 이월.
    pub carry_over: Vec<PathBuf>,
}

/// sweep을 시작할 수 없는 오류(아무 것도 삭제하지 않음).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetGcError {
    /// `assets/` 또는 shard 디렉터리가 symlink입니다(따라가지 않음).
    SymlinkedAssetsDirectory {
        /// symlink인 경로.
        path: PathBuf,
    },
}

impl fmt::Display for AssetGcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AssetGcError::SymlinkedAssetsDirectory { path } => write!(
                f,
                "에셋 디렉터리가 symlink라 GC를 하지 않습니다: {}",
                path.display()
            ),
        }
    }
}

impl std::error::Error for AssetGcError {}

/// `assets/` 항목 분류.
enum Entry {
    Content(ContentHash),
    Temp,
    Other,
}

/// shard 디렉터리 이름(소문자 hex 2자)인지.
fn is_shard_name(name: &str) -> bool {
    name.len() == 2
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// XIII.5.4 writer가 이 shard의 content에 대해 만드는 temp 이름
/// (`.<canonical content 이름>.tmp-<pid>-<n>`)과 **정확히** 같은지.
fn is_temp_name(prefix: &str, name: &str) -> bool {
    parse_temp_file_name(prefix, name).is_some()
}

fn classify(prefix: &str, name: &str) -> Entry {
    if let Some((_, hash)) = AssetObjectPath::parse(prefix, name) {
        Entry::Content(hash)
    } else if is_temp_name(prefix, name) {
        Entry::Temp
    } else {
        Entry::Other
    }
}

/// 수집한 content·temp 후보 파일(목록 수집 때 `lstat` identity 포함).
struct Collected {
    /// shard 이름.
    prefix: String,
    /// 파일 이름.
    name: String,
    /// 파일 경로.
    path: PathBuf,
    /// 파일 identity.
    identity: FileIdentity,
    /// shard 디렉터리 경로.
    shard: PathBuf,
    /// shard 디렉터리 identity.
    shard_identity: FileIdentity,
}

/// `assets/<prefix>/<file>` 일반 파일 목록(symlink·하위 디렉터리 제외)과 `assets/` identity.
///
/// `assets/`나 shard 이름 항목이 symlink면 따라가지 않고 오류입니다. `assets/`가 없거나 다룰 수
/// 없으면 `None`.
fn collect(
    assets: &Path,
    outcome: &mut AssetSweepOutcome,
) -> Result<Option<(FileIdentity, Vec<Collected>)>, AssetGcError> {
    let mut files = Vec::new();
    let symlinked = |path: PathBuf| AssetGcError::SymlinkedAssetsDirectory { path };
    let assets_identity = match FileIdentity::lstat(assets) {
        Ok((metadata, _)) if metadata.file_type().is_symlink() => {
            return Err(symlinked(assets.to_path_buf()))
        }
        Ok((metadata, identity)) if metadata.is_dir() => identity,
        // 없거나 디렉터리가 아니거나 조회 실패: 다룰 content가 없습니다.
        Ok(_) | Err(_) => return Ok(None),
    };
    let Ok(shards) = std::fs::read_dir(assets) else {
        return Ok(None);
    };
    for shard in shards.flatten() {
        let shard_name = shard.file_name().to_string_lossy().into_owned();
        // DirEntry::file_type·metadata는 symlink를 따라가지 않습니다.
        let file_type = shard.file_type().ok();
        if is_shard_name(&shard_name) && file_type.is_some_and(|t| t.is_symlink()) {
            return Err(symlinked(shard.path()));
        }
        let is_dir = file_type.is_some_and(|t| t.is_dir());
        if !is_dir || !is_shard_name(&shard_name) {
            outcome.ignored += 1;
            continue;
        }
        let (Ok(shard_metadata), Ok(entries)) = (shard.metadata(), std::fs::read_dir(shard.path()))
        else {
            outcome.carry_over.push(shard.path());
            continue;
        };
        let shard_identity = FileIdentity::of(&shard_metadata);
        for entry in entries.flatten() {
            let metadata = entry.metadata().ok().filter(|m| m.file_type().is_file());
            match (entry.file_name().to_str(), metadata) {
                (Some(name), Some(metadata)) => files.push(Collected {
                    prefix: shard_name.clone(),
                    name: name.to_string(),
                    path: entry.path(),
                    identity: FileIdentity::of(&metadata),
                    shard: shard.path(),
                    shard_identity,
                }),
                _ => outcome.ignored += 1,
            }
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Some((assets_identity, files)))
}

/// 경로가 지금도 `identity`의 실제 디렉터리인지(`lstat`, 따라가지 않음).
fn same_dir(path: &Path, identity: FileIdentity) -> bool {
    matches!(FileIdentity::lstat(path), Ok((metadata, id)) if metadata.is_dir() && id == identity)
}

/// unreferenced asset content를 sweep합니다.
///
/// - `live`: mark 집합. 포함된 hash의 content 파일은 절대 삭제하지 않습니다.
/// - `grace`: 이 시간보다 최근에 수정된 파일은 보존합니다(진행 중 import 보호).
/// - `now`: 현재 시각(테스트 주입용).
/// - `_gc`: V.7.4 scheduler의 GC guard — idle + 저장 없음 조건의 증거입니다.
///
/// `assets/`나 shard 디렉터리가 symlink면 아무 것도 삭제하지 않고
/// [`AssetGcError::SymlinkedAssetsDirectory`]입니다. 각 삭제 직전에 파일·shard·`assets/`를 다시
/// `lstat`해 목록 수집 때와 같은 항목인지 확인하고, 다르면 지우지 않고 이월합니다
/// (crate 내부 `fs_guard` 모듈).
pub fn sweep_unreferenced_assets(
    project_root: &Path,
    live: &BTreeSet<ContentHash>,
    grace: Duration,
    now: SystemTime,
    gc: &GcGuard<'_>,
) -> Result<AssetSweepOutcome, AssetGcError> {
    sweep_observed(project_root, live, grace, now, gc, &mut |_| {})
}

/// [`sweep_unreferenced_assets`]가 지울 파일을 지우지 않고 돌려줍니다. 결과의 `deleted`·`deleted_temp`는 지금 sweep하면
/// 지울 파일이고, 나머지 수는 sweep과 같은 분류입니다. 지우지 않으므로 GC guard가 필요 없습니다.
pub fn preview_unreferenced_assets(
    project_root: &Path,
    live: &BTreeSet<ContentHash>,
    grace: Duration,
    now: SystemTime,
) -> Result<AssetSweepOutcome, AssetGcError> {
    walk(project_root, live, grace, now, false, &mut |_| {})
}

/// [`sweep_unreferenced_assets`]에 삭제 판정 직전 hook을 주입한 버전(교체 경합 테스트용).
fn sweep_observed(
    project_root: &Path,
    live: &BTreeSet<ContentHash>,
    grace: Duration,
    now: SystemTime,
    _gc: &GcGuard<'_>,
    before_delete_check: &mut dyn FnMut(&Path),
) -> Result<AssetSweepOutcome, AssetGcError> {
    walk(project_root, live, grace, now, true, before_delete_check)
}

/// 분류와 (`delete`면) 삭제. `delete`가 거짓이면 지울 파일을 결과에 담기만 합니다.
fn walk(
    project_root: &Path,
    live: &BTreeSet<ContentHash>,
    grace: Duration,
    now: SystemTime,
    delete: bool,
    before_delete_check: &mut dyn FnMut(&Path),
) -> Result<AssetSweepOutcome, AssetGcError> {
    let mut outcome = AssetSweepOutcome::default();
    let assets = project_root.join(ASSETS_DIR);
    let Some((assets_identity, files)) = collect(&assets, &mut outcome)? else {
        return Ok(outcome);
    };
    for file in files {
        let temp = match classify(&file.prefix, &file.name) {
            Entry::Content(hash) if live.contains(&hash) => {
                outcome.kept_live += 1;
                continue;
            }
            Entry::Content(_) => false,
            Entry::Temp => true,
            Entry::Other => {
                outcome.ignored += 1;
                continue;
            }
        };
        before_delete_check(&file.path);
        // 목록 수집 뒤 같은 이름에 다른 항목(symlink·다른 파일)이 들어왔으면 지우지 않습니다.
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
        // grace 판정: mtime을 읽지 못하면 보수적으로 보존(이월).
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
        if !delete {
            if temp {
                outcome.deleted_temp.push(file.path);
            } else {
                outcome.deleted.push(file.path);
            }
            continue;
        }
        // 삭제 직전 디렉터리 확인: `assets/`·shard가 수집 때와 같은 실제 디렉터리여야 합니다.
        if !same_dir(&assets, assets_identity) || !same_dir(&file.shard, file.shard_identity) {
            outcome.carry_over.push(file.path);
            continue;
        }
        match std::fs::remove_file(&file.path) {
            Ok(()) if temp => outcome.deleted_temp.push(file.path),
            Ok(()) => outcome.deleted.push(file.path),
            Err(_) => outcome.carry_over.push(file.path),
        }
    }
    Ok(outcome)
}
