//! 프로젝트 status: raw Git status와 semantic status의 실패 분리 (XIV.4.5).
//!
//! Stellar 프로젝트의 status는 두 층입니다.
//!
//! 1. **raw Git status**: `git status --porcelain=v2 -z --branch` 결과([`RepositoryStatus`], non-Stellar
//!    raw 항목, Stellar 파일 단위 상태). Git이 디스크 파일을 읽어 계산하므로 프로젝트 내용이 손상돼도
//!    계산됩니다.
//! 2. **semantic status**: HEAD·Index·WorkingTree 프로젝트를 읽어 의미 변경을 계산합니다(semantic-diff
//!    `status`). 프로젝트 loader가 필요하므로 손상된 chunk·manifest가 있으면 실패할 수 있습니다.
//!
//! [`read_project_status`]는 raw status를 **먼저** 읽고, 그 다음 호출자가 공급한
//! [`SemanticStatusProvider`]를 실행합니다. provider 실패는 [`ProjectStatus::semantic`]에 `Err`로 그대로
//! 담기며 raw status는 계속 제공됩니다. 이 함수와 provider 계약은 **어떤 파일도 쓰지 않습니다** — 손상을
//! 자동으로 고치지 않고(작업 트리·index 불변), 복구는 사용자가 진단을 보고 결정합니다. raw status 자체가
//! 실패하면(Git 실행·해석 실패) provider는 실행하지 않습니다.
//!
//! git-porcelain은 crate 그래프상 프로젝트 loader·semantic-diff에 의존할 수 없으므로 semantic 계산은
//! trait로 받습니다(XIV.2.7 [`DiskProjectLoader`](crate::snapshot::DiskProjectLoader)와 같은 방식).

use std::path::Path;

use crate::classify::{partition_status, RawFileStatus};
use crate::file_status::{stellar_file_statuses, StellarFileStatus};
use crate::ops::GitOpError;
use crate::repo_status::{read_in_progress_operations, RepositoryStatus};
use crate::snapshot::SnapshotBasis;
use crate::status::{read_status, StatusOptions};
use crate::trust::GatedGitRunner;

/// semantic status 계산기(호출자가 프로젝트 loader·semantic-diff로 구현).
pub trait SemanticStatusProvider {
    /// semantic status 표현.
    type Status;
    /// 실패(손상된 프로젝트 등).
    type Error;

    /// raw status를 읽은 뒤 호출됩니다. `stellar_files`는 이번 status의 Stellar 파일 단위 상태입니다.
    ///
    /// 구현은 저장소·작업 트리를 **수정하지 않아야** 합니다(HEAD·Index는 임시 디렉터리에 materialize).
    fn semantic_status(
        &self,
        git: &GatedGitRunner,
        worktree: &Path,
        stellar_files: &[StellarFileStatus],
    ) -> Result<Self::Status, Self::Error>;
}

/// raw status와 semantic status 결과.
#[derive(Debug)]
pub struct ProjectStatus<S, E> {
    /// 기준(디스크에 저장된 파일, XIV.2.7).
    pub basis: SnapshotBasis,
    /// 저장소 요약(HEAD·upstream·변경 수·conflict).
    pub repository: RepositoryStatus,
    /// non-Stellar 파일 raw status(XIV.4.4).
    pub raw: Vec<RawFileStatus>,
    /// 경계를 넘는 rename/copy(raw 표시).
    pub cross_boundary: Vec<RawFileStatus>,
    /// Stellar 파일 단위 상태(XIV.4.3).
    pub stellar_files: Vec<StellarFileStatus>,
    /// semantic status. 실패해도 위 raw 정보는 유효합니다.
    pub semantic: Result<S, E>,
}

impl<S, E> ProjectStatus<S, E> {
    /// semantic status가 실패했는지.
    pub fn semantic_failed(&self) -> bool {
        self.semantic.is_err()
    }
}

/// raw status를 읽고 semantic status를 계산합니다(trust gate 적용, 읽기 전용).
///
/// raw status 실패만 `Err`입니다. semantic 실패는 [`ProjectStatus::semantic`]에 담깁니다.
pub fn read_project_status<P: SemanticStatusProvider>(
    git: &GatedGitRunner,
    worktree: &Path,
    provider: &P,
) -> Result<ProjectStatus<P::Status, P::Error>, GitOpError> {
    let report = read_status(git, worktree, StatusOptions::default())?;
    let operations = read_in_progress_operations(git, worktree)?;
    let repository = RepositoryStatus::from_report(&report, operations)?;
    let partition = partition_status(&report);
    let stellar_files = stellar_file_statuses(&partition.stellar);
    let semantic = provider.semantic_status(git, worktree, &stellar_files);
    Ok(ProjectStatus {
        basis: repository.basis(),
        repository,
        raw: partition.raw,
        cross_boundary: partition.cross_boundary,
        stellar_files,
        semantic,
    })
}
