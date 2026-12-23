//! 폴더 생성 트랜잭션 (IV.4.2).
//!
//! [`DirTransaction`]은 새 폴더를 생성하고, **`commit` 없이 드롭되면 생성한 폴더(와 그 안에
//! 만든 내용)를 제거**합니다(롤백). 생성 이후 어느 단계에서 실패하더라도 `?`로 일찍 반환하면
//! 가드가 드롭되며 롤백되어, **원래 부모 디렉터리가 오염되지 않습니다**.
//!
//! 폴더는 `create_dir`로 만들므로(이미 존재하면 실패), 트랜잭션이 잡는 폴더는 항상 **이 호출이
//! 새로 만든 것**입니다 — 롤백이 타인의 데이터를 지우지 않습니다.

use std::io;
use std::path::{Path, PathBuf};

/// 새로 만든 폴더의 생명주기를 관리하는 트랜잭션 가드.
#[derive(Debug)]
pub struct DirTransaction {
    path: PathBuf,
    committed: bool,
}

impl DirTransaction {
    /// `target` 폴더를 새로 만듭니다(이미 존재하거나 부모가 없으면 실패). 트랜잭션을 반환합니다.
    pub fn create(target: &Path) -> io::Result<DirTransaction> {
        std::fs::create_dir(target)?;
        Ok(DirTransaction {
            path: target.to_path_buf(),
            committed: false,
        })
    }

    /// 생성한 폴더 경로.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 트랜잭션을 확정합니다(드롭 시 롤백하지 않음).
    pub fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for DirTransaction {
    fn drop(&mut self) {
        if !self.committed {
            // 롤백: 우리가 만든 폴더와 그 안에 만든 내용을 모두 제거.
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}
