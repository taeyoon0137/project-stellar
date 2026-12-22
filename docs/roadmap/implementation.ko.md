# 기존 구현 계획과 제품 과제의 대응 관계

[English](implementation.md "Read the engineering task map in English") · **한국어** · [로드맵](README.ko.md#baseline "현재 확인한 범위와 근거 보기")

[제품 과제](#new "과제별로 먼저 살펴볼 기술 작업 찾기")에서 시작해 연결된 구현 계획과 해당 보고서를 확인합니다. 예를 들어 [IV.4.1 · 프로젝트 생성 요청](../task-reports/IV.4.1.md "프로젝트 생성 전 사전 검증 범위")의 검증을 마쳤어도 설계자가 앱에서 프로젝트를 만들고 다시 열 수 있는지는 따로 확인해야 합니다.

<a id="coverage"></a>

## 기존 작업에서 이어받을 것

[develop · 94b7dce5](https://github.com/taeyoon0137/project-stellar/commit/94b7dce505b5859e0f3fb437467ee121daf576f5 "구현 계획과 작업 원장을 대조한 기준 커밋")에서 [구현 계획](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#11-작업-상태-읽기 "기술 작업별 검증 상태의 의미")과 [작업 원장](../../planning/task-status.yaml "작업 ID와 상태·환경·커밋·보고서 대조")의 **1,160개** 작업 ID와 상태가 모두 일치했습니다. 수치는 전체 작업을 집계했습니다. 권고는 마지막 열에서 다루는 기능에 적용합니다. 같은 단계 안에서도 [세부 작업에 따라 판단이 달라집니다](#exceptions "이전 전제를 대체한 결정과 예외 확인").

이 절은 당시의 기술 기록을 다룹니다. [develop · b5f375cd](https://github.com/taeyoon0137/project-stellar/commit/b5f375cd8464449a88f0bafe63105d75c0d3ee3f "초안 57개를 대조한 개발 기준")에서 출발한 미병합 변경은 [로컬 초안 57개 검토](draft-review.ko.md#summary "개별 초안에서 유지할 구현과 재작업 사유")에서 따로 판정합니다.

**유지**는 기존 요건을 계속 적용합니다. **재사용**은 제품 과제에 연결할 기반입니다. **수정**은 기능 범위나 검증의 보완이 필요합니다. **후속**은 첫 사용자 검토 이후에도 진행할 수 있습니다. **보류**는 기존 결정이 바뀌어야 재개합니다. 부분 완료에는 검증 근거가 부족한 경우도 포함합니다.

| 기존 구현 단계 | 전체 | 검증 완료 | 부분 완료 | 미착수 | 차단 | 권고 | 제품 과제에 미치는 영향 |
| --- | ---: | ---: | ---: | ---: | ---: | --- | --- |
| [I · 기준선·작업 도구](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-i-저장소-기준선과-검증-도구-부트스트랩 "기준선·작업 도구 작업의 상태와 선행 조건 보기") | 36 | 36 | 0 | 0 | 0 | 유지 | 작업 원장과 근거 검사를 유지하고 새 기록에 현행 기여 규칙을 적용합니다. |
| [II · 런타임·셸](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-ii-rust-런타임-모노레포와-네이티브-셸-골격 "런타임·셸 작업의 상태와 선행 조건 보기") | 35 | 27 | 1 | 1 | 6 | 재사용 | 런타임·FFI 수명 관리를 재사용하고 macOS 창 연결은 다시 확인합니다. |
| [III · 식별자·값](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-iii-코어-식별자-값-타입과-런타임-자료구조 "식별자·값 작업의 상태와 선행 조건 보기") | 25 | 25 | 0 | 0 | 0 | 유지 | 영속 ID와 타입이 있는 값을 유지합니다. 정의와 방문을 구분합니다. |
| [IV · 생성·열기·복제](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-iv-프로젝트-매니페스트-생성열기clone "생성·열기·복제 작업의 상태와 선행 조건 보기") | 33 | 33 | 0 | 0 | 0 | 재사용 | 프로젝트 검사를 편집기에 연결하고 로컬 캐시가 없는 복제본을 다시 엽니다. |
| [V · 저장·이전](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-v-결정론적-청크-저장-세대-전환과-스키마-마이그레이션 "저장·이전 작업의 상태와 선행 조건 보기") | 58 | 53 | 5 | 0 | 0 | 수정 | Git의 텍스트 원본으로 차이를 비교합니다. 옛 프로젝트의 청크 복구와 변환 경로는 보존합니다. |
| [VI · 문서 모델](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-vi-문서-도메인-모델과-그래픽-노드 "문서 모델 작업의 상태와 선행 조건 보기") | 51 | 51 | 0 | 0 | 0 | 수정 | 화면·컴포넌트·엘리먼트를 구별합니다. 루트 Frame만으로 화면을 판정하지 않습니다. |
| [VII · 명령·되돌리기](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-vii-command-트랜잭션과-창별-undoredo "명령·되돌리기 작업의 상태와 선행 조건 보기") | 32 | 32 | 0 | 0 | 0 | 재사용 | 여러 설계 파일을 바꾼 한 편집을 한 번에 되돌립니다. |
| [VIII · 토큰·바인딩](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-viii-토큰-표현식과-통합-binding-graph "토큰·바인딩 작업의 상태와 선행 조건 보기") | 41 | 39 | 2 | 0 | 0 | 재사용 | 최종 값의 출처를 추적하고 일괄 수정한 직접 입력값은 각각 독립적으로 유지합니다. |
| [IX · 컴포넌트·Variant](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-ix-component-property-drilling-상태-머신-view-variant와-접근성 "컴포넌트·Variant 작업의 상태와 선행 조건 보기") | 93 | 70 | 21 | 2 | 0 | 수정 | 경로별로 도달한 상태에서 슬롯·재정의·컨트롤·접근성 의미를 확인합니다. |
| [X · 레이아웃·텍스트](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-x-결정론적-레이아웃과-텍스트-엔진 "레이아웃·텍스트 작업의 상태와 선행 조건 보기") | 56 | 53 | 2 | 0 | 1 | 재사용 | 한 분기의 문구를 바꿔 전체 계산과 증분 계산의 배치를 비교합니다. |
| [XI · 렌더링·선택 판정](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xi-scene-snapshot-hit-test와-metaldirect3d-12-렌더러 "렌더링·선택 판정 작업의 상태와 선행 조건 보기") | 65 | 53 | 4 | 1 | 7 | 재사용 | 보이는 요소와 선택 대상을 일치시키고 Metal 제출과 표시 예약까지 측정합니다. |
| [XII · 네이티브 편집](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xii-앱-프로세스-스레드-모델과-네이티브-셸-통합 "네이티브 편집 작업의 상태와 선행 조건 보기") | 89 | 34 | 26 | 20 | 9 | 수정 | 입력과 이력 처리를 보존하고 재설계한 창에서 조작별로 다시 검토합니다. |
| [XIII · 외부 파일·복구](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xiii-자동-저장-외부-파일-에셋폰트와-복구 "외부 파일·복구 작업의 상태와 선행 조건 보기") | 49 | 41 | 4 | 1 | 3 | 수정 | 저장한 변경이 사용처에 보이는지 확인하고 미저장 편집과 반입한 에셋을 보호합니다. |
| [XIV · Git·충돌](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xiv-시스템-git-semantic-diffstagingconflict "Git·충돌 작업의 상태와 선행 조건 보기") | 88 | 80 | 1 | 6 | 1 | 수정 | 호출과 결과, 함께 바꿔야 하는 파일까지 비교·스테이징·충돌 해결 범위를 넓힙니다. |
| [XV · 공용 라이브러리](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xv-git-기반-외부-componenttoken-library "공용 라이브러리 작업의 상태와 선행 조건 보기") | 40 | 34 | 0 | 0 | 6 | 수정 | 버전이 고정된 컴포넌트·토큰 참조 방식을 공개 Flow·화면·에셋으로 넓힙니다. |
| [XVI · 품질·출시](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xvi-성능-게이트-보안-진단-패키징과-초기-릴리스 "품질·출시 작업의 상태와 선행 조건 보기") | 68 | 27 | 31 | 3 | 7 | 수정 | 보안·복구·성능 요건을 유지합니다. 첫 출시 검증에 앱 내 에이전트·외부 MCP·공통 작업 스킬의 제공과 실제 사용을 포함합니다. |
| [XVII · 작업 순서](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xvii-실제-착수-순서와-병렬-작업-규칙 "작업 순서 작업의 상태와 선행 조건 보기") | 0 | 0 | 0 | 0 | 0 | 수정 | 공유 파일과 선행 작업 규칙을 지킵니다. 과거 착수 순서는 별도 원장 행이 없는 안내입니다. |
| [XVIII · 내장 터미널](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xviii-로드맵--내장-네이티브-pty-터미널 "내장 터미널 작업의 상태와 선행 조건 보기") | 22 | 14 | 1 | 2 | 5 | 후속 | 터미널 에뮬레이션과 설치된 CLI 연결을 구분합니다. |
| [XIX · 외부 에이전트·MCP](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xix-로드맵--mcp-서버와-외부-에이전트-편집 "외부 에이전트·MCP 작업의 상태와 선행 조건 보기") | 54 | 29 | 25 | 0 | 0 | 수정 | 첫 출시부터 외부 클라이언트로 설계를 조회하고 앱에 연결해 수정을 제안합니다. 외부 연결 권한과 앱 내 세션 권한을 구분합니다. |
| [XX · PNG·SVG 내보내기](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xx-로드맵--pngsvg-내보내기 "PNG·SVG 내보내기 작업의 상태와 선행 조건 보기") | 18 | 11 | 5 | 1 | 1 | 후속 | 첫 설계 검토에서 내보내기는 선택 사항입니다. 편집기에서 미디어 교체 시 동작 손실을 확인합니다. |
| [XXI · 플러그인](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxi-로드맵--htmljavascriptrustwasm-플러그인 "플러그인 작업의 상태와 선행 조건 보기") | 23 | 10 | 9 | 3 | 1 | 후속 | 격리 작업을 보존합니다. 첫 편집 과업은 플러그인 없이 진행할 수 있어야 합니다. |
| [XXII · 플랫폼 변환](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxii-로드맵--단방향-플랫폼-코드-생성 "플랫폼 변환 작업의 상태와 선행 조건 보기") | 23 | 2 | 20 | 0 | 1 | 재사용 | 플랫폼별 지원 판정으로 동작 손실을 확인합니다. 전체 코드 생성은 후속입니다. |
| [XXIII · 병합 결과 편집](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxiii-로드맵--merge-composer "병합 결과 편집 작업의 상태와 선행 조건 보기") | 11 | 11 | 0 | 0 | 0 | 후속 | 선택적인 스냅샷 조합 기능을 Git 충돌 해결과 구분합니다. |
| [XXIV · CLI·Git 드라이버](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxiv-로드맵--headless-cli와-git-driver "CLI·Git 드라이버 작업의 상태와 선행 조건 보기") | 23 | 12 | 8 | 3 | 0 | 재사용 | CLI·MCP가 편집기와 같은 ID와 최종 속성값을 반환하는지 확인합니다. |
| [XXV · 이력 복원·진단](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxv-로드맵--세션-간-undo-복원과-무결성-진단-패널 "이력 복원·진단 작업의 상태와 선행 조건 보기") | 11 | 5 | 5 | 1 | 0 | 후속 | 복구와 문제 위치 탐색은 유지합니다. 앱 재시작 후 되돌리기 이력 복원은 후속입니다. |
| [XXVI · 고급 Git UI](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxvi-로드맵--고급-git-ui와-worktree-관리 "고급 Git UI 작업의 상태와 선행 조건 보기") | 14 | 11 | 0 | 3 | 0 | 후속 | 일반 Git 도구로 브랜치를 바꾸며 재로딩을 확인합니다. 전용 관리 화면은 후속입니다. |
| [XXVII · Windows ARM64](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxvii-로드맵--windows-arm64 "Windows ARM64 작업의 상태와 선행 조건 보기") | 6 | 0 | 0 | 0 | 6 | 보류 | Windows 지원을 재개할 때까지 차단 기록을 유지합니다. |
| [XXVIII · 파일 형식 공개](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxviii-로드맵--파일-포맷-공개-명세 "파일 형식 공개 작업의 상태와 선행 조건 보기") | 11 | 5 | 2 | 3 | 1 | 재사용 | 적합성 예제를 활용합니다. 공개 버전 동결은 별도로 결정합니다. |
| [XXIX · 앱 내 에이전트](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxix-로드맵--3계층-에이전트-도구와-내장-에이전트-패널 "앱 내 에이전트 작업의 상태와 선행 조건 보기") | 44 | 11 | 17 | 16 | 0 | 수정 | 첫 출시에서 선택·제안·승인·출처·되돌리기를 연결하고 외부 MCP와 같은 스킬로 검토합니다. API 키 처리는 별도로 결정합니다. |
| [XXX · 프로토타입·Context](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxx-로드맵--노드-기반-프로토타이핑과-component-context "프로토타입·Context 작업의 상태와 선행 조건 보기") | 41 | 5 | 29 | 7 | 0 | 재사용 | 평가 로직을 재사용하고 View를 넘는 경로에서 호출자·방문·결과를 추적합니다. |
| **합계** | **1,160** | **814** | **218** | **73** | **55** |  |  |

<a id="exceptions"></a>

## 과거 검증을 해석할 때의 예외

| 근거 | 판단 범위 |
| --- | --- |
| [V.10.7 · 텍스트 원본 전환](../task-reports/V.10.7.md "전환 범위와 기준 장비 실측의 공백 확인") | 텍스트 프로젝트에서 파생 청크를 Git으로 관리한다는 전제는 **폐기**합니다. [ADR-0122 · 로컬 캐시](../adr/ADR-0122-chunk-cache-out-of-git.md#decision "기존 배치 이전과 원본에서 캐시를 복구하는 절차")에 따라 청크만 원본으로 남은 옛 프로젝트는 보호합니다. 기준 장비 성능은 별도로 확인해야 합니다. |
| [XII.10.1 · 캔버스 도구 상태](../task-reports/XII.10.1.md "코어의 도구 전환 검증 범위") | [ADR-0098 · 셸 초기화](../adr/ADR-0098-shell-ui-reset.md#decision "유지한 코어와 제거한 화면 범위")에 따라 삭제한 화면 배치와 도구 메뉴를 새 UI의 지시로 쓰는 전제는 **폐기**합니다. 코어 결과는 보존합니다. 도구 열거형만으로 [현재 창](../../apps/macos/Stellar/AppDelegate.swift "현재 macOS 빈 창 구현")에 노출할 조작을 정하지 않습니다. |
| [XIII.5.6 · 에셋 정리](../task-reports/XIII.5.6.md "에셋 정리 시 보존할 내용을 판정하는 방법") | 콘텐츠 정리 기능은 **재사용**합니다. 보존 대상을 판정할 때 카탈로그와 복구 가능한 기록을 포함합니다. 마지막 배치를 지운 뒤에도 반입한 에셋을 사용할 수 있어야 합니다. |
| [XV.5.1 · 라이브러리 스냅샷](../task-reports/XV.5.1.md "버전별 리소스 색인의 지원 범위") | 공개 리소스 범위를 **수정**합니다. [현재 키](../../crates/dependencies/src/library_snapshot.rs "컴포넌트와 토큰 계열의 리소스 종류")는 컴포넌트와 토큰 계열을 식별합니다. [공개 목록 생성기](../../crates/project/src/library_exports.rs "공개 항목에 담긴 참조 목록 확인")는 참조 목록을 비워 둡니다. 호출자를 갱신하기 전에 패키지의 Flow가 의존하는 정의를 확인해야 합니다. |
| [XVI.11.8 · 초기 빌드 기능 목록](../task-reports/XVI.11.8.md "이전 비노출 검사 범위")과 [XXIX.3.1 · 앱 내 에이전트 편집](../task-reports/XXIX.3.1.md "엔진 구현과 남은 셸 연결 범위") | [기준 버전의 빌드 설정](../release/initial-release-features.yaml "MCP와 에이전트의 비노출 설정")은 두 기능을 꺼 둡니다. 이 검사를 통과해도 [첫 출시 요건](acceptance.ko.md#policy "앱 내 에이전트·외부 MCP·스킬 제공 조건")을 충족하지 못합니다. 기존 검증 기록을 보존하고 별도 작업에서 기능 목록·검사·번들·사용 근거를 함께 갱신합니다. |
| [XXVIII.3.1 · 공개 버전 동결](../task-reports/XXVIII.3.1-blocked.md "안정판 형식 결정을 보류한 사유") | 파일 형식 동결은 **보류**합니다. [공개 조건](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.md#35-파일-포맷-공개-로드맵 "안정된 공개 형식에 필요한 조건")을 따르면서 읽을 수 있는 예제와 호환성 규칙 작업을 이어갑니다. |
| [ADR-0006 · Windows 지원 보류](../adr/ADR-0006-windows-support-deferred.md#decision "플랫폼별 검증 근거와 macOS 작업 범위") | 전 단계에서 Windows 전용 작업을 **보류**하고 코어의 플랫폼 중립성을 유지합니다. 공통 작업은 확인한 플랫폼과 근거의 한계를 기록합니다. 차단 사유는 작업별 보고서에서 확인합니다. |

<a id="new"></a>

## 신규로 추적할 작업

각 행은 제품 목표와 관련 있는 기존 기술 작업, 확인 절차를 연결합니다. 작업을 배정할 때는 [계획 변경 규칙](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#3-계획-변경-규칙 "착수한 항목 보존과 요구사항 변경 시 새 작업 추가")을 따릅니다. 기존 작업이 일부를 충족하면 보고서를 연결하고 부족한 부분만 범위에 넣습니다. 과거 결과는 보존하며 신규 구현 작업에는 별도 WBS ID를 부여합니다. 이 표는 원장 상태를 변경하지 않습니다.

| 제품 목표 | 기존 작업 중 먼저 살펴볼 곳 | 추가할 동작이나 근거 | 확인 절차 |
| --- | --- | --- | --- |
| [1A. 설계 규격 초안](../design/product-plan.ko.md#task-1a "Flow의 정의, 호출과 결과를 정리합니다") | [VI.1 · View 식별](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#vi1-문서페이지view-정의 "View 식별 작업의 상태와 선행 조건 보기") | 가입과 계정 복구에서 기대하는 경로를 각각 적습니다. 호출·인계의 결과 수신자, 미정인 선택과 끊긴 참조를 구별합니다. | [호출별 복귀](engine.ko.md#task-1a "호출별 복귀 검토 절차와 필요한 근거 보기") |
| [1B. 미통합 코드 대조](../design/product-plan.ko.md#task-1b "남아 있는 네 브랜치의 변경 범위를 대조합니다") | [V.10 · 텍스트 전환](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#v10-의미-단위-텍스트-원본-전환-adr-0059 "텍스트 전환 작업의 상태와 선행 조건 보기") | 미통합 변경별로 동일 기준 버전의 원본·복구·조회 결과를 비교해 채택 범위를 정합니다. | [미통합 변경 비교](engine.ko.md#task-1b "미통합 변경 비교 검토 절차와 필요한 근거 보기") |
| [1C. 현행 형식의 호환성 기준](../design/product-plan.ko.md#task-1c "컴포넌트의 파일 판독과 도구별 조회 차이를 확인합니다") | [XXIV.4 · 파일 조회](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxiv4-l1-확장과-실행-이름 "파일 조회 작업의 상태와 선행 조건 보기") | 텍스트·이미지·인스턴스를 함께 넣은 컴포넌트에서 자식 누락이나 조회 값 차이를 재현합니다. | [혼합 컴포넌트](engine.ko.md#task-1c "혼합 컴포넌트 검토 절차와 필요한 근거 보기") |
| [1D. 측정 기준 정리](../design/product-plan.ko.md#task-1d "같은 조건에서 성능을 비교할 방법을 정합니다") | [XVI.1 · 입력 계측](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xvi1-t0t5-성능-계측 "입력 계측 작업의 상태와 선행 조건 보기") | 코어 재생과 실제 앱 입력부터 GPU 제출·표시 예약까지의 측정을 분리하고 캐시 상태와 문서 규모를 기록합니다. | [측정 조건](engine.ko.md#task-1d "측정 조건 검토 절차와 필요한 근거 보기") |
| [2A. Flow 원본과 호환성](../design/product-plan.ko.md#task-2a "화면이 없는 Flow와 참조를 저장하고 다시 읽습니다") | [V.8 · 스키마 이전](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#v8-스키마-버전과-마이그레이션 "스키마 이전 작업의 상태와 선행 조건 보기") | 화면 없는 Flow를 옮겨도 Action과 처음 적은 기대가 유지되어야 합니다. 해석하지 못한 필수 정보의 덮어쓰기를 막습니다. | [재열기와 호환성](engine.ko.md#task-2a "재열기와 호환성 검토 절차와 필요한 근거 보기") |
| [2B. 경로 해석과 편집](../design/product-plan.ko.md#task-2b "호출과 방문을 구분해 원하는 분기만 편집합니다") | [IX.7 · View의 Variant](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#ix7-view-변수와-nullable-조합형-variant "View의 Variant 작업의 상태와 선행 조건 보기") | 호출·인계를 따라 보이는 Action과 반복 방문을 구합니다. 전파된 실패가 어디서 처리되는지 확인합니다. | [반복 방문](engine.ko.md#task-2b "반복 방문 검토 절차와 필요한 근거 보기") |
| [2C. 화면 결과 일치](../design/product-plan.ko.md#task-2c "레이아웃, 렌더링과 조회에서 같은 값을 확인합니다") | [XI.2 · 장면 갱신](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xi2-scene-증분-빌더 "장면 갱신 작업의 상태와 선행 조건 보기") | Variant를 바꾼 뒤 재정의와 슬롯의 최종 결과를 배치·렌더링·선택 판정에서 대조합니다. | [최종 값 대조](engine.ko.md#task-2c "최종 값 대조 검토 절차와 필요한 근거 보기") |
| [2D. 설계 탐색과 기계 인계](../design/product-plan.ko.md#task-2d "사용처와 변경 근거를 찾고 다른 도구에 전달합니다") | [XXIV.4 · 조회·변경](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxiv4-l1-확장과-실행-이름 "조회·변경 작업의 상태와 선행 조건 보기") | 원본만으로 호출자와 보존된 입력을 찾습니다. CLI·MCP 인계에서 같은 방문의 기대와 현재 경로를 별도로 설명합니다. | [결정 근거 추적](engine.ko.md#task-2d "결정 근거 추적 검토 절차와 필요한 근거 보기") |
| [2E. 변경·복구의 최소 단위](../design/product-plan.ko.md#task-2e "여러 파일에 걸친 한 편집을 함께 복구합니다") | [XIII.8 · 복구](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xiii8-복구-스냅샷-실행 "복구 작업의 상태와 선행 조건 보기") | 공용 Flow 분리 중 저장을 중단해도 화면·호출·기대를 캐시 없이 같은 시점으로 복구합니다. | [저장 중단](engine.ko.md#task-2e "저장 중단 검토 절차와 필요한 근거 보기") |
| [3A. 기본 편집](../design/product-plan.ko.md#task-3a "프로젝트를 열고 화면과 구성 요소를 편집합니다") | [XII.2 · 프로젝트 창](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xii2-네이티브-창과-프로젝트-세션 "프로젝트 창 작업의 상태와 선행 조건 보기") | 재설계한 앱에서 생성·편집·재열기를 연결하고 한글 입력과 키보드 이동을 포함합니다. | [생성과 편집](editor.ko.md#task-3a "생성과 편집 검토 절차와 필요한 근거 보기") |
| [3B. 세 모드 편집](../design/product-plan.ko.md#task-3b "세 모드에서 같은 설계 지점을 수정합니다") | [VII.4 · 이력 묶음](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#vii4-history-항목과-그룹화 "이력 묶음 작업의 상태와 선행 조건 보기") | 같은 과업의 Scenario를 겹쳐 공용 Flow를 분리합니다. 모드 전환 뒤 같은 방문을 찾고 분리를 한 번에 되돌립니다. | [모드 전환](editor.ko.md#task-3b "모드 전환 검토 절차와 필요한 근거 보기") |
| [3C. 경험 검토](../design/product-plan.ko.md#task-3c "성공, 취소와 만료 후 경험을 비교합니다") | [XXX.4 · 미리보기](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxx4-프리뷰 "미리보기 작업의 상태와 선행 조건 보기") | 원래 기대와 현재 결과에서 복귀 위치·포커스·보존한 입력이 처음 어긋나는 곳을 찾습니다. 대조만으로 파일은 바뀌지 않습니다. | [취소와 만료](editor.ko.md#task-3c "취소와 만료 검토 절차와 필요한 근거 보기") |
| [3D. 외부 편집과 이어서 작업](../design/product-plan.ko.md#task-3d "Git 변경을 확인하고 외부 수정 후 같은 지점에서 편집합니다") | [XIII.3 · 외부 변경](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xiii3-외부-변경-반영 "외부 변경 작업의 상태와 선행 조건 보기") | 연속 저장 후 마지막 유효한 외부 변경과 사용처를 보여 주고 로컬 편집과 선택을 유지합니다. | [외부 저장](editor.ko.md#task-3d "외부 저장 검토 절차와 필요한 근거 보기") |
| [4A. 값·에셋·토큰과 미디어](../design/product-plan.ko.md#task-4a "값, 에셋, 토큰의 사용과 미디어 교체를 구분합니다") | [XIII.5 · 에셋 저장](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xiii5-에셋-저장소 "에셋 저장 작업의 상태와 선행 조건 보기") | 마지막 배치를 지워도 반입한 에셋을 보존합니다. SVG를 PNG로 바꾸기 전에 영역별 동작 손실을 알립니다. | [미디어 교체](editor.ko.md#task-4a "미디어 교체 검토 절차와 필요한 근거 보기") |
| [4B. 프로젝트 패키지](../design/product-plan.ko.md#task-4b "공개 범위와 버전 변경의 영향을 확인합니다") | [XV.5 · 라이브러리 로드](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xv5-읽기-전용-library-로드 "라이브러리 로드 작업의 상태와 선행 조건 보기") | 공개 Flow·화면·에셋의 의존 관계를 따라가고 고정 버전을 갱신하기 전에 영향받는 호출자를 나열합니다. | [패키지 갱신](editor.ko.md#task-4b "패키지 갱신 검토 절차와 필요한 근거 보기") |
| [4C. Git과 외부 편집](../design/product-plan.ko.md#task-4c "분기를 독립적으로 병합하고 외부 변경을 반영합니다") | [XIV.10 · 의미 병합](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xiv10-3-way-semantic-merge-엔진 "의미 병합 작업의 상태와 선행 조건 보기") | 독립된 결과를 따로 스테이징하고 병합합니다. 같은 결과를 다르게 수정하면 충돌을 표시합니다. | [분기 병합](editor.ko.md#task-4c "분기 병합 검토 절차와 필요한 근거 보기") |
| [4D. 에이전트와 공동 작업](../design/product-plan.ko.md#task-4d "두 연결에서 조회·제안·승인·되돌리기 확인") | [XIX.2 · MCP 도구](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xix2-mcp-resources와-tools "조회와 편집 도구 범위") · [XXIX.3 · 승인·되돌리기](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxix3-ffi승인스레드채팅-조립 "앱 내 편집과 승인") · [XXIX.5 · 브리지 배포](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxix5-stellar-mcp-번들-배포 "번들 구성과 버전 호환성") | 첫 출시 후보에서 두 연결로 같은 방문을 검토합니다. [기능을 추가하거나 변경할 때](acceptance.ko.md#feature-updates "MCP 및 공통 스킬 갱신 범위") 해당 MCP 도구와 스킬 설명·예시를 함께 갱신하고 각 연결의 허용·거부 결과를 확인합니다. | [공통 작업 스킬 검토](editor.ko.md#task-4d "앱 내 에이전트와 외부 MCP의 권한과 결과 대조") |
