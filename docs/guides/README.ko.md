# 개발 가이드

[English](README.md "Read this guide in English") · **한국어**

이 폴더는 현재 코드가 실제로 어떻게 동작하고 어떻게 나뉘어 있는지 설명하는 안내 문서를 둡니다. 각
문서는 작성 기준 커밋을 밝히고, 코드에서 확인한 내용과 아직 구현되지 않은 계획을 구분해 씁니다.

이 폴더의 문서는 기술 기준이 아닙니다. 구현 판단의 1차 기준은
[기술 아키텍처 정의서](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.md "기술 아키텍처 정의서 살펴보기")이고, 결정 기록은 [ADR](../adr/ "ADR 살펴보기"),
작업 범위는 [구현 계획서](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md "구현 계획서 살펴보기")에 있습니다. 안내 문서와 코드가 다르면
코드가 기준이며, 코드를 바꾸는 작업은 관련 안내 문서의 영문과 국문을 함께 고칩니다.

## 문서 목록

| 문서 | 내용 | 기준 커밋 |
|---|---|---|
| [Stellar CLI](stellar-cli.ko.md "Stellar CLI 살펴보기") | headless `stellar` 명령, JSON 결과와 종료 코드, [명령줄 도구 계획(ADR-0005)](../adr/ADR-0005-agent-tool-layers.md "명령줄 도구 계획(ADR-0005) 살펴보기"). [기존 신뢰 프로젝트에서 MCP로 문서 읽기](stellar-cli.ko.md#신뢰된-프로젝트를-mcp로-읽기 "기존 신뢰 프로젝트에서 MCP로 문서 읽기 살펴보기") | [설계 조회 예제 기준 993d7d0](https://github.com/taeyoon0137/project-stellar/commit/993d7d0603b6ce857fec9d0032295dfe247bf95a "설계 조회 예제 기준 993d7d0 살펴보기"), [MCP 예제 기준 bc5b2db2](https://github.com/taeyoon0137/project-stellar/commit/bc5b2db2a5553f43a8fb7d6812920436a1a29eb8 "MCP 예제 기준 bc5b2db2 살펴보기") |
| [생성 코드](generated-code.ko.md "생성 코드 살펴보기") | 생성 코드는 단방향: 생성 파일 머리 경고, 출력 디렉터리의 사용자 파일 보존, 다시 가져오는 명령이 없는 이유 | [렌더링과 내보내기 결정(ADR-0142)](../adr/ADR-0142-render-export-commands-writer-reconciliation-and-export-background-policy.md "렌더링과 내보내기 결정(ADR-0142) 살펴보기") |
| [crate 지도](crate-map.ko.md "crate 지도 살펴보기") | 해당 커밋의 workspace member 32개의 책임, 주요 module, 허용 의존(crate graph 정책)과 실제 의존, 주요 ADR | [모듈 지도 기준 939d142](https://github.com/taeyoon0137/project-stellar/commit/939d142fd7c796fb2b81bd1d6d32c339bdbd311c "모듈 지도 기준 939d142 살펴보기") |

## 관련 문서

- [Crate 의존 그래프](../architecture/crate-dependency-graph.md "Crate 의존 그래프 살펴보기")
- [ADR-0005: 3계층 에이전트 도구 구조](../adr/ADR-0005-agent-tool-layers.md "ADR-0005: 3계층 에이전트 도구 구조 살펴보기")
- [Stellar 파일 포맷](../spec/stellar-format.md "Stellar 파일 포맷 살펴보기")
