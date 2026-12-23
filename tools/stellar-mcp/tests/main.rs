//! stellar-mcp 통합 테스트. 프로그램 하나로 link하고 주제별 module로 나눕니다.

#[cfg(target_os = "macos")]
mod attach_auth;
mod catalog_fixtures;
mod headless_tools;
mod protocol_smoke;
mod support;
