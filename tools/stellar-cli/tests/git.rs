//! `stellar git status → stage → commit` 실제 실행 파일 통합 테스트(ADR-0080). 로컬 저장소만 씁니다.

use stellar_cli::json::JsonValue;
use stellar_ops::test_support::{large_document, web_frame, FixtureDocument};

use crate::support::{save_text_document, string, Repo};

fn result(value: &JsonValue) -> &JsonValue {
    value.get("result").unwrap()
}

fn changes<'a>(status: &'a JsonValue, area: &str) -> Vec<&'a JsonValue> {
    let semantic = result(status).get("semantic").unwrap();
    let changes = semantic.get("changes").unwrap().as_array().unwrap();
    changes
        .iter()
        .filter(|c| string(c, "area") == area)
        .collect()
}

fn edited(model: &FixtureDocument) -> FixtureDocument {
    let mut records = model.to_records().unwrap();
    let root = records
        .nodes
        .iter_mut()
        .find(|n| n.parent.is_none())
        .unwrap();
    root.display_name = "cli name".into();
    root.locked = true;
    FixtureDocument::from_records(records).unwrap().0
}

#[test]
fn status_stage_commit_then_git_log_shows_commit() {
    let model = large_document(4);
    let repo = Repo::new("cli-git-flow", "");
    save_text_document(&repo.root, &model);
    repo.commit(&[("main", &repo.files())], "main");
    let baseline = std::fs::read_to_string(repo.root.join(".git/refs/heads/main")).unwrap();
    save_text_document(&repo.root, &edited(&model));

    let status = repo.stellar(&["git", "status", repo.path()], 0);
    let r = result(&status);
    assert_eq!(string(r, "worktree"), "main");
    assert_eq!(string(r.get("head").unwrap(), "branch"), "main");
    assert_eq!(
        r.get("identity").unwrap().get("configured"),
        Some(&JsonValue::Bool(true))
    );
    assert!(changes(&status, "staged").is_empty());
    let unstaged = changes(&status, "unstaged");
    assert_eq!(unstaged.len(), 2);
    // 첫 변경은 잠금(0xe002), 남겨 둘 변경은 이름(0xe003)입니다.
    let properties: Vec<_> = unstaged.iter().map(|c| string(c, "property")).collect();
    assert_eq!(properties, ["0xe002", "0xe003"]);
    let chosen = string(unstaged[0], "id");
    let files = repo.files();

    let staged = repo.stellar(&["git", "stage", repo.path(), chosen], 0);
    assert_eq!(
        result(&staged).get("applied_changes").unwrap().as_i64(),
        Some(1)
    );

    let message = "CLI 의미 단위 커밋";
    let committed = repo.stellar(&["git", "commit", repo.path(), "-m", message], 0);
    assert_eq!(
        result(&committed).get("staged_remaining").unwrap().as_i64(),
        Some(0)
    );
    // baseline 바로 위의 commit 하나이고, 고른 변경 줄만 담습니다.
    let log = repo.git(&["log", "-1", "-p", "-U0", "--format=%H%x00%P%x00%s"]);
    let (head, patch) = log.split_once('\n').unwrap();
    let commit = string(result(&committed), "commit");
    assert_eq!(head, format!("{commit}\0{}\0{message}", baseline.trim()));
    let changed: Vec<_> = patch
        .lines()
        .filter(|l| l.starts_with(['+', '-']) && !l.starts_with("+++") && !l.starts_with("---"))
        .map(|l| (&l[..1], l[1..].trim()))
        .collect();
    assert_eq!(
        changed,
        [("-", r#"locked: "false""#), ("+", r#"locked: "true""#)],
        "{patch}"
    );

    // 남은 변경은 작업 트리에 그대로 있고 stage되지 않았습니다.
    assert_eq!(repo.files(), files);
    assert_eq!(
        repo.git(&["status", "--porcelain", "-uall"]),
        " M design/pages/page/view.stellar.yaml\n"
    );
}

#[test]
fn companion_component_is_listed_and_included_only_with_approval() {
    use stellar_ops::git::COMPONENTS_DIR;
    let repo = Repo::new("cli-git-companion", "");
    save_text_document(&repo.root, &web_frame::document());
    repo.commit(&[("main", &repo.files())], "main");
    let dir = repo.root.join(COMPONENTS_DIR);
    std::fs::create_dir_all(&dir).unwrap();
    stellar_ops::component_source::create(
        &dir,
        "Card".into(),
        web_frame::id(70),
        web_frame::id(7_001),
    )
    .unwrap();
    save_text_document(&repo.root, &web_frame::placed_components(""));

    let index = || std::fs::read(repo.root.join(".git/index")).unwrap();
    let before = index();
    let refused = repo.stellar(&["git", "stage", repo.path(), "generation"], 1);
    assert_eq!(
        string(refused.get("error").unwrap(), "code"),
        "companion-required"
    );
    let required = result(&refused).get("required").unwrap();
    let [required] = required.as_array().unwrap() else {
        panic!("동반 단위 하나: {required:?}");
    };
    let required = required.as_str().unwrap();
    assert!(required.starts_with(&format!("file:{COMPONENTS_DIR}")));
    assert_eq!(index(), before, "거부한 stage는 index를 쓰지 않습니다");

    repo.stellar(
        &[
            "git",
            "stage",
            repo.path(),
            "generation",
            "--with",
            required,
        ],
        0,
    );
    // 텍스트 원본 프로젝트의 generation 묶음은 문서 원본 파일들이고(ADR-0122 결정 5), 동반 파일과 함께 모두 stage됐습니다.
    let status = repo.git(&["status", "--porcelain", "-uall"]);
    let component = required.strip_prefix("file:").unwrap();
    assert!(
        status.lines().any(|l| l == format!("A  {component}")),
        "{status}"
    );
    assert!(
        status.lines().any(|l| l.starts_with("M  design/pages/")),
        "{status}"
    );
    assert!(
        status.lines().all(|l| l.as_bytes()[1] == b' '),
        "stage하지 않은 변경이 없습니다: {status}"
    );
}
