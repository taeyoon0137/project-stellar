//! crate 의존 방향 정책 (II.2.8, XXIX.1.1).
//!
//! 제품 crate 간 허용된 직접 의존 edge를 정의하고, 실제 edge가 정책을 벗어나면(역방향·금지)
//! 보고합니다. `docs/architecture/crate-dependency-graph.md`와 동일한 방향을 인코딩합니다.
//!
//! XXIX.1.1 확장:
//! - [`manifest`]: `crates/*`, `tools/stellar-*`와 Cargo workspace member 전체(루트
//!   `[workspace].members`, path 의존으로 생기는 자동 member, root package. `exclude` 반영,
//!   xtask·bench fixture 제외) manifest의 `[dependencies]`·`[build-dependencies]`·
//!   `[dev-dependencies]`·`[target.<spec>.*]` 표(inline table 형태 포함)에서 내부 의존을 읽습니다.
//! - [`reach`]: 모든 표의 직접 edge를 이 정책으로 검사하고, ADR-0005 §8의 전이 도달 금지
//!   규칙([`reach::FORBIDDEN_REACH`])을 적용합니다.
//! - [`ai_inventory`]: `stellar` 명령의 도움말 명령과 도달 crate에 AI·MCP·모델·에이전트 관련 이름이 없음을
//!   검사합니다(XXIV.4.7).
//! - [`targets`]: 같은 manifest 해석기가 읽은 target 표로 Cargo package의 lib·bin·test target을 찾습니다(release
//!   inventory와 수용 기준 체크리스트, ADR-0144 개정).

pub mod ai_inventory;
pub mod manifest;
pub mod reach;
pub mod targets;

pub use reach::check_workspace_graph;

use std::collections::HashMap;

/// 의존 그래프 위반.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphViolation {
    pub code: &'static str,
    pub message: String,
}

impl GraphViolation {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        GraphViolation {
            code,
            message: message.into(),
        }
    }
}

/// 각 제품 crate가 직접 의존할 수 있는 crate 집합.
pub fn allowed_edges() -> HashMap<&'static str, Vec<&'static str>> {
    let core = "stellar-core-types";
    let entries: &[(&str, &[&str])] = &[
        (core, &[]),
        ("stellar-document", &[core, "stellar-expressions"]),
        ("stellar-commands", &["stellar-document", core]),
        ("stellar-history", &["stellar-commands", core]),
        ("stellar-expressions", &[core]),
        ("stellar-bindings", &[core, "stellar-expressions"]),
        ("stellar-layout", &[core]),
        ("stellar-text", &[core]),
        // 문서 → scene source 변환(`document` feature, ADR-0116 결정 1): 앱 runtime과 headless 도구가 같은 변환을 씁니다.
        // renderer는 이 feature를 켜지 않습니다. 변환은 layout 결과 위치·크기로 그립니다(layout, ADR-0125).
        (
            "stellar-scene",
            &[
                core,
                "stellar-document",
                "stellar-commands",
                "stellar-layout",
            ],
        ),
        ("stellar-renderer-core", &["stellar-scene"]),
        // PNG 내보내기 Metal offscreen target(ADR-0116 결정 4): export 렌더 계약·scene 값. test는 core-types 값을 씁니다.
        (
            "stellar-renderer-metal",
            &[
                "stellar-renderer-core",
                "stellar-export",
                "stellar-scene",
                "stellar-core-types",
            ],
        ),
        ("stellar-renderer-d3d12", &["stellar-renderer-core"]),
        ("stellar-storage", &[core]),
        ("stellar-assets", &["stellar-storage", core]),
        ("stellar-dependencies", &[core]),
        // `stellar.yaml` Target Profile 절은 target-profile 모델 하나로 읽고 씁니다(ADR-0159 결정 4). 의존성 절이
        // dependencies 모델을 쓰는 것과 같은 방향입니다.
        (
            "stellar-project",
            &[
                core,
                "stellar-document",
                "stellar-storage",
                "stellar-assets",
                "stellar-dependencies",
                "stellar-git-porcelain",
                "stellar-commands",
                "stellar-history",
                "stellar-text",
                "stellar-target-profile",
            ],
        ),
        ("stellar-semantic-diff", &["stellar-document", core]),
        ("stellar-semantic-merge", &["stellar-semantic-diff"]),
        ("stellar-git-porcelain", &[core]),
        ("stellar-target-profile", &[core]),
        ("stellar-accessibility", &[core]),
        ("stellar-diagnostics", &[core]),
        // 로드맵 crate(ADR-0019): 내보내기(Phase XX)와 내장 터미널 코어(Phase XVIII).
        // export는 backend 중립 renderer 계산(출력 색 변환·stroke tessellation)만 씁니다(ADR-0103).
        (
            "stellar-export",
            &[core, "stellar-scene", "stellar-renderer-core"],
        ),
        ("stellar-terminal", &[core]),
        // 단방향 코드 생성(Phase XXII, ADR-0049): 문서·binding 계층을 거치지 않고 하위 crate의 지역 모델만 읽습니다.
        (
            "stellar-codegen",
            &[
                core,
                "stellar-target-profile",
                "stellar-accessibility",
                "stellar-layout",
            ],
        ),
        // 노드 기반 프로토타이핑 엔진(Phase XXX, ADR-0094): 문서·binding·표현식 원본 위의 projection과 프리뷰 평가.
        (
            "stellar-prototype",
            &[
                core,
                "stellar-expressions",
                "stellar-document",
                "stellar-bindings",
            ],
        ),
        // 앱 프로세스 runtime(ADR-0013): thread 구성과 document thread event loop. 창 session의 scene camera
        // 입력(viewport → scene Viewport, XII.4.3)을 위해 scene에 직접 의존합니다(ADR-0028). 창 canvas Text의
        // layout·outline·caret을 공통 text 엔진으로 계산하려고 text에 직접 의존합니다(ADR-0013, ADR-0067).
        (
            "stellar-runtime",
            &[
                core,
                "stellar-document",
                "stellar-commands",
                "stellar-history",
                "stellar-project",
                "stellar-storage",
                "stellar-assets",
                "stellar-renderer-core",
                "stellar-scene",
                "stellar-text",
                "stellar-ops",
                "stellar-git-porcelain",
                // ADR-0005 §8 runtime 허용 의존의 agent-host(ADR-0101: 시작 확인·승인 요청을 앱 runtime에 연결).
                "stellar-agent-host",
                // 앱 쪽 에이전트 편집 구현 crate(XXIX.3.1, ADR-0112): 권한·lease 요청·출처 색인·종료 절차·되돌리기.
                "stellar-agent-edit",
                // attached host trait 구현(ADR-0005 §8, ADR-0124 결정 2)과 bridge↔app frame 앞단(ADR-0124 결정 3).
                "stellar-agent-protocol",
                "stellar-local-ipc",
            ],
        ),
        // 앱 쪽 에이전트 편집 구현(XXIX.3.1, ADR-0112, `crates/agent-edit`): ops 공개 진입점(commands 재수출·diff·
        // validate)과 L2 공용 정의(권한 어휘·결과 종류)만 씁니다. 에이전트 경로 crate는 이 crate에 닿지 않고, 이
        // crate도 MCP·CLI 호스트·runtime·FFI에 닿지 않습니다(`reach::FORBIDDEN_REACH`).
        (
            "stellar-agent-edit",
            &["stellar-ops", "stellar-agent-protocol"],
        ),
        // 셸 경계는 runtime을 통해서만 문서·프로젝트 작업에 도달합니다(ADR-0013).
        ("stellar-ffi", &[core, "stellar-runtime"]),
        // headless 도구(XXIV.1.1, `tools/stellar-cli`, 실행 이름 `stellar`): 직접 의존은 L1 공용
        // library와 diagnostics뿐입니다(ADR-0005 §8, XXIV.4.3). MCP·agent·FFI·GUI(renderer)
        // crate에 의존하지 않습니다.
        ("stellar-cli", &["stellar-ops", "stellar-diagnostics"]),
        // 파일 parser worker(XVI.7.4, ADR-0143, `tools/stellar-parser-worker`): frame·감시(assets)와 parser(text·export)만
        // 씁니다. 프로젝트·ops·runtime·FFI·에이전트 경로에는 전이적으로도 닿지 않습니다(`reach::FORBIDDEN_REACH`).
        (
            "stellar-parser-worker",
            &["stellar-assets", "stellar-text", "stellar-export"],
        ),
        // MCP stdio 브리지(XIX.1.1, `tools/stellar-mcp`): FFI·GUI crate에 의존하지 않습니다.
        // headless 도구(stellar-cli)는 이 브리지에 의존할 수 없습니다(위 항목에 없음).
        (
            "stellar-mcp",
            &[
                core,
                "stellar-diagnostics",
                "stellar-local-ipc",
                "stellar-mcp-core",
            ],
        ),
        // ADR-0005 §8의 L2 library 허용 경로(XIX.9.1).
        (
            "stellar-mcp-core",
            &[
                "stellar-ops",
                "stellar-agent-protocol",
                "stellar-local-ipc",
                "stellar-diagnostics",
            ],
        ),
        // L2 공용 정의(XIX.9.1, ADR-0005 §8, `crates/agent-protocol`): core-types만 허용합니다.
        // commands·document·ops·agent-host에는 전이적으로도 도달하지 않습니다(`reach::FORBIDDEN_REACH`).
        ("stellar-agent-protocol", &[core]),
        // L3 구독 CLI 호스트 코어(XXIX.2.1, ADR-0005 §8, ADR-0092, `crates/agent-host`): core-types·agent-protocol·
        // local-ipc·diagnostics만 허용합니다. document·commands·history·storage·ops에는 전이적으로도 도달하지
        // 않습니다(`reach::FORBIDDEN_REACH`).
        (
            "stellar-agent-host",
            &[
                core,
                "stellar-agent-protocol",
                "stellar-local-ipc",
                "stellar-diagnostics",
            ],
        ),
        // bridge↔app 로컬 IPC(ADR-0005 §8, `crates/local-ipc`): core-types만 허용합니다.
        // document·commands·ops에 도달하지 않습니다.
        ("stellar-local-ipc", &[core]),
        // 플러그인 코어(Phase XXI, ADR-0097, `crates/plugin-host`): Host API는 ops 공개 진입점만 부르고
        // manifest는 project의 제한 YAML loader로 읽습니다. MCP·agent·FFI에는 도달하지 않습니다.
        (
            "stellar-plugin-host",
            &[
                "stellar-ops",
                "stellar-project",
                "stellar-storage",
                "stellar-git-porcelain",
            ],
        ),
        // L1 headless 조회·편집 공용 library(XXIV.4.2, ADR-0005 §8, `crates/ops`).
        // local-ipc·agent-protocol·mcp-core·agent-host·ffi는 직접 edge가 없고 전이 도달도
        // `reach::FORBIDDEN_REACH`가 막습니다.
        (
            "stellar-ops",
            &[
                "stellar-project",
                "stellar-document",
                "stellar-commands",
                "stellar-history",
                "stellar-storage",
                "stellar-semantic-diff",
                "stellar-semantic-merge",
                "stellar-codegen",
                "stellar-accessibility",
                "stellar-target-profile",
                "stellar-diagnostics",
                "stellar-git-porcelain",
                "stellar-integrity",
                // PNG 내보내기 실행·atomic 저장(ADR-0103). 저장 문서 → scene 변환(`document` feature)과 이미지 asset
                // 내용 읽기는 `stellar export png`·MCP `document.export_png`가 씁니다(ADR-0116 결정 5).
                "stellar-export",
                "stellar-scene",
                "stellar-assets",
                // 외부 library 제품 경로(ADR-0127): 공용 cache store·keyer·lock 로드와 읽기 전용 사전 검사.
                "stellar-dependencies",
                // 신뢰하지 않는 이미지·글꼴 bytes를 정책에 따라 worker process에서 해석하는 job(ADR-0160). runtime·CLI는
                // ops를 통해서만 씁니다.
                "stellar-parser-worker",
                // 노드 최종 값의 scene Binding 평가(Context 경로 포함)를 프리뷰와 같은 함수로 씁니다(ADR-0163 결정 6).
                "stellar-prototype",
            ],
        ),
        // 무결성 진단 집계(ADR-0095, `crates/integrity`): 생산자 crate의 공개 결과만 읽고 셸·앱 runtime에 의존하지 않습니다.
        (
            "stellar-integrity",
            &[
                core,
                "stellar-document",
                "stellar-commands",
                "stellar-bindings",
                "stellar-expressions",
                "stellar-text",
                "stellar-accessibility",
                "stellar-dependencies",
                "stellar-target-profile",
            ],
        ),
    ];
    entries.iter().map(|(k, v)| (*k, v.to_vec())).collect()
}

/// 실제 edge((crate, dep))가 정책을 따르는지 검사합니다(빈 Vec = 통과).
pub fn check_crate_graph(edges: &[(String, String)]) -> Vec<GraphViolation> {
    let allowed = allowed_edges();
    let mut violations = Vec::new();
    for (from, to) in edges {
        match allowed.get(from.as_str()) {
            None => violations.push(GraphViolation::new(
                "unknown-crate",
                format!("정책에 없는 crate: {from}"),
            )),
            Some(deps) => {
                if !deps.contains(&to.as_str()) {
                    violations.push(GraphViolation::new(
                        "forbidden-edge",
                        format!("허용되지 않은 의존 edge: {from} -> {to}"),
                    ));
                }
            }
        }
    }
    violations
}
