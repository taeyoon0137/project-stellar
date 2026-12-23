//! Stellar 프로젝트 파일 단위 status (XIV.4.3).
//!
//! Semantic Status(semantic-diff `status`)는 객체·속성 단위이고, 이 모듈은 그 입력이 되는 **Stellar
//! 프로젝트 파일**(XIV.4.4 분류)의 파일 단위 변경을 영역별로 정리합니다.
//!
//! | 영역 | Git 비교 | 값 |
//! |---|---|---|
//! | staged | HEAD → Index(`XY`의 X) | [`FileChange`] |
//! | unstaged | Index → WorkingTree(`XY`의 Y, untracked 포함) | [`FileChange`] |
//!
//! - **untracked Stellar 파일**(새 chunk·asset 등)은 WorkingTree snapshot에는 포함되고(XIV.2.7
//!   `--others --exclude-standard`) index snapshot에는 없습니다. 그래서 unstaged
//!   [`FileChange::Untracked`]이고 `in_index == false`입니다. 그 안의 객체는 semantic 쪽에서
//!   WorkingTree에만 있는 AddObject가 됩니다.
//! - rename/copy의 원래 경로는 `R`·`C`가 있는 영역에 붙습니다. intent-to-add 경로의 worktree 쪽
//!   rename(`.R`)은 unstaged [`FileChange::Renamed`]입니다.
//! - ignored 항목은 WorkingTree snapshot에 들어가지 않으므로 목록에서 뺍니다.
//! - unmerged 항목은 conflict 흐름(XIV.11)으로 넘기므로 영역 변경 없이 `conflicted`로만 표시합니다.
//! - non-Stellar 파일과 경계를 넘는 rename/copy는 raw status(XIV.4.4)로만 표시하고 여기 넣지
//!   않습니다.

use std::path::Path;

use crate::classify::{classify_project_path, partition_status, ProjectFileClass, StellarFileKind};
use crate::decode::GitPath;
use crate::ops::GitOpError;
use crate::status::{read_status, ChangedEntry, StatusCode, StatusEntry, StatusOptions};
use crate::trust::GatedGitRunner;

/// 한 영역에서 파일 하나의 변경.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileChange {
    /// 추가(staged 쪽 `A`).
    Added,
    /// 내용 수정(`M`).
    Modified,
    /// 종류 변경(파일↔symlink 등, `T`).
    TypeChanged,
    /// 삭제(`D`).
    Deleted,
    /// 이름 변경(`R`).
    Renamed {
        /// 원래 경로.
        from: GitPath,
    },
    /// 복사(`C`).
    Copied {
        /// 원본 경로.
        from: GitPath,
    },
    /// Git이 추적하지 않는 새 파일(WorkingTree에만 있음).
    Untracked,
}

/// Stellar 프로젝트 파일 하나의 영역별 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StellarFileStatus {
    /// 경로(저장소 root 기준).
    pub path: GitPath,
    /// Stellar 파일 종류.
    pub kind: StellarFileKind,
    /// HEAD → Index 변경.
    pub staged: Option<FileChange>,
    /// Index → WorkingTree 변경.
    pub unstaged: Option<FileChange>,
    /// index(stage 0)에 이 경로가 있는지.
    pub in_index: bool,
    /// 병합되지 않은 경로인지(conflict 흐름 대상).
    pub conflicted: bool,
}

impl StellarFileStatus {
    /// untracked(WorkingTree에만 있고 index에는 없음)인지.
    pub fn is_untracked(&self) -> bool {
        self.unstaged == Some(FileChange::Untracked)
    }
}

fn code_change(code: StatusCode, from: Option<&GitPath>) -> Option<FileChange> {
    match code {
        StatusCode::Unmodified | StatusCode::Unmerged => None,
        StatusCode::Added => Some(FileChange::Added),
        StatusCode::Modified => Some(FileChange::Modified),
        StatusCode::TypeChanged => Some(FileChange::TypeChanged),
        StatusCode::Deleted => Some(FileChange::Deleted),
        StatusCode::Renamed => from.map(|from| FileChange::Renamed { from: from.clone() }),
        StatusCode::Copied => from.map(|from| FileChange::Copied { from: from.clone() }),
    }
}

/// 두 영역의 변경. rename/copy 항목(`2`)의 `from`은 `R`·`C` 코드를 가진 영역에 붙습니다. index 쪽은
/// HEAD→Index rename(`R.`), worktree 쪽은 intent-to-add 경로의 Index→WorkingTree rename(`.R`)입니다. Git은
/// 항목마다 원래 경로를 하나만 내보내고, intent-to-add 경로는 HEAD→Index diff에 나오지 않으므로 두 영역이
/// 동시에 rename/copy인 항목은 만들지 않습니다(만일 오면 같은 `from`을 양쪽에 붙여 변경을 버리지 않습니다).
fn changed(
    entry: &ChangedEntry,
    from: Option<&GitPath>,
) -> (Option<FileChange>, Option<FileChange>) {
    (
        code_change(entry.index, from),
        code_change(entry.worktree, from),
    )
}

/// status 항목 하나를 Stellar 파일 상태로 바꿉니다. Stellar 파일이 아니거나 ignored면 `None`.
pub fn stellar_file_status(entry: &StatusEntry) -> Option<StellarFileStatus> {
    let ProjectFileClass::Stellar(kind) = classify_project_path(entry.path().as_bytes()) else {
        return None;
    };
    let (staged, unstaged, in_index, conflicted) = match entry {
        StatusEntry::Ordinary(e) => {
            let (staged, unstaged) = changed(e, None);
            // index 쪽이 삭제면 index에 없습니다(`D.`). WorkingTree 삭제(`.D`)는 index에 남습니다.
            (staged, unstaged, e.index != StatusCode::Deleted, false)
        }
        StatusEntry::Renamed(e) => {
            let (staged, unstaged) = changed(&e.entry, Some(&e.original_path));
            (staged, unstaged, true, false)
        }
        StatusEntry::Unmerged(_) => (None, None, false, true),
        StatusEntry::Untracked(_) => (None, Some(FileChange::Untracked), false, false),
        StatusEntry::Ignored(_) => return None,
    };
    Some(StellarFileStatus {
        path: entry.path().clone(),
        kind,
        staged,
        unstaged,
        in_index,
        conflicted,
    })
}

/// status 항목 목록에서 Stellar 파일 상태를 만듭니다(Git 출력 순서, 경계 넘는 rename/copy 제외).
pub fn stellar_file_statuses(entries: &[StatusEntry]) -> Vec<StellarFileStatus> {
    entries.iter().filter_map(stellar_file_status).collect()
}

/// worktree의 status를 읽어 Stellar 파일 상태를 만듭니다(trust gate 적용, 읽기 전용).
pub fn read_stellar_file_statuses(
    git: &GatedGitRunner,
    worktree: &Path,
) -> Result<Vec<StellarFileStatus>, GitOpError> {
    let report = read_status(git, worktree, StatusOptions::default())?;
    let partition = partition_status(&report);
    Ok(stellar_file_statuses(&partition.stellar))
}
