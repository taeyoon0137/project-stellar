//! 커밋 실행 (XIV.8.2~XIV.8.3).
//!
//! commit message는 **stdin**으로 시스템 Git에 전달합니다(`git commit --file=-`). message는 argv에
//! 들어가지 않으므로 shell escaping·quote에 의존하지 않고, `-`로 시작하는 줄이나 shell
//! metacharacter도 그대로 message 내용이 됩니다.
//!
//! `--cleanup=verbatim`을 명시해 사용자 config(`commit.cleanup`)와 무관하게 message를 바꾸지
//! 않습니다(주석처럼 보이는 `#` 줄·공백 보존). hooks는 Git이 그대로 실행하며 우회하지 않습니다.
//! 모든 실행은 trust gate(XIV.1.1)를 거칩니다.
//!
//! 커밋 전에 author·committer identity(Git과 같은 순서: 환경 변수 → `author.*`/`committer.*` →
//! `user.*` → `EMAIL`)를 확인하고, 누락되면 `git commit`을 실행하지 않고
//! [`CommitError::MissingIdentity`]로 누락 항목을 구조화해 반환합니다(XIV.8.3).
//! Stellar는 global·local Git config를 **자동으로 수정하지 않습니다**. 설정은 UI 안내에 따라
//! 사용자가 직접 합니다.

use std::path::Path;

use crate::command::{GitCommandFailure, GitCommandResult};
use crate::identity::{resolve_commit_identity, IdentityReadError};
use crate::runner::argv;
use crate::trust::{GatedGitRunner, GatedRunError};

/// commit message 전달 argv(message 자체는 포함하지 않음).
pub const COMMIT_FROM_STDIN_ARGS: [&str; 3] = ["commit", "--file=-", "--cleanup=verbatim"];

pub use crate::identity::{IdentityKey, MissingIdentity};

/// 커밋 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitError {
    /// trust gate 거부 또는 Git 실행 실패.
    Gate(GatedRunError),
    /// message에 NUL 문자가 있어 Git commit message로 전달할 수 없음(Git 미실행).
    MessageContainsNul,
    /// `user.name`/`user.email` 미설정으로 커밋을 실행하지 않음(Git config는 수정하지 않음).
    MissingIdentity(MissingIdentity),
    /// `git commit` 비영 종료(hook 실패·빈 message 등, Git 결과 보존).
    Git(GitCommandFailure),
}

impl std::fmt::Display for CommitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CommitError::Gate(e) => write!(f, "{e}"),
            CommitError::MessageContainsNul => {
                f.write_str("commit message에 NUL 문자를 넣을 수 없습니다")
            }
            CommitError::MissingIdentity(missing) => {
                let keys: Vec<&str> = missing
                    .missing_keys()
                    .into_iter()
                    .map(IdentityKey::config_key)
                    .collect();
                write!(
                    f,
                    "Git 사용자 identity가 설정되지 않았습니다({}). 설정 후 다시 커밋하세요",
                    keys.join(", ")
                )
            }
            CommitError::Git(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for CommitError {}

/// staged 변경을 `message`로 커밋합니다(message는 stdin으로 전달).
pub fn commit_with_message(
    git: &GatedGitRunner,
    worktree: &Path,
    message: &str,
) -> Result<(), CommitError> {
    if message.contains('\0') {
        return Err(CommitError::MessageContainsNul);
    }
    if let Some(missing) = check_commit_identity(git, worktree)? {
        return Err(CommitError::MissingIdentity(missing));
    }
    let output = git
        .run_with_input(&argv(COMMIT_FROM_STDIN_ARGS), worktree, message.as_bytes())
        .map_err(CommitError::Gate)?;
    GitCommandResult::from(output)
        .require_success()
        .map_err(CommitError::Git)?;
    Ok(())
}

/// 커밋 전에 author·committer identity가 명시적으로 설정되어 있는지 확인합니다(읽기 전용).
///
/// 해석 순서는 Git과 같습니다(`GIT_AUTHOR_*`/`GIT_COMMITTER_*` 환경 → `author.*`/`committer.*` →
/// `user.*` → `EMAIL`, [`crate::identity`] 참고). 모두 있으면 `None`, 하나라도 없으면 누락 항목을
/// 반환합니다. config를 쓰지 않습니다.
pub fn check_commit_identity(
    git: &GatedGitRunner,
    worktree: &Path,
) -> Result<Option<MissingIdentity>, CommitError> {
    resolve_commit_identity(git, worktree).map_err(|e| match e {
        IdentityReadError::Gate(gate) => CommitError::Gate(gate),
        IdentityReadError::Git(failure) => CommitError::Git(failure),
    })
}
