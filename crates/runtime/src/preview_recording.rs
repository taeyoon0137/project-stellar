//! 프리뷰 입력 기록 파일 저장소 (XXX.4.2, ADR-0141 결정 1).
//!
//! 프리뷰 입력 기록(`stellar-preview-replay v1`, 형식은 `stellar_prototype::recording`)은 프로젝트 working tree를 바꾸지
//! 않도록 **프로젝트 밖 사용자 위치**에만 씁니다. 이 module은 그 위치 규칙과 파일 쓰기·읽기, 기록 대상 hash 계산을
//! 맡습니다. 기록 내용(텍스트)은 만들거나 해석하지 않습니다.
//!
//! - 기본 위치: OS 사용자 데이터 영역(`stellar_project::trust_store::os_user_data_base`) 아래
//!   `<APP_DATA_DIR>/preview-recordings/`([`default_dir`]). 처음 쓸 때 폴더를 만듭니다.
//! - 사용자가 고른 위치([`save`])도 받지만, 절대 경로여야 하고 `..` 구성 요소가 없어야 하며, 이미 있는 가장 가까운 조상을
//!   실제 경로로 풀었을 때(symlink 해석) 프로젝트 root 안이면 거부합니다([`RecordingStoreError::InsideProject`]). 대상
//!   파일이 이미 있으면 그 파일의 실제 경로로 다시 검사합니다(프로젝트 안을 가리키는 symlink 거부). 부모 폴더는 이미
//!   있어야 합니다.
//! - 쓰기는 `stellar_storage::atomic_file::write_file_atomic`(temp → sync → rename)입니다.
//! - 읽기([`load`])는 일반 파일만, [`MAX_RECORDING_BYTES`] 이하만, UTF-8만 받습니다.
//! - [`subject_hash`]: 기록 대상 문서 입력 bytes(`stellar_prototype::recording::subject_bytes`)의 SHA-256입니다. 저장소의
//!   content hash와 같은 함수(`stellar_storage::hash::ContentHash`)를 씁니다.
//!
//! 기록·재생은 인터랙션 동기 경로가 아닌 명시 동작(기록 저장·재생 열기)에서만 부릅니다(아키텍처 6.4: 저장은 동기
//! 경로에서 실행 금지).

use std::fmt;
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};

use stellar_ops::lock::APP_DATA_DIR;
use stellar_project::trust_store::os_user_data_base;
use stellar_storage::atomic_file::write_file_atomic;
use stellar_storage::hash::ContentHash;

/// 사용자 데이터 영역 아래 기록 폴더 이름.
pub const RECORDINGS_DIR: &str = "preview-recordings";

/// 기록 파일 확장자(`stellar_prototype::recording::RECORDING_EXTENSION`과 같은 값).
pub const RECORDING_EXTENSION: &str = "stellar-preview-replay";

/// 읽는 기록 파일 크기 상한(bytes).
pub const MAX_RECORDING_BYTES: u64 = 64 * 1024 * 1024;

/// 기록 저장소 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordingStoreError {
    /// OS 사용자 데이터 영역을 알 수 없습니다.
    NoUserDataDir,
    /// 절대 경로가 아니거나 `..`가 있습니다.
    InvalidPath {
        /// 경로.
        path: PathBuf,
    },
    /// 기록 이름이 파일 이름 하나가 아닙니다.
    InvalidName {
        /// 이름.
        name: String,
    },
    /// 위치가 프로젝트 안입니다.
    InsideProject {
        /// 실제 경로.
        path: PathBuf,
    },
    /// 일반 파일이 아닙니다.
    NotRegularFile {
        /// 경로.
        path: PathBuf,
    },
    /// 크기 상한을 넘습니다.
    TooLarge {
        /// 크기.
        bytes: u64,
    },
    /// UTF-8 텍스트가 아닙니다.
    NotUtf8,
    /// 파일 입출력 오류.
    Io {
        /// 종류.
        kind: ErrorKind,
        /// 설명.
        message: String,
    },
}

impl fmt::Display for RecordingStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecordingStoreError::NoUserDataDir => write!(f, "사용자 데이터 폴더를 알 수 없습니다"),
            RecordingStoreError::InvalidPath { path } => {
                write!(
                    f,
                    "기록 위치는 `..` 없는 절대 경로여야 합니다: {}",
                    path.display()
                )
            }
            RecordingStoreError::InvalidName { name } => {
                write!(f, "기록 이름은 파일 이름 하나여야 합니다: {name}")
            }
            RecordingStoreError::InsideProject { path } => {
                write!(f, "기록 파일은 프로젝트 밖에 둡니다: {}", path.display())
            }
            RecordingStoreError::NotRegularFile { path } => {
                write!(f, "일반 파일이 아닙니다: {}", path.display())
            }
            RecordingStoreError::TooLarge { bytes } => {
                write!(f, "기록 파일이 너무 큽니다: {bytes} bytes")
            }
            RecordingStoreError::NotUtf8 => write!(f, "기록 파일이 UTF-8 텍스트가 아닙니다"),
            RecordingStoreError::Io { kind, message } => write!(f, "{kind:?}: {message}"),
        }
    }
}

impl std::error::Error for RecordingStoreError {}

fn io(error: std::io::Error) -> RecordingStoreError {
    RecordingStoreError::Io {
        kind: error.kind(),
        message: error.to_string(),
    }
}

/// 기본 기록 폴더(만들지 않음).
pub fn default_dir() -> Result<PathBuf, RecordingStoreError> {
    os_user_data_base()
        .map(|base| base.join(APP_DATA_DIR).join(RECORDINGS_DIR))
        .ok_or(RecordingStoreError::NoUserDataDir)
}

/// 기록 대상 문서 입력 bytes의 SHA-256.
pub fn subject_hash(bytes: &[u8]) -> [u8; 32] {
    *ContentHash::compute(bytes).digest()
}

fn check_absolute(path: &Path) -> Result<(), RecordingStoreError> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(RecordingStoreError::InvalidPath {
            path: path.to_path_buf(),
        });
    }
    Ok(())
}

/// `path`의 실제 경로: 이미 있는 가장 가까운 조상을 canonicalize하고 나머지 구성 요소를 붙입니다.
fn resolved(path: &Path) -> Result<PathBuf, RecordingStoreError> {
    let mut rest = Vec::new();
    let mut current = path.to_path_buf();
    loop {
        match std::fs::canonicalize(&current) {
            Ok(real) => {
                let mut out = real;
                for part in rest.iter().rev() {
                    out.push(part);
                }
                return Ok(out);
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let Some(name) = current.file_name().map(|n| n.to_os_string()) else {
                    return Err(io(e));
                };
                rest.push(name);
                if !current.pop() {
                    return Err(io(e));
                }
            }
            Err(e) => return Err(io(e)),
        }
    }
}

/// `target`이 기록 파일을 둘 수 있는 위치인지 검사하고 실제 경로를 돌려줍니다(module 문서 규칙).
pub fn check_location(project_root: &Path, target: &Path) -> Result<PathBuf, RecordingStoreError> {
    check_absolute(target)?;
    let project = std::fs::canonicalize(project_root).map_err(io)?;
    let real = resolved(target)?;
    if real.starts_with(&project) {
        return Err(RecordingStoreError::InsideProject { path: real });
    }
    Ok(real)
}

/// 기록 텍스트를 사용자가 고른 `target`에 씁니다. 부모 폴더는 이미 있어야 합니다. 쓴 실제 경로를 돌려줍니다.
pub fn save(
    project_root: &Path,
    target: &Path,
    text: &str,
) -> Result<PathBuf, RecordingStoreError> {
    let real = check_location(project_root, target)?;
    match std::fs::symlink_metadata(&real) {
        Ok(meta) if !meta.is_file() => {
            return Err(RecordingStoreError::NotRegularFile { path: real });
        }
        Ok(_) | Err(_) => {}
    }
    write_file_atomic(&real, text.as_bytes()).map_err(io)?;
    Ok(real)
}

/// 기록 텍스트를 기본 기록 폴더 `dir`(보통 [`default_dir`])에 `<name>.stellar-preview-replay`로 씁니다. 폴더가 없으면
/// 만듭니다. `name`은 경로 구분자·`.`으로 시작하는 이름이 아닌 파일 이름 하나입니다.
pub fn save_named(
    project_root: &Path,
    dir: &Path,
    name: &str,
    text: &str,
) -> Result<PathBuf, RecordingStoreError> {
    let valid = !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    if !valid {
        return Err(RecordingStoreError::InvalidName {
            name: name.to_owned(),
        });
    }
    let target = dir.join(format!("{name}.{RECORDING_EXTENSION}"));
    // 폴더를 만들기 전에 위치를 검사합니다(프로젝트 안에 폴더를 만들지 않음).
    check_location(project_root, &target)?;
    std::fs::create_dir_all(dir).map_err(io)?;
    save(project_root, &target, text)
}

/// 기록 파일을 읽습니다(일반 파일, 크기 상한, UTF-8).
pub fn load(path: &Path) -> Result<String, RecordingStoreError> {
    check_absolute(path)?;
    let meta = std::fs::metadata(path).map_err(io)?;
    if !meta.is_file() {
        return Err(RecordingStoreError::NotRegularFile {
            path: path.to_path_buf(),
        });
    }
    if meta.len() > MAX_RECORDING_BYTES {
        return Err(RecordingStoreError::TooLarge { bytes: meta.len() });
    }
    let file = std::fs::File::open(path).map_err(io)?;
    let mut bytes = Vec::new();
    file.take(MAX_RECORDING_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() as u64 > MAX_RECORDING_BYTES {
        return Err(RecordingStoreError::TooLarge {
            bytes: bytes.len() as u64,
        });
    }
    String::from_utf8(bytes).map_err(|_| RecordingStoreError::NotUtf8)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> TempDir {
            let n = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "stellar-preview-recording-{tag}-{}-{n}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            TempDir(std::fs::canonicalize(&path).unwrap())
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn saves_outside_the_project_and_reads_back() {
        let project = TempDir::new("project");
        let user = TempDir::new("user");
        let dir = user.0.join("recordings");
        let path = save_named(&project.0, &dir, "toggle-1", "stellar-preview-replay v1\n").unwrap();
        assert!(path.starts_with(&user.0));
        assert_eq!(
            path.file_name().unwrap().to_str().unwrap(),
            "toggle-1.stellar-preview-replay"
        );
        assert_eq!(load(&path).unwrap(), "stellar-preview-replay v1\n");
        // 프로젝트 폴더에는 아무것도 생기지 않습니다.
        assert_eq!(std::fs::read_dir(&project.0).unwrap().count(), 0);
    }

    #[test]
    fn refuses_locations_inside_the_project() {
        let project = TempDir::new("inside");
        let inside = project.0.join("design").join("x.stellar-preview-replay");
        assert!(matches!(
            check_location(&project.0, &inside),
            Err(RecordingStoreError::InsideProject { .. })
        ));
        assert!(matches!(
            save_named(&project.0, &project.0.join(".stellar"), "a", "x"),
            Err(RecordingStoreError::InsideProject { .. })
        ));
        // 폴더를 만들지 않았습니다.
        assert!(!project.0.join(".stellar").exists());
        assert!(matches!(
            check_location(&project.0, Path::new("relative/x")),
            Err(RecordingStoreError::InvalidPath { .. })
        ));
        let outside = TempDir::new("outside");
        let sneaky = outside.0.join("..").join("x");
        assert!(matches!(
            check_location(&project.0, &sneaky),
            Err(RecordingStoreError::InvalidPath { .. })
        ));
        for bad in ["", ".hidden", "a/b", "a b"] {
            assert!(matches!(
                save_named(&project.0, &outside.0, bad, "x"),
                Err(RecordingStoreError::InvalidName { .. })
            ));
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinks_into_the_project() {
        let project = TempDir::new("link-project");
        let user = TempDir::new("link-user");
        let link = user.0.join("into-project");
        std::os::unix::fs::symlink(&project.0, &link).unwrap();
        assert!(matches!(
            save(&project.0, &link.join("x.stellar-preview-replay"), "x"),
            Err(RecordingStoreError::InsideProject { .. })
        ));
        let file_link = user.0.join("file-link.stellar-preview-replay");
        std::fs::write(project.0.join("victim"), "keep").unwrap();
        std::os::unix::fs::symlink(project.0.join("victim"), &file_link).unwrap();
        assert!(matches!(
            save(&project.0, &file_link, "x"),
            Err(RecordingStoreError::InsideProject { .. })
        ));
        assert_eq!(
            std::fs::read_to_string(project.0.join("victim")).unwrap(),
            "keep"
        );
    }

    #[test]
    fn load_rejects_non_text_and_directories() {
        let user = TempDir::new("load");
        assert!(matches!(
            load(&user.0),
            Err(RecordingStoreError::NotRegularFile { .. })
        ));
        let bad = user.0.join("bad.stellar-preview-replay");
        std::fs::write(&bad, [0xff, 0xfe]).unwrap();
        assert_eq!(load(&bad), Err(RecordingStoreError::NotUtf8));
    }

    #[test]
    fn subject_hash_is_sha256() {
        assert_eq!(
            subject_hash(b"abc")[..4],
            [0xba, 0x78, 0x16, 0xbf],
            "SHA-256(abc) 앞 4 bytes"
        );
    }
}
