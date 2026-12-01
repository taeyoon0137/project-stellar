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
        // 병합하지 않은 원본을 고쳐 stage함(작업 트리 = index). 세 쪽 commit의 파일 단위 3-way 결과와 index가 다릅니다.
        let relative = "design/assets/catalog.stellar.yaml";
        std::fs::write(&catalog, &edited).unwrap();
        fx.git(["add", "--", relative]).unwrap();
        assert!(sides().is_none(), "stage한 손 편집");
        std::fs::write(&catalog, &original).unwrap();
        fx.git(["add", "--", relative]).unwrap();
        assert!(sides().is_some());
        // 병합하지 않은 원본을 `git rm`함.
        fx.git(["rm", "-q", "--", relative]).unwrap();
        assert!(sides().is_none(), "git rm");
        fx.git(["checkout", "HEAD", "--", relative]).unwrap();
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

    /// `n`번째(0부터) 자식 node를 `edit`으로 고친 문서.
    fn edited_node(
        model: &FixtureDocument,
        n: usize,
        edit: impl FnOnce(&mut stellar_document::records::NodeRecord),
    ) -> FixtureDocument {
        let mut records = model.to_records().unwrap();
        let node = records
            .nodes
            .iter_mut()
            .filter(|node| node.parent.is_some())
            .nth(n)
            .unwrap();
        edit(node);
        let (mut copy, _) = FixtureDocument::from_records(records).unwrap();
        copy.replace_context(model.context().live(model));
        copy
    }

    fn display_name(fx: &GitFixture) -> String {
        let files = read_source(fx.work()).unwrap().unwrap();
        decode_source(&files)
            .unwrap()
            .document
            .definition()
            .display_name()
            .to_owned()
    }

    /// 검토가 찾은 경우: driver 없는 병합이 View 파일의 이웃한 두 줄(같은 node의 표시·잠금)에서 멈춘 뒤, 사용자가 충돌
    /// 없던 문서 원본의 이름을 고쳐 stage했습니다. 세션은 그 손 편집을 되돌리지 않습니다(작업 트리 문맥으로 물러섬).
    #[test]
    fn a_staged_hand_edit_of_a_clean_source_survives_the_session() {
        let (fx, base) = repository("session-tree-staged");
        commit_on(
            &fx,
            "ours",
            &edited_node(&base, 0, |node| node.visible = false),
        );
        commit_on(
            &fx,
            "theirs",
            &edited_node(&base, 0, |node| node.locked = true),
        );
        fx.git(["checkout", "-q", "ours"]).unwrap();
        assert!(fx.git(["merge", "--no-edit", "theirs"]).is_err(), "줄 충돌");
        let document = fx.work().join("design/document.stellar.yaml");
        let text = std::fs::read_to_string(&document).unwrap();
        let renamed = text.replace("display_name: Large", "display_name: \"Hand Renamed\"");
        assert_ne!(text, renamed);
        std::fs::write(&document, renamed).unwrap();
        fx.git(["add", "--", "design/document.stellar.yaml"])
            .unwrap();
        assert!(read_side_files(&fx.gated(), fx.work(), GitOperation::Merge)
            .unwrap()
            .is_none());
        let git = GatedMergeGit::new(fx.gated());
        let session = ConflictSession::open(&git, fx.work()).unwrap();
        assert!(
            session.unsupported().is_empty(),
            "{:?}",
            session.unsupported()
        );
        assert!(session.units()[0].status().writable());
        apply_session(&git, &session).unwrap();
        assert!(fx.git(["ls-files", "-u"]).unwrap().stdout.is_empty());
        assert_eq!(display_name(&fx), "Hand Renamed");
        let files = read_source(fx.work()).unwrap().unwrap();
        let model = decode_source(&files).unwrap().document;
        let records = model.to_records().unwrap();
        let node = records
            .nodes
            .iter()
            .find(|node| node.parent.is_some())
            .unwrap();
        assert!(!node.visible && node.locked, "두 쪽 변경");
    }

    /// merge commit을 `-m 2`로 cherry-pick하면 Git의 세 쪽은 두 번째 부모·HEAD·그 commit이고, 세션이 정하는 base(첫
    /// 부모)와 다릅니다. stage blob이 세 쪽 commit과 맞지 않으면 작업 트리 문맥으로 물러서서, Git이 놓은 새 View 파일을
    /// 지우거나 반대쪽 부모의 변경을 들이지 않습니다.
    #[test]
    fn a_mainline_two_cherry_pick_does_not_use_the_first_parent_as_base() {
        let (fx, base) = repository("session-tree-mainline");
        commit_on(&fx, "ours", &with_view(&base, 1));
        commit_on(&fx, "theirs", &with_view(&base, 2));
        // M = ours(View 1) + theirs(View 2): 병합 상태에서 두 View를 모두 담은 원본을 저장해 commit합니다.
        fx.git(["checkout", "-q", "ours"]).unwrap();
        fx.git(["merge", "-q", "--no-commit", "-s", "ours", "theirs"])
            .unwrap();
        save_text_document(fx.work(), &with_view(&with_view(&base, 1), 2));
        fx.commit_all("both views").unwrap();
        let added: Vec<String> = String::from_utf8(
            fx.git([
                "diff",
                "--name-only",
                "theirs",
                "HEAD",
                "--",
                "design/pages",
            ])
            .unwrap()
            .stdout,
        )
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
        assert_eq!(
            added.len(),
            1,
            "M이 두 번째 부모에 더한 View 1 파일: {added:?}"
        );
        // base에서 갈라진 branch에 View 3을 더하고 M을 mainline 2로 cherry-pick합니다(가져올 것은 View 1).
        fx.git(["checkout", "-q", "-b", "third", "theirs~1"])
            .unwrap();
        save_text_document(fx.work(), &with_view(&base, 3));
        fx.commit_all("third").unwrap();
        assert!(
            fx.git(["cherry-pick", "-m", "2", "ours"]).is_err(),
            "줄 충돌"
        );
        assert!(
            fx.work().join(&added[0]).is_file(),
            "Git이 View 1 파일을 놓음"
        );
        assert!(
            read_side_files(&fx.gated(), fx.work(), GitOperation::CherryPick)
                .unwrap()
                .is_none()
        );
        let git = GatedMergeGit::new(fx.gated());
        let session = ConflictSession::open(&git, fx.work()).unwrap();
        assert_eq!(session.operation(), GitOperation::CherryPick);
        if session
            .units()
            .first()
            .is_some_and(|unit| unit.status().writable())
        {
            apply_session(&git, &session).unwrap();
        }
        assert!(fx.work().join(&added[0]).is_file(), "View 1 파일이 남음");
    }

    /// merge base가 둘이면 Git은 둘을 합친 가상 base로 병합합니다. conflict 경로의 stage 1이 `git merge-base`가 고른
    /// base의 blob과 다르면 세 쪽 commit을 쓰지 않습니다.
    #[test]
    fn a_virtual_merge_base_falls_back_to_the_working_tree_context() {
        let (fx, _) = repository("session-tree-criss-cross");
        let name = |n: usize, text: &'static str| {
            move |model: &FixtureDocument| {
                edited_node(model, n, |node| node.display_name = text.into())
            }
        };
        let large = large_document(12);
        save_text_document(fx.work(), &large);
        fx.commit_all("large").unwrap();
        fx.git(["branch", "-f", "ours"]).unwrap();
        fx.git(["branch", "-f", "theirs"]).unwrap();
        let a1 = name(1, "a1")(&large);
        let b1 = name(8, "b1")(&large);
        commit_on(&fx, "ours", &a1);
        commit_on(&fx, "theirs", &b1);
        // 엇갈린 병합: 두 branch가 서로를 병합해 merge base가 둘(ours~, theirs~)이 됩니다.
        let both = name(8, "b1")(&a1);
        fx.git(["checkout", "-q", "ours"]).unwrap();
        fx.git(["merge", "--no-edit", "theirs~0"]).unwrap();
        fx.git(["checkout", "-q", "theirs"]).unwrap();
        fx.git(["merge", "--no-edit", "ours~1"]).unwrap();
        commit_on(&fx, "ours", &name(4, "ours-z")(&both));
        commit_on(&fx, "theirs", &name(4, "theirs-z")(&both));
        fx.git(["checkout", "-q", "ours"]).unwrap();
        let bases = fx.git(["merge-base", "--all", "ours", "theirs"]).unwrap();
        assert_eq!(String::from_utf8(bases.stdout).unwrap().lines().count(), 2);
        assert!(fx.git(["merge", "--no-edit", "theirs"]).is_err(), "줄 충돌");
        assert!(read_side_files(&fx.gated(), fx.work(), GitOperation::Merge)
            .unwrap()
            .is_none());
        let git = GatedMergeGit::new(fx.gated());
        let session = ConflictSession::open(&git, fx.work()).unwrap();
        assert_eq!(session.conflicts().len(), 1, "{:?}", session.unsupported());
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

/// 세 쪽 commit에서 읽은 파일에 AppleDouble 파일(`._` 이름과 그 머리)이 있으면 작업 트리 읽기처럼 원본에서 뺍니다(ADR-0149
/// 결정 7 개정). 이름만 `._`이고 머리가 다른 파일은 그대로 원본 집합에 남아 reader가 판정합니다.
#[test]
fn apple_double_blobs_from_the_three_commits_are_not_sources() {
    let side = || {
        BTreeMap::from([
            (
                "design/document.stellar.yaml".to_owned(),
                b"format: stellar-document\n".to_vec(),
            ),
            (
                "design/pages/p/._v.stellar.yaml".to_owned(),
                vec![0x00, 0x05, 0x16, 0x07, 0, 2],
            ),
            (
                "design/pages/p/._w.stellar.yaml".to_owned(),
                b"format: stellar-view\n".to_vec(),
            ),
        ])
    };
    let sides = tree_sides([side(), side(), side()]).unwrap();
    for files in [&sides.base, &sides.ours, &sides.theirs] {
        assert!(!files.contains_key("pages/p/._v.stellar.yaml"), "{files:?}");
        assert!(files.contains_key("pages/p/._w.stellar.yaml"));
        assert!(files.contains_key("document.stellar.yaml"));
    }
}
