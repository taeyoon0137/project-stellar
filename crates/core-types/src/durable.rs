//! 파일과 폴더의 변경을 디스크까지 기록합니다.

use std::fs::File;
use std::io;

/// 이 환경 변수가 있으면 debug 빌드가 디스크 강제 기록을 건너뜁니다. 저장소의 `.cargo/config.toml`이 cargo 실행에만
/// 설정하며, 테스트가 매번 수십 ms를 기다리지 않게 합니다.
pub const SKIP_SYNC_ENV: &str = "STELLAR_TEST_SKIP_SYNC";

/// `file`의 내용과 metadata를 디스크까지 기록합니다. release 빌드는 항상 기록합니다.
pub fn sync(file: &File) -> io::Result<()> {
    #[cfg(debug_assertions)]
    {
        static SKIP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *SKIP.get_or_init(|| std::env::var_os(SKIP_SYNC_ENV).is_some()) {
            return Ok(());
        }
    }
    file.sync_all()
}
