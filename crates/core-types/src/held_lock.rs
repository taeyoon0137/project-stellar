//! 놓는 즉시 풀리는 파일 잠금.
//!
//! `flock(2)`은 같은 open file description의 마지막 fd가 닫힐 때 풀립니다. 같은 프로세스의 다른 thread가 자식 프로세스를
//! 만드는 순간에는 자식이 exec 전까지 fd 사본을 가지므로, 파일만 닫으면 잠금이 잠깐 더 남아 바로 다시 잡는 쪽이 실패할 수
//! 있습니다. 명시적으로 풀면 사본이 남아 있어도 바로 풀립니다(ADR-0186).

use std::fs::{File, TryLockError};

/// 쥐고 있는 배타 잠금. drop하면 fd 사본이 남아 있어도 풀립니다.
#[derive(Debug)]
pub struct HeldLock(File);

impl HeldLock {
    /// 기다리지 않고 배타 잠금을 잡습니다.
    pub fn try_exclusive(file: File) -> Result<HeldLock, TryLockError> {
        file.try_lock()?;
        Ok(HeldLock(file))
    }

    /// 잠근 파일.
    pub fn file(&self) -> &File {
        &self.0
    }
}

impl Drop for HeldLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::HeldLock;
    use std::fs::File;

    /// 자식 프로세스가 잠깐 갖는 fd 사본이 남아 있어도 다음 저장이 바로 잠금을 잡습니다.
    #[test]
    fn a_released_lock_is_free_while_a_copy_of_the_file_is_open() {
        let path = std::env::temp_dir().join(format!("stellar-held-lock-{}", std::process::id()));
        let held = HeldLock::try_exclusive(File::create(&path).unwrap()).unwrap();
        let copy = held.file().try_clone().unwrap();
        assert!(HeldLock::try_exclusive(File::open(&path).unwrap()).is_err());
        drop(held);
        let again = HeldLock::try_exclusive(File::open(&path).unwrap());
        std::fs::remove_file(&path).unwrap();
        assert!(again.is_ok());
        drop(copy);
    }
}
