//! stellar-plugin-host — 플러그인 코어 (Phase XXI, ADR-0097).
//!
//! WebView·셸 없이 검증할 수 있는 플러그인 엔진 부분입니다.
//!
//! - [`manifest`]: `.stellar-plugin` package의 `plugin.yaml` 형식(XXI.1.1).
//! - [`path`]: package 상대 경로 문법(XXI.1.1·XXI.1.2).
//! - [`permission`]: 닫힌 권한 enum(XXI.1.1, XXI.4.5).
//! - [`package`]: `.stellar-plugin` package 검증과 플러그인 디렉터리 훑기(XXI.1.2).
//! - [`admission`]: 서명 gate와 release·development 적재 정책(XXI.1.3).
//! - [`idl`]·[`bindgen`]·[`generated`]: versioned Host API IDL과 생성 Rust binding·SDK JavaScript client·TypeScript
//!   선언(XXI.4.1, ADR-0140).
//! - [`wasm`]·[`sdk_sample`]: SDK 예제 WASM module encoder와 import decoder(XXI.3).
//! - [`boundary_lint`]: DOM은 JS, 계산은 WASM이라는 책임 경계 권고 lint(XXI.3.4).
//! - [`host`]: namespace별 Host API dispatcher. 기존 ops 공개 함수만 부릅니다(XXI.4.2). 협업 확장점(semantic 기준점과
//!   변경, session 상태)도 여기입니다(XXI.6.1, ADR-0140).
//! - [`session_state`]: 앱이 쓰고 플러그인이 읽는 편집 session 상태(XXI.6.1).
//! - [`plugin_data`]: 플러그인 전용 `plugins/<plugin-id>/` 디렉터리(XXI.6.2).
//! - [`rpc`]: RPC 오류·상한(XXI.4.3).
//! - [`session`]: 비동기 request/response·batch session과 호출량 상한(XXI.4.3).
//! - [`grants`]: 플러그인별 권한 승인·저장(XXI.4.5).
//! - [`process`]: 외부 process 플러그인 IPC 계약과 heartbeat·timeout·철회 수명(XXI.5.1·XXI.5.2).
//!
//! 의존 방향: ops(Host API가 부르는 L1 공용 진입점), project(제한 YAML loader), storage(package digest),
//! git-porcelain(Git 신뢰 gate)만 직접 의존합니다. MCP·agent crate와 FFI에는 도달하지 않습니다. 앱 프로세스에 플러그인 native library를 적재하지 않습니다(기술 아키텍처 §33.1).

/// 엄격 JSON reader·writer(mcp-core 사본).
pub mod json;

/// `plugin.yaml` manifest 형식.
pub mod manifest;

/// package 상대 경로.
pub mod path;

/// 플러그인 권한.
pub mod permission;

/// package 검증.
pub mod package;

/// 적재 gate.
pub mod admission;

/// 이 빌드가 제공하는 Host API major version(IDL `host_api_version`).
pub use generated::host_api::HOST_API_VERSION;

/// Host API IDL 해석.
pub mod idl;

/// IDL → Rust·TypeScript binding 생성.
pub mod bindgen;

/// 생성 binding.
pub mod generated;

/// Host API dispatcher.
pub mod host;

/// 앱 편집 session 상태(선택·커서·viewport).
pub mod session_state;

/// 플러그인 data namespace.
pub mod plugin_data;

/// RPC 오류·상한.
pub mod rpc;

/// 비동기 RPC session.
pub mod session;

/// 권한 승인 저장.
pub mod grants;

/// 외부 process 플러그인.
pub mod process;

/// 작은 WASM encoder·import decoder(SDK 예제 module, 책임 경계 lint).
pub mod wasm;

/// SDK 예제 WASM module.
pub mod sdk_sample;

/// DOM·계산 책임 경계 권고 lint.
pub mod boundary_lint;

/// 생성 파일 목록(schema·binding·SDK). bindgen과 drift test가 같은 표를 씁니다.
pub mod generated_files;
