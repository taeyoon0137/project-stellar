//! 프로젝트·시스템·외부 폰트 (XIII.6).
//!
//! 폰트 face 정체성은 텍스트 엔진(X.8)의 규칙을 따릅니다: 폰트 파일 콘텐츠 해시 + face index
//! ([`stellar_text::registry::FontFaceKey`]). 이 모듈은 출처별로 실제 파일을 찾아 hash·face를
//! 계산하고 [`stellar_text::registry::FontRegistry`]에 등록합니다.
//!
//! - [`sfnt`]: 폰트 파일 container probe(형식, face 수, face 이름). 신뢰하지 않는 입력 기준으로
//!   모든 offset·개수를 제한합니다.
//! - [`license`]: 사용자 입력 라이선스 metadata와 라이선스·임베딩 상태(Stellar는 판정을 자동
//!   확정하지 않음).
//! - [`project_font`]: Project Font import(AssetStore 연결)와 record.
//! - [`system`]: 시스템 폰트 discovery(원래 위치에서 hash·probe 후 등록, 복사 없음). macOS
//!   adapter는 `system_macos`(CoreText)입니다.
//! - [`external`]: External Font — 관리형 패키지의 고정 hash/face 참조 인터페이스(다운로드 없음).
//! - [`reproducibility`]: 같은 family 이름·다른 파일 hash를 다른 face로 보고 재현성 경고를 만듭니다.
//! - [`missing`]: missing face에 명시 fallback chain만 적용하고 줄바꿈 변경 진단을 만듭니다.
//! - [`check`]: project 글꼴 bytes를 앱 process가 열기 전의 검사 interface(격리 정책, ADR-0160).
//!
//! 하위 모듈 선언에는 바깥 doc 주석(`///`)을 달지 않습니다. 바깥 doc이 있으면 rustdoc이 각 모듈의
//! 안쪽 doc(`//!`) 링크를 이 모듈 기준으로 해석해 깨집니다. 설명은 각 파일의 안쪽 doc에 둡니다.

// 폰트 파일 container probe (XIII.6.1).
pub mod sfnt;

// 프로젝트 폰트 라이선스 metadata (XIII.6.1)와 라이선스·임베딩 상태 (XIII.6.6).
pub mod license;

// Project Font import와 record (XIII.6.1).
pub mod project_font;

// 시스템 폰트 discovery (XIII.6.2).
pub mod system;

// macOS CoreText 시스템 폰트 locator (XIII.6.2).
#[cfg(target_os = "macos")]
pub mod system_macos;

// External Font 패키지 참조 인터페이스 (XIII.6.4).
pub mod external;

// 폰트 파일 hash 불일치 재현성 경고 (XIII.6.5).
pub mod reproducibility;

// missing font의 명시 fallback 적용과 줄바꿈 변경 진단 (XIII.6.7).
pub mod missing;

// 문서 스타일 표의 고정 project face 등록·재열기.
pub mod document;

pub mod defaults;
pub mod glyph;
pub mod layout;

// project 글꼴 bytes를 앱 process가 열기 전의 검사 (ADR-0160).
pub mod check;
