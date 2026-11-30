//! 텍스트 원본 규모 benchmark: 열기·저장·status (ADR-0158).
//!
//! 기본 저장 경로(텍스트 원본, ADR-0059·ADR-0088)로 저장한 프로젝트를 앱 창 session(`ProjectWindowSession`)과 의미 Git
//! status(`stellar git status`와 같은 `GitSession::status`)로 재고, `config/performance-budgets.yaml`의 `text_source_io:`
//! 열기·저장 예산과 비교합니다.
//!
//! | 문서 | 모양 |
//! |---|---|
//! | `synthetic-<n>` | `stellar-bench-fixtures` synthetic(View당 500 node, 여러 page·View) |
//! | `one-view-<n>` | View 하나: root 아래 Frame 묶음 40개, 묶음마다 Frame 249개(하위 Frame 묶음이 분할 파일이 됨) |
//!
//! 단계마다 시간(ms)과 그 단계 뒤 프로세스 RSS(KiB, `ps -o rss=`)를 남깁니다.
//!
//! | 단계 | 범위 |
//! |---|---|
//! | `cold_open` | `.stellar`(cache·stamp)를 지운 뒤 `ProjectWindowSession::load`. 계획은 `FromText`여야 합니다 |
//! | `warm_open` | cache가 있는 상태의 `load`. 계획은 `Cache`여야 합니다 |
//! | `save_edit` | node 이름 하나를 바꾸는 transaction 뒤 `save_now` |
//! | `status` | 첫 상태를 commit한 저장소에서 위 저장 뒤 의미 Git status |
//!
//! 모든 열기는 텍스트 원본 경로여야 합니다: `chunk_only_reason()`이 `None`이 아니면(텍스트로 옮길 수 없어 chunk 전용 session으로
//! 열림) 실패합니다. 측정이 기본 저장 경로가 아닌 경로를 재지 않게 하기 위함입니다.
//!
//! - 측정 실행(release, 결과 JSON 한 줄): `cargo test --release -p stellar-bench-fixtures --test text_source_benchmark -- --ignored --nocapture`
//!   synthetic 10,000·50,000과 one-view 10,000을 재고, synthetic 두 크기의 cold·warm 열기와 저장 중앙값을 예산과 비교합니다.
//!   넘은 항목이 있으면 실패합니다(회귀 gate). `STELLAR_TEXT_SOURCE_BENCH_OUT=<path>`면 같은 JSON을 그 파일에도 씁니다.
//! - 기본 `cargo test`는 1,000 node 문서 두 개로 경로·계획·JSON 구성만 확인합니다(시간 판정 없음).

use std::path::{Path, PathBuf};
use std::time::Instant;

use stellar_bench_fixtures::synthetic::{generate_synthetic, SyntheticSpec};
use stellar_commands::command::Command;
use stellar_commands::id::{CommandId, CommandOrigin};
use stellar_commands::transaction::CommandTransaction;
use stellar_core_types::ids::{StableId, WindowSessionId};
use stellar_core_types::order_key::OrderKey;
use stellar_diagnostics::budget::{TextSourceIoBudget, TextSourceIoItem};
use stellar_document::definitions::{DocumentDefinition, PageDefinition, ViewDefinition};
use stellar_document::frame::FramePayload;
use stellar_document::model::DocumentModel;
use stellar_document::records::{NodePayload, NodeRecord};
use stellar_ops::git::{GitSession, StatusRequest};
use stellar_ops::test_support::{
    project_id, save_text_document, scaffold_project, FileTrustStore, ProjectIdentity, TempDir,
};
use stellar_project::document_io::session::OpenPlan;
use stellar_runtime::window_session::ProjectWindowSession;

fn sid(n: u64) -> StableId {
    StableId::new_v7(n, 0, n)
}

/// synthetic 문서(View당 500 node).
fn synthetic(nodes: usize) -> DocumentModel {
    let spec = SyntheticSpec::custom("text-source-bench", 1, vec![nodes]);
    let mut out = None;
    generate_synthetic(&spec, |doc| {
        let records = doc.built.model.to_records().expect("records");
        out = Some(DocumentModel::from_records(records).expect("model").0);
        Ok(())
    })
    .expect("synthetic");
    out.expect("문서 하나")
}

/// View 하나: root 아래 묶음 Frame `nodes / 250`개, 묶음마다 Frame 249개.
fn one_view(nodes: usize) -> DocumentModel {
    let groups = (nodes / 250).max(1) as u64;
    let frame = |id: u64, parent: Option<u64>, index: u64| NodeRecord {
        id: sid(id),
        parent: parent.map(sid),
        order_key: OrderKey::from_bytes(vec![
            0x10 + ((index / 200) % 200) as u8,
            0x10 + (index % 200) as u8,
        ])
        .expect("order key"),
        visible: true,
        locked: false,
        display_name: format!("n{id}"),
        payload: NodePayload::Frame(FramePayload::default()),
    };
    let mut definition = DocumentDefinition::new(sid(1), "한 View".into());
    let mut page = PageDefinition::new(sid(2), "페이지".into());
    page.add_view(ViewDefinition::new(sid(3), "화면".into(), sid(10)))
        .expect("view");
    definition.add_page(page).expect("page");
    let mut model = DocumentModel::new(definition);
    model.insert_node(frame(10, None, 0)).expect("root");
    for g in 0..groups {
        let group = 1_000 + g;
        model.insert_node(frame(group, Some(10), g)).expect("group");
        for c in 0..249 {
            model
                .insert_node(frame(10_000_000 + g * 10_000 + c, Some(group), c))
                .expect("frame");
        }
    }
    model
}

/// 측정할 문서.
#[derive(Debug, Clone, Copy)]
struct Case {
    shape: Shape,
    nodes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Synthetic,
    OneView,
}

impl Case {
    fn name(self) -> String {
        match self.shape {
            Shape::Synthetic => format!("synthetic-{}", self.nodes),
            Shape::OneView => format!("one-view-{}", self.nodes),
        }
    }

    fn model(self) -> DocumentModel {
        match self.shape {
            Shape::Synthetic => synthetic(self.nodes),
            Shape::OneView => one_view(self.nodes),
        }
    }
}

/// 반복 횟수.
#[derive(Debug, Clone, Copy)]
struct Reps {
    cold: usize,
    warm: usize,
    save: usize,
    status: usize,
}

/// 문서 하나의 측정값.
#[derive(Debug, Clone)]
struct Measured {
    name: String,
    nodes: usize,
    source_files: usize,
    source_bytes: u64,
    cold_open_ms: Vec<f64>,
    warm_open_ms: Vec<f64>,
    save_edit_ms: Vec<f64>,
    status_ms: Vec<f64>,
    /// 단계 뒤 RSS(KiB): cold_open, warm_open, save_edit, status.
    rss_kib: [u64; 4],
}

fn ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1_000.0
}

/// 지금 프로세스 RSS(KiB). 읽지 못하면 0.
fn rss_kib() -> u64 {
    std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0)
}

fn git(root: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .env("GIT_AUTHOR_NAME", "bench")
        .env("GIT_AUTHOR_EMAIL", "bench@invalid")
        .env("GIT_COMMITTER_NAME", "bench")
        .env("GIT_COMMITTER_EMAIL", "bench@invalid")
        .output()
        .expect("git 실행");
    assert!(status.status.success(), "git {args:?}: {status:?}");
}

/// `design/` 아래 텍스트 원본 파일 수와 bytes.
fn source_size(root: &Path) -> (usize, u64) {
    let mut stack = vec![root.join("design")];
    let (mut files, mut bytes) = (0, 0);
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("design 읽기").flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.to_string_lossy().ends_with(".stellar.yaml") {
                files += 1;
                bytes += entry.metadata().map_or(0, |m| m.len());
            }
        }
    }
    (files, bytes)
}

fn window(n: u64) -> WindowSessionId {
    WindowSessionId::from_stable_id(StableId::new_v7(9_000 + n, 0x0123, n))
}

/// 앱 창 session으로 엽니다. 텍스트 원본 경로(chunk 전용 아님)이고 계획이 `expected`인지 확인합니다.
fn open(root: &Path, n: u64, expected: OpenPlan) -> (ProjectWindowSession, f64) {
    let identity = ProjectIdentity::new(project_id(), root).expect("identity");
    let started = Instant::now();
    let session = ProjectWindowSession::load(identity, window(n)).expect("열기");
    let elapsed = ms(started);
    assert_eq!(session.open_plan(), expected, "{}", root.display());
    assert_eq!(
        session.chunk_only_reason(),
        None,
        "텍스트 원본이 아닌 chunk 전용 session으로 열렸습니다"
    );
    (session, elapsed)
}

/// 저장한 프로젝트를 만들고 단계를 잽니다.
fn measure(case: Case, reps: Reps) -> Measured {
    let dir = TempDir::new(&case.name());
    let root: PathBuf = dir.path.join("project");
    scaffold_project(&root);
    // scaffold의 빈 `.git` 대신 실제 저장소(의미 Git status용).
    std::fs::remove_dir_all(root.join(".git")).expect(".git 정리");
    git(&root, &["init", "-q", "-b", "main"]);
    let model = case.model();
    let nodes = model.node_count();
    save_text_document(&root, &model);
    drop(model);
    let (source_files, source_bytes) = source_size(&root);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "기준"]);
    let data = stellar_ops::trusted::os_trust_data_dir().expect("사용자 데이터 위치");
    std::fs::create_dir_all(&data).expect("사용자 데이터 폴더");
    FileTrustStore::open(&data)
        .expect("신뢰 저장소")
        .grant(&ProjectIdentity::new(project_id(), &root).expect("identity"))
        .expect("신뢰 등록");

    let mut rss = [0u64; 4];
    let mut window_no = 0u64;
    let mut cold_open_ms = Vec::new();
    for _ in 0..reps.cold {
        std::fs::remove_dir_all(root.join(".stellar")).expect("cache 지우기");
        window_no += 1;
        let (session, elapsed) = open(&root, window_no, OpenPlan::FromText);
        cold_open_ms.push(elapsed);
        drop(session);
    }
    rss[0] = rss_kib();
    let mut warm_open_ms = Vec::new();
    for _ in 0..reps.warm {
        window_no += 1;
        let (session, elapsed) = open(&root, window_no, OpenPlan::Cache);
        warm_open_ms.push(elapsed);
        drop(session);
    }
    rss[1] = rss_kib();

    window_no += 1;
    let (mut session, _) = open(&root, window_no, OpenPlan::Cache);
    let target = {
        let records = session
            .document()
            .expect("문서")
            .model()
            .to_records()
            .expect("records");
        records.nodes[records.nodes.len() / 2].id
    };
    let mut save_edit_ms = Vec::new();
    for i in 0..reps.save as u64 {
        let document = session.document().expect("문서");
        let tx = CommandTransaction::new(
            CommandId::from_stable_id(StableId::new_v7(70_000 + i, 0x0c0c, 70_000 + i)),
            CommandOrigin::User,
        )
        .with_command(
            document.revision(),
            Command::rename_node(target, format!("저장 {i}")),
        );
        session.apply(&tx, 0).expect("편집");
        let started = Instant::now();
        let outcome = session.save_now().expect("저장");
        save_edit_ms.push(ms(started));
        assert!(outcome.written, "저장이 쓰지 않았습니다");
    }
    drop(session);
    rss[2] = rss_kib();

    let mut status_ms = Vec::new();
    for _ in 0..reps.status {
        let started = Instant::now();
        let git_session = GitSession::open_for_os_user(&root).expect("Git session");
        let report = git_session
            .status(&StatusRequest::default())
            .expect("status");
        status_ms.push(ms(started));
        let page = report.semantic.expect("의미 status");
        assert!(
            page.unstaged_total > 0,
            "이름 바꾸기가 의미 변경으로 보여야 합니다"
        );
    }
    rss[3] = rss_kib();
    Measured {
        name: case.name(),
        nodes,
        source_files,
        source_bytes,
        cold_open_ms,
        warm_open_ms,
        save_edit_ms,
        status_ms,
        rss_kib: rss,
    }
}

/// 중앙값(짝수 개면 아래 중앙).
fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted
        .get((sorted.len().max(1) - 1) / 2)
        .copied()
        .unwrap_or(0.0)
}

/// 예산 위반(문서, 항목, 중앙값 ms, 예산 ms).
type Violation = (String, &'static str, f64, u64);

/// synthetic 10,000·50,000의 열기·저장 중앙값을 예산과 비교합니다.
fn judge(results: &[Measured], budget: &TextSourceIoBudget) -> Vec<Violation> {
    let mut out = Vec::new();
    for item in TextSourceIoItem::ALL {
        let name = format!("synthetic-{}", item.nodes());
        let Some(measured) = results.iter().find(|m| m.name == name) else {
            continue;
        };
        let values = match item.phase() {
            "cold_open" => &measured.cold_open_ms,
            "warm_open" => &measured.warm_open_ms,
            _ => &measured.save_edit_ms,
        };
        let value = median(values);
        let limit = budget.get(item);
        if value > limit as f64 {
            out.push((name, item.key(), value, limit));
        }
    }
    out
}

fn list(values: &[f64]) -> String {
    let items: Vec<String> = values.iter().map(|v| format!("{v:.1}")).collect();
    format!("[{}]", items.join(", "))
}

/// 결과 JSON(`stellar.text-source-io-result.v1`). 경로·이름은 담지 않습니다.
fn to_json(results: &[Measured], violations: &[Violation]) -> String {
    let documents: Vec<String> = results
        .iter()
        .map(|m| {
            format!(
                "{{\"document\": \"{}\", \"nodes\": {}, \"source_files\": {}, \"source_bytes\": {}, \"cold_open_ms\": {}, \
                 \"warm_open_ms\": {}, \"save_edit_ms\": {}, \"status_ms\": {}, \"rss_kib\": {{\"cold_open\": {}, \
                 \"warm_open\": {}, \"save_edit\": {}, \"status\": {}}}}}",
                m.name,
                m.nodes,
                m.source_files,
                m.source_bytes,
                list(&m.cold_open_ms),
                list(&m.warm_open_ms),
                list(&m.save_edit_ms),
                list(&m.status_ms),
                m.rss_kib[0],
                m.rss_kib[1],
                m.rss_kib[2],
                m.rss_kib[3]
            )
        })
        .collect();
    let violations: Vec<String> = violations
        .iter()
        .map(|(document, key, value, limit)| {
            format!("{{\"document\": \"{document}\", \"budget\": \"{key}\", \"median_ms\": {value:.1}, \"limit_ms\": {limit}}}")
        })
        .collect();
    format!(
        "{{\"schema\": \"stellar.text-source-io-result.v1\", \"profile\": \"{}\", \"documents\": [{}], \"violations\": [{}]}}",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        documents.join(", "),
        violations.join(", ")
    )
}

fn budget() -> TextSourceIoBudget {
    TextSourceIoBudget::parse(include_str!("../../../config/performance-budgets.yaml"))
        .expect("text_source_io 예산")
}

#[test]
fn small_projects_measure_the_text_source_paths() {
    // 1,000 node 문서 두 모양으로 경로·계획·JSON만 확인합니다(시간 판정 없음).
    let reps = Reps {
        cold: 1,
        warm: 1,
        save: 1,
        status: 1,
    };
    let results: Vec<Measured> = [Shape::Synthetic, Shape::OneView]
        .into_iter()
        .map(|shape| {
            measure(
                Case {
                    shape,
                    nodes: 1_000,
                },
                reps,
            )
        })
        .collect();
    for m in &results {
        assert!(m.source_files > 0 && m.source_bytes > 0, "{m:?}");
        assert_eq!(m.cold_open_ms.len(), 1);
        assert_eq!(m.save_edit_ms.len(), 1);
    }
    assert_eq!(results[0].nodes, 1_000);
    // 한 View 문서는 묶음 Frame이 분할 파일이 되어 파일이 여러 개입니다.
    assert!(results[1].source_files > 2, "{:?}", results[1]);
    let json = to_json(&results, &[]);
    assert!(json.starts_with("{\"schema\": \"stellar.text-source-io-result.v1\""));
    assert!(json.contains("\"document\": \"one-view-1000\""));
    assert!(json.ends_with("\"violations\": []}"));
    // 예산 절은 synthetic 두 크기의 세 단계입니다.
    assert_eq!(TextSourceIoItem::ALL.len(), 6);
    assert!(judge(&results, &budget()).is_empty());
}

#[test]
#[ignore = "release 측정: cargo test --release -p stellar-bench-fixtures --test text_source_benchmark -- --ignored --nocapture"]
fn text_source_io_stays_within_budget() {
    let reps = Reps {
        cold: 2,
        warm: 5,
        save: 5,
        status: 2,
    };
    let cases = [
        Case {
            shape: Shape::Synthetic,
            nodes: 10_000,
        },
        Case {
            shape: Shape::Synthetic,
            nodes: 50_000,
        },
        Case {
            shape: Shape::OneView,
            nodes: 10_000,
        },
    ];
    let results: Vec<Measured> = cases.into_iter().map(|case| measure(case, reps)).collect();
    let violations = judge(&results, &budget());
    let json = to_json(&results, &violations);
    println!("{json}");
    if let Some(path) = std::env::var_os("STELLAR_TEXT_SOURCE_BENCH_OUT") {
        std::fs::write(path, format!("{json}\n")).expect("결과 쓰기");
    }
    assert!(violations.is_empty(), "열기·저장 예산 초과: {violations:?}");
}
