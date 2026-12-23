//! 텍스트 원본 쓰기 v4(ADR-0077).
//!
//! - 영속 속성 하나 = 키 하나·한 줄. 키는 document 속성 registry 이름이고 순서는 registry 순서입니다([`keys`]).
//! - 값은 CSS 문법 그대로이며 float은 정확히 왕복합니다([`css`]).
//! - 모르는 키·값은 거부하고, 모델 의미 가운데 텍스트로 정확히 복원할 수 없는 것이 하나라도 있으면 쓰기를
//!   거부합니다. 손실 저장은 없습니다.
//! - View·컴포넌트 원본 v1~v3은 읽기 전용이고, 실제 편집 때만 v4로 다시 씁니다.

/// node 속성 Binding 표기(ADR-0162).
pub(crate) mod binding;
/// 텍스트 asset catalog(V.10.9).
pub mod catalog;
/// Component Context 원본(XXX.7, ADR-0099).
pub mod context;
/// CSS 값 문법.
pub(crate) mod css;
/// 추가 root 문서(ADR-0131 결정 3).
pub mod documents;
/// 식 문장·값 리터럴(ADR-0161).
pub mod formula;
/// 증분 인코딩(ADR-0150).
pub mod incremental;
/// 컴포넌트 Property·Slot·상태 머신 원본(ADR-0131 결정 1).
pub mod interface;
/// registry 기반 파일 키.
pub(crate) mod keys;
/// node·modifier 레코드.
pub(crate) mod node;
/// 프로젝트 전체 의미의 다중 파일 원본(V.10.4).
pub mod project;
/// 파일 이름 slug.
pub(crate) mod slug;
/// node → 파일·줄 범위(V.10.10).
pub mod span;
/// 문서 Text style 표.
pub(crate) mod styles;
/// token set 원본.
pub mod token;
/// 단일 View 원본.
pub(crate) mod view;
/// Frame 가이드·레이아웃 그리드와 View 변수·Variant 표기(ADR-0126).
pub mod view_data;

/// 텍스트 원본의 쓰기 버전.
pub const VERSION: &str = "4";

/// 식을 식 문장으로 쓰는 파일(token set·Context·컴포넌트 interface)의 버전(ADR-0161 결정 4). 식 문장이 하나라도 있는
/// 파일만 이 버전이고, 없으면 [`VERSION`] 그대로입니다.
pub const FORMULA_VERSION: &str = "5";

/// 공개 포맷 동결 전 검증(V.10.4, ADR-0131 결정 5).
#[cfg(test)]
pub(crate) mod freeze_tests;
#[cfg(test)]
mod incremental_tests;
#[cfg(test)]
mod tests;
