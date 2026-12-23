//! exact commit의 library `stellar.yaml` 읽기 (XV.2.2 resolver 연결).
//!
//! resolver([`resolve_dependency_graph`](stellar_dependencies::resolver::resolve_dependency_graph))는
//! 각 resolved commit의 library 매니페스트를 [`LibraryManifestSource`]로 읽습니다. 이 모듈은 그
//! 공급자를 실제 `stellar.yaml` 파서(제한 loader → [`Manifest::from_yaml`])로 구현합니다.
//!
//! [`GitManifestSource`]는 이미 fetch된 repository mirror(XV.3.2)에서 시스템 Git 명령 출력만
//! 해석합니다(Git 객체를 직접 파싱하지 않음).
//!
//! 1. `git --git-dir <mirror> ls-tree -l -z <commit> -- stellar.yaml`: commit이 없으면 `Unavailable`,
//!    항목이 없으면 `NotAStellarProject`(일반 Git 저장소)입니다. 일반 파일 blob이 아니거나(symlink 등)
//!    크기가 제한 loader 입력 상한을 넘으면 `InvalidManifest`입니다.
//! 2. `git --git-dir <mirror> cat-file blob <oid>`: 원시 bytes(filter·textconv 없음)를 실제 파서로
//!    검증합니다. `project.id`가 [`LibraryId`]가 아니면 `InvalidManifest`입니다.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use stellar_dependencies::cache_root::LibraryCacheRoot;
use stellar_dependencies::declaration::{CommitId, LibraryId, RepositoryUrl};
use stellar_dependencies::git::{git_args, GitCommandRunner};
use stellar_dependencies::mirror::{mirror_path, RepositoryKeyer};
use stellar_dependencies::resolver::{LibraryManifest, LibraryManifestSource, ManifestSourceError};

use crate::manifest::Manifest;
use crate::root::MANIFEST_FILE;
use crate::yaml::load_restricted;
use crate::yaml::loader::MAX_INPUT_BYTES;

/// `stellar.yaml` 텍스트를 실제 파서로 읽어 resolver용 library 매니페스트로 바꿉니다.
///
/// 문법·스키마 오류, `project.id`가 UUID가 아닌 경우는 [`ManifestSourceError::InvalidManifest`]입니다.
/// library 매니페스트의 `local_override`는 resolver가 무시합니다(사용 프로젝트 선언에만 적용).
pub fn library_manifest_from_text(text: &str) -> Result<LibraryManifest, ManifestSourceError> {
    let value = load_restricted(text).map_err(|_| ManifestSourceError::InvalidManifest)?;
    let manifest = Manifest::from_yaml(&value).map_err(|_| ManifestSourceError::InvalidManifest)?;
    let library_id = manifest
        .project
        .id
        .parse::<LibraryId>()
        .map_err(|_| ManifestSourceError::InvalidManifest)?;
    Ok(LibraryManifest {
        library_id,
        schema_version: manifest.schema_version,
        dependencies: manifest.dependencies,
    })
}

/// fetch된 mirror에서 commit의 `stellar.yaml`을 읽는 공급자.
pub struct GitManifestSource<R, K> {
    runner: R,
    root: LibraryCacheRoot,
    keyer: K,
}

impl<R: GitCommandRunner, K: RepositoryKeyer> GitManifestSource<R, K> {
    /// 공급자를 만듭니다. `root`·`keyer`는 mirror cache(XV.3.2)와 같아야 같은 mirror를 읽습니다.
    pub fn new(runner: R, root: LibraryCacheRoot, keyer: K) -> GitManifestSource<R, K> {
        GitManifestSource {
            runner,
            root,
            keyer,
        }
    }

    /// 실행기.
    pub fn runner(&self) -> &R {
        &self.runner
    }

    fn mirror(&self, repository: &RepositoryUrl) -> Result<PathBuf, ManifestSourceError> {
        let dir = mirror_path(&self.root, &self.keyer, repository);
        if dir.join("HEAD").is_file() {
            Ok(dir)
        } else {
            Err(ManifestSourceError::Unavailable)
        }
    }

    fn git(&mut self, git_dir: &Path, args: &[&str]) -> Result<Vec<u8>, ManifestSourceError> {
        let mut full = vec![OsString::from("--git-dir"), git_dir.as_os_str().to_owned()];
        full.extend(git_args(args.iter().copied()));
        let out = self
            .runner
            .run_git(&full, git_dir)
            .map_err(|_| ManifestSourceError::Unavailable)?;
        if out.success() {
            Ok(out.stdout)
        } else {
            Err(ManifestSourceError::Unavailable)
        }
    }
}

/// `ls-tree -l -z` 한 항목(`<mode> SP <type> SP <oid> SP+ <size> TAB <path> NUL`)을 해석합니다.
fn parse_manifest_entry(stdout: &[u8]) -> Result<Option<(String, u64)>, ManifestSourceError> {
    let mut records = stdout.split(|b| *b == 0).filter(|r| !r.is_empty());
    let Some(record) = records.next() else {
        return Ok(None);
    };
    if records.next().is_some() {
        return Err(ManifestSourceError::InvalidManifest);
    }
    let text = std::str::from_utf8(record).map_err(|_| ManifestSourceError::InvalidManifest)?;
    let (meta, path) = text
        .split_once('\t')
        .ok_or(ManifestSourceError::InvalidManifest)?;
    if path != MANIFEST_FILE {
        return Err(ManifestSourceError::InvalidManifest);
    }
    let mut fields = meta.split(' ').filter(|f| !f.is_empty());
    let (Some(mode), Some(kind), Some(oid), Some(size), None) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) else {
        return Err(ManifestSourceError::InvalidManifest);
    };
    // 일반 파일 blob만(symlink `120000`·submodule `160000`·tree 거부).
    if !matches!(mode, "100644" | "100755") || kind != "blob" {
        return Err(ManifestSourceError::InvalidManifest);
    }
    if oid.parse::<CommitId>().is_err() {
        // object id 형식(40/64 hex)은 commit id와 같습니다.
        return Err(ManifestSourceError::InvalidManifest);
    }
    let size = size
        .parse::<u64>()
        .map_err(|_| ManifestSourceError::InvalidManifest)?;
    Ok(Some((oid.to_string(), size)))
}

impl<R: GitCommandRunner, K: RepositoryKeyer> LibraryManifestSource for GitManifestSource<R, K> {
    fn manifest_at(
        &mut self,
        repository: &RepositoryUrl,
        commit: &CommitId,
    ) -> Result<LibraryManifest, ManifestSourceError> {
        let dir = self.mirror(repository)?;
        let listing = self.git(
            &dir,
            &["ls-tree", "-l", "-z", commit.as_str(), "--", MANIFEST_FILE],
        )?;
        let Some((oid, size)) = parse_manifest_entry(&listing)? else {
            return Err(ManifestSourceError::NotAStellarProject);
        };
        if size > MAX_INPUT_BYTES as u64 {
            return Err(ManifestSourceError::InvalidManifest);
        }
        let bytes = self.git(&dir, &["cat-file", "blob", &oid])?;
        let text = String::from_utf8(bytes).map_err(|_| ManifestSourceError::InvalidManifest)?;
        library_manifest_from_text(&text)
    }
}
