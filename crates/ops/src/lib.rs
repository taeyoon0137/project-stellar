//! stellar-ops — headless 조회·편집 공용 library (XXIV.4.2, ADR-0005 §1·§8).
//!
//! L1 계층입니다. 실행 중 앱 없이 core crate로 프로젝트 폴더를 직접 열어 조회·검증·편집합니다.
//! `stellar` 명령(package `stellar-cli`)과 L2 MCP backend가 같은 구현을 in-process로 호출합니다.
//!
//! - 의존 방향: 직접 의존할 수 있는 crate는 `docs/architecture/crate-dependency-graph.md`에 있습니다.
//!   local-ipc·agent-protocol·mcp-core·agent-host·ffi에는 전이적으로도 도달하지 않습니다(`cargo xtask validate-crate-graph`).
//! - AI·MCP·모델·에이전트 관련 코드를 두지 않습니다.
//! - 읽기 경로([`snapshot`])는 프로젝트를 편집하지 않습니다. 다만 프로젝트를 열 때 중단된 저장을 마치거나 되돌리고,
//!   옛 저장 배치를 옮기거나 변환할 수 있습니다.
//!
//! 결과 타입은 출력 형식(JSON 등)과 무관한 Rust 값입니다. 출력 형식은 호출자가 정합니다.

/// StableId·PropertyPath 등 core 값 타입(semantic-diff 재노출 경유, 직접 edge 없음).
pub use stellar_semantic_diff::core_types;

/// 프로젝트 매니페스트·root 검사 타입(stellar-project 재노출). 상위 도구가 project crate에 직접
/// 의존하지 않고 결과를 해석할 수 있게 합니다(ADR-0005 §8 `stellar-cli` 허용 의존 ops·diagnostics).
pub mod types {
    pub use stellar_project::manifest::{Manifest, ManifestError};
    pub use stellar_project::root::{GitLink, RootError};
    pub use stellar_project::yaml::{LoaderError, LoaderErrorKind};
}

/// 디스크 generation 기준 프로젝트 revision (XXIV.4.2).
pub mod revision;

/// 프로젝트 열기 오류 (XXIV.4.2).
pub mod error;

/// 앱 없이 연 읽기 전용 프로젝트 snapshot (XXIV.4.2).
pub mod snapshot;

/// 루트로 고정하고 기존 신뢰 등록으로 확인한 읽기 전용 snapshot.
pub mod trusted;

/// 읽기 전용 조회: 프로젝트 구조, 문서 트리 page, node 속성, token·component (XXIV.4.3).
pub mod query;

/// 문서 레코드의 semantic diff 요약 (XXIV.4.4).
pub mod diff;

/// headless 편집 적용: base revision 검사, closed enum 검증, 세대 전환 저장 (XXIV.4.4).
pub mod apply;

/// 교차 프로세스 저장 잠금 (XXIV.4.5).
pub mod lock;

/// 외부 library 제품 경로 (XV.5.5·XV.5.3, ADR-0127).
pub mod library;

/// 외부 library 제품 명령: 의존성 추가·update·cache 받기·외부 component 참조 저장 (XV.4.3·XV.7.4·XV.7.5, ADR-0137).
pub mod library_materialize;

/// 열린 창의 외부 library 재로드 판정: lock·cache 지문 (XV.7.4, ADR-0137).
pub mod library_watch;

/// 프로젝트 검증 (XXIV.1.3).
pub mod validate;

/// 프로젝트 사이 semantic diff와 3-way semantic merge (XXIV.1.3).
pub mod compare;

/// 선택 staging 후보의 무손실 검사와 기존 generation 파일 직렬화(XIV.5.5).
pub mod candidate;

/// Git 엔진: 상태·선택 stage·재검증 commit (ADR-0080).
pub mod git;

/// Git 밖 chunk cache 관리 명령: 상태·다시 만들기·GC·옛 배치 migration (V.10.7, ADR-0122).
pub mod git_cache;
/// merge driver의 컴포넌트 interface·추가 root 문서 원본 3-way 의미 병합(ADR-0145 결정 4).
pub mod git_merge_sources;

/// 저장 스키마 migration (XXIV.1.3).
pub mod migrate;

/// CI 검사: lockfile·검증·migration 필요 여부 (XXIV.3.1).
pub mod ci;

/// redaction을 기본으로 하는 semantic diff 요약 artifact (XXIV.3.2).
pub mod summary;

/// opt-in 단일 View 텍스트 원본 export·읽기 전용 검사 (ADR-0059).
pub mod text_source;

/// Where a saved component and its public properties are used.
pub mod component_uses;

/// Flow changes by caller, call, result and field.
pub mod flow_review;

/// Flow source reads and single-definition saves.
pub mod flow_source;

/// 저장된 고정 Free Frame View 하나의 HTML+CSS 투영.
pub mod web_frame;

/// 저장 View 내보내기의 CSS layout 계획과 React Native 스타일 객체 출력 (IX.11.30, ADR-0089).
pub mod export_css;

/// 저장 View → SwiftUI·AppKit·Compose 소스 (ADR-0107).
pub mod export_native;

/// CSS 선언 블록 복사·붙여넣기 (IX.11.15).
pub mod css;

/// 문서 값 → 코드 생성 IR 입력 (XXII.1, ADR-0106).
pub mod codegen;
/// PNG 내보내기 실행과 atomic 저장 (XX.2.3, ADR-0103).
pub mod export_png;

/// 저장 View 이미지 내보내기 공용 준비: scene 변환·입력 고정·사전 진단 (XXIV.1.4, ADR-0142).
pub mod export_view;

/// 저장 View의 노드 최종 값 입력: 기본 Target Profile 환경, scene Binding 평가, 정의 node 속성 연결 (ADR-0163).
pub mod node_values;

/// 신뢰하지 않는 이미지·글꼴 bytes의 해석 위치 정책: 사용자 설정 × 프로젝트 신뢰 (ADR-0143, ADR-0160).
pub mod parser_isolation;

/// parser worker job(PNG 검사·font 검사)과 worker 실행 파일 응답 처리 (ADR-0143, ADR-0160).
pub use stellar_parser_worker as parser_worker;

/// 저장 View → SVG 파일 (XXIV.1.4, ADR-0142).
pub mod export_svg;

/// 생성 코드 파일 집합과 출력 디렉터리 쓰기(머리 경고 marker 포함) (XXII.5.3, ADR-0142).
pub mod export_files;

/// 토큰 → Web CSS custom property·생성 상수 (XXII.2.3, ADR-0106).
pub mod export_web_tokens;

/// codegen Web 출력의 문서 CSS 이름·값 표기와 Context 출력 (XXII.2.5, ADR-0106).
pub mod export_web_css;

/// 상태 머신·MotionSpec·상호작용 상태 토큰의 Web 출력 (XXII.2.6, ADR-0106).
pub mod export_web_motion;

/// IR → Web 생성 파일 집합 (XXII.5.1, ADR-0106).
pub mod export_web;

/// 생성 파일 쓰기: 임시 디렉터리 교체 또는 generated marker 구간 갱신 (XXII.5.2, ADR-0106).
pub mod export_web_write;

/// 기본값 세트(ADR-0082, ADR-0086): 세트 표·해석 함수(document)와 프로젝트 선택·사용자 세트 파일(project)을
/// 상위 도구가 같은 구현으로 쓰도록 다시 냅니다.
pub mod style_defaults {
    pub use stellar_document::css::style_defaults::*;
    pub use stellar_document::layout_record;
    pub use stellar_project::manifest_style_defaults::*;
}

/// 테스트 전용 프로젝트 fixture 생성기. 프로덕션 경로에서 사용하지 않습니다.
#[doc(hidden)]
pub mod test_support;
/// 편집 command 모델 재수출. L2(mcp-core)가 commands crate에 직접 의존하지 않고 같은 lease 판정·실행 경로를
/// 씁니다(ADR-0093). 테스트 fixture도 이 경로를 씁니다.
pub use stellar_commands as commands;

/// opt-in 컴포넌트별 텍스트 원본 파일 (ADR-0059).
pub mod component_source;

/// 형식 중립 command 입력 해석과 command 종류 표: L2 MCP와 schema 생성이 쓰는 진입점 (XIX.5.1, ADR-0085).
pub mod mcp_command_input;

/// 진행 중 merge의 semantic conflict 읽기 전용 진입점: L2 MCP가 쓰는 얇은 경로 (XIX.9.3, ADR-0085).
pub mod mcp_merge;

/// Component Context override 조립과 조회 (XXX.7.9·XXX.7.11, ADR-0099).
pub mod context;
/// Frame 가이드·레이아웃 그리드와 View 변수·Variant 조회 (XII.10.19·XII.10.20·XVI.11.1, ADR-0126).
pub mod guides;
/// 줄 병합 결과를 받기 전의 구조 확인: 두 쪽 변경이 각자 제자리에 있는지(ADR-0153 개정 1).
pub mod merge_lines_check;
/// 텍스트 원본(View·문서·token·catalog·Context 파일)의 3-way semantic merge (ADR-0113 결정 5).
pub mod merge_text;
/// 프로젝트 Target Profile 만들기·바꾸기·지우기(`stellar target-profile`, ADR-0166 결정 4).
pub mod target_profiles;

/// 같은 원본 digest의 semantic snapshot 재사용(semantic Git status, ADR-0138 개정·ADR-0153 결정 4).
pub mod snapshot_store;

/// 병합 결과 적용: 창 문서 3-way reconciliation과 Merge Composer 결과 target 적용 (XIII.3.4, XXIII.3, ADR-0110).
pub mod merge_apply;

/// 참조 없는 이미지 record·에셋 파일의 진단과 명시 정리, 에셋 폴더 줄 끝 보호(ADR-0159 결정 1·5).
pub mod asset_cleanup;

/// 무결성 진단(ADR-0095): 공통 DiagnosticIndex·필터·pagination·remediation(`stellar-integrity`)과 저장 snapshot 수집.
/// `stellar diagnose`와 MCP `document.diagnostics`가 같은 수집 함수를 씁니다.
pub mod integrity {
    pub use stellar_integrity::*;

    use crate::core_types::ids::StableId;
    use crate::snapshot::ProjectSnapshot;
    use stellar_integrity::incremental::{origins, CheckContext, IntegrityEngine};
    use stellar_project::migration::SchemaDecision;

    /// 저장 snapshot 진단 결과.
    #[derive(Debug)]
    pub struct SnapshotDiagnostics {
        /// 진단 index를 가진 엔진.
        pub engine: IntegrityEngine,
        /// 검사한 문서 수.
        pub documents_checked: usize,
        /// 읽지 못한 문서와 이유(진단에 넣지 않고 따로 보고, `stellar validate`의 `document-load`와 같은 원인).
        pub unreadable: Vec<(StableId, String)>,
        /// 프로젝트를 연 일의 진단(원본을 읽을 수 없음·cache 손상·복구한 저장, ADR-0152 결정 3). 원본을 읽을 수 없으면
        /// 검사한 문서가 0개여도 여기에 그 이유가 있습니다.
        pub issues: Vec<crate::snapshot::SnapshotIssue>,
    }

    /// 저장 snapshot에서 앱 상태 없이 계산할 수 있는 진단을 모읍니다: 모든 문서의 미해결 참조(내장 checker), 메모리
    /// migration 상태, 외부 library 부분 열기(OS 기본 library cache, ADR-0127 결정 2)와 문서의 외부 component 참조(ADR-0137 결정 2),
    /// 참조 없는 이미지 record·에셋 파일과 에셋 줄 끝 보호(ADR-0159 결정 5). asset store·font registry·접근성
    /// tree·Target Profile이 필요한 생산자는 headless snapshot에 그 입력이 없어 실행하지 않습니다(ADR-0095 결정 7).
    pub fn diagnose_snapshot(snapshot: &ProjectSnapshot) -> SnapshotDiagnostics {
        let mut engine = IntegrityEngine::new();
        let mut unreadable = Vec::new();
        let mut documents_checked = 0;
        if let SchemaDecision::MigrateInMemory { from, to } = snapshot.schema() {
            engine.submit(None, origins::MIGRATION, sources::migration(from, to));
        }
        crate::library::submit_snapshot(snapshot, &mut engine);
        // 문서 레코드는 한 번만 읽어 문서별 검사와 에셋 참조 판정이 함께 씁니다(ADR-0167 결정 4).
        let mut documents = Vec::with_capacity(snapshot.documents().len());
        for definition in snapshot.documents() {
            match snapshot.document_records(definition.id) {
                Ok(records) => {
                    documents_checked += 1;
                    engine.check_document(definition.id, &records, &CheckContext::default());
                    documents.push(records);
                }
                Err(e) => unreadable.push((definition.id, e.to_string())),
            }
        }
        crate::asset_cleanup::submit_snapshot(
            snapshot,
            unreadable.is_empty().then_some(documents.as_slice()),
            &mut engine,
        );
        SnapshotDiagnostics {
            engine,
            documents_checked,
            unreadable,
            issues: snapshot.issues(),
        }
    }
}
