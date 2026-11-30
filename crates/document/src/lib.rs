//! stellar-document — Project Stellar 문서 모델 (구현은 후속).
//!
//! 현재는 골격이며 의존 방향 `history -> commands -> document -> core-types`를 고정합니다.

/// Generational arena (III.6.1).
pub mod arena;

/// 공통 node 필드의 SoA 저장 (III.6.2).
pub mod node_columns;

/// 문서 소유자와 읽기 전용 스냅샷 view (III.6.3).
pub mod snapshot;

pub mod component;

/// Frame에 부착하는 control 계약 (IX.6).
pub mod control;

/// 문서·페이지·View 정의 (VI.1.1).
pub mod definitions;
/// View 변수·Variant 영속 형식 보조 (XVI.11.1, ADR-0126).
pub mod view_variables;
/// View 변수와 nullable 조합형 Variant (IX.7).
pub mod view_variant;

/// 열린 문서 집합 (VI.1.4).
pub mod open_set;

/// 열린 문서 수 제한 (VI.1.5).
pub mod open_limits;

/// Node 종류 (VI.2.1).
pub mod node_kind;

/// parent-child 삽입·이동 validator (VI.2.3).
pub mod tree_ops;

/// 참조 inbound/outbound index (VI.2.5).
pub mod reference_index;

/// node count·depth incremental 훅 (VI.2.6).
pub mod tree_stats;

/// Frame payload (VI.3.1).
pub mod frame;

/// Frame 소유 눈금자 가이드·레이아웃 그리드 값 (XII.10.18~XII.10.20, ADR-0117).
pub mod guides;

/// Frame property metadata registry (VI.3.5).
pub mod frame_metadata;

/// node 종류 capability validator (VI.3.2).
pub mod capabilities;

/// Fragment payload (VI.4).
pub mod fragment;

/// Shape payload (VI.5).
pub mod shape;

/// Path command (VI.6).
pub mod path;

/// Text payload (VI.7).
pub mod text;

/// Image payload (VI.8).
pub mod image;

/// Shape·Image property metadata registry (UX.2.1).
pub mod payload_metadata;

/// CSS 속성 체계: 묶음 key, CSS 매핑, 값 문법 (IX.11).
pub mod css;

/// Modifier stack (VI.9).
pub mod modifier;

/// Modifier property metadata와 무효화 class registry (VI.9.7).
pub mod modifier_metadata;

/// 영속 문서 레코드 (VI.10).
pub mod records;

/// node 속성 Binding의 영속 record (ADR-0162).
pub mod binding_record;

/// node별 명시 layout longhand record (IX.11.6, ADR-0086).
pub mod layout_record;

/// 전체 document validator (VI.10.1).
pub mod validate;

/// 영속 레코드 canonical 인코딩과 View subtree 분할 (VI.10.2).
pub mod record_codec;

/// 런타임 문서 모델 (VI.10.2).
pub mod model;

/// 내부 루프 작업량 계수기(테스트 빌드에서만 셈, 성능 회귀 검사용).
#[doc(hidden)]
pub mod op_count;

/// 테스트 전용 지원 코드. 프로덕션 저장·로드 경로에서 사용하지 않습니다 (VI.10.4).
///
/// 이 crate의 unit test와, 기본값이 꺼진 `test-support` feature를 `[dev-dependencies]`에서
/// 켠 다른 crate의 테스트에서만 컴파일됩니다.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod test_support;

/// 문서 단위 Text style 표 및 상속.
pub mod text_styles;

/// 시간축 원본 `MotionSpec` (XXX.1.1, ADR-0094).
pub mod motion;

/// 노드 기반 프로토타이핑의 문서 쪽 정의 (XXX.1.2~XXX.1.5, ADR-0094).
pub mod prototype;

/// 표현식 AST·타입(Context 값 식, XXX.7). crate 정책상 expressions에 직접 의존하지 않는 하위 crate(project 등)가 Context
/// 원본을 읽고 쓸 때 같은 타입을 이름 붙이도록 재수출합니다.
pub use stellar_expressions as expressions;

/// Component Context: `ContextKey`·provision·requirement·Slot 공개 목록, 해석·진단 (XXX.7, ADR-0025 결정 3, ADR-0099).
pub mod context;
