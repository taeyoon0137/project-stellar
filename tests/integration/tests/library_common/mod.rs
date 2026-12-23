//! 외부 library 종단 시험 공용 helper (XV.3.4·XV.4·XV.5, ADR-0119, ADR-0127).
//!
//! 제품 의존성 엔진(resolver·cache entry·lock)과 제품 연결(`stellar_project::library_*`)로 사용 프로젝트를 만듭니다. 시험
//! 안에서 판정을 다시 구현하지 않습니다. 받아 온 library commit만 [`Libraries`]가 메모리에서 Git 명령 출력 형식으로
//! 돌려주므로 Git·network를 쓰지 않습니다.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use stellar_core_types::ids::StableId;
use stellar_dependencies::content_hash::ContentHashText;
use stellar_dependencies::declaration::{CommitId, LibraryId, RepositoryUrl, VersionSelector};
use stellar_dependencies::git::{GitCommandOutput, GitCommandRunner, GitInvocationError};
use stellar_dependencies::git_refs::FetchedRefs;
use stellar_dependencies::graph::DependencyNodeKey;
use stellar_dependencies::lock::LockDocument;
use stellar_dependencies::resolver::{
    resolve_dependency_graph, LibraryManifest, LibraryManifestSource, ManifestSourceError,
};
use stellar_dependencies::selection::{SelectorError, SelectorResolver};
use stellar_document::component::definition::ComponentLibrary;
use stellar_document::context::fixtures::{ComponentBuilder, SceneBuilder};
use stellar_document::model::DocumentModel;
use stellar_ops::library::LibraryCache;
use stellar_project::document_io::source_v4::project::{encode, TextProject};
use stellar_project::lockfile_write::write_resolved_lockfile;
use stellar_project::manifest_source::library_manifest_from_text;
use stellar_storage::hash::ContentHash;

/// library id.
pub fn library_id(n: u64) -> LibraryId {
    format!("0195c530-3acd-7bc1-8414-{n:012}").parse().unwrap()
}

/// fixture StableId(공간 `space`).
pub fn sid(space: u64, n: u64) -> StableId {
    StableId::new_v7(5_000_000 + space * 1_000 + n, 0x0119, n)
}

/// `stellar.yaml` 텍스트. `dependencies`: (이름, id, tag). 저장소 주소는 [`url_of`]입니다.
pub fn manifest_text(
    schema_version: u32,
    id: LibraryId,
    name: &str,
    dependencies: &[(&str, LibraryId, &str)],
) -> String {
    let mut text = format!(
        "schema_version: {schema_version}\nproject:\n  id: \"{id}\"\n  name: \"{name}\"\ntarget_profiles: []\n"
    );
    if dependencies.is_empty() {
        text.push_str("dependencies: {}\n");
    } else {
        text.push_str("dependencies:\n");
        for (dep, dep_id, tag) in dependencies {
            text.push_str(&format!(
                "  {dep}:\n    source: git\n    library_id: \"{dep_id}\"\n    repository: \"{}\"\n    version: \"{tag}\"\n",
                url_text(dep)
            ));
        }
    }
    text
}

fn url_text(name: &str) -> String {
    format!("file:///stellar-fixture/{name}")
}

/// library `name`의 저장소 주소.
pub fn url_of(name: &str) -> RepositoryUrl {
    RepositoryUrl::new(&url_text(name)).unwrap()
}

/// 이름만 있는 component 하나를 가진 정의 묶음.
pub fn component(id: StableId, root: StableId, name: &str) -> ComponentLibrary {
    let mut library = ComponentLibrary::new();
    ComponentBuilder::new(id, name, root).register(&mut library);
    library
}

/// 문서와 컴포넌트를 제품 encoder로 바꾼 `design/` 파일(상대 경로 → 내용).
pub fn design_files(
    document: DocumentModel,
    components: ComponentLibrary,
) -> BTreeMap<String, String> {
    encode(&TextProject {
        document,
        components,
        token_sets: Vec::new(),
        images: BTreeMap::new(),
    })
    .expect("텍스트 원본 encode")
    .files
}

#[derive(Clone)]
struct Release {
    url: String,
    tag: String,
    commit: CommitId,
    files: BTreeMap<String, Vec<u8>>,
}

/// release한 library 모음. resolver·manifest·cache entry 엔진에 commit 내용을 공급합니다.
#[derive(Clone, Default)]
pub struct Libraries(Vec<Release>);

fn blob_id(bytes: &[u8]) -> String {
    let digest = ContentHash::compute(bytes);
    digest.digest()[..20]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Libraries {
    /// `name` 저장소에 컴포넌트를 담은 commit 하나와 `tag`를 더합니다.
    pub fn release(
        &mut self,
        name: &str,
        id: LibraryId,
        tag: &str,
        components: ComponentLibrary,
    ) -> DependencyNodeKey {
        let document = SceneBuilder::new(sid(77, 900), sid(77, 901), sid(77, 902), sid(77, 903));
        let mut files: BTreeMap<String, Vec<u8>> = design_files(document.build(), components)
            .into_iter()
            .map(|(path, text)| (format!("design/{path}"), text.into_bytes()))
            .collect();
        files.insert(
            "stellar.yaml".into(),
            manifest_text(4, id, name, &[]).into_bytes(),
        );
        let commit: CommitId = format!("{:040x}", self.0.len() + 1).parse().unwrap();
        self.0.push(Release {
            url: url_of(name).comparison_key(),
            tag: tag.into(),
            commit: commit.clone(),
            files,
        });
        DependencyNodeKey::new(id, commit)
    }

    fn commit(&self, commit: &str) -> Option<&Release> {
        self.0.iter().find(|r| r.commit.as_str() == commit)
    }

    /// `key` commit을 `cache`에 받습니다. 반환: content hash와 entry 폴더.
    pub fn materialize(
        &mut self,
        cache: &mut LibraryCache,
        name: &str,
        key: &DependencyNodeKey,
    ) -> (ContentHashText, PathBuf) {
        let mut fetched = self.clone();
        let entry = cache
            .store_mut()
            .materialize(self, &mut fetched, &url_of(name), &key.commit, 1)
            .expect("materialize");
        (entry.content_hash, entry.dir)
    }

    /// 사용 프로젝트 선언(`stellar.yaml`)을 제품 resolver로 해석하고 lock을 만들어 `project`에 씁니다.
    pub fn lock(
        &self,
        project: &Path,
        hashes: &BTreeMap<DependencyNodeKey, ContentHashText>,
    ) -> LockDocument {
        let text = std::fs::read_to_string(project.join("stellar.yaml")).unwrap();
        let declared = library_manifest_from_text(&text).unwrap().dependencies;
        let graph = resolve_dependency_graph(&declared, &mut self.clone(), &mut self.clone())
            .expect("의존성 해석");
        let lock = LockDocument::from_graph(&graph, hashes).expect("lock");
        write_resolved_lockfile(project, &lock).expect("lock 기록");
        lock
    }
}

impl SelectorResolver for Libraries {
    fn resolve(
        &mut self,
        repository: &RepositoryUrl,
        selector: &VersionSelector,
    ) -> Result<CommitId, SelectorError> {
        let VersionSelector::Tag(tag) = selector else {
            panic!("fixture는 tag만 씁니다: {selector:?}");
        };
        let url = repository.comparison_key();
        let release = self
            .0
            .iter()
            .find(|r| r.url == url && r.tag == tag.to_string());
        Ok(release.expect("release한 tag").commit.clone())
    }
}

impl LibraryManifestSource for Libraries {
    fn manifest_at(
        &mut self,
        _: &RepositoryUrl,
        commit: &CommitId,
    ) -> Result<LibraryManifest, ManifestSourceError> {
        let release = self.commit(commit.as_str()).expect("release한 commit");
        library_manifest_from_text(std::str::from_utf8(&release.files["stellar.yaml"]).unwrap())
    }
}

impl FetchedRefs for Libraries {
    fn fetched_git_dir(&mut self, _: &RepositoryUrl) -> Result<PathBuf, SelectorError> {
        Ok(PathBuf::from("/stellar-fixture"))
    }
}

fn done(stdout: Vec<u8>) -> Result<GitCommandOutput, GitInvocationError> {
    Ok(GitCommandOutput {
        exit_code: Some(0),
        stdout,
        stderr: Vec::new(),
    })
}

impl GitCommandRunner for Libraries {
    /// `cat-file -t <commit>`과 `ls-tree -r -l -z --full-tree <commit>`.
    fn run_git(
        &mut self,
        args: &[OsString],
        _: &Path,
    ) -> Result<GitCommandOutput, GitInvocationError> {
        let release = self
            .commit(args.last().unwrap().to_str().unwrap())
            .expect("release한 commit");
        if args[2] == "cat-file" {
            return done(b"commit\n".to_vec());
        }
        assert_eq!(args[2], "ls-tree");
        let mut out = String::new();
        for (path, bytes) in &release.files {
            out += &format!("100644 blob {} {}\t{path}\0", blob_id(bytes), bytes.len());
        }
        done(out.into_bytes())
    }

    /// `cat-file --batch`.
    fn run_git_with_input(
        &mut self,
        _: &[OsString],
        _: &Path,
        input: &[u8],
    ) -> Result<GitCommandOutput, GitInvocationError> {
        let blobs: BTreeMap<String, &Vec<u8>> = self
            .0
            .iter()
            .flat_map(|release| release.files.values())
            .map(|bytes| (blob_id(bytes), bytes))
            .collect();
        let mut out = Vec::new();
        for id in std::str::from_utf8(input).unwrap().lines() {
            out.extend(format!("{id} blob {}\n", blobs[id].len()).into_bytes());
            out.extend_from_slice(blobs[id]);
            out.push(b'\n');
        }
        done(out)
    }
}
