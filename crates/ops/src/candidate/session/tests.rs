use super::*;
use std::cell::RefCell;

use super::super::file_merge::tests::{card, edited, resized, AR, CHILD};
use super::super::git_port::StageBlob;
use crate::test_support::TempDir;
use stellar_project::document_io::component_source::add_frame;
use stellar_semantic_diff::core_types::value::Size2;

/// 메모리 Git: unmerged 목록과 blob을 돌려주고 호출을 기록합니다. `add_fails`면 add가 실패합니다.
#[derive(Default)]
pub(crate) struct MemoryGit {
    pub(crate) entries: RefCell<Vec<UnmergedEntry>>,
    pub(crate) blobs: RefCell<BTreeMap<String, Vec<u8>>>,
    pub(crate) calls: RefCell<Vec<String>>,
    pub(crate) add_fails: bool,
    pub(crate) operation: Option<GitOperation>,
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
        if self.add_fails {
            return Err(GitPortError("index.lock".into()));
        }
        let mut entries = self.entries.borrow_mut();
        entries.retain(|e| !paths.contains(&e.path));
        Ok(())
    }
    fn operation(&self, _: &Path) -> Result<GitOperation, GitPortError> {
        self.calls.borrow_mut().push("operation".into());
        Ok(self.operation.unwrap_or(GitOperation::Merge))
    }
    fn local_config(&self, _: &Path, _: &str) -> Result<Option<String>, GitPortError> {
        Ok(None)
    }
    fn set_local_config(&self, _: &Path, key: &str, _: &str) -> Result<(), GitPortError> {
        self.calls.borrow_mut().push(format!("config {key}"));
        Ok(())
    }
}

/// 컴포넌트 원본 conflict 하나(폭), clean하게 합쳐지는 원본 하나는 없음, raw README, Stellar manifest 경로.
pub(crate) fn fixture(dir: &TempDir) -> (MemoryGit, PathBuf) {
    let (relative, path) = card(&dir.path);
    let base = std::fs::read(&path).unwrap();
    let ours = resized(&path, 144.0, 60.0);
    let theirs = edited(&path, |path, hash| {
        let (_, hash) = add_frame(
            path,
            hash,
            AR.parse().unwrap(),
            CHILD.parse().unwrap(),
            "Badge".into(),
            Size2::new(10.0, 10.0).unwrap(),
        )
        .unwrap();
        stellar_project::document_io::component_source::resize(
            path,
            hash,
            Size2::new(128.0, 60.0).unwrap(),
        )
        .unwrap();
    });
    // 작업 트리에는 driver가 남긴 ours bytes가 있습니다.
    std::fs::write(&path, &ours).unwrap();
    let git = MemoryGit::default();
    git.conflict(relative.to_str().unwrap(), [&base, &ours, &theirs]);
    git.conflict("README.md", [b"a\n", b"b\n", b"c\n"]);
    git.conflict("stellar.yaml", [b"x", b"y", b"z"]);
    (git, relative)
}

#[test]
fn conflict_paths_map_to_semantic_objects() {
    let dir = TempDir::new("session-mapping");
    let (git, component) = fixture(&dir);
    let session = ConflictSession::open(&git, &dir.path).unwrap();
    assert_eq!(session.operation(), GitOperation::Merge);
    assert_eq!(session.raw_conflicts(), &[PathBuf::from("README.md")]);
    assert_eq!(session.unsupported().len(), 1);
    assert_eq!(session.unsupported()[0].0, PathBuf::from("stellar.yaml"));
    assert_eq!(session.units().len(), 1);
    let unit = &session.units()[0];
    assert_eq!(unit.kind(), UnitKind::ComponentSource);
    assert_eq!(unit.path(), component.as_path());
    // raw 경로 → 객체: 정의, root, theirs가 더한 자식(세 snapshot 합집합).
    let a: StableId = super::super::file_merge::tests::A.parse().unwrap();
    let root: StableId = AR.parse().unwrap();
    let child: StableId = CHILD.parse().unwrap();
    let mapping = session.objects_by_path();
    assert_eq!(
        mapping[component.as_path()]
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        {
            let mut ids = vec![a, root, child];
            ids.sort();
            ids
        }
    );
    // semantic conflict → raw 경로: 폭 conflict는 root Frame의 속성이고 그 원본 파일로 돌아갑니다.
    let conflicts = session.conflicts();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].index, 0);
    assert_eq!(conflicts[0].conflict.object, root);
    assert_eq!(conflicts[0].unit.path(), component.as_path());
    assert_eq!(session.paths_for(root), vec![component.as_path()]);
    assert_eq!(session.paths_for(child), vec![component.as_path()]);
    assert!(session.paths_for(StableId::NIL).is_empty());
    // 자동 병합된 자식 추가는 C에 있고 출처는 B(theirs)입니다.
    let candidate = unit.candidate();
    assert!(candidate.snapshot().contains(child));
    assert_eq!(
        candidate.provenance(
            child,
            &stellar_semantic_merge::model::ConflictTarget::Object
        ),
        stellar_semantic_merge::candidate::Source::B
    );
    assert_eq!(
        git.calls.borrow().as_slice(),
        ["unmerged", "operation"],
        "읽기만"
    );
}

#[test]
fn unreadable_stage_is_reported_not_merged() {
    let dir = TempDir::new("session-unreadable");
    let (relative, path) = card(&dir.path);
    let base = std::fs::read(&path).unwrap();
    let git = MemoryGit::default();
    let marker = [b"<".repeat(7), b" ours\n".to_vec()].concat();
    git.conflict(relative.to_str().unwrap(), [&base, &marker, &base]);
    let session = ConflictSession::open(&git, &dir.path).unwrap();
    assert!(session.units().is_empty());
    assert_eq!(session.unsupported().len(), 1);
}

// ── 세 쪽 commit에서 읽은 텍스트 원본(ADR-0153 결정 2) ──

mod tree_sides {
    use super::super::super::apply::apply_session;
    use super::super::super::git_port::GatedMergeGit;
    use super::super::read_side_files;
    use super::*;
    use crate::test_support::{large_document, save_text_document, scaffold_project, with_view};
    use stellar_git_porcelain::fixture::GitFixture;
    use stellar_project::document_io::session::{decode_source, read_source};

    /// 텍스트 원본 프로젝트를 commit한 저장소와 base 문서. `ours`·`theirs` branch가 base에서 갈라져 있습니다.
    fn repository(tag: &str) -> (GitFixture, FixtureDocument) {
        let Some(fx) = GitFixture::with_system_git(tag).unwrap() else {
            panic!("system Git required");
        };
        scaffold_project(fx.work());
        let base = large_document(4);
        save_text_document(fx.work(), &base);
        fx.commit_all("base").unwrap();
        fx.git(["branch", "ours"]).unwrap();
        fx.git(["branch", "theirs"]).unwrap();
        (fx, base)
    }

    fn commit_on(fx: &GitFixture, branch: &str, model: &FixtureDocument) {
        fx.git(["checkout", "-q", branch]).unwrap();
        save_text_document(fx.work(), model);
        fx.commit_all(branch).unwrap();
    }

    use crate::test_support::FixtureDocument;

    fn views(fx: &GitFixture) -> usize {
        let files = read_source(fx.work()).unwrap().unwrap();
        decode_source(&files).unwrap().document.definition().pages[0]
            .views
            .len()
    }

    /// 두 branch가 View를 하나씩 더해 문서 원본이 줄 단위 충돌이면, 세션은 세 쪽 commit의 원본(각자 맞는 View 파일
    /// 집합)으로 병합합니다. 작업 트리 문맥을 세 쪽에 복사하던 옛 방식은 base·ours에 참조 없는 View 파일이 생겨 읽지
    /// 못했습니다.
    #[test]
    fn views_added_on_both_branches_merge_from_the_three_commits() {
        let (fx, base) = repository("session-tree-merge");
        commit_on(&fx, "ours", &with_view(&base, 1));
        commit_on(&fx, "theirs", &with_view(&base, 2));
        fx.git(["checkout", "-q", "ours"]).unwrap();
        assert!(fx.git(["merge", "--no-edit", "theirs"]).is_err(), "줄 충돌");
        let git = GatedMergeGit::new(fx.gated());
        let session = ConflictSession::open(&git, fx.work()).unwrap();
        assert_eq!(session.operation(), GitOperation::Merge);
        assert!(
            session.unsupported().is_empty(),
            "{:?}",
            session.unsupported()
        );
        assert_eq!(session.units().len(), 1);
        let unit = &session.units()[0];
        assert_eq!(unit.kind(), UnitKind::TextSource);
        assert!(unit.status().writable(), "{:?}", unit.status());
        apply_session(&git, &session).unwrap();
        let unmerged = fx.git(["ls-files", "-u"]).unwrap();
        assert!(unmerged.stdout.is_empty());
        assert_eq!(views(&fx), 3);
    }

    /// 첫 자식 node 이름을 `name`으로 바꾼 문서(View 파일 한 줄 변경).
    fn renamed_node(model: &FixtureDocument, name: &str) -> FixtureDocument {
        let mut records = model.to_records().unwrap();
        let node = records
            .nodes
            .iter_mut()
            .find(|node| node.parent.is_some())
            .unwrap();
        node.display_name = name.into();
        let (mut copy, _) = FixtureDocument::from_records(records).unwrap();
        copy.replace_context(model.context().live(model));
        copy
    }

    /// 병합이 멈춘 뒤 사용자가 원본을 손으로 해결(`git add`)했거나 고쳤으면 세 쪽 commit에서 다시 계산하지 않고 작업 트리
    /// 문맥으로 물러섭니다. 다시 계산한 결과가 그 손작업을 덮어쓰지 않게 합니다.
    #[test]
    fn hand_resolved_or_edited_sources_keep_the_working_tree_context() {
        let (fx, base) = repository("session-tree-hand");
        commit_on(
            &fx,
            "ours",
            &renamed_node(&with_view(&base, 1), "ours-node"),
        );
        commit_on(
            &fx,
            "theirs",
            &renamed_node(&with_view(&base, 2), "theirs-node"),
        );
        fx.git(["checkout", "-q", "ours"]).unwrap();
        assert!(fx.git(["merge", "--no-edit", "theirs"]).is_err(), "줄 충돌");
        let listed = fx.git(["diff", "--name-only", "--diff-filter=U"]).unwrap();
        let unmerged: Vec<String> = String::from_utf8(listed.stdout)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        assert_eq!(unmerged.len(), 2, "{unmerged:?}");
        let sides = || read_side_files(&fx.gated(), fx.work(), GitOperation::Merge).unwrap();
        assert!(sides().is_some());
        // 병합하지 않은 원본을 작업 트리에서 고침(stat만 바뀐 파일은 고친 것이 아님).
        let catalog = fx.work().join("design/assets/catalog.stellar.yaml");
        let original = std::fs::read(&catalog).unwrap();
        std::fs::write(&catalog, &original).unwrap();
        assert!(sides().is_some(), "내용이 같으면 그대로");
        let mut edited = original.clone();
        edited.extend_from_slice(b"\n");
        std::fs::write(&catalog, &edited).unwrap();
        assert!(sides().is_none());
        std::fs::write(&catalog, &original).unwrap();
        assert!(sides().is_some());
        // unmerged 원본 하나를 손으로 해결.
        let view = unmerged
            .iter()
            .find(|path| !path.ends_with("document.stellar.yaml"))
            .unwrap();
        fx.git(["checkout", "--theirs", "--", view]).unwrap();
        fx.git(["add", "--", view]).unwrap();
        assert!(sides().is_none());
    }

    /// cherry-pick의 세 쪽은 고른 commit의 부모·HEAD·고른 commit입니다.
    #[test]
    fn a_cherry_picked_view_addition_merges_from_the_picked_commit_and_its_parent() {
        let (fx, base) = repository("session-tree-pick");
        commit_on(&fx, "ours", &with_view(&base, 1));
        commit_on(&fx, "theirs", &with_view(&base, 2));
        fx.git(["checkout", "-q", "ours"]).unwrap();
        assert!(fx.git(["cherry-pick", "theirs"]).is_err(), "줄 충돌");
        let git = GatedMergeGit::new(fx.gated());
        let session = ConflictSession::open(&git, fx.work()).unwrap();
        assert_eq!(session.operation(), GitOperation::CherryPick);
        assert!(
            session.unsupported().is_empty(),
            "{:?}",
            session.unsupported()
        );
        assert!(session.units()[0].status().writable());
        apply_session(&git, &session).unwrap();
        assert_eq!(views(&fx), 3);
    }
}
