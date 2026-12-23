//! Git unmerged index 수집 (XIV.11.1~).
//!
//! `git ls-files -u -z --full-name -- :/`로 병합되지 않은 index 항목(stage 1 = base, 2 = ours,
//! 3 = theirs)의 mode와 blob ID를 경로별로 모읍니다. 레코드 형식은 `ls-files --stage`와 같으므로
//! XIV.2.5 해석기([`parse_ls_files_stage`])를 그대로 씁니다.
//!
//! 한쪽에 없는 stage(추가/추가 충돌의 base, 삭제/수정 충돌의 한쪽)는 `None`입니다. 같은 경로·stage가
//! 두 번 나오거나 stage 0이 섞이면 해석 오류입니다. 이 모듈은 index를 읽기만 합니다.

use std::path::Path;

use crate::decode::GitPath;
use crate::object::{FileMode, ObjectId};
use crate::ops::{run_ok, GitOpError, ParseFailure};
use crate::runner::argv;
use crate::snapshot::index::{parse_ls_files_stage, StagedEntry};
use crate::trust::GatedGitRunner;

/// 한 stage의 mode와 blob ID.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StageBlob {
    /// mode.
    pub mode: FileMode,
    /// blob ID(gitlink면 commit ID).
    pub oid: ObjectId,
}

/// 병합되지 않은 경로 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmergedPath {
    /// 경로.
    pub path: GitPath,
    /// stage 1(공통 조상).
    pub base: Option<StageBlob>,
    /// stage 2(ours, 현재 branch).
    pub ours: Option<StageBlob>,
    /// stage 3(theirs, 병합 대상).
    pub theirs: Option<StageBlob>,
}

impl UnmergedPath {
    /// stage 번호(1·2·3)의 blob.
    pub fn stage(&self, stage: u8) -> Option<&StageBlob> {
        match stage {
            1 => self.base.as_ref(),
            2 => self.ours.as_ref(),
            3 => self.theirs.as_ref(),
            _ => None,
        }
    }
}

const COMMAND: &str = "ls-files -u -z";

/// stage 항목(1·2·3)을 경로별로 묶습니다(Git index 순서 유지).
pub fn group_unmerged(entries: Vec<StagedEntry>) -> Result<Vec<UnmergedPath>, ParseFailure> {
    let mut paths: Vec<UnmergedPath> = Vec::new();
    for entry in entries {
        let bad = |detail: &str| ParseFailure::new(COMMAND, detail, entry.path.as_bytes());
        let index = match paths.iter().position(|p| p.path == entry.path) {
            Some(i) => i,
            None => {
                paths.push(UnmergedPath {
                    path: entry.path.clone(),
                    base: None,
                    ours: None,
                    theirs: None,
                });
                paths.len() - 1
            }
        };
        let slot = match entry.stage {
            1 => &mut paths[index].base,
            2 => &mut paths[index].ours,
            3 => &mut paths[index].theirs,
            _ => return Err(bad("unmerged 목록에 stage 0 항목")),
        };
        if slot.is_some() {
            return Err(bad("같은 경로·stage 중복"));
        }
        *slot = Some(StageBlob {
            mode: entry.mode,
            oid: entry.oid,
        });
    }
    Ok(paths)
}

/// 병합되지 않은 경로를 읽습니다(trust gate 적용, 읽기 전용).
pub fn read_unmerged_paths(
    git: &GatedGitRunner,
    worktree: &Path,
) -> Result<Vec<UnmergedPath>, GitOpError> {
    let output = run_ok(
        git,
        worktree,
        &argv(["ls-files", "-u", "-z", "--full-name", "--", ":/"]),
    )?;
    Ok(group_unmerged(parse_ls_files_stage(&output.stdout)?)?)
}

/// raw Git conflict 표시(XIV.11.4, Semantic Merge로 해석하지 않음).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawConflict {
    /// 경로.
    pub path: GitPath,
    /// Git 2글자 unmerged 상태(`UU`, `AA`, `DU`, `UD`, `AU`, `UA`, `DD`), stage 존재로 결정.
    pub xy: &'static str,
    /// stage 원본(사용자가 외부 도구로 해결할 때 참고).
    pub stages: UnmergedPath,
}

/// stage 존재 여부를 Git unmerged `XY`로 바꿉니다(`git status`와 같은 표기).
pub fn unmerged_xy(path: &UnmergedPath) -> &'static str {
    match (
        path.base.is_some(),
        path.ours.is_some(),
        path.theirs.is_some(),
    ) {
        (true, true, true) => "UU",
        (false, true, true) => "AA",
        (true, false, true) => "DU",
        (true, true, false) => "UD",
        (false, true, false) => "AU",
        (false, false, true) => "UA",
        (true, false, false) | (false, false, false) => "DD",
    }
}

/// Semantic Merge 대상과 raw conflict로 나눈 결과.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConflictPartition {
    /// Stellar 프로젝트 파일 conflict(Semantic Merge 입력).
    pub semantic: Vec<UnmergedPath>,
    /// non-Stellar 파일 conflict(raw 표시 전용).
    pub raw: Vec<RawConflict>,
}

/// conflict를 Stellar 파일(semantic)과 그 밖(raw)으로 나눕니다([`crate::classify`] 분류).
pub fn partition_conflicts(paths: Vec<UnmergedPath>) -> ConflictPartition {
    use crate::classify::{classify_project_path, ProjectFileClass};
    let mut out = ConflictPartition::default();
    for path in paths {
        if classify_project_path(path.path.as_bytes()) == ProjectFileClass::NonStellar {
            out.raw.push(RawConflict {
                path: path.path.clone(),
                xy: unmerged_xy(&path),
                stages: path,
            });
        } else {
            out.semantic.push(path);
        }
    }
    out
}

/// 현재 conflict를 읽어 semantic/raw로 나눕니다(읽기 전용).
pub fn read_conflict_partition(
    git: &GatedGitRunner,
    worktree: &Path,
) -> Result<ConflictPartition, GitOpError> {
    Ok(partition_conflicts(read_unmerged_paths(git, worktree)?))
}
