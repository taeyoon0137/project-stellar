//! 캔버스 배치 명령의 문서 쪽 계획 (XII.10.21, XII.10.23, ADR-0105).
//!
//! - [`place`]: 부모 공간 affine 변경과 크기 longhand를 기존 command로 바꾸는 한 곳. 크기 조절·회전·뒤집기·비례
//!   확대·정렬·분배·키보드 이동이 모두 이 module을 지나므로 저장 위치 규칙(IX.11.9 전후)은 여기에만 있습니다.
//! - [`align`]: 정렬 6종·분배 2종·행열 정리의 순수 계산과 흐름 자식 정렬(`align-self`·`justify-self`).
//! - [`order`]: Bring Forward·Send Backward·Bring to Front·Send to Back(OrderKey를 바꾸는 MoveNode).
//! - [`group`]: Group·Ungroup·Frame Selection.
//! - [`plan`]: 상자 원천([`plan::Geometry`])을 받아 정렬·분배·행열 정리·뒤집기·비례 확대 계획을 만드는 한 곳(runtime은
//!   scene, CLI·MCP는 문서 값).
//!
//! 계산은 셸·scene 없이 문서 모델과 호출자가 준 상자만 읽습니다. 화면 상자(Text layout 결과 등)가 필요한 값은
//! 호출자(runtime `canvas::transform`, 이후 CLI·MCP)가 넘깁니다.

pub mod align;
pub mod group;
pub mod order;
pub mod place;
pub mod plan;
