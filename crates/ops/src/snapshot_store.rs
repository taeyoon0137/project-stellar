//! 같은 원본 digest의 semantic snapshot 재사용 (ADR-0138 개정, ADR-0153 결정 4).
//!
//! semantic Git status는 HEAD·index·작업 트리 각각의 텍스트 원본을 해석해 semantic snapshot을 만듭니다(ADR-0113
//! 결정 6). 그 결과는 원본 파일 집합(`design/` 기준 경로와 bytes, 기본값 세트 제외)에만 달린 값입니다. 그래서 (원본 파일
//! 집합 digest, 제품 schema 번호, 실행 중인 build)가 같으면 같은 snapshot이고, 한 번 만든 snapshot을 그 key로 보관해 다음
//! 호출은 원본을 해석하지 않고 꺼냅니다. 편집 하나 뒤의 status는 바뀐 작업 트리 하나만 해석합니다.
//!
//! - **위치**: ADR-0138 snapshot cache 폴더([`SnapshotStore::user`], 비공개·소유자 검사를 통과한 폴더) 아래
//!   [`SEMANTIC_DIR`]. 이 폴더도 `0700`이고 symlink가 아니어야 씁니다. 아니면 재사용하지 않습니다(원본에서 만듦).
//! - **항목**: `<key 64자 hex>.semantic` 파일 하나: 형식 이름 줄, key 32 bytes, 본문 hash 32 bytes, 본문(semantic-diff
//!   canonical bytes, `put_snapshot`). 같은 폴더의 임시 이름으로 다 쓴 뒤 rename으로 공개하므로 반쯤 쓴 항목은 보이지
//!   않습니다. 같은 key를 두 프로세스가 동시에 공개하면 나중 rename이 남습니다(내용이 같음). fsync하지 않습니다(덜 쓰인
//!   항목은 꺼낼 때 본문 hash로 걸러짐).
//! - **꺼내기**: 형식 이름·key·본문 hash가 맞고 본문을 끝까지 읽어 canonical 순서를 통과해야 씁니다. 하나라도 어긋나면
//!   없는 것으로 보고 원본에서 만듭니다.
//! - **수명**: 마지막 사용 시각(파일 수정 시각, 꺼낼 때 갱신) 기준으로 최근 [`MAX_ENTRIES`]개만 남기고, 보존 정책의 유예
//!   시간(`config/storage-gc.yaml` `grace_period_seconds`)보다 오래 쓰지 않은 항목은 지웁니다([`SemanticStore::prune`]).
//!   공개할 때 부릅니다.
//!
//! 작업 트리 원본은 읽은 bytes 그대로 digest를 내고 같은 bytes로 해석하므로(다시 읽지 않음), 해석 중 파일이 바뀌어도 key와
//! 내용이 어긋나지 않습니다.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use stellar_project::cache::SnapshotStore;
use stellar_project::private_temp::PRIVATE_DIR_MODE;
use stellar_semantic_diff::codec::{put_snapshot, read_snapshot, Reader};
use stellar_semantic_diff::snapshot::SemanticSnapshot;
use stellar_storage::hash::ContentHash;

/// ADR-0138 store 폴더 아래 semantic snapshot 폴더 이름.
pub const SEMANTIC_DIR: &str = "semantic";

/// 남기는 최근 항목 수. status 한 번에 HEAD·index·작업 트리 셋을 쓰고 작업 트리는 편집마다 바뀌므로 그보다 넉넉한
/// 값입니다. 항목 하나는 1만 node 문서에서 약 4 MB입니다.
pub const MAX_ENTRIES: usize = 8;

/// 항목 파일 확장자.
const EXT: &str = ".semantic";

/// 항목 파일 첫 줄.
const FILE_MAGIC: &[u8] = b"stellar-semantic-snapshot/1\n";

/// key 형식 첫 bytes.
const KEY_MAGIC: &[u8] = b"stellar-semantic-snapshot-key/1";

/// semantic snapshot key: (원본 파일 집합 digest, 제품 schema 번호, 실행 중인 build).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemanticKey(ContentHash);

impl SemanticKey {
    /// 이 build의 key. build 식별자를 얻지 못하면 `None`(재사용하지 않음)입니다.
    pub fn new(source: ContentHash) -> Option<SemanticKey> {
        Some(SemanticKey::with_build(source, build_fingerprint()?))
    }

    /// build 식별자를 직접 준 key(시험용).
    pub fn with_build(source: ContentHash, build: [u8; 32]) -> SemanticKey {
        let mut input = KEY_MAGIC.to_vec();
        input.extend_from_slice(&build);
        input.extend_from_slice(&stellar_project::migration::PRODUCT_SCHEMA_VERSION.to_le_bytes());
        input.extend_from_slice(source.digest());
        SemanticKey(ContentHash::compute(&input))
    }

    fn file_name(&self) -> String {
        format!("{}{EXT}", self.0.digest_hex())
    }
}

/// 실행 중인 build 식별자: 실행 파일 경로·크기·수정 시각의 hash(ADR-0138 결정 1의 snapshot cache key와 같은 방법).
/// 해석 code가 바뀐 build가 옛 항목을 쓰지 않게 합니다.
fn build_fingerprint() -> Option<[u8; 32]> {
    static FINGERPRINT: OnceLock<Option<[u8; 32]>> = OnceLock::new();
    *FINGERPRINT.get_or_init(|| {
        let exe = std::env::current_exe().ok()?;
        let meta = std::fs::metadata(&exe).ok()?;
        let modified = meta
            .modified()
            .ok()?
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?;
        let mut input = exe.to_string_lossy().into_owned().into_bytes();
        input.push(0);
        input.extend_from_slice(&meta.len().to_le_bytes());
        input.extend_from_slice(&modified.as_nanos().to_le_bytes());
        Some(*ContentHash::compute(&input).digest())
    })
}

/// semantic snapshot 보관소(모듈 문서).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticStore {
    dir: PathBuf,
}

#[cfg(unix)]
fn private_dir(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o777 == PRIVATE_DIR_MODE
}

#[cfg(not(unix))]
fn private_dir(_meta: &std::fs::Metadata) -> bool {
    true
}

impl SemanticStore {
    /// 이 사용자의 기본 store(ADR-0138 store 아래 [`SEMANTIC_DIR`]). 비공개 조건을 만족하지 않으면 `None`입니다.
    /// 프로세스마다 한 번 확인합니다.
    pub fn user() -> Option<SemanticStore> {
        static USER: OnceLock<Option<SemanticStore>> = OnceLock::new();
        USER.get_or_init(|| {
            let store = SnapshotStore::user()?;
            SemanticStore::at(&store.root().join(SEMANTIC_DIR)).ok()
        })
        .clone()
    }

    /// `dir`의 store를 만들거나 엽니다. 부모는 이미 비공개 폴더여야 합니다([`SnapshotStore::at`]). `dir`이 symlink이거나
    /// `0700`이 아니면 거부합니다.
    pub fn at(dir: &Path) -> io::Result<SemanticStore> {
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(PRIVATE_DIR_MODE);
        }
        match builder.create(dir) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        let meta = std::fs::symlink_metadata(dir)?;
        if !meta.is_dir() || meta.file_type().is_symlink() || !private_dir(&meta) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "semantic snapshot 폴더가 비공개가 아닙니다",
            ));
        }
        Ok(SemanticStore {
            dir: dir.to_path_buf(),
        })
    }

    /// store 폴더.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// `key` 항목의 snapshot. 없거나 확인에 실패하면 `None`입니다. 꺼낸 항목은 마지막 사용 시각을 갱신합니다.
    pub fn get(&self, key: &SemanticKey) -> Option<SemanticSnapshot> {
        let path = self.dir.join(key.file_name());
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let bytes = std::fs::read(&path).ok()?;
        let rest = bytes.strip_prefix(FILE_MAGIC)?;
        let (stored_key, rest) = rest.split_at_checked(32)?;
        let (stored_hash, body) = rest.split_at_checked(32)?;
        if stored_key != key.0.digest() || stored_hash != ContentHash::compute(body).digest() {
            return None;
        }
        let mut reader = Reader::new(body);
        let snapshot = read_snapshot(&mut reader).ok()?;
        reader.finish().ok()?;
        touch(&path);
        Some(snapshot)
    }

    /// `snapshot`을 `key` 항목으로 공개하고 [`SemanticStore::prune`]을 부릅니다. 실패는 무시해도 됩니다(다음 호출이
    /// 원본에서 다시 만듦).
    pub fn put(&self, key: &SemanticKey, snapshot: &SemanticSnapshot) -> io::Result<()> {
        let mut body = Vec::new();
        put_snapshot(&mut body, snapshot);
        let mut bytes = FILE_MAGIC.to_vec();
        bytes.extend_from_slice(key.0.digest());
        bytes.extend_from_slice(ContentHash::compute(&body).digest());
        bytes.extend_from_slice(&body);
        let target = self.dir.join(key.file_name());
        let temp = self
            .dir
            .join(format!(".{}.{}.tmp", key.file_name(), std::process::id()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        // fsync하지 않습니다. 비정상 종료로 덜 쓰인 항목은 꺼낼 때 본문 hash가 맞지 않아 쓰이지 않습니다.
        let written = options.open(&temp).and_then(|mut file| {
            use std::io::Write;
            file.write_all(&bytes)
        });
        let published = written.and_then(|()| std::fs::rename(&temp, &target));
        if published.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        published?;
        self.prune(
            SystemTime::now(),
            stellar_project::cache::default_retention().grace_period_seconds,
        );
        Ok(())
    }

    /// 최근 [`MAX_ENTRIES`]개만 남기고 `max_idle_seconds`보다 오래 쓰지 않은 항목과 남은 임시 파일을 지웁니다. 지운 항목
    /// 수를 돌려줍니다. 지우지 못한 항목은 다음 실행으로 넘깁니다.
    pub fn prune(&self, now: SystemTime, max_idle_seconds: u64) -> usize {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return 0;
        };
        let max_idle = Duration::from_secs(max_idle_seconds);
        let mut found: Vec<(SystemTime, PathBuf)> = Vec::new();
        let mut removed = 0;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let path = entry.path();
            let used = std::fs::symlink_metadata(&path)
                .and_then(|meta| meta.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            let idle = now.duration_since(used).is_ok_and(|idle| idle > max_idle);
            if name.starts_with('.') && name.ends_with(".tmp") {
                // 비정상 종료로 남은 임시 파일. 쓰는 중일 수 있어 유예 시간이 지난 것만 지웁니다.
                if idle && std::fs::remove_file(&path).is_ok() {
                    removed += 1;
                }
                continue;
            }
            let Some(stem) = name.strip_suffix(EXT) else {
                continue;
            };
            if stem.len() != 64 || !stem.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            found.push((used, path));
        }
        // 최근 사용 순(같은 시각이면 이름 순).
        found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        for (index, (used, path)) in found.into_iter().enumerate() {
            let stale = now.duration_since(used).is_ok_and(|idle| idle > max_idle);
            if (index >= MAX_ENTRIES || stale) && std::fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
        removed
    }
}

/// 마지막 사용 시각을 지금으로 바꿉니다(실패는 무시: 수명 계산만 늦어짐).
fn touch(path: &Path) {
    if let Ok(file) = std::fs::File::options().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{large_document, TempDir};

    fn store(dir: &TempDir) -> SemanticStore {
        let parent = dir.path.join("store");
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(PRIVATE_DIR_MODE);
        }
        builder.create(&parent).unwrap();
        SemanticStore::at(&parent.join(SEMANTIC_DIR)).unwrap()
    }

    fn snapshot() -> SemanticSnapshot {
        let model = large_document(40);
        let mut records = model.to_records().unwrap();
        records.sort_canonical();
        let context = model.context().live(&model);
        crate::diff::snapshot_of(&[crate::diff::DocumentInput {
            records: &records,
            context: &context,
        }])
        .unwrap()
    }

    #[test]
    fn a_stored_snapshot_comes_back_equal_and_a_damaged_entry_is_ignored() {
        let dir = TempDir::new("semantic-store");
        let store = store(&dir);
        let key = SemanticKey::with_build(ContentHash::compute(b"source"), [7; 32]);
        assert!(store.get(&key).is_none());
        let original = snapshot();
        store.put(&key, &original).unwrap();
        assert_eq!(store.get(&key), Some(original.clone()));
        // 다른 build·다른 원본은 다른 key입니다.
        let other = SemanticKey::with_build(ContentHash::compute(b"source"), [8; 32]);
        assert_ne!(other, key);
        assert!(store.get(&other).is_none());
        // 본문이 바뀐 항목은 쓰지 않습니다(원본에서 다시 만듦).
        let path = store.dir().join(key.file_name());
        let mut bytes = std::fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        std::fs::write(&path, &bytes).unwrap();
        assert!(store.get(&key).is_none());
        // 다른 key 이름으로 옮긴 항목도 쓰지 않습니다.
        store.put(&key, &original).unwrap();
        std::fs::rename(&path, store.dir().join(other.file_name())).unwrap();
        assert!(store.get(&other).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_shared_or_linked_folder_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("semantic-store-open");
        let open = dir.path.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(SemanticStore::at(&open).is_err());
        let target = dir.path.join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = dir.path.join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(SemanticStore::at(&link).is_err());
    }

    #[test]
    fn prune_keeps_the_most_recent_entries() {
        let dir = TempDir::new("semantic-store-prune");
        let store = store(&dir);
        let original = snapshot();
        let keys: Vec<SemanticKey> = (0..MAX_ENTRIES + 3)
            .map(|n| SemanticKey::with_build(ContentHash::compute(&[n as u8]), [1; 32]))
            .collect();
        let base = SystemTime::now() - Duration::from_secs(100);
        for (n, key) in keys.iter().enumerate() {
            store.put(key, &original).unwrap();
            let file = std::fs::File::options()
                .write(true)
                .open(store.dir().join(key.file_name()))
                .unwrap();
            file.set_modified(base + Duration::from_secs(n as u64))
                .unwrap();
        }
        // 공개할 때마다 prune이 가장 오래 쓰지 않은 항목부터 지워 최근 MAX_ENTRIES개만 남습니다.
        assert_eq!(store.prune(SystemTime::now(), 3600), 0);
        for (n, key) in keys.iter().enumerate() {
            assert_eq!(store.get(key).is_some(), n >= 3, "{n}");
        }
        // 유예 시간보다 오래 쓰지 않은 항목은 모두 지웁니다.
        assert_eq!(
            store.prune(SystemTime::now() + Duration::from_secs(7200), 3600),
            MAX_ENTRIES
        );
    }
}
