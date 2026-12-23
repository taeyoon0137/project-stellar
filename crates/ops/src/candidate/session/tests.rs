use super::*;
use std::cell::RefCell;

use super::super::git_port::StageBlob;

/// 메모리 Git: unmerged 목록과 blob을 돌려주고 호출을 기록합니다.
#[derive(Default)]
pub(crate) struct MemoryGit {
    pub(crate) entries: RefCell<Vec<UnmergedEntry>>,
    blobs: RefCell<BTreeMap<String, Vec<u8>>>,
    pub(crate) calls: RefCell<Vec<String>>,
}

impl MemoryGit {
    /// 경로 하나의 세 stage(빈 bytes = 그 stage 없음).
    pub(crate) fn conflict(&self, path: &str, stages: [&[u8]; 3]) {
        let mut entry = UnmergedEntry {
            path: PathBuf::from(path),
            stages: [None, None, None],
        };
        for (index, bytes) in stages.into_iter().enumerate() {
            if bytes.is_empty() {
                continue;
            }
            let oid = format!("{path}#{index}");
            self.blobs.borrow_mut().insert(oid.clone(), bytes.to_vec());
            entry.stages[index] = Some(StageBlob {
                mode: "100644".into(),
                oid,
            });
        }
        self.entries.borrow_mut().push(entry);
    }
}

impl MergeGit for MemoryGit {
    fn unmerged(&self, _: &Path) -> Result<Vec<UnmergedEntry>, GitPortError> {
        self.calls.borrow_mut().push("unmerged".into());
        Ok(self.entries.borrow().clone())
    }
    fn blob(&self, _: &Path, oid: &str, _: u64) -> Result<Vec<u8>, GitPortError> {
        self.blobs
            .borrow()
            .get(oid)
            .cloned()
            .ok_or_else(|| GitPortError(format!("blob {oid} 없음")))
    }
    fn add(&self, _: &Path, paths: &[PathBuf]) -> Result<(), GitPortError> {
        self.calls.borrow_mut().push(format!("add {}", paths.len()));
        let mut entries = self.entries.borrow_mut();
        entries.retain(|e| !paths.contains(&e.path));
        Ok(())
    }
    fn operation(&self, _: &Path) -> Result<GitOperation, GitPortError> {
        self.calls.borrow_mut().push("operation".into());
        Ok(GitOperation::Merge)
    }
    fn local_config(&self, _: &Path, _: &str) -> Result<Option<String>, GitPortError> {
        Ok(None)
    }
    fn set_local_config(&self, _: &Path, key: &str, _: &str) -> Result<(), GitPortError> {
        self.calls.borrow_mut().push(format!("config {key}"));
        Ok(())
    }
}
