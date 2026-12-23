//! 기존 Git 이력의 LFS 변환 미지원 (XIII.7.4).
//!
//! `git lfs migrate import/export`는 commit을 다시 써서 이력(commit ID)을 바꿉니다. Stellar는 기존 이력을
//! 자동·수동 어느 쪽으로도 마이그레이션하지 않습니다(아키텍처 29.2). 요청 경로는 타입으로 남겨 두되
//! [`migrate_lfs_history`]는 항상 [`UnsupportedOperation`]을 반환하며 Git 프로세스를 만들지 않습니다.
//! 성공 타입이 [`Infallible`]이라 성공 값을 만들 수 없습니다.
//!
//! LFS 추적은 승인 후 `git lfs track`(XIII.7.3)으로 **앞으로의 commit**에만 적용합니다.

use std::convert::Infallible;
use std::path::Path;

use crate::trust::GatedGitRunner;

/// 이력 변환 방향.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LfsMigrationMode {
    /// 기존 blob을 LFS pointer로 변환(`git lfs migrate import`).
    Import,
    /// LFS pointer를 일반 blob으로 되돌림(`git lfs migrate export`).
    Export,
}

/// 이력 변환 요청(지원하지 않음).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LfsMigrationRequest {
    /// 방향.
    pub mode: LfsMigrationMode,
    /// 대상 패턴.
    pub patterns: Vec<String>,
}

/// 지원하지 않는 연산.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnsupportedOperation {
    /// 연산 이름(고정 문자열).
    pub operation: &'static str,
}

impl UnsupportedOperation {
    /// 고정 오류 코드.
    pub const CODE: &'static str = "unsupported-operation";

    /// 고정 오류 코드.
    pub fn code(&self) -> &'static str {
        Self::CODE
    }
}

impl std::fmt::Display for UnsupportedOperation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "지원하지 않는 연산입니다: {}. Stellar는 기존 Git 이력을 다시 쓰지 않습니다",
            self.operation
        )
    }
}

impl std::error::Error for UnsupportedOperation {}

/// 기존 이력의 LFS 변환 요청을 거부합니다(항상 [`UnsupportedOperation`], 프로세스 생성 0).
pub fn migrate_lfs_history(
    _git: &GatedGitRunner,
    _worktree_root: &Path,
    request: &LfsMigrationRequest,
) -> Result<Infallible, UnsupportedOperation> {
    Err(UnsupportedOperation {
        operation: match request.mode {
            LfsMigrationMode::Import => "git lfs migrate import",
            LfsMigrationMode::Export => "git lfs migrate export",
        },
    })
}
