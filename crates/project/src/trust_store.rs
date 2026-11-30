//! 프로젝트 신뢰 grant/revoke API와 OS 사용자 데이터 저장소 (XVI.7.2).
//!
//! IV.5.2의 신뢰 정책([`trust_key`] = [`ProjectIdentity`]의 canonical target)을 그대로 따르며,
//! 신뢰 목록을 **OS 사용자 데이터 영역**의 파일 하나에 기록합니다. 프로젝트 폴더 안의 파일,
//! `.git/config`, Git 전역 설정은 **읽지도 쓰지도 않습니다**(기술 아키텍처 24.3: 신뢰 등록은
//! Git 설정을 변경하지 않음).
//!
//! - 저장 위치: `<data_dir>/trust/trusted-projects.yaml`. `data_dir`은 셸이 정한 Stellar 앱 데이터
//!   디렉터리이며, OS 기본 위치의 base는 [`os_user_data_base`]로 구합니다. 사용자 데이터 위치를 정하는 함수는
//!   이것 하나이고, 시험 실행은 [`USER_DATA_DIR_ENV`]로 그 base를 바꿉니다(ADR-0028 개정 2026-11-30).
//! - 형식: 제한 YAML(IV.1)의 canonical writer로 기록합니다. 항목은 canonical target 순으로
//!   정렬되어 결정론적입니다.
//! - 기록: 같은 디렉터리의 임시 파일에 쓴 뒤 rename으로 교체하고 부모 디렉터리를 sync합니다(부분
//!   기록 노출 없음, rename 항목 내구성). Unix에서는 `trust/` 디렉터리를 소유자 전용(`0700`), 파일을
//!   소유자 전용(`0600`)으로 만듭니다.
//! - 동시 갱신: grant/revoke는 **프로세스 간 배타 잠금**(Unix: `trust/` 디렉터리 fd의 `flock(2)`)을
//!   잡은 뒤 파일을 **다시 읽어** 변경을 적용하고 기록합니다. 여러 인스턴스(창·프로세스)가 오래된
//!   메모리 상태로 덮어써 철회된 신뢰를 되살리는 lost update가 없습니다.
//! - 판정: canonical target이 일치하고 **project id도 일치**할 때만 `Trusted`입니다. 같은 경로에
//!   다른 프로젝트가 놓이면 신뢰가 이어지지 않습니다. revoke도 project id가 일치하는 기록만
//!   제거합니다.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use stellar_core_types::ids::StableId;

use crate::identity::{parse_project_id, ProjectIdentity};
use crate::trust::{trust_key, TrustStatus};
use crate::yaml::scalar;
use crate::yaml::{load_restricted, write_canonical_checked, LoaderError, WriteError, YamlValue};

/// 신뢰 목록 하위 디렉터리 이름.
pub const TRUST_DIR: &str = "trust";
/// 신뢰 목록 파일 이름.
pub const TRUST_FILE: &str = "trusted-projects.yaml";
/// 신뢰 목록 스키마 버전.
pub const TRUST_STORE_SCHEMA_VERSION: u32 = 1;

/// 신뢰 저장소 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustStoreError {
    /// 파일 시스템 오류.
    Io {
        /// 실패한 경로.
        path: PathBuf,
        /// io 오류 종류.
        kind: io::ErrorKind,
    },
    /// 신뢰 목록 파일의 YAML 문법 오류(손상).
    Syntax(LoaderError),
    /// 신뢰 목록 파일의 스키마 오류(손상).
    Schema {
        /// 사유.
        reason: String,
    },
    /// UTF-8로 표현할 수 없는 경로(기록 불가).
    NonUtf8Path {
        /// 문제된 경로.
        path: PathBuf,
    },
    /// 새 목록이 제한 loader 상한을 넘어 다시 읽을 수 없으므로 기록하지 않음(기존 파일 유지).
    Write(WriteError),
}

impl std::fmt::Display for TrustStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TrustStoreError::Io { path, kind } => {
                write!(f, "신뢰 목록 입출력 실패 {path:?}: {kind:?}")
            }
            TrustStoreError::Syntax(e) => write!(f, "신뢰 목록 파일 손상: {e}"),
            TrustStoreError::Schema { reason } => write!(f, "신뢰 목록 스키마 오류: {reason}"),
            TrustStoreError::NonUtf8Path { path } => {
                write!(
                    f,
                    "UTF-8이 아닌 경로는 신뢰 목록에 기록할 수 없습니다: {path:?}"
                )
            }
            TrustStoreError::Write(e) => write!(f, "신뢰 목록을 기록할 수 없습니다: {e}"),
        }
    }
}

impl std::error::Error for TrustStoreError {}

/// 사용자 데이터 base를 OS 기본 위치 대신 정하는 환경 변수(ADR-0028 개정 2026-11-30).
///
/// 저장소 `.cargo/config.toml`의 `[env]`가 cargo가 띄우는 실행(`cargo test`·`cargo run`·`cargo bench`)에만 Git 추적
/// 밖 `target/test-user-data`를 넣어, 시험이 사용자 실제 데이터 폴더에 잠금·lease·복구본·신뢰 목록을 남기지 않게
/// 합니다. 값은 실행할 때 환경에서만 읽으므로 빌드 산출물(앱 staticlib, `stellar`, `stellar-mcp`)에 들어가지 않습니다.
/// 앱 bundle과 배포 실행 파일은 이 변수를 직접 둔 환경에서 띄울 때만 따릅니다.
pub const USER_DATA_DIR_ENV: &str = "STELLAR_USER_DATA_DIR";

/// OS별 사용자 데이터 영역의 base 디렉터리를 환경 변수로 구합니다.
///
/// - [`USER_DATA_DIR_ENV`]가 있으면 그 값(검증은 [`user_data_base_from`])
/// - macOS: `$HOME/Library/Application Support`
/// - Windows: `%APPDATA%`
/// - 그 밖의 Unix: `$XDG_DATA_HOME`(절대 경로일 때) 또는 `$HOME/.local/share`
///
/// 앱 전용 하위 폴더 이름은 셸이 정해 이 base에 붙입니다. 환경 변수가 없으면 `None`.
pub fn os_user_data_base() -> Option<PathBuf> {
    user_data_base_from(|key| std::env::var_os(key))
}

/// 사용자 데이터 base를 정하는 유일한 판정입니다([`os_user_data_base`]는 이 함수에 프로세스 환경을 넘김). 환경 조회를
/// 주입받으므로 시험과 개발 도구가 다른 환경(예: [`USER_DATA_DIR_ENV`]를 뺀 환경의 OS 기본 위치)을 같은 규칙으로 구합니다.
///
/// [`USER_DATA_DIR_ENV`]가 있으면 OS 기본 위치를 보지 않습니다. 값이 빈 값, 상대 경로, `.`·`..` 요소를 담은 경로이거나,
/// 그 자리에 symlink·디렉터리가 아닌 항목이 있거나 확인할 수 없으면 `None`입니다(fail closed). 잘못된 값이 OS 기본
/// 위치(사용자 실제 데이터)로 넘어가지 않게 하기 위함입니다. 자리가 아직 없으면 그대로 돌려주고, 만드는 일은 쓰는
/// 쪽(잠금·복구본·신뢰 저장소)이 합니다. symlink 검사는 마지막 요소만 합니다(상위 경로는 OS 기본 위치의 `$HOME`과 같은
/// 수준으로 믿음).
pub fn user_data_base_from(get: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    if let Some(value) = get(USER_DATA_DIR_ENV) {
        return checked_user_data_override(PathBuf::from(value));
    }
    let non_empty = |key: &str| get(key).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(target_os = "macos") {
        non_empty("HOME").map(|home| home.join("Library").join("Application Support"))
    } else if cfg!(windows) {
        non_empty("APPDATA")
    } else {
        non_empty("XDG_DATA_HOME")
            .filter(|p| p.is_absolute())
            .or_else(|| non_empty("HOME").map(|home| home.join(".local").join("share")))
    }
}

/// [`USER_DATA_DIR_ENV`] 값 검증([`user_data_base_from`] 문서). 통과하지 못하면 `None`입니다.
fn checked_user_data_override(path: PathBuf) -> Option<PathBuf> {
    if path.as_os_str().is_empty() || !path.is_absolute() {
        return None;
    }
    if path
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return None;
    }
    match std::fs::symlink_metadata(&path) {
        // symlink 자신의 metadata라 symlink는 디렉터리로 보지 않습니다.
        Ok(meta) if meta.file_type().is_dir() => Some(path),
        Ok(_) => None,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(path),
        Err(_) => None,
    }
}

/// OS 사용자 데이터 영역에 영속하는 신뢰 저장소.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTrustStore {
    /// 신뢰 목록 파일 경로.
    file: PathBuf,
    /// canonical target → project id.
    entries: BTreeMap<PathBuf, StableId>,
}

impl FileTrustStore {
    /// `data_dir`의 신뢰 목록을 엽니다. 파일이 없으면 빈 저장소이며 **파일을 만들지 않습니다**.
    /// 파일이 손상되었으면 오류를 반환합니다(빈 목록으로 덮어쓰지 않음).
    pub fn open(data_dir: &Path) -> Result<FileTrustStore, TrustStoreError> {
        let file = data_dir.join(TRUST_DIR).join(TRUST_FILE);
        let entries = read_entries(&file)?;
        Ok(FileTrustStore { file, entries })
    }

    /// 신뢰 목록 파일 경로.
    pub fn file_path(&self) -> &Path {
        &self.file
    }

    /// 신뢰된 canonical target 목록(정렬 순).
    pub fn trusted_targets(&self) -> Vec<&Path> {
        self.entries.keys().map(PathBuf::as_path).collect()
    }

    /// canonical target에 기록된 project id. 등록이 없으면 `None`입니다.
    ///
    /// 경로로 고정한 프로젝트의 등록을 찾을 때 씁니다. 같은 ID의 작업 폴더(worktree·복사본)가
    /// 여러 개 등록돼 있어도 target마다 따로 찾습니다.
    pub fn project_at(&self, canonical_target: &Path) -> Option<StableId> {
        self.entries.get(canonical_target).copied()
    }

    /// identity의 신뢰 상태. canonical target과 project id가 모두 일치해야 `Trusted`입니다.
    pub fn status(&self, identity: &ProjectIdentity) -> TrustStatus {
        match self.entries.get(trust_key(identity)) {
            Some(id) if *id == identity.project_id() => TrustStatus::Trusted,
            _ => TrustStatus::NotTrusted,
        }
    }

    /// 다른 인스턴스가 기록한 최신 신뢰 목록을 다시 읽습니다.
    pub fn reload(&mut self) -> Result<(), TrustStoreError> {
        self.entries = read_entries(&self.file)?;
        Ok(())
    }

    /// identity를 신뢰합니다(grant).
    ///
    /// 배타 잠금 아래에서 파일을 다시 읽어 항목을 추가하고 기록합니다. 기록에 성공한 뒤에만 메모리
    /// 상태를 바꿉니다(메모리는 잠금 아래 읽은 최신 목록으로 갱신).
    pub fn grant(&mut self, identity: &ProjectIdentity) -> Result<(), TrustStoreError> {
        let key = trust_key(identity);
        if key.to_str().is_none() {
            return Err(TrustStoreError::NonUtf8Path {
                path: key.to_path_buf(),
            });
        }
        let id = identity.project_id();
        self.update(|entries| entries.insert(key.to_path_buf(), id) != Some(id))
    }

    /// identity의 신뢰를 철회합니다(revoke).
    ///
    /// canonical target과 **project id가 모두 일치하는** 기록만 제거합니다. 배타 잠금 아래에서 파일을
    /// 다시 읽으므로 다른 인스턴스의 변경을 덮어쓰지 않습니다. 제거할 기록이 없으면 파일을 쓰지 않고,
    /// 신뢰 목록 디렉터리가 아예 없으면 아무것도 만들지 않습니다.
    pub fn revoke(&mut self, identity: &ProjectIdentity) -> Result<(), TrustStoreError> {
        let key = trust_key(identity);
        let id = identity.project_id();
        if !self.dir()?.exists() {
            // 디렉터리가 없으면 기록도 없습니다(잠금·디렉터리를 만들지 않음).
            self.entries.clear();
            return Ok(());
        }
        self.update(|entries| {
            if entries.get(key) == Some(&id) {
                entries.remove(key);
                true
            } else {
                false
            }
        })
    }

    /// 신뢰 목록 디렉터리(`<data_dir>/trust`).
    fn dir(&self) -> Result<&Path, TrustStoreError> {
        self.file.parent().ok_or_else(|| TrustStoreError::Io {
            path: self.file.clone(),
            kind: io::ErrorKind::InvalidInput,
        })
    }

    /// 배타 잠금 → 최신 목록 재읽기 → 변경 → (바뀌었으면) 원자적 기록 → 메모리 갱신.
    ///
    /// `change`는 목록을 실제로 바꿨는지 반환합니다.
    fn update(
        &mut self,
        change: impl FnOnce(&mut BTreeMap<PathBuf, StableId>) -> bool,
    ) -> Result<(), TrustStoreError> {
        let dir = self.dir()?.to_path_buf();
        ensure_private_dir(&dir)?;
        let lock = StoreLock::acquire(&dir)?;
        let mut latest = read_entries(&self.file)?;
        if change(&mut latest) {
            let text = render_entries(&latest)?;
            persist(&self.file, &dir, &text, &lock)?;
        }
        drop(lock);
        self.entries = latest;
        Ok(())
    }
}

/// 신뢰 목록 파일을 읽습니다. 없으면 빈 목록, 손상되었으면 오류(덮어쓰지 않음).
fn read_entries(file: &Path) -> Result<BTreeMap<PathBuf, StableId>, TrustStoreError> {
    match std::fs::read_to_string(file) {
        Ok(text) => parse_entries(&text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(io_error(file, &e)),
    }
}

/// 신뢰 목록 디렉터리를 소유자 전용(`0700`)으로 준비합니다. 이미 있으면 더 넓은 권한을 좁힙니다.
fn ensure_private_dir(dir: &Path) -> Result<(), TrustStoreError> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io_error(parent, &e))?;
    }
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(io_error(dir, &e)),
    }
    let meta = std::fs::metadata(dir).map_err(|e| io_error(dir, &e))?;
    if !meta.is_dir() {
        return Err(TrustStoreError::Io {
            path: dir.to_path_buf(),
            kind: io::ErrorKind::NotADirectory,
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
                .map_err(|e| io_error(dir, &e))?;
        }
    }
    Ok(())
}

/// 신뢰 목록 갱신용 프로세스 간 배타 잠금. drop 시(파일 닫힘) 해제됩니다.
///
/// Unix에서는 신뢰 목록 디렉터리 자체의 fd에 `flock(2)`(std `File::lock`)을 겁니다. 목록 파일은
/// rename으로 교체되므로 파일이 아닌 디렉터리를 잠가야 교체 후에도 같은 잠금 대상이 유지되고, 잠금용
/// 파일을 따로 남기지 않습니다. 그 밖의 플랫폼은 디렉터리 안의 고정 잠금 파일을 씁니다.
struct StoreLock {
    handle: std::fs::File,
}

/// Unix 외 플랫폼의 잠금 파일 이름.
#[cfg(not(unix))]
const LOCK_FILE: &str = ".trusted-projects.lock";

impl StoreLock {
    /// 배타 잠금을 얻을 때까지 기다립니다.
    fn acquire(dir: &Path) -> Result<StoreLock, TrustStoreError> {
        let handle = open_lock_handle(dir).map_err(|e| io_error(dir, &e))?;
        handle.lock().map_err(|e| io_error(dir, &e))?;
        Ok(StoreLock { handle })
    }

    /// rename 항목의 내구성을 위해 디렉터리를 sync합니다(Unix 전용, 그 밖에는 no-op).
    fn sync_dir(&self, dir: &Path) -> Result<(), TrustStoreError> {
        #[cfg(unix)]
        {
            self.handle.sync_all().map_err(|e| io_error(dir, &e))
        }
        #[cfg(not(unix))]
        {
            let _ = (&self.handle, dir);
            Ok(())
        }
    }
}

#[cfg(unix)]
fn open_lock_handle(dir: &Path) -> io::Result<std::fs::File> {
    std::fs::File::open(dir)
}

#[cfg(not(unix))]
fn open_lock_handle(dir: &Path) -> io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK_FILE))
}

/// 신뢰 목록을 임시 파일 + rename + 디렉터리 sync로 기록합니다(잠금 보유 중에만 호출).
fn persist(file: &Path, dir: &Path, text: &str, lock: &StoreLock) -> Result<(), TrustStoreError> {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!(".{TRUST_FILE}.tmp-{}-{n}", std::process::id()));
    let result =
        write_private_file(&temp, text.as_bytes()).and_then(|()| std::fs::rename(&temp, file));
    if let Err(e) = result {
        let _ = std::fs::remove_file(&temp);
        return Err(io_error(file, &e));
    }
    lock.sync_dir(dir)
}

/// 소유자 전용 권한으로 새 파일을 만들어 내용을 쓰고 디스크에 동기화합니다.
fn write_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// 신뢰 목록을 canonical YAML로 렌더링합니다(target 정렬 순).
///
/// loader 제한을 강제하는 writer를 쓰므로, 상한을 넘어 다시 읽을 수 없는 목록은
/// [`TrustStoreError::Write`]로 거부되고 파일은 바뀌지 않습니다.
fn render_entries(entries: &BTreeMap<PathBuf, StableId>) -> Result<String, TrustStoreError> {
    write_canonical_checked(&entries_tree(entries)?).map_err(TrustStoreError::Write)
}

/// 신뢰 목록의 YAML 값 트리.
fn entries_tree(entries: &BTreeMap<PathBuf, StableId>) -> Result<YamlValue, TrustStoreError> {
    let mut items = Vec::with_capacity(entries.len());
    for (target, id) in entries {
        let Some(target_text) = target.to_str() else {
            return Err(TrustStoreError::NonUtf8Path {
                path: target.clone(),
            });
        };
        items.push(YamlValue::Mapping(vec![
            (
                YamlValue::scalar("project_id"),
                YamlValue::scalar(id.to_string()),
            ),
            (YamlValue::scalar("target"), YamlValue::scalar(target_text)),
        ]));
    }
    let root = YamlValue::Mapping(vec![
        (
            YamlValue::scalar("schema_version"),
            YamlValue::scalar(TRUST_STORE_SCHEMA_VERSION.to_string()),
        ),
        (YamlValue::scalar("trusted"), YamlValue::Sequence(items)),
    ]);
    Ok(root)
}

/// 신뢰 목록 텍스트를 파싱합니다. 알 수 없는 키·중복 target·형식 오류는 손상으로 거부합니다.
fn parse_entries(text: &str) -> Result<BTreeMap<PathBuf, StableId>, TrustStoreError> {
    let value = load_restricted(text).map_err(TrustStoreError::Syntax)?;
    let schema = |reason: &str| TrustStoreError::Schema {
        reason: reason.to_string(),
    };
    let pairs = value
        .as_mapping()
        .ok_or_else(|| schema("최상위는 매핑이어야 합니다"))?;
    for (key, _) in pairs {
        match key.as_scalar() {
            Some("schema_version" | "trusted") => {}
            _ => return Err(schema("알 수 없는 최상위 키")),
        }
    }
    let version = value
        .get("schema_version")
        .and_then(YamlValue::as_scalar)
        .and_then(scalar::parse_u32)
        .ok_or_else(|| schema("schema_version 누락 또는 형식 오류"))?;
    if version != TRUST_STORE_SCHEMA_VERSION {
        return Err(schema("지원하지 않는 schema_version"));
    }
    let items = value
        .get("trusted")
        .and_then(YamlValue::as_sequence)
        .ok_or_else(|| schema("trusted 시퀀스 누락"))?;

    let mut entries = BTreeMap::new();
    for item in items {
        let fields = item
            .as_mapping()
            .ok_or_else(|| schema("trusted 항목은 매핑이어야 합니다"))?;
        for (key, _) in fields {
            match key.as_scalar() {
                Some("project_id" | "target") => {}
                _ => return Err(schema("trusted 항목의 알 수 없는 키")),
            }
        }
        let id = item
            .get("project_id")
            .and_then(YamlValue::as_scalar)
            .and_then(parse_project_id)
            .ok_or_else(|| schema("project_id 누락 또는 형식 오류"))?;
        let target = item
            .get("target")
            .and_then(YamlValue::as_scalar)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| schema("target 누락 또는 절대 경로 아님"))?;
        if entries.insert(target, id).is_some() {
            return Err(schema("중복 target"));
        }
    }
    Ok(entries)
}

/// io 오류를 경로와 함께 변환합니다.
fn io_error(path: &Path, error: &io::Error) -> TrustStoreError {
    TrustStoreError::Io {
        path: path.to_path_buf(),
        kind: error.kind(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root::MANIFEST_FILE;
    use std::collections::BTreeMap;

    struct TempDir {
        path: PathBuf,
    }
    impl TempDir {
        fn new() -> TempDir {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "stellar-trust-store-test-{}-{n}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            TempDir { path }
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    const PROJECT_ID: &str = "0195c530-3acd-7bc1-8414-c213f61cb965";

    /// 프로젝트 폴더(`project/`, 매니페스트·`.git/config`·문서 포함)와 사용자 데이터 폴더(`data/`).
    struct Fixture {
        dir: TempDir,
        project: PathBuf,
        data: PathBuf,
    }

    fn fixture() -> Fixture {
        let dir = TempDir::new();
        let project = dir.path.join("project");
        let data = dir.path.join("user data");
        std::fs::create_dir_all(project.join(".git")).unwrap();
        std::fs::create_dir_all(project.join("design")).unwrap();
        std::fs::write(
            project.join(MANIFEST_FILE),
            format!("schema_version: 1\nproject:\n  id: {PROJECT_ID}\n  name: Demo\n"),
        )
        .unwrap();
        std::fs::write(
            project.join(".git/config"),
            "[core]\n\trepositoryformatversion = 0\n",
        )
        .unwrap();
        std::fs::write(project.join("design/page.bin"), [1u8, 2, 3]).unwrap();
        Fixture { dir, project, data }
    }

    fn identity(path: &Path) -> ProjectIdentity {
        ProjectIdentity::new(parse_project_id(PROJECT_ID).unwrap(), path).unwrap()
    }

    /// 디렉터리 트리의 (상대 경로 → bytes) 스냅샷.
    fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let rel = path.strip_prefix(root).unwrap().to_path_buf();
                if path.is_dir() {
                    out.insert(rel, Vec::new());
                    walk(root, &path, out);
                } else {
                    out.insert(rel, std::fs::read(&path).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(root, root, &mut out);
        out
    }

    #[test]
    fn open_missing_store_is_empty_and_creates_nothing() {
        let fx = fixture();
        let store = FileTrustStore::open(&fx.data).unwrap();
        assert_eq!(
            store.status(&identity(&fx.project)),
            TrustStatus::NotTrusted
        );
        assert!(store.trusted_targets().is_empty());
        assert!(!fx.data.exists(), "열기만으로 파일·디렉터리를 만들면 안 됨");
    }

    #[test]
    fn grant_revoke_reopen_round_trip() {
        let fx = fixture();
        let id = identity(&fx.project);

        // grant → 같은 세션에서 Trusted.
        let mut store = FileTrustStore::open(&fx.data).unwrap();
        store.grant(&id).unwrap();
        assert_eq!(store.status(&id), TrustStatus::Trusted);
        assert!(store.file_path().starts_with(&fx.data));
        assert!(store.file_path().is_file());
        drop(store);

        // reopen → 영속된 신뢰 유지.
        let mut reopened = FileTrustStore::open(&fx.data).unwrap();
        assert_eq!(reopened.status(&id), TrustStatus::Trusted);
        assert_eq!(reopened.trusted_targets(), vec![id.canonical_target()]);

        // revoke → reopen 후에도 NotTrusted.
        reopened.revoke(&id).unwrap();
        assert_eq!(reopened.status(&id), TrustStatus::NotTrusted);
        drop(reopened);
        let again = FileTrustStore::open(&fx.data).unwrap();
        assert_eq!(again.status(&id), TrustStatus::NotTrusted);
        assert!(again.trusted_targets().is_empty());
    }

    #[test]
    fn project_at_finds_each_worktree_of_the_same_project_id() {
        // 같은 ID의 작업 폴더가 둘 등록돼 있어도 target마다 따로 찾습니다.
        let fx = fixture();
        let worktree = fx.dir.path.join("worktree");
        std::fs::create_dir_all(&worktree).unwrap();
        let (main, other) = (identity(&fx.project), identity(&worktree));
        let mut store = FileTrustStore::open(&fx.data).unwrap();
        assert_eq!(store.project_at(main.canonical_target()), None);
        store.grant(&main).unwrap();
        store.grant(&other).unwrap();
        for id in [&main, &other] {
            assert_eq!(
                store.project_at(id.canonical_target()),
                Some(id.project_id())
            );
        }
        store.revoke(&other).unwrap();
        assert_eq!(store.project_at(other.canonical_target()), None);
        assert_eq!(
            store.project_at(main.canonical_target()),
            Some(main.project_id())
        );
    }

    #[test]
    fn grant_and_revoke_do_not_touch_project_or_git_config() {
        let fx = fixture();
        let before = snapshot(&fx.project);
        let id = identity(&fx.project);

        let mut store = FileTrustStore::open(&fx.data).unwrap();
        store.grant(&id).unwrap();
        assert_eq!(
            snapshot(&fx.project),
            before,
            "grant가 프로젝트 파일을 변경함"
        );
        store.revoke(&id).unwrap();
        assert_eq!(
            snapshot(&fx.project),
            before,
            "revoke가 프로젝트 파일을 변경함"
        );
        // 신뢰 목록은 프로젝트 밖(사용자 데이터 폴더)에만 기록됨.
        assert!(!store.file_path().starts_with(&fx.project));
        assert_eq!(
            std::fs::read_to_string(fx.project.join(".git/config")).unwrap(),
            "[core]\n\trepositoryformatversion = 0\n"
        );
    }

    #[test]
    fn persisted_file_is_canonical_and_sorted() {
        let fx = fixture();
        let other = fx.dir.path.join("another");
        std::fs::create_dir_all(&other).unwrap();
        let a = identity(&fx.project);
        let b = identity(&other);

        let mut store = FileTrustStore::open(&fx.data).unwrap();
        // 삽입 순서와 무관하게 target 정렬 순으로 기록.
        store.grant(&a).unwrap();
        store.grant(&b).unwrap();
        let first = std::fs::read_to_string(store.file_path()).unwrap();

        let data2 = fx.dir.path.join("data2");
        let mut store2 = FileTrustStore::open(&data2).unwrap();
        store2.grant(&b).unwrap();
        store2.grant(&a).unwrap();
        let second = std::fs::read_to_string(store2.file_path()).unwrap();
        assert_eq!(first, second);
        assert!(first.starts_with("schema_version: \"1\"\ntrusted:\n"));
        assert!(first.ends_with('\n'));
        // 임시 파일이 남지 않음.
        let names: Vec<_> = std::fs::read_dir(store.file_path().parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![OsString::from(TRUST_FILE)]);
    }

    #[test]
    fn different_project_id_at_same_target_is_not_trusted() {
        let fx = fixture();
        let mut store = FileTrustStore::open(&fx.data).unwrap();
        store.grant(&identity(&fx.project)).unwrap();
        // 같은 경로에 다른 project id의 프로젝트가 놓인 경우.
        let impostor = ProjectIdentity::new(StableId::new_v7(9, 9, 9), &fx.project).unwrap();
        assert_eq!(store.status(&impostor), TrustStatus::NotTrusted);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_alias_shares_and_rename_drops_persisted_trust() {
        use std::os::unix::fs::symlink;
        let fx = fixture();
        let alias = fx.dir.path.join("alias");
        symlink(&fx.project, &alias).unwrap();

        let mut store = FileTrustStore::open(&fx.data).unwrap();
        store.grant(&identity(&fx.project)).unwrap();
        drop(store);

        let reopened = FileTrustStore::open(&fx.data).unwrap();
        // IV.5.2 정책: alias는 신뢰 공유.
        assert_eq!(reopened.status(&identity(&alias)), TrustStatus::Trusted);
        // root rename은 신뢰 비계승.
        let moved = fx.dir.path.join("moved");
        std::fs::remove_file(&alias).unwrap();
        std::fs::rename(&fx.project, &moved).unwrap();
        assert_eq!(reopened.status(&identity(&moved)), TrustStatus::NotTrusted);
    }

    #[cfg(unix)]
    #[test]
    fn trust_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let fx = fixture();
        let mut store = FileTrustStore::open(&fx.data).unwrap();
        store.grant(&identity(&fx.project)).unwrap();
        let mode = std::fs::metadata(store.file_path())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn revoke_without_record_writes_nothing() {
        let fx = fixture();
        let mut store = FileTrustStore::open(&fx.data).unwrap();
        store.revoke(&identity(&fx.project)).unwrap();
        assert!(!fx.data.exists());
    }

    #[test]
    fn corrupt_store_is_rejected_and_preserved() {
        let fx = fixture();
        let file = fx.data.join(TRUST_DIR).join(TRUST_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        for bad in [
            "trusted: &a []\n",                                // anchor(문법 손상)
            "schema_version: 1\n",                             // trusted 누락
            "schema_version: 2\ntrusted: []\n",                // 미지원 버전
            "schema_version: 1\ntrusted: []\nextra: x\n",      // 알 수 없는 키
            "schema_version: 1\ntrusted:\n  - target: rel\n    project_id: 0195c530-3acd-7bc1-8414-c213f61cb965\n",
        ] {
            std::fs::write(&file, bad).unwrap();
            assert!(FileTrustStore::open(&fx.data).is_err(), "입력: {bad:?}");
            // 손상 파일을 덮어쓰지 않음.
            assert_eq!(std::fs::read_to_string(&file).unwrap(), bad);
        }
        let dup = format!(
            "schema_version: 1\ntrusted:\n  - project_id: {PROJECT_ID}\n    target: /a\n  - project_id: {PROJECT_ID}\n    target: /a\n"
        );
        std::fs::write(&file, &dup).unwrap();
        assert_eq!(
            FileTrustStore::open(&fx.data),
            Err(TrustStoreError::Schema {
                reason: "중복 target".to_string()
            })
        );
    }

    #[test]
    fn user_data_base_follows_platform_convention() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |key: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| OsString::from(*v))
            }
        };
        let home_only = env(&[
            ("HOME", "/home/u"),
            ("APPDATA", "C:\\Users\\u\\AppData\\Roaming"),
        ]);
        let base = user_data_base_from(home_only);
        if cfg!(target_os = "macos") {
            assert_eq!(
                base,
                Some(PathBuf::from("/home/u/Library/Application Support"))
            );
        } else if cfg!(windows) {
            assert_eq!(base, Some(PathBuf::from("C:\\Users\\u\\AppData\\Roaming")));
        } else {
            assert_eq!(base, Some(PathBuf::from("/home/u/.local/share")));
        }
        // 환경 변수가 없으면 None(추측하지 않음).
        assert_eq!(user_data_base_from(env(&[])), None);
    }

    /// [`USER_DATA_DIR_ENV`]가 있으면 OS 기본 위치 대신 그 값을 쓰고, 잘못된 값은 OS 기본 위치로 넘어가지 않고
    /// `None`입니다(fail closed).
    #[test]
    fn user_data_override_replaces_the_os_default_and_fails_closed() {
        let dir = TempDir::new();
        let with = |value: &Path| {
            let value = value.as_os_str().to_owned();
            user_data_base_from(move |key| match key {
                USER_DATA_DIR_ENV => Some(value.clone()),
                "HOME" | "APPDATA" | "XDG_DATA_HOME" => Some(OsString::from("/home/u")),
                _ => None,
            })
        };
        // 있는 디렉터리와 아직 없는 자리는 그대로 씁니다(만드는 일은 쓰는 쪽).
        assert_eq!(with(&dir.path), Some(dir.path.clone()));
        let missing = dir.path.join("not-yet");
        assert_eq!(with(&missing), Some(missing.clone()));
        assert!(!missing.exists(), "판정은 폴더를 만들지 않음");
        // 빈 값·상대 경로·`..` 요소는 거부합니다.
        assert_eq!(with(Path::new("")), None);
        assert_eq!(with(Path::new("target/test-user-data")), None);
        assert_eq!(with(&dir.path.join("a").join("..").join("b")), None);
        // 디렉터리가 아닌 항목과 symlink는 따라가지 않고 거부합니다.
        let file = dir.path.join("file");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(with(&file), None);
        #[cfg(unix)]
        {
            let link = dir.path.join("link");
            std::os::unix::fs::symlink(&dir.path, &link).unwrap();
            assert_eq!(with(&link), None);
        }
    }

    /// 시험 실행은 저장소 `.cargo/config.toml`의 `[env]`가 준 시험 전용 사용자 데이터 위치를 씁니다. 이 값이 없거나
    /// 사용자 실제 데이터(OS 기본 위치)를 가리키면, 같은 실행의 다른 시험이 그 폴더에 잠금·복구본·신뢰 목록을 남기므로
    /// 실패합니다. 저장소 안의 위치라면 Git 추적 밖인 `target/` 아래여야 합니다.
    #[test]
    fn test_runs_use_the_test_only_user_data_dir() {
        let configured = std::env::var_os(USER_DATA_DIR_ENV)
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                panic!("{USER_DATA_DIR_ENV}가 없습니다. 저장소 안에서 cargo로 시험을 실행하세요")
            });
        assert_eq!(os_user_data_base(), Some(configured.clone()));
        let real = user_data_base_from(|key| {
            (key != USER_DATA_DIR_ENV)
                .then(|| std::env::var_os(key))
                .flatten()
        });
        if let Some(real) = real {
            assert!(
                !configured.starts_with(&real),
                "시험 사용자 데이터 {configured:?}가 실제 위치 {real:?} 안에 있음"
            );
        }
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap();
        if configured.starts_with(workspace) {
            assert!(
                configured.starts_with(workspace.join("target")),
                "저장소 안의 시험 사용자 데이터 {configured:?}는 target 아래여야 함"
            );
        }
    }

    /// 서로 다른 project id로 `count`개의 프로젝트 폴더를 만들고 identity를 반환합니다.
    fn many_identities(fx: &Fixture, count: usize) -> Vec<ProjectIdentity> {
        (0..count)
            .map(|i| {
                let path = fx.dir.path.join(format!("p{i}"));
                std::fs::create_dir_all(&path).unwrap();
                ProjectIdentity::new(StableId::new_v7(100 + i as u64, 1, 1), &path).unwrap()
            })
            .collect()
    }

    #[test]
    fn stale_instance_never_resurrects_revoked_trust() {
        let fx = fixture();
        let ids = many_identities(&fx, 3);
        let (a, b, c) = (&ids[0], &ids[1], &ids[2]);

        // 두 인스턴스(예: 두 창·두 프로세스)가 같은 저장소를 엽니다.
        let mut first = FileTrustStore::open(&fx.data).unwrap();
        first.grant(a).unwrap();
        let mut second = FileTrustStore::open(&fx.data).unwrap();
        assert_eq!(second.status(a), TrustStatus::Trusted);

        // first가 a를 철회한 뒤, a를 Trusted로 기억하는 second가 b를 grant.
        first.revoke(a).unwrap();
        second.grant(b).unwrap();
        // second의 오래된 메모리(a 포함)가 기록되지 않았고, 메모리도 최신으로 갱신됨.
        assert_eq!(second.status(a), TrustStatus::NotTrusted);
        let disk = FileTrustStore::open(&fx.data).unwrap();
        assert_eq!(disk.status(a), TrustStatus::NotTrusted, "철회된 신뢰 부활");
        assert_eq!(disk.status(b), TrustStatus::Trusted);

        // 반대 방향: second가 b를 철회한 뒤 b를 기억하는 first가 c를 grant.
        assert_eq!(first.status(b), TrustStatus::NotTrusted); // first는 아직 b를 모름
        first.reload().unwrap();
        assert_eq!(first.status(b), TrustStatus::Trusted);
        second.revoke(b).unwrap();
        first.grant(c).unwrap();
        let disk = FileTrustStore::open(&fx.data).unwrap();
        assert_eq!(disk.status(a), TrustStatus::NotTrusted);
        assert_eq!(disk.status(b), TrustStatus::NotTrusted, "철회된 신뢰 부활");
        assert_eq!(disk.status(c), TrustStatus::Trusted);
        // revoke는 다른 인스턴스의 grant를 지우지 않음.
        assert_eq!(disk.trusted_targets(), vec![c.canonical_target()]);
    }

    #[test]
    fn concurrent_instances_do_not_lose_updates() {
        let fx = fixture();
        const THREADS: usize = 8;
        const PER_THREAD: usize = 4;
        let ids = many_identities(&fx, THREADS * PER_THREAD);
        let data = fx.data.clone();
        std::thread::scope(|scope| {
            for chunk in ids.chunks(PER_THREAD) {
                let data = data.clone();
                scope.spawn(move || {
                    // 스레드마다 독립 인스턴스(별도 open file description → 별도 잠금 경쟁).
                    for id in chunk {
                        let mut store = FileTrustStore::open(&data).unwrap();
                        store.grant(id).unwrap();
                    }
                });
            }
        });
        let store = FileTrustStore::open(&fx.data).unwrap();
        assert_eq!(store.trusted_targets().len(), THREADS * PER_THREAD);
        for id in &ids {
            assert_eq!(store.status(id), TrustStatus::Trusted);
        }

        // 동시 revoke(짝수)와 재조회: 홀수만 남고 짝수는 되살아나지 않음.
        std::thread::scope(|scope| {
            for (i, id) in ids.iter().enumerate() {
                let data = data.clone();
                scope.spawn(move || {
                    let mut store = FileTrustStore::open(&data).unwrap();
                    if i % 2 == 0 {
                        store.revoke(id).unwrap();
                    } else {
                        store.grant(id).unwrap();
                    }
                });
            }
        });
        let store = FileTrustStore::open(&fx.data).unwrap();
        for (i, id) in ids.iter().enumerate() {
            let expected = if i % 2 == 0 {
                TrustStatus::NotTrusted
            } else {
                TrustStatus::Trusted
            };
            assert_eq!(store.status(id), expected, "index {i}");
        }
    }

    #[test]
    fn revoke_only_removes_matching_project_id() {
        let fx = fixture();
        let original = identity(&fx.project);
        let mut store = FileTrustStore::open(&fx.data).unwrap();
        store.grant(&original).unwrap();
        let before = std::fs::read(store.file_path()).unwrap();

        // 같은 경로의 다른 project id로 revoke해도 원래 기록은 남음(파일도 불변).
        let impostor = ProjectIdentity::new(StableId::new_v7(9, 9, 9), &fx.project).unwrap();
        store.revoke(&impostor).unwrap();
        assert_eq!(std::fs::read(store.file_path()).unwrap(), before);
        let reopened = FileTrustStore::open(&fx.data).unwrap();
        assert_eq!(reopened.status(&original), TrustStatus::Trusted);
    }

    #[cfg(unix)]
    #[test]
    fn trust_dir_is_owner_only_and_tightened() {
        use std::os::unix::fs::PermissionsExt;
        let fx = fixture();
        let mut store = FileTrustStore::open(&fx.data).unwrap();
        store.grant(&identity(&fx.project)).unwrap();
        let dir = fx.data.join(TRUST_DIR);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);

        // 이전에 넓은 권한으로 만들어진 디렉터리는 다음 기록 때 좁혀짐.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        store.revoke(&identity(&fx.project)).unwrap();
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(store.file_path()), 0o600);
    }

    #[test]
    fn update_exceeding_loader_limit_is_refused_and_file_kept() {
        use crate::yaml::loader::{MAX_EVENT_LOOKAHEAD_CHARS, MAX_INPUT_BYTES};
        use crate::yaml::write_canonical;
        let fx = fixture();
        let long_target = |i: usize| {
            PathBuf::from(format!(
                "/{}{i:04}",
                "d".repeat(MAX_EVENT_LOOKAHEAD_CHARS - 100)
            ))
        };
        let size = |entries: &BTreeMap<PathBuf, StableId>| {
            write_canonical(&entries_tree(entries).unwrap()).len()
        };
        // 다음 항목 하나를 더하면 입력 상한을 넘는 지점까지 목록을 채움.
        let mut entries = BTreeMap::new();
        let mut i = 0;
        loop {
            entries.insert(long_target(i), StableId::new_v7(i as u64 + 1, 1, 1));
            if size(&entries) > MAX_INPUT_BYTES {
                entries.remove(&long_target(i));
                break;
            }
            i += 1;
        }
        let file = fx.data.join(TRUST_DIR).join(TRUST_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, render_entries(&entries).unwrap()).unwrap();
        let before = std::fs::read(&file).unwrap();

        let mut store = FileTrustStore::open(&fx.data).unwrap();
        let count = store.trusted_targets().len();
        let result = store.update(|e| {
            e.insert(long_target(i), StableId::new_v7(9_999, 1, 1));
            true
        });
        assert!(matches!(
            result,
            Err(TrustStoreError::Write(WriteError::OutputTooLarge { .. }))
        ));
        // 다시 읽을 수 없는 파일을 쓰지 않음: 기존 파일·메모리 상태 유지, 재열기 가능.
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert_eq!(store.trusted_targets().len(), count);
        assert_eq!(
            FileTrustStore::open(&fx.data)
                .unwrap()
                .trusted_targets()
                .len(),
            count
        );
    }
}
