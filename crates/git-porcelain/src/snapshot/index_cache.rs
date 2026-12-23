//! index 파일이 그대로일 때 `git ls-files --stage`를 다시 실행하지 않게 하는 보관값.
//!
//! index snapshot은 index 파일 내용만으로 정해집니다. 그래서 읽을 때마다 index 파일을 다시 읽어 **bytes 전체가 같을
//! 때만** 앞서 Git이 해석한 결과를 돌려줍니다. 한 byte라도 다르거나 파일을 읽지 못하면 Git을 다시 실행하므로, 다른
//! 프로그램이 index를 바꿨는지 확인하는 검사는 그대로 동작합니다. index 형식은 해석하지 않습니다.
//!
//! index 경로는 [`crate::location::locate_repository`]가 Git에 물어 기록한 값만 씁니다. 실행기가 저장소나 index를 환경
//! 변수로 바꾸면 쓰지 않습니다.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::index::IndexSnapshot;
use crate::runner::GitRunner;

/// 보관할 index 파일의 최대 크기. 넘으면 매번 Git으로 읽습니다.
const MAX_INDEX_BYTES: u64 = 16 * 1024 * 1024;

/// 저장소·index 위치를 바꾸는 환경 변수.
pub(crate) const REDIRECTING_ENV: [&str; 4] = [
    "GIT_INDEX_FILE",
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
];

#[derive(Debug)]
struct Entry {
    root: PathBuf,
    index: PathBuf,
    read: Option<(Witness, IndexSnapshot)>,
}

/// 같은 index임을 확인하는 원시 bytes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Witness {
    /// `.git`이 파일(linked worktree)이면 그 내용. 가리키는 Git dir가 바뀌면 달라집니다.
    git_file: Option<Vec<u8>>,
    index: Vec<u8>,
}

/// 실행기와 그 사본이 함께 쓰는 보관값(저장소 하나).
#[derive(Debug, Clone, Default)]
pub(crate) struct IndexCache(Arc<Mutex<Option<Entry>>>);

impl IndexCache {
    fn lock(&self) -> MutexGuard<'_, Option<Entry>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Git이 알려 준 worktree root와 index 경로를 기록합니다.
    pub(crate) fn locate(&self, runner: &GitRunner, root: &Path, index: PathBuf) {
        if redirected(runner) {
            return;
        }
        let mut entry = self.lock();
        if !entry
            .as_ref()
            .is_some_and(|known| known.root == root && known.index == index)
        {
            *entry = Some(Entry {
                root: root.to_path_buf(),
                index,
                read: None,
            });
        }
    }

    /// `root`가 기록한 worktree root인지.
    pub(crate) fn knows(&self, runner: &GitRunner, root: &Path) -> bool {
        !redirected(runner) && self.lock().as_ref().is_some_and(|e| e.root == root)
    }

    /// 지금 index 파일의 bytes. 기록한 root가 아니거나 읽을 수 없으면 `None`입니다.
    pub(crate) fn observe(&self, runner: &GitRunner, root: &Path) -> Option<Witness> {
        if redirected(runner) {
            return None;
        }
        let index = self
            .lock()
            .as_ref()
            .filter(|entry| entry.root == root)?
            .index
            .clone();
        let dot_git = root.join(".git");
        let git_file = if std::fs::symlink_metadata(&dot_git).ok()?.is_file() {
            Some(std::fs::read(&dot_git).ok()?)
        } else {
            None
        };
        let meta = std::fs::symlink_metadata(&index).ok()?;
        if !meta.is_file() || meta.len() > MAX_INDEX_BYTES {
            return None;
        }
        Some(Witness {
            git_file,
            index: std::fs::read(&index).ok()?,
        })
    }

    /// `witness`와 같은 bytes에서 Git이 해석한 결과.
    pub(crate) fn get(&self, root: &Path, witness: &Witness) -> Option<IndexSnapshot> {
        let entry = self.lock();
        let (known, snapshot) = entry.as_ref().filter(|e| e.root == root)?.read.as_ref()?;
        (known == witness).then(|| snapshot.clone())
    }

    /// Git 실행 앞뒤의 bytes가 같을 때만 결과를 보관합니다.
    pub(crate) fn put(
        &self,
        runner: &GitRunner,
        root: &Path,
        before: Witness,
        snapshot: &IndexSnapshot,
    ) {
        if self.observe(runner, root).as_ref() != Some(&before) {
            return;
        }
        if let Some(entry) = self.lock().as_mut().filter(|e| e.root == root) {
            entry.read = Some((before, snapshot.clone()));
        }
    }
}

fn redirected(runner: &GitRunner) -> bool {
    REDIRECTING_ENV
        .iter()
        .any(|name| runner.child_env_var(name).is_some())
}

#[cfg(test)]
mod tests {
    use crate::fixture::GitFixture;
    use crate::location::locate_repository;
    use crate::snapshot::read_index_snapshot;

    /// 다른 프로그램이 index를 바꾸면 보관값을 쓰지 않습니다. 쓰면 그 변경을 덮어쓸 수 있습니다.
    #[test]
    fn an_index_changed_by_another_program_is_read_again() {
        let fx = GitFixture::with_system_git("index-cache").unwrap().unwrap();
        fx.write("a", b"1").unwrap();
        fx.git(["add", "a"]).unwrap();
        let git = fx.gated();
        let root = locate_repository(&git, fx.work()).unwrap().worktree_root;
        let first = read_index_snapshot(&git, &root).unwrap();
        let started = git.spawn_count();
        assert_eq!(read_index_snapshot(&git, &root).unwrap(), first);
        assert_eq!(git.spawn_count(), started);

        // 크기가 같은 index로 바꿉니다.
        fx.write("a", b"2").unwrap();
        fx.git(["add", "a"]).unwrap();
        assert_ne!(read_index_snapshot(&git, &root).unwrap(), first);
    }
}
