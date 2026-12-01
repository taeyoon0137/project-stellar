//! 텍스트 원본(Git 원본)을 CLI 편집·merge driver·conflict 세션이 함께 쓰는 시나리오(ADR-0113).
//!
//! `stellar text-source adopt`로 chunk 프로젝트를 텍스트 원본으로 옮긴 뒤, `stellar apply`는 원본과 로컬 cache를 함께
//! 쓰고, 원본만 바뀐 상태(Git pull)는 `stellar query`가 원본에서 읽습니다. 두 branch가 같은 View 파일의 이웃한 줄을
//! 바꾸면 Git 텍스트 merge는 충돌하지만 driver는 의미 단위로 병합하고, 남은 cache pointer conflict는
//! `merge-driver resolve --apply`가 원본 결과로 다시 써서 unmerged가 0이 됩니다.
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use stellar_cli::json::{parse, JsonLimits, JsonValue};
use stellar_ops::test_support::{
    edited_first_leaf, flat_document, large_document, renamed_document, replaced_first_leaf,
    save_documents, save_text_document, scaffold_project, wide_document, with_child_names,
    with_root_child_names, with_root_name, with_view, without_first_group, FixtureDocument,
    TempDir,
};

const STELLAR: &str = env!("CARGO_BIN_EXE_stellar");

fn stellar(work: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new(STELLAR)
        .args(args)
        .current_dir(work)
        .env_clear()
        .env("HOME", home)
        .output()
        .unwrap()
}

fn result(output: &Output, exit: i32) -> JsonValue {
    assert_eq!(
        output.status.code(),
        Some(exit),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    parse(
        std::str::from_utf8(&output.stdout).unwrap().trim(),
        JsonLimits::default(),
    )
    .unwrap()
}

fn string<'a>(value: &'a JsonValue, key: &str) -> &'a str {
    value.get(key).unwrap().as_str().unwrap()
}

struct Repo {
    _fixture: TempDir,
    root: PathBuf,
    home: PathBuf,
}

impl Repo {
    /// 텍스트 원본으로 옮긴 프로젝트를 담은 Git 저장소(main에 commit).
    fn new(label: &str) -> Repo {
        Repo::with_document(label, &large_document(4))
    }

    /// `model`을 텍스트 원본으로 옮긴 프로젝트를 담은 Git 저장소(main에 commit).
    fn with_document(label: &str, model: &FixtureDocument) -> Repo {
        let fixture = TempDir::new(label);
        let root = fixture.path.join("project");
        let home = fixture.path.join("home");
        fs::create_dir(&home).unwrap();
        fs::write(home.join(".gitconfig"), "").unwrap();
        scaffold_project(&root);
        save_documents(&root, &[model]);
        let repo = Repo {
            _fixture: fixture,
            root,
            home,
        };
        let before = repo.revision();
        let adopted = result(&repo.stellar(&["text-source", "adopt", "."]), 0);
        let adopted = adopted.get("result").unwrap();
        assert_eq!(string(adopted, "revision"), before, "generation은 그대로");
        assert!(repo.root.join("design/document.stellar.yaml").is_file());
        // 두 번째 adopt는 이미 원본이 있어 거부합니다.
        let again = result(&repo.stellar(&["text-source", "adopt", "."]), 1);
        assert_eq!(
            string(again.get("error").unwrap(), "code"),
            "text-source-present"
        );
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["add", "."]);
        repo.git(&["commit", "-qm", "base"]);
        repo
    }

    fn stellar(&self, args: &[&str]) -> Output {
        stellar(&self.root, &self.home, args)
    }

    fn git_output(&self, args: &[&str]) -> Output {
        Command::new("git")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.home.join(".gitconfig"))
            .env("HOME", &self.home)
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .current_dir(&self.root)
            .output()
            .unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        let out = self.git_output(args);
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn revision(&self) -> String {
        let project = result(&self.stellar(&["query", ".", "project"]), 0);
        string(
            project.get("result").unwrap().get("revision").unwrap(),
            "token",
        )
        .to_owned()
    }

    fn apply(&self, label: &str, command: &str) {
        self.apply_with(label, command, &[]);
    }

    fn apply_with(&self, label: &str, command: &str, flags: &[&str]) -> JsonValue {
        let document = large_document(4).document_id().to_string();
        let token = self.revision();
        let input = format!(
            r#"{{"format":"stellar-apply","format_version":1,"base_revision":"{token}","document":"{document}","commands":[{command}]}}"#
        );
        let file = self.home.join(format!("{label}.json"));
        fs::write(&file, input).unwrap();
        let mut args = vec!["apply", ".", file.to_str().unwrap()];
        args.extend_from_slice(flags);
        result(&self.stellar(&args), 0)
    }

    fn node(&self, node: &str) -> JsonValue {
        let document = large_document(4).document_id().to_string();
        let found = result(&self.stellar(&["query", ".", "node", &document, node]), 0);
        found.get("result").unwrap().get("node").unwrap().clone()
    }

    fn view_file(&self) -> PathBuf {
        let pages = self.root.join("design/pages");
        let page = fs::read_dir(&pages)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::read_dir(&page)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.is_file())
            .unwrap()
    }

    fn trust_and_install(&self) {
        use stellar_ops::test_support::{project_id, FileTrustStore, ProjectIdentity};
        let data = self
            .home
            .join("Library/Application Support/xyz.taeyoon.stellar");
        FileTrustStore::open(&data)
            .unwrap()
            .grant(&ProjectIdentity::new(project_id(), &self.root.canonicalize().unwrap()).unwrap())
            .unwrap();
        result(&self.stellar(&["merge-driver", "install", "."]), 0);
        let attributes = fs::read_to_string(self.root.join(".gitattributes")).unwrap();
        assert!(
            attributes.contains("design/pages/**/*.stellar.yaml merge=stellar"),
            "{attributes}"
        );
        self.git(&["add", ".gitattributes"]);
        self.git(&["commit", "-qm", "driver"]);
    }

    fn branch(&self, name: &str, label: &str, command: &str) {
        self.git(&["switch", "-q", "main"]);
        self.git(&["switch", "-qc", name]);
        self.apply(label, command);
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", name]);
    }

    /// `name` branch를 main에서 만들고 원본을 `model`로 저장해 commit합니다.
    fn branch_with(&self, name: &str, model: &FixtureDocument) {
        self.branch_from("main", name, model);
    }

    /// `name` branch를 `from`에서 만들고 원본을 `model`로 저장해 commit합니다.
    fn branch_from(&self, from: &str, name: &str, model: &FixtureDocument) {
        self.git(&["switch", "-q", from]);
        self.git(&["switch", "-qc", name]);
        save_text_document(&self.root, model);
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", name]);
    }

    /// 첫 문서의 (이름, View 수).
    fn document_summary(&self) -> (String, usize) {
        let project = result(&self.stellar(&["query", ".", "project"]), 0);
        let document = &project
            .get("result")
            .unwrap()
            .get("documents")
            .unwrap()
            .as_array()
            .unwrap()[0];
        let views = document.get("pages").unwrap().as_array().unwrap()[0]
            .get("views")
            .unwrap()
            .as_array()
            .unwrap()
            .len();
        (string(document, "name").to_owned(), views)
    }

    /// `design/` 아래 원본 파일(상대 경로).
    fn source_files(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![self.root.join("design")];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    out.push(
                        path.strip_prefix(&self.root)
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
        }
        out.sort();
        out
    }

    /// `ours` branch에서 `theirs`를 병합하면 Git이 conflict로 남기고(driver가 줄 병합 결과를 받지 않음), conflict 세션이
    /// 세 쪽 commit으로 병합해 conflict를 냅니다. 확인한 뒤 병합을 되돌립니다.
    fn merge_stays_a_conflict(&self, ours: &str, theirs: &str) {
        self.git(&["switch", "-q", ours]);
        let merged = self.git_output(&["merge", "--no-edit", theirs]);
        assert_eq!(
            merged.status.code(),
            Some(1),
            "{ours} <- {theirs}: {}\n{}",
            String::from_utf8_lossy(&merged.stdout),
            String::from_utf8_lossy(&merged.stderr)
        );
        assert!(!self.unmerged().is_empty());
        let listed = result(&self.stellar(&["merge-driver", "resolve", "."]), 0);
        let units = listed.get("result").unwrap().get("units").unwrap();
        let conflicts: usize = units
            .as_array()
            .unwrap()
            .iter()
            .map(|unit| unit.get("conflicts").unwrap().as_array().unwrap().len())
            .sum();
        assert!(conflicts > 0, "{ours} <- {theirs}: {listed:?}");
        self.git(&["merge", "--abort"]);
    }

    fn unmerged(&self) -> Vec<String> {
        let text = self.git(&["diff", "--name-only", "--diff-filter=U"]);
        text.lines().map(str::to_owned).collect()
    }
}

fn kids() -> Vec<String> {
    large_document(4)
        .to_records()
        .unwrap()
        .nodes
        .iter()
        .filter(|n| n.parent.is_some())
        .map(|n| n.id.to_string())
        .collect()
}

#[test]
fn cli_edits_write_the_text_source_and_a_pulled_source_is_read_from_text() {
    let repo = Repo::new("text-cli");
    let kid = &kids()[0];
    let view = repo.view_file();
    let rename = format!(r#"{{"kind":"rename","node":"{kid}","name":"from-cli"}}"#);
    // dry-run은 semantic diff만 내고 원본·cache를 쓰지 않습니다.
    let before = repo.git(&["status", "--porcelain"]);
    let dry = repo.apply_with("dry", &rename, &["--dry-run"]);
    assert_eq!(string(dry.get("result").unwrap(), "mode"), "dry-run");
    assert_eq!(repo.git(&["status", "--porcelain"]), before);
    repo.apply("rename", &rename);
    assert!(fs::read_to_string(&view).unwrap().contains("from-cli"));
    assert_eq!(string(&repo.node(kid), "name"), "from-cli");
    // 원본 변경이 commit할 파일로 보이고, Git diff는 바뀐 이름 줄 하나입니다.
    let status = repo.git(&["status", "--porcelain", "--", "design/pages"]);
    assert!(status.contains(".stellar.yaml"), "{status}");
    let diff = repo.git(&["diff", "-U0", "--", "design/pages"]);
    let changed: Vec<&str> = diff
        .lines()
        .filter(|l| {
            (l.starts_with('+') || l.starts_with('-'))
                && !l.starts_with("+++")
                && !l.starts_with("---")
        })
        .collect();
    assert_eq!(changed.len(), 2, "{diff}");
    assert!(changed[1].contains("display_name: from-cli"), "{diff}");
    // 다시 열어도(새 프로세스) 같은 값입니다.
    assert_eq!(string(&repo.node(kid), "name"), "from-cli");

    // Git pull처럼 원본만 바뀌면 조회는 원본을 읽고 revision이 바뀝니다.
    let before = repo.revision();
    let text = fs::read_to_string(&view).unwrap();
    fs::write(&view, text.replace("from-cli", "pulled")).unwrap();
    assert_eq!(string(&repo.node(kid), "name"), "pulled");
    assert_ne!(repo.revision(), before);
}

#[test]
fn adjacent_line_edits_in_one_view_file_merge_through_the_driver_and_resolve_clears_the_cache_conflict(
) {
    let repo = Repo::new("text-driver");
    repo.trust_and_install();
    let kid = kids()[0].clone();
    repo.branch(
        "renamed",
        "rename",
        &format!(r#"{{"kind":"rename","node":"{kid}","name":"renamed"}}"#),
    );
    repo.branch(
        "locked",
        "lock",
        &format!(r#"{{"kind":"set-locked","node":"{kid}","locked":true}}"#),
    );
    // 대조군: driver 없는 Git 텍스트 merge는 이웃한 두 줄(locked·display_name) 변경을 충돌로 남깁니다.
    let view_path = repo
        .view_file()
        .strip_prefix(&repo.root)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let sides = repo.home.join("sides");
    fs::create_dir_all(&sides).unwrap();
    for (name, rev) in [("base", "main"), ("ours", "renamed"), ("theirs", "locked")] {
        let bytes = repo
            .git_output(&["show", &format!("{rev}:{view_path}")])
            .stdout;
        fs::write(sides.join(name), bytes).unwrap();
    }
    let textual = repo.git_output(&[
        "merge-file",
        "-p",
        sides.join("ours").to_str().unwrap(),
        sides.join("base").to_str().unwrap(),
        sides.join("theirs").to_str().unwrap(),
    ]);
    assert_ne!(textual.status.code(), Some(0), "텍스트 merge는 충돌");

    repo.git(&["switch", "-q", "renamed"]);
    let merged = repo.git_output(&["merge", "--no-edit", "locked"]);
    // View 파일은 driver가 의미 단위로 병합하고, chunk cache는 Git 밖이라(ADR-0122) conflict 후보가 없습니다.
    assert_eq!(
        merged.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&merged.stderr)
    );
    assert!(repo.unmerged().is_empty());
    let view = fs::read_to_string(repo.view_file()).unwrap();
    assert!(!view.contains("<<<<<<<"), "{view}");
    assert!(view.contains("renamed"));
    // merge commit의 tree에는 cache 경로가 없습니다.
    let tracked = repo.git(&["ls-files"]);
    assert!(
        !tracked
            .lines()
            .any(|l| l.starts_with(".stellar/") || l == "design/current"),
        "{tracked}"
    );
    // 병합 뒤 로컬 cache는 원본과 짝이 아니고, 열기는 원본에서 읽습니다.
    let node = repo.node(&kid);
    assert_eq!(string(&node, "name"), "renamed");
    assert_eq!(node.get("locked"), Some(&JsonValue::Bool(true)));
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

#[test]
fn a_real_text_source_conflict_is_listed_and_resolved_to_theirs() {
    let repo = Repo::new("text-conflict");
    repo.trust_and_install();
    let kid = kids()[0].clone();
    repo.branch(
        "ours",
        "ours",
        &format!(r#"{{"kind":"rename","node":"{kid}","name":"ours-name"}}"#),
    );
    repo.branch(
        "theirs",
        "theirs",
        &format!(r#"{{"kind":"rename","node":"{kid}","name":"theirs-name"}}"#),
    );
    repo.git(&["switch", "-q", "ours"]);
    let merged = repo.git_output(&["merge", "--no-edit", "theirs"]);
    assert_eq!(merged.status.code(), Some(1));
    let unmerged = repo.unmerged();
    assert!(
        unmerged.iter().any(|p| p.starts_with("design/pages/")),
        "{unmerged:?}"
    );
    let listed = result(&repo.stellar(&["merge-driver", "resolve", "."]), 0);
    let unit = &listed
        .get("result")
        .unwrap()
        .get("units")
        .unwrap()
        .as_array()
        .unwrap()[0];
    assert_eq!(string(unit, "kind"), "text-source");
    assert_eq!(unit.get("conflicts").unwrap().as_array().unwrap().len(), 1);
    assert_eq!(unit.get("writable"), Some(&JsonValue::Bool(false)));

    result(
        &repo.stellar(&[
            "merge-driver",
            "resolve",
            ".",
            "--resolve",
            "0=theirs",
            "--apply",
        ]),
        0,
    );
    assert!(repo.unmerged().is_empty());
    assert_eq!(string(&repo.node(&kid), "name"), "theirs-name");
    assert_eq!(repo.git(&["diff", "--name-only"]), "");
}

/// 한 branch가 View(새 원본 파일)를 더하고 다른 branch가 문서 이름을 바꾸면 driver 없는 Git은 깨끗이 합칩니다. driver를
/// 설치해도 같아야 합니다(ADR-0153 결정 1): driver 문맥(작업 트리 = ours)에는 새 View 파일이 없어 의미 병합은 그쪽을
/// 읽지 못하지만, 충돌 없는 줄 병합 결과를 받습니다.
#[test]
fn a_view_added_on_one_branch_merges_with_a_rename_on_the_other_through_the_driver() {
    let repo = Repo::new("text-driver-view");
    repo.trust_and_install();
    repo.branch_with("view", &with_view(&large_document(4), 1));
    repo.branch_with("renamed", &renamed_document(&large_document(4), "New Name"));
    let merged = repo.git_output(&["merge", "--no-edit", "view"]);
    assert_eq!(
        merged.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&merged.stderr)
    );
    assert!(repo.unmerged().is_empty());
    assert_eq!(repo.document_summary(), ("New Name".to_owned(), 2));
    result(&repo.stellar(&["validate", "."]), 0);
}

/// 두 branch가 View를 하나씩 더하면 문서 원본의 View 목록 끝이 줄 단위로 충돌합니다. driver는 병합하지 않고(일반 Git과
/// 같이 conflict), conflict 세션은 세 쪽 commit의 원본으로 병합해 unmerged가 0이 됩니다(ADR-0153 결정 2).
#[test]
fn views_added_on_both_branches_are_resolved_by_the_conflict_session() {
    let repo = Repo::new("text-session-views");
    repo.trust_and_install();
    repo.branch_with("left", &with_view(&large_document(4), 1));
    repo.branch_with("right", &with_view(&large_document(4), 2));
    let merged = repo.git_output(&["merge", "--no-edit", "left"]);
    assert_eq!(merged.status.code(), Some(1));
    assert_eq!(
        repo.unmerged(),
        vec!["design/document.stellar.yaml".to_owned()]
    );
    let listed = result(&repo.stellar(&["merge-driver", "resolve", "."]), 0);
    let listed = listed.get("result").unwrap();
    assert!(
        listed
            .get("unsupported")
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty(),
        "{listed:?}"
    );
    let unit = &listed.get("units").unwrap().as_array().unwrap()[0];
    assert_eq!(string(unit, "kind"), "text-source");
    assert_eq!(unit.get("writable"), Some(&JsonValue::Bool(true)));
    result(
        &repo.stellar(&["merge-driver", "resolve", ".", "--apply"]),
        0,
    );
    assert!(repo.unmerged().is_empty());
    assert_eq!(repo.document_summary().1, 3);
    result(&repo.stellar(&["validate", "."]), 0);
}

/// 한 branch가 잎 node를 지우고 새 node를 더했고 다른 branch가 지운 node를 숨기면, driver 없는 Git(histogram)은 충돌로
/// 남깁니다. driver도 그 변경을 이웃 node에 붙여 깨끗이 합치지 않고 conflict로 남겨야 합니다(ADR-0153 개정 1). 옛 줄 병합
/// (Myers)은 같은 줄이 반복되는 node 항목을 한 칸씩 당겨 맞춰, 숨김이 이웃 node로 옮겨진 결과를 받았습니다.
#[test]
fn a_change_to_a_node_deleted_on_the_other_branch_stays_a_conflict_with_the_driver() {
    let repo = Repo::new("text-driver-delete-modify");
    repo.trust_and_install();
    repo.branch_with("replaced", &replaced_first_leaf(&large_document(6)));
    repo.branch_with(
        "hidden",
        &edited_first_leaf(&large_document(6), |node| node.visible = false),
    );
    let merged = repo.git_output(&["merge", "--no-edit", "replaced"]);
    assert_eq!(
        merged.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&merged.stdout)
    );
    assert_eq!(repo.unmerged().len(), 1, "{:?}", repo.unmerged());
    let listed = result(&repo.stellar(&["merge-driver", "resolve", "."]), 0);
    let units = listed.get("result").unwrap().get("units").unwrap();
    assert_eq!(units.as_array().unwrap().len(), 1, "{listed:?}");
}

/// 한 branch가 Frame 아래 이름 하나를 키워 그 Frame을 64 KiB 경계 너머 하위 파일로 옮기고(ADR-0147) 다른 branch가 그
/// Frame을 지우면, View 파일만 보면 두 쪽이 같은 node 항목을 뺀 깨끗한 줄 병합입니다. driver는 그 결과를 받지 않고
/// conflict 세션으로 넘겨야 합니다(ADR-0153 개정 3). 받으면 옮긴 쪽의 새 하위 파일 때문에 지운 Frame이 되살아납니다.
/// 반대 경계(하위 파일을 부모 파일로 되돌림 대 나뉜 Frame 삭제)도 같습니다.
#[test]
fn a_frame_moved_across_the_64_kib_boundary_and_deleted_on_the_other_branch_stays_a_conflict() {
    let base = wide_document(240, true);
    let grown = with_child_names(&base, 1, 9_000);
    let repo = Repo::with_document("text-driver-split-delete", &base);
    repo.trust_and_install();
    let inline = repo.source_files();
    repo.branch_with("grow", &grown);
    repo.git(&["switch", "-q", "grow"]);
    let split = repo.source_files();
    assert!(
        split.len() > inline.len(),
        "분할이 생겨야 함: {inline:?} {split:?}"
    );
    repo.branch_with("delete", &without_first_group(&base, true));
    repo.merge_stays_a_conflict("delete", "grow");
    repo.merge_stays_a_conflict("grow", "delete");

    // 반대 경계: 나뉜 상태에서 한쪽은 이름을 줄여 Frame을 부모 파일로 되돌리고, 다른 쪽은 나뉜 Frame을 지웁니다.
    repo.git(&["switch", "-q", "grow"]);
    repo.git(&["switch", "-qc", "split-base"]);
    repo.branch_from("split-base", "shrink", &base);
    repo.branch_from(
        "split-base",
        "delete-split",
        &without_first_group(&grown, true),
    );
    repo.merge_stays_a_conflict("delete-split", "shrink");
    repo.merge_stays_a_conflict("shrink", "delete-split");
}

/// 한 branch가 Fragment 아래 이름 둘을 키워 View 파일을 묶음 파일로 나누고(ADR-0147) 다른 branch가 그 Fragment의 자식을
/// 모두 지워도 같습니다. 묶음 경계를 넘는 편집은 View 파일 약 4만 줄을 옮기므로 줄 병합의 차이 계산도 큰 영역을 다룹니다.
#[test]
fn children_moved_into_parts_and_deleted_on_the_other_branch_stay_a_conflict() {
    let base = wide_document(4_140, false);
    let repo = Repo::with_document("text-driver-part-delete", &base);
    repo.trust_and_install();
    let inline = repo.source_files();
    repo.branch_with("grow", &with_child_names(&base, 2, 20_000));
    repo.git(&["switch", "-q", "grow"]);
    let parts = repo.source_files();
    assert!(
        parts.iter().any(|path| path.contains(".part-")),
        "묶음이 생겨야 함: {inline:?} {parts:?}"
    );
    repo.branch_with("delete-kids", &without_first_group(&base, false));
    repo.merge_stays_a_conflict("delete-kids", "grow");
    repo.merge_stays_a_conflict("grow", "delete-kids");
}

/// 묶음 경계를 넘는 편집(View 파일 약 4만 줄이 묶음 파일로 옮겨 감)과 같은 파일의 다른 줄(root 이름) 변경은 driver 없는
/// Git처럼 driver도 깨끗이 병합합니다. 줄 병합의 Myers 차이가 탐색 반경 상한에 닿아도 충돌로 답하지 않습니다(ADR-0153
/// 개정 2).
#[test]
fn a_part_boundary_edit_and_a_root_rename_merge_through_the_driver() {
    let base = flat_document(4_150);
    let repo = Repo::with_document("text-driver-part-rename", &base);
    repo.trust_and_install();
    repo.branch_with("grow", &with_root_child_names(&base, 2, 20_000));
    repo.branch_with("rename-root", &with_root_name(&base, "Root2"));
    for (ours, theirs) in [("rename-root", "grow"), ("grow", "rename-root")] {
        repo.git(&["switch", "-q", ours]);
        let merged = repo.git_output(&["merge", "--no-edit", theirs]);
        assert_eq!(
            merged.status.code(),
            Some(0),
            "{ours} <- {theirs}: {}\n{}",
            String::from_utf8_lossy(&merged.stdout),
            String::from_utf8_lossy(&merged.stderr)
        );
        assert!(repo.unmerged().is_empty());
        result(&repo.stellar(&["validate", "."]), 0);
        let view = fs::read_to_string(repo.view_file()).unwrap();
        assert!(view.contains("Root2"), "{view}");
        assert!(repo
            .source_files()
            .iter()
            .any(|path| path.contains(".part-")));
        repo.git(&["reset", "-q", "--hard", "HEAD~1"]);
    }
}
