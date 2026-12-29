# PR별 검증 근거와 반영 범위

[English](coverage.md "Read how to record PR evidence in English") · **한국어** · [로드맵](README.ko.md#dependencies "과업별 선행 조건") · [작업표](weights.ko.md#selection "구현 PR에 배정할 결과 하나 고르기") · [검토 형식](#report "승인 전에 공유할 자료")

<a id="features"></a>

## 구현 작업

[개발 기준 94b7dce5](https://github.com/taeyoon0137/project-stellar/commit/94b7dce505b5859e0f3fb437467ee121daf576f5 "최초 검토 시점의 develop 커밋")에서 [기존 작업표](weights.ko.md#totals "과업별 상대적인 구현 범위")에 반영한 병합 PR은 없습니다. [기존 기술 기록](implementation.ko.md#coverage "기존 작업의 범위와 근거의 한계")에는 검증을 마친 코어 작업이 있습니다. 같은 입력과 결과를 확인할 수 있는 근거는 재사용합니다. 빈 프로젝트에서 여러 경로를 작성하고 공용 인증을 분리한 뒤 가입 취소 안내만 고쳐 다시 여는 첫 사용자 검토는 아직 남았습니다.

[develop · b5f375cd](https://github.com/taeyoon0137/project-stellar/commit/b5f375cd8464449a88f0bafe63105d75c0d3ee3f "초안 57개를 대조한 개발 기준")에서 출발한 [로컬 초안 57개 검토](draft-review.ko.md#summary "개별 초안에서 유지할 구현과 재작업 사유") 결과는 **유지 후보 24개, 재작업 33개**입니다. 이 수치는 검토한 초안 수입니다. 사용자 과업의 검증 결과와 `develop`에 반영한 점수는 아래에서 별도로 추적합니다.

PR을 열기 전에는 브랜치와 검토 커밋으로 변경을 식별합니다. PR이 생기면 아래에 연결하고 보완한 근거는 같은 행에 갱신합니다. 작업 ID를 배정하기 전에는 이 표와 `origin/develop`의 결정 기록에서 이미 맡은 PR이 있는지 확인합니다.

| 작업표 행 | PR과 비교 기준 | 확인한 근거와 한계 | 다음 통과 조건 | 반영 점수 |
| --- | --- | --- | --- | ---: |
| 최초 기준에서 반영된 구현 PR 없음 | — | [시작 시점의 근거](README.ko.md#baseline "개발 기준과 로컬 브랜치에서 확인한 범위") | [분리 전후의 기대 경로 대조](engine.ko.md#unit-s-flow-examples "저장을 평가하기 전에 공통 예제부터 준비") | 0 |
| [2A.1 · 화면 없는 Flow](engine.ko.md#unit-2a-1 "화면 없는 Flow") | `feat/screenless-flow-storage` · [a4785750](https://github.com/taeyoon0137/project-stellar/commit/a4785750ad95b8876045dfe41a283437490bbe9a "develop") | [로컬 검증](../task-reports/V.10.13.md "화면 없는 Flow · DEV-MAC") · 문서와 캐시 없이 두 호출자와 공통 정의를 다시 읽었습니다. 각 복귀 위치와 미정인 만료 안내를 보존했고, 이전 해시로 덮어쓰는 요청은 거부했습니다. | 남은 범위는 보고서에서 확인합니다. | 6 |
| [2A.2 · 참조 유지](engine.ko.md#unit-2a-2 "참조 유지") | `feat/stable-flow-references` · [8c9c26a3](https://github.com/taeyoon0137/project-stellar/commit/8c9c26a3ba8b52ca68751be17f96eaa7fd7152b9 "develop") | [로컬 검증](../task-reports/V.10.14.md "참조 유지 · DEV-MAC") · 공통 정의를 옮기고 이름을 바꿔도 두 호출자가 같은 정의를 찾았습니다. 대상 하나를 끊자 해당 호출에만 진단이 나왔습니다. | 남은 범위는 보고서에서 확인합니다. | 6 |
| [2A.3 · 버전 호환성](engine.ko.md#unit-2a-3 "버전 호환성") | `fix/guard-source-versions` · [55963cc0](https://github.com/taeyoon0137/project-stellar/commit/55963cc006b8ae41de95e1cb7a72e1c541bf4b80 "develop") | [로컬 검증](../task-reports/V.10.15.md "버전 호환성 · DEV-MAC") · 기존 프로젝트를 열 때 Flow를 만들지 않았습니다. 지원하지 않는 프로젝트와 Flow 버전은 원본을 덮어쓰지 않고 거부했습니다. | 남은 범위는 보고서에서 확인합니다. | 6 |
| [2A.4 · Action과 계약](engine.ko.md#unit-2a-4 "완료 조건과 검증") | [PR #88 · Action과 계약](https://github.com/taeyoon0137/project-stellar/pull/88 "Feat: Preserve Flow contracts and Action state changes") · [ec824456](https://github.com/taeyoon0137/project-stellar/commit/ec824456b45d45fdd8b543a2f559163506ed8a1c "develop 병합 결과") | 형식과 인계가 유지됐고 잘못된 조합은 원본을 바꾸지 않았습니다. | 편집기에서 계약을 저장하고 다시 엽니다. | 0 |
| [2A.5 · 기대 경로 보존](engine.ko.md#unit-2a-5 "완료 조건과 검증") | [PR #89 · 기대 경로 보존](https://github.com/taeyoon0137/project-stellar/pull/89 "Feat: Keep Scenario expectations independent of route changes") · [c6d71e66](https://github.com/taeyoon0137/project-stellar/commit/c6d71e668cd331ed84006ae82d66c10db2e185b7 "develop 병합 결과") | 다시 시도와 입력 유지 조건이 달라진 방문을 찾았고 기대는 그대로였습니다. | 편집기에서 분리한 뒤 두 호출자를 대조합니다. | 0 |
| [2B.1 · 결과 전달](engine.ko.md#unit-2b-1 "완료 조건과 검증") | [PR #90 · 결과 전달](https://github.com/taeyoon0137/project-stellar/pull/90 "Feat: Route outcomes across calls and handoffs") · [2b200e1e](https://github.com/taeyoon0137/project-stellar/commit/2b200e1e3fae639e7e21ce6add164a75e999b1fc "develop 병합 결과") | 반복 완료와 중첩 실패가 지정한 처리기에 전달됐습니다. | 편집기에서 같은 경로를 확인합니다. | 0 |
| [2B.2 · 방문 해석](engine.ko.md#unit-2b-2 "완료 조건과 검증") | [PR #91 · 방문 해석](https://github.com/taeyoon0137/project-stellar/pull/91 "Feat: Locate the source of a repeated visit") · [1caa9283](https://github.com/taeyoon0137/project-stellar/commit/1caa9283a1dabb96d6dff5c50718fc2719dc639f "develop 병합 결과") | CLI와 헤드리스 MCP가 같은 양식으로 돌아온 두 방문의 안내 위치를 구별했습니다. | 창에서 해당 방문을 선택해 대조합니다. | 0 |
| [2B.3 · 편집 범위](engine.ko.md#unit-2b-3 "완료 조건과 검증") | [PR #92 · 편집 범위](https://github.com/taeyoon0137/project-stellar/pull/92 "Feat: Choose the scope of a Flow visit edit") · [d2f32c7e](https://github.com/taeyoon0137/project-stellar/commit/d2f32c7e125f1c024888cd65843509dfe788c71c "develop 병합 결과") | 되돌리기로 원본이 복원됐고 오래된 수정 요청은 거부됐습니다. | 편집기의 되돌리기와 다시 실행을 확인합니다. | 0 |
| [2B.4 · 사용자 경로 해석](engine.ko.md#unit-2b-4 "완료 조건과 검증") | [PR #93 · 사용자 경로 해석](https://github.com/taeyoon0137/project-stellar/pull/93 "Feat: Overlay selected paths for one task") · [0173bd0f](https://github.com/taeyoon0137/project-stellar/commit/0173bd0fcf2c4e2132fa06194abfde67c1869ace "develop 병합 결과") | 선택 경로를 다섯 번 바꾼 결과가 매번 전체 계산과 일치했습니다. | 창에서 경로를 바꿀 때 표시 결과를 확인합니다. | 0 |
| [2C.1 · 값의 출처](engine.ko.md#unit-2c-1 "완료 조건과 검증") | [PR #101 · 값의 출처](https://github.com/taeyoon0137/project-stellar/pull/101 "Feat: Trace saved property values") · [88721a9a](https://github.com/taeyoon0137/project-stellar/commit/88721a9a5c05bc486c4132651f47973cd39467e9 "develop 병합 결과") | 40페이지에서 79행을 읽고 오래된 커서를 거부했습니다. | 편집기의 같은 선택과 대조합니다. | 0 |
| [2C.2 · 증분 배치](engine.ko.md#unit-2c-2 "완료 조건과 검증") | [PR #95 · 증분 배치](https://github.com/taeyoon0137/project-stellar/pull/95 "Feat: Recompute affected layout uses") · [c625dd46](https://github.com/taeyoon0137/project-stellar/commit/c625dd464ca909b5989236a4fc5982ffd7be69f8 "develop 병합 결과") | 슬롯 순서와 크기를 바꾼 뒤 형제 위치를 대조했습니다. | 크기별로 잘린 글과 줄바꿈을 대조합니다. | 0 |
| [2C.3 · 그리기와 선택](engine.ko.md#unit-2c-3 "완료 조건과 검증") | [PR #96 · 그리기와 선택](https://github.com/taeyoon0137/project-stellar/pull/96 "Feat: Keep selection aligned with visible content") · [d049343d](https://github.com/taeyoon0137/project-stellar/commit/d049343d99e3ab7174426e7c77f0556b65ba16aa "develop 병합 결과") | 이동과 숨김 뒤 선택 후보 순서 85건이 전체 계산과 일치했습니다. | 편집기에서 포인터로 확인합니다. | 0 |
| [2C.4 · 미리보기와 조회](engine.ko.md#unit-2c-4 "완료 조건과 검증") | [PR #102 · 미리보기와 조회](https://github.com/taeyoon0137/project-stellar/pull/102 "Feat: Share saved View projection across exports") · [5db81f11](https://github.com/taeyoon0137/project-stellar/commit/5db81f11682179d98940de42ed250d5f5443a9be "develop 병합 결과") | 한글을 그린 CLI와 MCP PNG가 같았고 SVG는 윤곽을 썼습니다. | 다른 내보내기 형식과 글꼴을 대조합니다. | 0 |
| [2C.5 · 큰 컨테이너 편집](engine.ko.md#unit-2c-5 "완료 조건과 검증") | [PR #97 · 큰 컨테이너 편집](https://github.com/taeyoon0137/project-stellar/pull/97 "Feat: Reuse translated subtrees during container edits") · [b56b5c9b](https://github.com/taeyoon0137/project-stellar/commit/b56b5c9b7bfa3db58d360510321aa065febd62c8 "develop 병합 결과") | 이동과 실행 취소 2,000프레임이 전체 계산과 일치했습니다. | 기준 장비에서 연속 이동을 측정합니다. | 0 |
| [2C.6 · Variant 전환](engine.ko.md#unit-2c-6 "완료 조건과 검증") | [PR #98 · Variant 전환](https://github.com/taeyoon0137/project-stellar/pull/98 "Feat: Reuse unaffected bindings across Variant changes") · [b50ac0c6](https://github.com/taeyoon0137/project-stellar/commit/b50ac0c6a81a47396283d519096921a7c2521f70 "develop 병합 결과") | 전환 1,000회가 전체 계산과 일치했습니다. | 기준 장비에서 측정합니다. | 0 |
| [2C.7 · Pan 렌더 그래프](engine.ko.md#unit-2c-7 "완료 조건과 검증") | [PR #99 · Pan 렌더 그래프](https://github.com/taeyoon0137/project-stellar/pull/99 "Feat: Reuse visible draws and Metal canvas geometry") · [2512b1c9](https://github.com/taeyoon0137/project-stellar/commit/2512b1c976dbf8c77963ab62347b6fb59350476b "develop 병합 결과") | 2,320프레임의 픽셀이 일치했지만 그래프와 GPU p99가 상한을 넘었습니다. | 두 상한을 충족하고 실제 입력을 측정합니다. | 0 |
| [2D.2 · 정의와 사용처](engine.ko.md#unit-2d-2 "완료 조건과 검증") | [PR #94 · 정의와 사용처](https://github.com/taeyoon0137/project-stellar/pull/94 "Fix: Locate broken overrides in nested components") · [2b84ff1d](https://github.com/taeyoon0137/project-stellar/commit/2b84ff1dabdb793b9b3dc6d145b9fc75d340930b "develop 병합 결과") | 유효하지 않은 재정의의 위치를 찾았고 편집과 내보내기는 거부됐습니다. | 다른 재정의 실패 사례를 확인합니다. | 0 |

위 표에서 병합한 변경은 각 PR의 검증 범위에 한정됩니다. 선행 조건과 실제 편집기 검증이 남은 행은 제품 점수에 포함하지 않습니다.

<a id="support"></a>

## 지원 작업

새로운 지원 결정마다 고유한 `S-` ID 하나를 씁니다. 문서·조사·개발 절차에는 제품 점수를 부여하지 않습니다. 예를 들어 [이번 로드맵 정의](#plan "작업표 전체를 검토하는 문서 변경")는 표 전체를 한 번에 검토합니다.

- [S-storage-review · 브랜치 대조](engine.ko.md#unit-s-storage-review "완료 조건과 검증") · [PR #86 · 브랜치 대조](https://github.com/taeyoon0137/project-stellar/pull/86 "Docs: Compare storage changes with the current implementation") · [e6aa8c1f](https://github.com/taeyoon0137/project-stellar/commit/e6aa8c1f1672eca0537f7fe463a3d94c0f58815f "develop 병합 결과")
- [S-reader-audit · 판독기 대조](engine.ko.md#unit-s-reader-audit "완료 조건과 검증") · [PR #87 · 판독기 대조](https://github.com/taeyoon0137/project-stellar/pull/87 "Docs: Record component reader parity across saved revisions") · [1ebc2cdf](https://github.com/taeyoon0137/project-stellar/commit/1ebc2cdfe57c3d7c7d76f02992338d1bba173cf8 "develop 병합 결과")
- [S-measurement · 측정 계획](engine.ko.md#unit-s-measurement "완료 조건과 검증") · [PR #100 · 측정 계획](https://github.com/taeyoon0137/project-stellar/pull/100 "Feat: Measure replay stages and compare frames") · [487fd66c](https://github.com/taeyoon0137/project-stellar/commit/487fd66c5840917be108620f5a47834c5ced41ff "develop 병합 결과")

<a id="plan"></a>

[S-product-roadmap · 제품 로드맵과 완료 기준](README.ko.md#scope "검토 대상인 문서의 전체 범위")에서는 첫 출시 에이전트 요건을 포함해 작업 단위, 추정치와 검토 절차를 정합니다. [현재 출시 설정과 검사기](acceptance.ko.md#release-gap "출시 전에 바꿀 기존 조건과 필요한 검증")는 구현과 함께 바꿔야 합니다.

[PR #7 · 제품 로드맵 기준](https://github.com/taeyoon0137/project-stellar/pull/7 "승인된 작업표와 검토 방식")은 [develop · b5f375cd](https://github.com/taeyoon0137/project-stellar/commit/b5f375cd8464449a88f0bafe63105d75c0d3ee3f "초안 57개를 대조한 개발 기준")에 반영됐습니다.

<a id="design-process"></a>

**[S-design-process · 경험 설계 순서와 기존 초안 재검토](README.ko.md#first "설계 경로 발견부터 사용자 검토까지")**는 승인된 문서 개정입니다. [설계 원칙](../design/flow.ko.md#design-process "세 모드에서 같은 원본 편집"), [첫 사용자 검토](acceptance.ko.md#first-use "기대와 실제 비교"), [로컬 초안 57개 검토](draft-review.ko.md#summary "개별 초안에서 유지할 구현과 재작업 사유")와 [작업표 변경](weights.ko.md#revision "새로 필요한 결과와 배점")을 함께 반영했습니다. 이 결정은 개별 구현의 승인이나 배점 반영을 포함하지 않습니다.

아래 결정은 ID를 도입하기 전에 병합했습니다. 당시 기록을 유지합니다.

| 기존 PR | develop의 커밋 | 근거가 보장하는 범위 |
| --- | --- | --- |
| [PR #1 · 원본 파일과 캐시](https://github.com/taeyoon0137/project-stellar/pull/1 "Docs: Distinguish project sources from the local chunk cache") | [병합 8b1916fd](https://github.com/taeyoon0137/project-stellar/commit/8b1916fd2f62ece4529a4af00eb8915b6e8a7a33 "변경 내역과 검증 근거") | Git에서 관리할 파일을 정했습니다. 저장과 재열기 동작은 별도 검증이 필요합니다. |
| [PR #2 · 경험 설계 모델](https://github.com/taeyoon0137/project-stellar/pull/2 "Docs: Define product experience design around a shared Flow") | [병합 792abd3d](https://github.com/taeyoon0137/project-stellar/commit/792abd3da1426820d487e9989a109135ed197a32 "변경 내역과 검증 근거") | 세 모드가 공유하는 Flow를 정의했습니다. 같은 방문의 편집은 미검증입니다. |
| [PR #3 · 한·영 공개 문서](https://github.com/taeyoon0137/project-stellar/pull/3 "Docs: Publish English references alongside Korean editions") | [병합 ea2af802](https://github.com/taeyoon0137/project-stellar/commit/ea2af802a0e4661fa021e538f251cb7a456663a5 "변경 내역과 검증 근거") | 두 언어의 문서를 연결하고 프로젝트 안내를 다시 생성했습니다. |
| [PR #4 · 사용자 과업](https://github.com/taeyoon0137/project-stellar/pull/4 "Docs: Assess editor readiness through user journeys") | [병합 f038ab40](https://github.com/taeyoon0137/project-stellar/commit/f038ab40ee113270000c7d43ec2d891601fbdfa1 "변경 내역과 검증 근거") | 가입과 복구의 완료 기준을 정했습니다. 앱에서 두 경로를 실행하지 않았습니다. |
| [PR #5 · PR별 의사결정](https://github.com/taeyoon0137/project-stellar/pull/5 "Chore: Record one decision per pull request") | [병합 0591946e](https://github.com/taeyoon0137/project-stellar/commit/0591946eab9e62e11aaade379d3d6c0e6e58f160 "변경 내역과 검증 근거") | 결정과 이유, 검증을 기록하고 기존 기술 근거 요건을 유지했습니다. |
| [PR #6 · 개발 흐름](https://github.com/taeyoon0137/project-stellar/pull/6 "Chore: Use develop as the base for reviewed work") | [병합 94b7dce5](https://github.com/taeyoon0137/project-stellar/commit/94b7dce505b5859e0f3fb437467ee121daf576f5 "변경 내역과 검증 근거") | 작업 브랜치에서 검토한 변경을 develop에 squash 병합하는 절차를 정했습니다. |

<a id="report"></a>

## PR별 보고 방법

[영문 PR 양식](../../.github/pull_request_template.md "결정·이유·검증 기록 위치")을 채우고 PR을 열기 전에 소유자에게 국문으로 요약해 공유합니다.

- **Decision** · 첫 문단에 `Roadmap: <ID>` 한 줄만 적고 한 줄을 비웁니다. 이름이 있는 작업 링크, 완료 조건, 선행 작업과 직전 버전에서 달라진 점을 적습니다. 스택이면 직전 부모와 비교합니다.
- **Why** · 이전에 할 수 없었던 일과 이번 변경을 함께 검토할 이유, 범위 밖에 남겨 둔 일을 설명합니다.
- **Verification** · 기준·작업 커밋, 변경 내역, 환경, 기대 결과와 관찰 결과, 거부·복구 경로, 한계와 다음 통과 조건을 적습니다. 사용자 기능은 [에이전트 지원 범위](acceptance.ko.md#feature-updates "영향받는 권한·도구·스킬 검토")를 확인합니다. WBS 작업은 Verification에 [기술 검증 근거](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#12-원자적-작업-패키지-규칙 "WBS 표기 하나, 검증 환경과 해당 보고서")도 구분해 남깁니다.

[기준 버전과 단계별 비중](weights.ko.md#credit "산정한 작업 범위와 실제 반영분 구분") 옆에 실제 반영분을 표시합니다. 두 언어판에 PR과 검증한 버전을 기록합니다. squash 병합 후 `origin/develop`에서 제목과 결정을 대조합니다. 다음 근거 갱신 때 PR 링크와 병합 커밋을 연결합니다. 체크 표시만으로는 점수를 부여하지 않습니다.
