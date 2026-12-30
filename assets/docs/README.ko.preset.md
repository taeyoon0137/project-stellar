<!--
  README.ko.md는 assets/docs/README.ko.preset.md를 기반으로 자동 생성됩니다.
  이 파일을 직접 수정한 내용은 재생성 시 사라집니다.
  내용을 바꾸려면 assets/docs/README.ko.preset.md를 수정한 뒤 ./scripts/readme_update.sh를 실행하세요.
-->

<!-- Hero Image -->
<!--
  히어로 이미지를 넣으려면 assets/docs/hero.png를 추가하세요.
  라이트/다크 모드별 이미지는 assets/docs/hero.light.png, assets/docs/hero.dark.png로 추가합니다.
  같은 이름의 .jpg 파일도 지원합니다.
  이미지를 추가한 뒤 ./scripts/readme_update.sh를 실행하면 실제 존재하는 이미지가 assets/docs/readme-hero.svg에 base64로 내장됩니다.
-->
<p align="center">
  <a href="${repositoryUrl}" title="Project Stellar 저장소 열기">
    <img src="../../assets/docs/readme-hero.svg" alt="Project Stellar 히어로 이미지" width="100%" />
  </a>
</p>

<h1 align="center">Project Stellar</h1>
<p align="center">Stellar. Light, left behind.</p>

<p align="center">
  <a href="../../docs/PROJECT_STELLAR_IMPLEMENTATION_PLAN.md" title="구현 작업과 검증 조건 확인하기"><img src="https://img.shields.io/badge/status-in%20development-4D24E2" alt="status: in development" /></a>
  <a href="../../docs/adr/ADR-0006-windows-support-deferred.md" title="Windows 지원을 보류한 이유 확인하기"><img src="https://img.shields.io/badge/platform-macOS%2026%2B-4D24E2" alt="platform: macOS 26+" /></a>
</p>
<p align="center">
  <a href="https://www.rust-lang.org/" title="공통 코어에 쓰이는 Rust 알아보기"><img src="https://img.shields.io/badge/Rust-%23000000?logo=rust&logoColor=%23FFFFFF" alt="Rust" /></a>
  <a href="https://www.swift.org/" title="macOS 셸에 쓰이는 Swift 알아보기"><img src="https://img.shields.io/badge/Swift-%23F05138?logo=swift&logoColor=%23FFFFFF" alt="Swift" /></a>
</p>

<p align="center"><a href="../../README.md" title="영문판 프로젝트 개요 읽기" lang="en">English</a> · <strong>한국어</strong></p>

- [🧭 목적](#role "Stellar의 제품 사용자 경험 설계 방향 살펴보기")
- [🚀 시작하기](#getting-started "개발 환경과 로컬 명령 확인하기")
- [🌿 Stellar 개발 흐름](#workflow "브랜치·승인·병합·배포 규칙 확인하기")
- [📚 문서](#docs "영문·국문 문서 찾아보기")
- [🛠️ 스크립트](#scripts "문서 생성·검증·빌드 명령 찾기")
- [🗂️ 저장소 구성](#repository-structure "코드·설계 문서·개발 도구 위치 찾기")

<a id="role"></a>

## 🧭 목적

**Stellar는 디지털 프로덕트의 기획부터 디자인, 설계까지 아우르는 초고성능 디자인 도구입니다.** 사용자 경험을 결정하는 정책과 비즈니스 로직부터 화면의 구성과 동작까지 하나의 프로젝트에 담습니다.

**하나의 제품 안에서 여러 프로젝트를 동시에 관리합니다.** Git의 브랜치와 워크트리를 활용해 각 프로젝트를 독립적으로 진행하고, 프로젝트 간 의존 관계와 변경 사항을 추적하며 병합할 수 있습니다.

**에이전트 기반 작업에 최적화되어 있습니다.** 평소 쓰던 AI 에이전트를 Stellar에서도 그대로 사용할 수 있습니다. 기획부터 디자인, 설계까지 프로젝트 전반을 직접 이끌 수 있습니다. 에이전트는 같은 프로젝트를 읽고 편집하며, 설계에 담긴 의도를 바탕으로 구현까지 이어갑니다.

[Flow 기반 제품 설계](../../docs/design/flow.ko.md "Flow·User Flow·Scenario 설계 기준 살펴보기")에서 목표로 하는 작업 방식은 다음과 같습니다.

- 하나의 목적을 중심으로 **Flow**를 먼저 정의하고 필요한 화면을 하나씩 설계합니다. **Scenario**에서 한 경로를 따라가고 **User Flow**에서 여러 경로와 분기를 비교합니다. 어느 모드에서 수정해도 같은 설계에 반영됩니다.
- 프로젝트를 설계 패키지로 재사용합니다. 여러 제품에서 본인인증 Flow를 함께 쓰거나 디자인 시스템의 컴포넌트와 토큰을 가져다 쓸 수 있도록 합니다.
- 화면, 컴포넌트, 엘리먼트의 역할을 구분합니다. 타입이 있는 CSS 속성으로 배치와 모양을 정합니다. 어떤 규칙이 경험에 영향을 주면 사용자가 무엇을 보고 선택할 수 있는지, 막혔을 때 어떻게 다시 진행할지를 설계합니다.
- Git과 에이전트로 협업합니다. 객체·속성별 변경이 사용자 과업에 미치는 영향을 검토합니다. CLI와 MCP로 같은 설계를 다루고, JSON 또는 YAML로 인계할 때도 설계 요소 사이의 관계와 미정 사항을 보존합니다.

[첫 출시 목표](../../docs/roadmap/acceptance.ko.md#policy "앱 내 에이전트, 외부 MCP와 공통 스킬")에 앱 내 에이전트와 외부 MCP 연결을 포함합니다. 두 경로는 작업 스킬을 공유하고 권한은 별도로 받습니다. 기능이 바뀌면 [도구와 스킬도 함께 갱신](../../docs/roadmap/acceptance.ko.md#feature-updates "기능 추가·변경·제거 시 지원 범위 검토")합니다.

입력 수신부터 변경 프레임의 GPU 제출과 화면 표시 예약까지 5–10ms를 목표로 합니다. 측정 범위는 [성능 계약](../../docs/PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.md#6-인터랙션-성능-계약 "입력 응답 시간 측정 방법 확인하기")에서 정합니다.

공식 협업 방식은 Git 기반 비동기 협업입니다. 클라우드 문서 서비스, 실시간 공동 편집 서버, 자체 AI 모델은 제품 범위에서 제외합니다.

<a id="getting-started"></a>

## 🚀 시작하기

**현재 개발 중입니다.** 저장소에는 공통 Rust 코어, macOS 네이티브 셸, `stellar` 명령과 MCP 브리지가 있습니다. CLI로 저장된 프로젝트를 조회하고 `apply --dry-run`으로 편집 결과를 미리 볼 수 있습니다. 위에서 설명한 세 가지 편집 모드와 Flow 패키지 재사용은 제품 요구사항입니다. 구현 상태와 근거는 [작업 원장](../../planning/task-status.yaml "작업별 상태 기록 확인하기")과 [작업 보고서](../../docs/task-reports/ "작업별 보고서와 검증 근거 확인하기")에서 확인할 수 있습니다.

현재 지원 대상은 Apple silicon 기반 macOS 26 이상입니다. Windows 지원은 [플랫폼 지원 결정](../../docs/adr/ADR-0006-windows-support-deferred.md "Windows 지원을 보류한 이유 확인하기")에 따라 보류했고 코어는 플랫폼 중립으로 유지합니다.

macOS 26 SDK가 포함된 Xcode 26 이상과 [도구체인 설정](../../rust-toolchain.toml "고정된 Rust 버전과 구성 요소 확인하기")에 고정된 Rust 1.96.0이 필요합니다. 변경 범위에 따라 저장소 루트에서 Rust 워크스페이스 검사나 macOS 앱 Debug 빌드·smoke 검사에 해당하는 명령을 실행합니다. Xcode 프로젝트는 Cargo로 `stellar-ffi`를 함께 빌드합니다.

```bash
cargo xtask check-core
./scripts/macos/smoke.sh
```

저장소를 복제할 때마다 로컬 Git 훅을 한 번 활성화합니다.

```bash
git config core.hooksPath .githooks
```

<a id="workflow"></a>

## 🌿 Stellar 개발 흐름

[제품 로드맵](../../docs/roadmap/README.ko.md#first "지금 시작할 일과 검토 근거")에서 작업을 고릅니다. 이어받을 때는 [선행 조건](../../docs/roadmap/README.ko.md#dependencies "세부 작업과 필요한 결과")과 [인수인계](../../docs/roadmap/README.ko.md#resume "마지막으로 확인한 결과에서 이어가기")를 먼저 확인합니다.

이 규칙은 Stellar 자체를 개발하는 저장소에 적용합니다. Stellar에서 새로 만드는 설계 프로젝트는 계속 `main`에서 시작합니다.

브랜치와 PR, 배포는 [공통 작업 방식](https://github.com/taeyoon0137/configs/blob/v0.1.2/docs/WORKFLOW.md "소유자의 저장소가 함께 따르는 브랜치와 릴리스 규칙")을 따릅니다. 아래 표에는 Stellar에만 적용하는 규칙을 더했습니다.

| 단계 | 규칙 |
| --- | --- |
| 브랜치 | 최신 `develop`에서 분기합니다. `develop`은 기본 브랜치이며 PR로만 바꿉니다. `feat/`, `fix/`, `refactor/`, `test/`, `docs/`, `chore/` 중 하나에 소문자와 하이픈으로 된 이름을 붙입니다. 병합 커밋을 만들지 않습니다. |
| 승인 | 명시적으로 승인된 범위에서만 커밋합니다. [변경 내역과 검증 결과](../../docs/roadmap/README.ko.md#review "PR별 검토 자료와 승인 범위")를 검토한 소유자가 승인하면 해당 변경을 푸시하고 PR을 열어 `develop`에 병합합니다. 승인 범위에 제한이 있으면 따릅니다. 이력 재작성은 별도 승인 대상입니다. |
| 커밋 | 코드·커밋·PR은 영어로 작성합니다. `Docs: Clarify the editing workflow`처럼 유형과 제목 요약의 첫 단어를 대문자로 시작합니다. |
| PR | 구현 PR 하나에 [작업표 한 행](../../docs/roadmap/weights.ko.md#selection "구현 범위와 완료 조건 선정")을 배정합니다. 보완 커밋은 같은 PR에 둡니다. 문서와 도구에는 별도 지원 ID를 씁니다. 제목 유형을 브랜치에 맞춥니다. **Decision** 첫 줄에 `Roadmap: <ID>`를 쓰고 한 줄을 비운 뒤 변경을 설명합니다. **Why**와 **Verification**은 [보고 기준](../../docs/roadmap/coverage.ko.md#report "검증 근거와 실제 진척 반영분")을 따릅니다. |
| 병합 | 미커밋 변경이 없는 상태에서 대상과 작업 브랜치의 SHA 및 차이를 확인합니다. 승인한 선행 항목부터 번호가 붙은 PR 제목과 본문으로 `develop`에 squash 병합합니다. 병합한 브랜치는 GitHub이 삭제합니다. 검토한 내용이 달라지면 변경분을 다시 검토합니다. |
| 배포 | 명시적인 배포 요청이 있을 때만 진행합니다. PR로 `MARKETING_VERSION`을 올린 뒤 `develop`에서 [Release 워크플로](../../.github/workflows/release.yml "배포 전 검사와 태그, GitHub Release")를 실행합니다. 이 워크플로가 `main`을 fast-forward하고 태그와 GitHub Release를 만듭니다. 앱을 빌드하거나 첨부하지는 않습니다. `main`으로 PR을 열거나 직접 푸시하지 않습니다. |

[PR 양식](../../.github/pull_request_template.md "결정과 근거, 검증 결과를 기록하는 순서")을 사용합니다. WBS 작업은 커밋 본문과 PR의 Verification에 `WBS: <ID>` 한 줄을 적고 PR에 검증 환경과 해당 보고서 링크를 함께 남깁니다. 최종 결정은 `git log origin/develop`에서 확인합니다.

변경 위험에 맞는 검사만 로컬에서 실행합니다. 입력과 환경이 같으면 통과한 결과를 재사용합니다. [부트스트랩 워크플로](../../.github/workflows/bootstrap.yml "수동 실행 조건과 검사 항목 확인하기")는 수동 요청으로만 실행됩니다. 자동으로 실행되는 것은 [Policy 워크플로](../../.github/workflows/policy.yml "대상 브랜치와 브랜치 이름, PR 제목·본문 검사")뿐입니다. PR마다 검사하며 통과해야 병합할 수 있습니다. 그 밖의 자동 실행은 소유자가 요청하기 전까지 꺼 둡니다. 건너뛴 검사는 검증 근거에 포함하지 않습니다.

<a id="docs"></a>

## 📚 문서

영문을 공개 기준으로 삼고 국문판을 함께 갱신합니다.

| 주제 | English | 한국어 |
| --- | --- | --- |
| 프로젝트 개요 | [Project overview](../../README.md "영문판 프로젝트 개요 읽기") | 현재 페이지 |
| 사용자 경험·Flow·패키지 | [Design model](../../docs/design/flow.md "영문 Flow·User Flow·Scenario 설계 기준 읽기") | [제품 사용자 경험 설계](../../docs/design/flow.ko.md "Flow·User Flow·Scenario 설계 기준 살펴보기") |
| 우선순위·진행 상태·출시 범위 | [Product roadmap](../../docs/roadmap/README.md "영문 작업별 상태와 검증 근거 확인하기") | [제품 로드맵](../../docs/roadmap/README.ko.md "국문 작업별 상태와 검증 근거 확인하기") |
| 완성 기준·작업 순서 | [Product work plan](../../docs/design/product-plan.md "영문 제품 완성 기준과 작업 계획 읽기") | [제품 작업 계획](../../docs/design/product-plan.ko.md "국문 제품 완성 기준과 작업 계획 읽기") |
| 아키텍처와 성능 | [Technical architecture](../../docs/PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md "영문 기술 아키텍처와 성능 기준 읽기") | [기술 아키텍처](../../docs/PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.md "국문 기술 아키텍처와 성능 기준 읽기") |
| CLI·MCP | [Command guide](../../docs/guides/stellar-cli.md "영문 CLI·MCP 사용법 읽기") | [명령 사용 안내](../../docs/guides/stellar-cli.ko.md "국문 CLI·MCP 사용법 읽기") |
| 생성 코드·crate 지도 | [Developer guides](../../docs/guides/README.md "영문 개발 가이드 살펴보기") | [개발 가이드](../../docs/guides/README.ko.md "국문 개발 가이드 살펴보기") |
| 플러그인 개발 | [Plugin SDK](../../sdk/plugin/README.md "영문 플러그인 SDK 사용법 읽기") · [Plugin examples](../../examples/plugins/README.md "영문 플러그인 예제 살펴보기") | [플러그인 SDK](../../sdk/plugin/README.ko.md "국문 플러그인 SDK 사용법 읽기") · [플러그인 예제](../../examples/plugins/README.ko.md "국문 플러그인 예제 살펴보기") |

국문 개발 기록에는 [구현·검증 계획](../../docs/PROJECT_STELLAR_IMPLEMENTATION_PLAN.md "구현 작업과 검증 조건 확인하기"), [아키텍처 결정](../../docs/adr/ "아키텍처 결정 기록 찾기"), [내부 명세](../../docs/spec/ "내부 파일 형식 명세 살펴보기"), [기술 정책](../../docs/architecture/ "기술 정책 확인하기"), [측정 결과](../../docs/status/ "저장소 측정 결과와 기준 확인하기")가 있습니다. [작업 원장](../../planning/task-status.yaml "작업별 상태 기록 확인하기")은 `cargo xtask generate-ledger`로 생성합니다.

<a id="scripts"></a>

## 🛠️ 스크립트

| 명령                                    | 설명                                                                                                                                  |
| :-------------------------------------- | :------------------------------------------------------------------------------------------------------------------------------------ |
| `./scripts/readme_update.sh` | `assets/docs/`의 원본으로 영문·국문 README와 공용 히어로를 재생성합니다. |
| `./scripts/source_inventory.sh`         | 추적 파일의 확장자별 수와 자동 생성물·vendored code를 집계해 `docs/status/source-inventory.md`를 재생성합니다.                        |
| `./scripts/macos/smoke.sh`              | macOS 앱을 Debug로 빌드하고 FFI·수명주기·명령 설치기·업데이트 smoke 검사를 실행합니다.                             |
| `./scripts/macos/release_build.sh`      | 서명하지 않은 arm64 Release 앱을 빌드하고 배포 구성과 번들 구조를 검사합니다.                                                         |
| `./scripts/macos/bundle_check.sh`       | `Stellar.app`의 번들 구조·링크·rpath·코드 서명 구조를 검사하고 재배치 실행 smoke를 실행합니다.                                     |
| `./scripts/macos/codesign_bundle.sh`    | 앱 번들을 안쪽 코드부터 Hardened Runtime으로 서명합니다.                                                                              |
| `./scripts/macos/sign_release.sh`       | Release 빌드 후 Developer ID(`--development`이면 Apple Development)로 서명하고 검증합니다.                                            |
| `./scripts/macos/notarize.sh`           | Developer ID로 서명된 앱을 공증·stapling하고 Gatekeeper 평가를 확인합니다.                                                            |
| `./scripts/ci/check-commit-subjects.sh` | 기준 커밋 이후 커밋 제목이 커밋 원칙 형식을 따르는지 검사합니다.                                                                      |
| `./scripts/ci/check-adr-policy.sh`      | 변경된 경로에 ADR 보호 경로 정책을 적용합니다.                                                                                        |
| `cargo xtask <명령>`                    | 저장소 작업 도구입니다. `cargo xtask help`로 명령 목록을 봅니다.                                                                      |

<a id="repository-structure"></a>

## 🗂️ 저장소 구성

```plaintext
project-stellar
├── .cargo/                 # cargo 별칭 설정 (`cargo xtask`)
├── .githooks/              # 로컬 Git 훅
├── .github/                # PR 템플릿과 워크플로
├── apps/                   # 네이티브 셸 (현재 macOS: AppKit·Swift)
├── assets/                 # README 원본·히어로 이미지(docs/), 로고 마크·앱 아이콘(icons/)
├── benchmarks/             # 성능 기준 fixture 생성기
├── config/                 # 의존성·버전·성능 예산·검증 환경 등 정책 설정
├── crates/                 # 공통 Rust 코어 crate
├── docs/                   # 제품 설계·기술 아키텍처·계획·검증 근거
├── examples/               # 예제 플러그인
├── planning/               # 작업 상태 ledger (생성 결과물)
├── scripts/                # README 생성, CI 정책 검사, macOS 빌드·서명·smoke 스크립트
├── sdk/                    # 플러그인 SDK
├── skills/                 # 외부 에이전트용 디자인 작업 안내
├── tests/                  # crate 사이 종단 시나리오 통합 테스트
├── tools/                  # 저장소 작업 도구(xtask), stellar 명령, MCP 브리지
├── .gitattributes          # 줄바꿈·속성 규칙
├── .gitignore              # Git 추적 제외 규칙
├── AGENTS.md               # 에이전트 작업 지침 (source of truth)
├── CLAUDE.md               # AGENTS.md 심볼릭 링크
├── Cargo.lock              # 의존성 잠금 파일
├── Cargo.toml              # Rust workspace 정의
├── README.md               # 영문 개요(생성 결과물)
├── README.ko.md            # 국문 개요(생성 결과물)
└── rust-toolchain.toml     # Rust 도구체인 고정 (1.96.0)
```
