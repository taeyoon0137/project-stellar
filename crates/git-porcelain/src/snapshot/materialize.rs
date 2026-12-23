//! snapshot을 임시 virtual project 디렉터리로 materialize (XIV.2.6).
//!
//! [`SnapshotEntry`] 목록(HEAD·commit·tree·index)의 blob을 `git cat-file --batch`
//! ([`read_blobs`])로 읽어 **새 임시 디렉터리**에 원시 바이트 그대로 씁니다. Semantic snapshot
//! loader는 이 디렉터리를 일반 프로젝트 폴더처럼 읽습니다.
//!
//! 안전 규칙:
//! - **`.git`을 만들지 않습니다.** 경로 component가 `.git`(대소문자 무시, 끝 공백·점 무시, macOS가
//!   무시하는 Unicode 문자 제거 후 비교)이면 거부합니다. 빈 component, `.`, `..`, 절대 경로도
//!   거부합니다. 모든 경로를 먼저 검증하므로 거부 시 Git을 실행하지 않고 파일도 만들지 않습니다.
//! - 파일·symlink는 이미 있으면 실패하는 방식(`create_new`)으로 만듭니다. 대소문자만 다른 경로나
//!   파일/디렉터리 충돌은 덮어쓰지 않고 [`MaterializeError::PathCollision`]입니다.
//! - 상위 component가 symlink이면 그 아래에 쓰지 않습니다(snapshot 밖으로 쓰기 방지). symlink는
//!   대상 경로 바이트로 링크만 만들고 따라가지 않습니다.
//! - mode: `100755`는 `0755`, 일반 파일은 `0644`, root 디렉터리는 `0700`(unix).
//! - submodule(gitlink)은 내용이 다른 저장소이므로 만들지 않고 [`MaterializedSnapshot`]에 기록합니다.
//! - 크기 상한(SEC-3): 모든 blob 크기를 먼저 확인해 [`BlobLimits`] 상한(blob 하나·batch·전체)을 넘으면
//!   임시 디렉터리를 만들기 전에 거부합니다. 내용은 batch 하나씩 읽어 쓰므로 snapshot 전체를 메모리에
//!   모으지 않습니다.
//! - 실패하면 만든 디렉터리 전체를 지웁니다. 성공 결과도 drop 시 지우며, 보존하려면
//!   [`MaterializedSnapshot::keep`]을 호출합니다.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::blob::{BlobError, BlobLimits, OrderedBlobReader};
use super::SnapshotEntry;
use crate::decode::GitPath;
use crate::object::FileModeKind;
use crate::trust::GatedGitRunner;

/// 경로 거부 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsafePathReason {
    /// 빈 경로.
    Empty,
    /// `/`로 시작(절대 경로).
    Absolute,
    /// 빈 component(`a//b`, 끝 `/`).
    EmptyComponent,
    /// `.` 또는 `..`.
    DotComponent,
    /// `.git` 또는 그와 같게 해석될 수 있는 이름.
    DotGit,
    /// NUL 포함.
    Nul,
    /// 이 플랫폼에서 표현할 수 없는 경로(Windows의 non-UTF8 등).
    NotRepresentable,
}

/// materialize 실패.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MaterializeError {
    /// blob 읽기 실패.
    Blob(BlobError),
    /// 안전하지 않은 경로(Git 실행·파일 생성 전 거부).
    UnsafePath {
        /// 경로.
        path: GitPath,
        /// 이유.
        reason: UnsafePathReason,
    },
    /// 같은 위치에 이미 항목이 있음(대소문자 충돌, 파일/디렉터리 충돌, symlink 상위).
    PathCollision {
        /// 경로.
        path: GitPath,
    },
    /// mode를 materialize할 수 없음(tree·없음 mode 등).
    UnsupportedMode {
        /// 경로.
        path: GitPath,
    },
    /// 이 플랫폼에서 symlink를 만들 수 없음.
    SymlinkUnsupported {
        /// 경로.
        path: GitPath,
    },
    /// 파일 시스템 오류.
    Io {
        /// 관련 경로(임시 root면 `None`).
        path: Option<GitPath>,
        /// io 오류 종류.
        kind: std::io::ErrorKind,
    },
}

impl std::fmt::Display for MaterializeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MaterializeError::Blob(e) => write!(f, "{e}"),
            MaterializeError::UnsafePath { path, reason } => write!(
                f,
                "안전하지 않은 snapshot 경로 {:?}: {reason:?}",
                path.text().display()
            ),
            MaterializeError::PathCollision { path } => {
                write!(f, "snapshot 경로 충돌: {:?}", path.text().display())
            }
            MaterializeError::UnsupportedMode { path } => {
                write!(f, "materialize할 수 없는 mode: {:?}", path.text().display())
            }
            MaterializeError::SymlinkUnsupported { path } => write!(
                f,
                "이 플랫폼에서 symlink를 만들 수 없음: {:?}",
                path.text().display()
            ),
            MaterializeError::Io { path, kind } => match path {
                Some(p) => write!(f, "파일 시스템 오류 {:?}: {kind:?}", p.text().display()),
                None => write!(f, "임시 디렉터리 오류: {kind:?}"),
            },
        }
    }
}

impl std::error::Error for MaterializeError {}

impl From<BlobError> for MaterializeError {
    fn from(e: BlobError) -> MaterializeError {
        MaterializeError::Blob(e)
    }
}

/// materialize된 임시 프로젝트 디렉터리(drop 시 삭제, `keep`으로 보존).
#[derive(Debug)]
pub struct MaterializedSnapshot {
    root: PathBuf,
    keep: bool,
    files: u64,
    symlinks: u64,
    skipped_gitlinks: Vec<GitPath>,
}

impl MaterializedSnapshot {
    /// 임시 프로젝트 root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 만든 일반·실행 파일 수.
    pub fn files(&self) -> u64 {
        self.files
    }

    /// 만든 symlink 수.
    pub fn symlinks(&self) -> u64 {
        self.symlinks
    }

    /// 만들지 않은 submodule(gitlink) 경로.
    pub fn skipped_gitlinks(&self) -> &[GitPath] {
        &self.skipped_gitlinks
    }

    /// drop 시 삭제하지 않고 경로를 돌려줍니다(호출자가 정리 책임).
    pub fn keep(mut self) -> PathBuf {
        self.keep = true;
        self.root.clone()
    }
}

impl Drop for MaterializedSnapshot {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

/// macOS(HFS+/APFS)가 이름 비교에서 무시하는 Unicode 문자.
fn is_ignorable_char(c: char) -> bool {
    matches!(c,
        '\u{200C}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{206A}'..='\u{206F}' | '\u{FEFF}')
}

/// component가 `.git`으로 해석될 수 있는지.
fn is_dot_git(component: &[u8]) -> bool {
    let normalized: Vec<u8> = match std::str::from_utf8(component) {
        Ok(text) => text
            .chars()
            .filter(|c| !is_ignorable_char(*c))
            .collect::<String>()
            .into_bytes(),
        Err(_) => component.to_vec(),
    };
    let mut trimmed: &[u8] = &normalized;
    while let Some(rest) = trimmed
        .strip_suffix(b" ")
        .or_else(|| trimmed.strip_suffix(b"."))
    {
        trimmed = rest;
    }
    trimmed.eq_ignore_ascii_case(b".git")
}

/// snapshot 경로를 검증하고 component로 나눕니다.
pub fn validate_snapshot_path(raw: &[u8]) -> Result<Vec<&[u8]>, UnsafePathReason> {
    if raw.is_empty() {
        return Err(UnsafePathReason::Empty);
    }
    if raw.contains(&0) {
        return Err(UnsafePathReason::Nul);
    }
    if raw.starts_with(b"/") {
        return Err(UnsafePathReason::Absolute);
    }
    let components: Vec<&[u8]> = raw.split(|b| *b == b'/').collect();
    for c in &components {
        if c.is_empty() {
            return Err(UnsafePathReason::EmptyComponent);
        }
        if *c == b"." || *c == b".." {
            return Err(UnsafePathReason::DotComponent);
        }
        if is_dot_git(c) {
            return Err(UnsafePathReason::DotGit);
        }
    }
    Ok(components)
}

#[cfg(unix)]
fn component_os(c: &[u8]) -> Option<&std::ffi::OsStr> {
    use std::os::unix::ffi::OsStrExt;
    Some(std::ffi::OsStr::from_bytes(c))
}

#[cfg(not(unix))]
fn component_os(c: &[u8]) -> Option<&std::ffi::OsStr> {
    std::str::from_utf8(c).ok().map(std::ffi::OsStr::new)
}

/// `parent` 아래에 0700 권한의 새 고유 디렉터리를 만듭니다.
pub(crate) fn create_unique_root(parent: &Path) -> Result<PathBuf, MaterializeError> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let io = |e: std::io::Error| MaterializeError::Io {
        path: None,
        kind: e.kind(),
    };
    for _ in 0..64 {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let root = parent.join(format!(
            "stellar-snapshot-{}-{n}-{nanos:08x}",
            std::process::id()
        ));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&root) {
            Ok(()) => return Ok(root),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io(e)),
        }
    }
    Err(MaterializeError::Io {
        path: None,
        kind: std::io::ErrorKind::AlreadyExists,
    })
}

/// root 아래 상위 디렉터리를 symlink를 따르지 않고 만듭니다.
fn ensure_parent_dirs(
    root: &Path,
    components: &[&[u8]],
    path: &GitPath,
) -> Result<PathBuf, MaterializeError> {
    let mut current = root.to_path_buf();
    let io = |e: std::io::Error| MaterializeError::Io {
        path: Some(path.clone()),
        kind: e.kind(),
    };
    for c in &components[..components.len() - 1] {
        let os = component_os(c).ok_or_else(|| MaterializeError::UnsafePath {
            path: path.clone(),
            reason: UnsafePathReason::NotRepresentable,
        })?;
        current.push(os);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
            Ok(_) => return Err(MaterializeError::PathCollision { path: path.clone() }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&current).map_err(io)?;
            }
            Err(e) => return Err(io(e)),
        }
    }
    let last = components[components.len() - 1];
    let os = component_os(last).ok_or_else(|| MaterializeError::UnsafePath {
        path: path.clone(),
        reason: UnsafePathReason::NotRepresentable,
    })?;
    current.push(os);
    Ok(current)
}

fn write_file(
    target: &Path,
    bytes: &[u8],
    executable: bool,
    path: &GitPath,
) -> Result<(), MaterializeError> {
    use std::io::Write;
    let map = |e: std::io::Error| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            MaterializeError::PathCollision { path: path.clone() }
        } else {
            MaterializeError::Io {
                path: Some(path.clone()),
                kind: e.kind(),
            }
        }
    };
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(map)?;
    file.write_all(bytes).map_err(map)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if executable { 0o755 } else { 0o644 };
        std::fs::set_permissions(target, std::fs::Permissions::from_mode(mode)).map_err(map)?;
    }
    #[cfg(not(unix))]
    let _ = executable;
    Ok(())
}

#[cfg(unix)]
fn write_symlink(target: &Path, link_bytes: &[u8], path: &GitPath) -> Result<(), MaterializeError> {
    use std::os::unix::ffi::OsStrExt;
    std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(link_bytes), target).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            MaterializeError::PathCollision { path: path.clone() }
        } else {
            MaterializeError::Io {
                path: Some(path.clone()),
                kind: e.kind(),
            }
        }
    })
}

#[cfg(not(unix))]
fn write_symlink(_target: &Path, _link: &[u8], path: &GitPath) -> Result<(), MaterializeError> {
    Err(MaterializeError::SymlinkUnsupported { path: path.clone() })
}

/// snapshot 항목을 `parent` 아래 새 임시 디렉터리에 materialize합니다(`.git` 없음).
///
/// blob 크기 상한은 [`BlobLimits::MATERIALIZE`]입니다([`materialize_snapshot_with_limits`]).
pub fn materialize_snapshot(
    git: &GatedGitRunner,
    worktree: &Path,
    entries: &[SnapshotEntry],
    parent: &Path,
) -> Result<MaterializedSnapshot, MaterializeError> {
    materialize_snapshot_with_limits(git, worktree, entries, parent, &BlobLimits::MATERIALIZE)
}

/// `limits` 상한으로 snapshot 항목을 materialize합니다(SEC-3).
///
/// 경로 검증 뒤 모든 blob 크기를 먼저 확인하므로, blob 하나 또는 쓸 내용 전체(같은 blob 반복 포함)가
/// 상한을 넘으면 임시 디렉터리를 만들기 전에 [`MaterializeError::Blob`]입니다. 내용은 batch 하나씩
/// 읽어 쓰므로 메모리에는 batch 하나만 있습니다.
pub fn materialize_snapshot_with_limits(
    git: &GatedGitRunner,
    worktree: &Path,
    entries: &[SnapshotEntry],
    parent: &Path,
    limits: &BlobLimits,
) -> Result<MaterializedSnapshot, MaterializeError> {
    // 1) 모든 경로·mode를 먼저 검증(Git 실행·파일 생성 전).
    for entry in entries {
        validate_snapshot_path(entry.path.as_bytes()).map_err(|reason| {
            MaterializeError::UnsafePath {
                path: entry.path.clone(),
                reason,
            }
        })?;
        match entry.kind() {
            Some(
                FileModeKind::Regular
                | FileModeKind::Executable
                | FileModeKind::Symlink
                | FileModeKind::Gitlink,
            ) => {}
            _ => {
                return Err(MaterializeError::UnsupportedMode {
                    path: entry.path.clone(),
                })
            }
        }
    }

    // 2) blob 크기를 확인하고 상한을 검사합니다(파일 생성 전). submodule(gitlink)은 읽지 않습니다.
    let (gitlinks, content_entries): (Vec<&SnapshotEntry>, Vec<&SnapshotEntry>) =
        entries.iter().partition(|e| e.is_gitlink());
    let mut blobs = OrderedBlobReader::new(
        git,
        worktree,
        content_entries.iter().map(|e| e.oid.clone()).collect(),
        limits,
    )?;

    // 3) 임시 root(실패 시 drop guard가 삭제).
    let mut snapshot = MaterializedSnapshot {
        root: create_unique_root(parent)?,
        keep: false,
        files: 0,
        symlinks: 0,
        skipped_gitlinks: gitlinks.iter().map(|e| e.path.clone()).collect(),
    };

    // 4) blob을 batch 하나씩 읽어 Git 출력 buffer에서 바로 씁니다.
    for entry in content_entries {
        let components = validate_snapshot_path(entry.path.as_bytes()).map_err(|reason| {
            MaterializeError::UnsafePath {
                path: entry.path.clone(),
                reason,
            }
        })?;
        let target = ensure_parent_dirs(&snapshot.root, &components, &entry.path)?;
        let bytes = blobs.next_content(&entry.oid)?;
        match entry.kind() {
            Some(FileModeKind::Symlink) => {
                write_symlink(&target, bytes, &entry.path)?;
                snapshot.symlinks += 1;
            }
            Some(FileModeKind::Executable) => {
                write_file(&target, bytes, true, &entry.path)?;
                snapshot.files += 1;
            }
            _ => {
                write_file(&target, bytes, false, &entry.path)?;
                snapshot.files += 1;
            }
        }
    }
    Ok(snapshot)
}

/// [`materialize_with`]가 쓰기 전에 하는 경로·종류 검증(일반·실행 파일과 symlink만 허용). 호출자는 Git을
/// 실행하기 전에 같은 검증을 먼저 할 수 있습니다.
pub(crate) fn validate_entries(
    entries: &[(GitPath, FileModeKind)],
) -> Result<(), MaterializeError> {
    for (path, kind) in entries {
        validate_snapshot_path(path.as_bytes()).map_err(|reason| MaterializeError::UnsafePath {
            path: path.clone(),
            reason,
        })?;
        if !matches!(
            kind,
            FileModeKind::Regular | FileModeKind::Executable | FileModeKind::Symlink
        ) {
            return Err(MaterializeError::UnsupportedMode { path: path.clone() });
        }
    }
    Ok(())
}

/// 경로·종류 목록을 새 임시 디렉터리에 materialize하되 내용은 `read`가 항목마다 공급합니다(Git 실행 없음,
/// XXIII.1.3 작업 트리 source).
///
/// [`materialize_snapshot`]과 같은 안전 규칙(먼저 모든 경로·종류 검증, `.git` 거부, `create_new`, 상위
/// symlink 거부, 실패 시 전체 삭제)을 씁니다. 종류는 일반·실행 파일과 symlink만 허용합니다. symlink 내용은
/// 대상 경로 바이트입니다. 내용을 한 항목씩 읽어 쓰므로 전체를 메모리에 모으지 않습니다.
pub(crate) fn materialize_with<F>(
    entries: &[(GitPath, FileModeKind)],
    parent: &Path,
    mut read: F,
) -> Result<MaterializedSnapshot, MaterializeError>
where
    F: FnMut(usize, &GitPath, FileModeKind) -> Result<Vec<u8>, MaterializeError>,
{
    validate_entries(entries)?;
    let mut snapshot = MaterializedSnapshot {
        root: create_unique_root(parent)?,
        keep: false,
        files: 0,
        symlinks: 0,
        skipped_gitlinks: Vec::new(),
    };
    for (index, (path, kind)) in entries.iter().enumerate() {
        let components = validate_snapshot_path(path.as_bytes()).map_err(|reason| {
            MaterializeError::UnsafePath {
                path: path.clone(),
                reason,
            }
        })?;
        let target = ensure_parent_dirs(&snapshot.root, &components, path)?;
        let bytes = read(index, path, *kind)?;
        match kind {
            FileModeKind::Symlink => {
                write_symlink(&target, &bytes, path)?;
                snapshot.symlinks += 1;
            }
            FileModeKind::Executable => {
                write_file(&target, &bytes, true, path)?;
                snapshot.files += 1;
            }
            _ => {
                write_file(&target, &bytes, false, path)?;
                snapshot.files += 1;
            }
        }
    }
    Ok(snapshot)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    mod real_git {
        use super::*;
        use crate::fixture::GitFixture;
        use crate::object::{FileMode, ObjectId};

        fn entry(path: &[u8], mode: FileMode, oid: &ObjectId) -> SnapshotEntry {
            SnapshotEntry {
                path: GitPath::from_bytes(path),
                mode,
                oid: oid.clone(),
            }
        }

        #[test]
        fn unsafe_entries_spawn_nothing_and_create_nothing() {
            let fx = GitFixture::new("/usr/bin/git".into(), "materialize-unsafe").unwrap();
            let gate = fx.gated();
            let out = fx.root().join("out");
            std::fs::create_dir(&out).unwrap();
            let oid = ObjectId::parse(&"7".repeat(40)).unwrap();
            for bad in [&b".git/hooks/post-checkout"[..], b"x/../../escape", b"/abs"] {
                let entries = [
                    entry(b"ok.txt", FileMode::REGULAR, &oid),
                    entry(bad, FileMode::REGULAR, &oid),
                ];
                assert!(matches!(
                    materialize_snapshot(&gate, fx.work(), &entries, &out),
                    Err(MaterializeError::UnsafePath { .. })
                ));
            }
            assert_eq!(fx.runner().spawn_count(), 0);
            assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
        }

        #[test]
        fn collisions_and_symlink_parents_do_not_escape() {
            let fx = GitFixture::with_system_git("materialize-collision")
                .unwrap()
                .expect("system Git required");
            let gate = fx.gated();
            let [out, outside] = ["out", "outside-dir"].map(|name| {
                let dir = fx.root().join(name);
                std::fs::create_dir(&dir).unwrap();
                dir
            });
            fx.write("blob", b"x\n").unwrap();
            fx.write("link", outside.to_str().unwrap().as_bytes())
                .unwrap();
            let oids = fx.git(["hash-object", "-w", "blob", "link"]).unwrap();
            let oids = String::from_utf8(oids.stdout).unwrap();
            let (blob, link) = oids.trim().split_once('\n').unwrap();
            let [blob, link] = [blob, link].map(|oid| ObjectId::parse(oid).unwrap());
            let cases = [
                // symlink 상위 아래에 쓰기 → 충돌(밖에 쓰지 않음).
                [
                    entry(b"link", FileMode::SYMLINK, &link),
                    entry(b"link/evil.txt", FileMode::REGULAR, &blob),
                ],
                // 파일/디렉터리 충돌.
                [
                    entry(b"x", FileMode::REGULAR, &blob),
                    entry(b"x/y", FileMode::REGULAR, &blob),
                ],
                // 같은 경로 두 번 → 덮어쓰지 않고 충돌.
                [
                    entry(b"same.txt", FileMode::REGULAR, &blob),
                    entry(b"same.txt", FileMode::REGULAR, &link),
                ],
            ];
            std::thread::scope(|scope| {
                for case in &cases {
                    let (gate, work, out) = (&gate, fx.work(), &out);
                    scope.spawn(move || {
                        let result = materialize_snapshot(gate, work, case, out);
                        assert!(
                            matches!(result, Err(MaterializeError::PathCollision { .. })),
                            "{case:?}: {result:?}"
                        );
                    });
                }
            });
            assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
            // 실패한 시도는 임시 디렉터리를 남기지 않음.
            assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
        }
    }
}
