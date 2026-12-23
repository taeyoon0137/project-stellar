//! 새 프로젝트 생성 요청과 사전 검증 (IV.4.1).
//!
//! [`ProjectCreateRequest`]는 새 프로젝트의 입력(부모 디렉터리·폴더 이름·프로젝트 이름)을
//! 담습니다. [`validate_create_request`]는 **사전 검증만** 수행하며 파일을 만들지 않습니다
//! (실제 생성은 IV.4.2 이후). 폴더 이름 규칙은 IV.2.1을 재사용합니다.

mod initial_document;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use stellar_git_porcelain::repo::{self, CommitReadiness, RepoError};
use stellar_git_porcelain::runner::GitRunner;
use stellar_git_porcelain::version::GitVersion;

use crate::folder_name::{validate_folder_name, FolderNameError};
use crate::fs_transaction::DirTransaction;
use crate::scaffold::write_default_scaffold;

/// 새 프로젝트 생성 요청.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectCreateRequest {
    /// 부모 디렉터리(여기 아래에 새 폴더 생성).
    pub parent_dir: PathBuf,
    /// 새 폴더 이름.
    pub folder_name: String,
    /// 사람이 읽는 프로젝트 이름.
    pub project_name: String,
}

/// 사전 검증 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateValidationError {
    /// 프로젝트 이름이 비어 있음.
    EmptyProjectName,
    /// 폴더 이름 규칙 위반(IV.2.1).
    InvalidFolderName(FolderNameError),
    /// 부모가 디렉터리가 아님(없거나 파일).
    ParentNotADirectory,
    /// 대상 경로(부모/폴더)가 이미 존재함.
    TargetExists,
    /// 부모 디렉터리에 쓰기 권한이 없음.
    ParentNotWritable,
}

impl std::fmt::Display for CreateValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CreateValidationError::EmptyProjectName => f.write_str("프로젝트 이름이 비어 있습니다"),
            CreateValidationError::InvalidFolderName(e) => write!(f, "폴더 이름 오류: {e}"),
            CreateValidationError::ParentNotADirectory => {
                f.write_str("부모 경로가 디렉터리가 아닙니다")
            }
            CreateValidationError::TargetExists => f.write_str("대상 경로가 이미 존재합니다"),
            CreateValidationError::ParentNotWritable => {
                f.write_str("부모 디렉터리에 쓰기 권한이 없습니다")
            }
        }
    }
}

impl std::error::Error for CreateValidationError {}

impl ProjectCreateRequest {
    /// 생성될 대상 경로(부모/폴더).
    pub fn target_path(&self) -> PathBuf {
        self.parent_dir.join(&self.folder_name)
    }
}

/// 생성 요청을 사전 검증합니다(파일을 만들지 않음; 쓰기 권한은 임시 probe로만 확인).
pub fn validate_create_request(
    request: &ProjectCreateRequest,
) -> Result<(), CreateValidationError> {
    if request.project_name.trim().is_empty() {
        return Err(CreateValidationError::EmptyProjectName);
    }
    validate_folder_name(&request.folder_name).map_err(CreateValidationError::InvalidFolderName)?;
    if !request.parent_dir.is_dir() {
        return Err(CreateValidationError::ParentNotADirectory);
    }
    if request.target_path().exists() {
        return Err(CreateValidationError::TargetExists);
    }
    if !is_writable(&request.parent_dir) {
        return Err(CreateValidationError::ParentNotWritable);
    }
    Ok(())
}

/// git init 이후 단계 실패 사유(폴더는 유지됨).
#[derive(Debug)]
pub enum IncompleteReason {
    /// user.name/email 누락으로 커밋 중단.
    MissingIdentity {
        /// `user.name` 누락.
        name_missing: bool,
        /// `user.email` 누락.
        email_missing: bool,
    },
    /// `git add` 단계 실패.
    AddFailed(RepoError),
    /// 커밋 단계 실패.
    CommitFailed(RepoError),
}

/// 프로젝트 생성 결과.
#[derive(Debug)]
pub enum ProjectCreated {
    /// 생성 완료(최초 커밋까지).
    Created {
        /// 생성된 프로젝트 경로.
        path: PathBuf,
    },
    /// git repo는 생성됐으나 이후 단계 실패 — **폴더를 삭제하지 않음**.
    InitializationIncomplete {
        /// 생성된(불완전) 프로젝트 경로.
        path: PathBuf,
        /// 실패 사유.
        reason: IncompleteReason,
    },
}

/// git init **이전/at** 실패(폴더가 롤백되어 제거됨).
#[derive(Debug)]
pub enum ProjectCreateError {
    /// 사전 검증 실패(아무 것도 생성되지 않음).
    Validation(CreateValidationError),
    /// 폴더 생성·scaffold io 오류(롤백됨).
    Io(std::io::ErrorKind),
    /// git init 실패(롤백됨).
    GitInit(RepoError),
}

impl std::fmt::Display for ProjectCreateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProjectCreateError::Validation(e) => write!(f, "사전 검증 실패: {e}"),
            ProjectCreateError::Io(kind) => write!(f, "파일시스템 오류(롤백됨): {kind:?}"),
            ProjectCreateError::GitInit(e) => write!(f, "git init 실패(롤백됨): {e}"),
        }
    }
}

impl std::error::Error for ProjectCreateError {}

/// 새 프로젝트를 생성합니다(검증 → 폴더 → scaffold → git init → add → 커밋).
///
/// **rollback 정책**(IV.4.7):
/// - git init **이전/at** 실패(검증·scaffold·init)는 생성한 폴더를 롤백해 제거하고 `Err`를
///   반환합니다.
/// - git init **이후** 실패(add·identity·commit)는 폴더를 **삭제하지 않고**
///   `Ok(InitializationIncomplete)`를 반환합니다(사용자가 복구 가능).
pub fn create_project(
    request: &ProjectCreateRequest,
    project_id: &str,
    runner: &GitRunner,
    version: &GitVersion,
) -> Result<ProjectCreated, ProjectCreateError> {
    create_with(request, project_id, runner, version, |_| Ok(()))
}

/// 새 편집 프로젝트를 생성합니다. 첫 문서·Page·View·Frame을 최초 commit 전에 generation 1로 저장합니다.
pub fn create_editable_project(
    request: &ProjectCreateRequest,
    runner: &GitRunner,
    version: &GitVersion,
) -> Result<ProjectCreated, ProjectCreateError> {
    let ids = crate::new_ids::new_ids().map_err(|e| ProjectCreateError::Io(e.kind()))?;
    create_with(request, &ids[0].to_string(), runner, version, |root| {
        initial_document::save(root, ids)
    })
}

fn create_with(
    request: &ProjectCreateRequest,
    project_id: &str,
    runner: &GitRunner,
    version: &GitVersion,
    initialize: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<ProjectCreated, ProjectCreateError> {
    validate_create_request(request).map_err(ProjectCreateError::Validation)?;

    // 폴더 생성 트랜잭션(commit 전 드롭되면 롤백).
    let tx = DirTransaction::create(&request.target_path())
        .map_err(|e| ProjectCreateError::Io(e.kind()))?;

    // scaffold(pre-init): 실패 시 tx 드롭 → 롤백.
    if let Err(e) = write_default_scaffold(tx.path(), &request.project_name, project_id) {
        return Err(ProjectCreateError::Io(e.kind()));
    }

    initialize(tx.path()).map_err(|e| ProjectCreateError::Io(e.kind()))?;

    // git init(at-init): 실패 시 tx 드롭 → 롤백.
    if let Err(e) = repo::git_init_main(runner, version, tx.path()) {
        return Err(ProjectCreateError::GitInit(e));
    }

    // git init 성공 → 이후 실패는 폴더를 유지. 롤백 취소.
    let path = tx.path().to_path_buf();
    tx.commit();

    // post-init: add + identity 검사.
    let readiness = match repo::stage_and_check_identity(runner, &path) {
        Ok(r) => r,
        Err(e) => {
            return Ok(ProjectCreated::InitializationIncomplete {
                path,
                reason: IncompleteReason::AddFailed(e),
            });
        }
    };
    if let CommitReadiness::HaltedMissingIdentity {
        name_missing,
        email_missing,
    } = readiness
    {
        return Ok(ProjectCreated::InitializationIncomplete {
            path,
            reason: IncompleteReason::MissingIdentity {
                name_missing,
                email_missing,
            },
        });
    }

    // 커밋(post-init): 실패해도 폴더 유지.
    if let Err(e) = repo::create_initial_commit(runner, &path) {
        return Ok(ProjectCreated::InitializationIncomplete {
            path,
            reason: IncompleteReason::CommitFailed(e),
        });
    }

    Ok(ProjectCreated::Created { path })
}

/// 디렉터리 쓰기 권한을 임시 probe 파일로 확인합니다(즉시 삭제).
fn is_writable(dir: &Path) -> bool {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let probe = dir.join(format!(".stellar-write-probe-{}-{n}", std::process::id()));
    match std::fs::File::create_new(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_git::{hermetic_runner, system_git};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use stellar_git_porcelain::runner::argv;

    const ID: &str = "0195c530-3acd-7bc1-8414-c213f61cb965";

    struct TempDir {
        path: PathBuf,
    }
    impl TempDir {
        fn new() -> TempDir {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("stellar-create-test-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            TempDir { path }
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn request(parent: &Path, folder: &str) -> ProjectCreateRequest {
        ProjectCreateRequest {
            parent_dir: parent.to_path_buf(),
            folder_name: folder.to_string(),
            project_name: "My Project".to_string(),
        }
    }

    // --- IV.4.7: rollback 정책 fault injection ---

    /// identity 없는 새 프로젝트도 열리고 원본이 stage되며, 같은 자리에 다시 만들거나 쓰기가 실패해도 있던 파일이
    /// 남습니다. commit까지 끝나는 경우는 FFI 생성 시험이 봅니다.
    #[test]
    fn editable_project_is_openable_and_original_files_survive_every_outcome() {
        use crate::saved_project::SavedProjectLoader;
        let runner = hermetic_runner(system_git());
        // `init -b`를 쓰는 버전. 실제 Git이 더 낮으면 아래 생성이 실패합니다.
        let version = GitVersion {
            major: 2,
            minor: 28,
            patch: 0,
            raw: String::new(),
        };
        let dir = TempDir::new();
        let req = request(&dir.path, "한글 UI");
        let saved = create_editable_project(&req, &runner, &version).unwrap();
        assert!(
            matches!(
                saved,
                ProjectCreated::InitializationIncomplete {
                    reason: IncompleteReason::MissingIdentity { .. },
                    ..
                }
            ),
            "{saved:?}"
        );
        let root = req.target_path();
        let loaded = SavedProjectLoader::new().open(&root).unwrap();
        assert_eq!(loaded.generation_number(), 1);
        let ids = loaded.document_ids().unwrap();
        assert_eq!(ids.len(), 1);
        let records = loaded
            .load_document(ids[0])
            .unwrap()
            .model
            .to_records()
            .unwrap();
        assert_eq!(records.definition.pages.len(), 1);
        assert_eq!(records.definition.pages[0].views.len(), 1);
        assert_eq!(records.nodes.len(), 1);
        assert_eq!(
            records.nodes[0].id,
            records.definition.pages[0].views[0].root_frame
        );
        // Git 원본은 텍스트 원본이고 chunk cache는 Git 밖입니다(ADR-0122).
        let staged = runner.run(&argv(["ls-files"]), &root).unwrap();
        assert!(staged.success());
        let staged = String::from_utf8(staged.stdout).unwrap();
        assert!(
            staged.lines().any(|l| l == "design/document.stellar.yaml"),
            "{staged}"
        );
        assert!(
            !staged.lines().any(|l| l.starts_with(".stellar/cache/")),
            "{staged}"
        );
        assert!(stellar_storage::generation::current::current_pointer_path(&root).is_file());

        std::fs::write(root.join("keep.txt"), b"keep").unwrap();
        assert!(matches!(
            create_editable_project(&req, &runner, &version),
            Err(ProjectCreateError::Validation(
                CreateValidationError::TargetExists
            ))
        ));
        assert_eq!(std::fs::read(root.join("keep.txt")).unwrap(), b"keep");
        assert_eq!(
            SavedProjectLoader::new().open(&root).unwrap().project_id,
            loaded.project_id
        );

        let req = request(&dir.path, "rollback");
        assert!(create_with(&req, ID, &runner, &version, |_| Err(
            std::io::ErrorKind::WriteZero.into()
        ))
        .is_err());
        assert!(!req.target_path().exists());
        assert!(root.join("keep.txt").exists());
    }
}
