//! stellar-runtime — 앱 프로세스 runtime: thread 구성과 document thread event loop.
//!
//! 아키텍처 §9.2의 앱 내부 thread 모델(Native UI, Document, Render, Worker Pool)을 코어 쪽에서
//! 구성합니다. 네이티브 셸은 안정 C ABI(`stellar-ffi`)를 거쳐 이 crate에 도달하고, 이 crate는
//! ffi를 역참조하지 않습니다. crate 경계와 thread 모델 결정은 ADR-0013에 기록합니다.

/// DocumentThread event loop (XII.1.1).
pub mod document_thread;

/// UI→DocumentThread bounded command queue와 입력 우선순위 (XII.1.2).
pub mod command_queue;

/// RenderThread와 최신 scene snapshot lock-free handoff (XII.1.3).
pub mod render_thread;

/// worker pool: 작업 class와 priority tag (XII.1.4).
pub mod worker_pool;

/// worker result 출처(source revision·input hash)와 stale result 거부 (XII.1.5).
pub mod worker_result;

/// cache 예산: memory pressure 증분 제거와 썸네일 cache (XVI.5.3·XVI.5.4).
pub mod cache;

pub mod input_trace;

/// 캔버스 탐색 입력: 확대 제스처·smart magnify·스크롤·Hand·Zoom 도구 (XII.10.36, ADR-0117).
pub mod input_gesture;

/// 셸 경계용 앱 runtime: 프로젝트·문서 session, 완료 event, 상태 snapshot.
pub mod app;

/// 창 하나의 프로젝트 편집 session (XII.2.1).
pub mod window_session;

/// 창 session의 외부 library (XV.5.5·XV.5.3, ADR-0127).
pub mod library;

/// 창의 고정 Free Frame scene.
pub mod canvas;

/// 창 session 명령 (XII.6.4).
pub mod app_command;

/// 실제 index에서 선택 staging용 임시 후보를 준비합니다(XIV.5.5).
pub mod staging;

/// 내장 에이전트 세션의 프로젝트 identity·신뢰 판정 연결 (XXIX.3.2·XXIX.3.5, ADR-0101).
pub mod agent;

/// 창 하나의 에이전트 편집 상태와 창 history 연결 (XXIX.3.1 엔진 부분, ADR-0112).
pub mod agent_edit;

/// 앱 Agent Host·IPC I/O 스레드의 코어: 검증한 에이전트 요청을 낮은 priority로 document thread에 넣음 (XXIX.3.4, ADR-0112).
pub mod agent_io;

/// 앱이 시작한 에이전트 세션(agent-host AgentSession)과 창 에이전트 편집 세션의 연결 (XXIX.3.1, ADR-0124).
pub mod agent_session;

/// 앱 runtime의 attached host trait 구현 (ADR-0005 §8, ADR-0124).
pub mod agent_attached;

/// bridge frame을 에이전트 요청으로 바꾸는 앞단 (XXIX.3.4, ADR-0124).
pub mod agent_frame;

/// 사용자 편집·외부 변경을 에이전트 출처 색인에 알리는 관찰 대기열 (XIX.6.7, XIX.7.2, ADR-0124).
pub(crate) mod agent_observe;

/// 직접 파일 편집 경고 상태 (XIX.8.2, ADR-0139).
pub mod agent_direct_edit;

/// 승인 대기 결과: 판정 신호, 대기 상한, 대기 요청 닫기 (XIX.9.5, ADR-0139).
pub mod agent_wait;

/// 열린 창의 외부 변경 semantic reconciliation (XIII.3.4, ADR-0110).
pub mod reconcile;

/// 창 base 이후 generation 사슬의 writer 판정: 사이에 외부 writer generation이 있으면 reconciliation (XXIV.4.6, ADR-0142).
pub mod external_change;
/// 프리뷰 입력 기록 파일 저장소: 프로젝트 밖 사용자 위치 (XXX.4.2, ADR-0141).
pub mod preview_recording;

/// 창 session을 앱 runtime 경계로 다루는 테스트.
#[cfg(test)]
mod app_window_tests;
