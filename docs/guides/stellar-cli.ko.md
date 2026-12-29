# `stellar` 명령 사용 안내

[English](stellar-cli.md "Stellar CLI 사용 안내 영문판") · **한국어**

이 문서는 headless 명령 `stellar`(package `stellar-cli`, `tools/stellar-cli`)의 현재 동작과 계획을
설명합니다. 기존 `inspect` 실행 예시는 [커밋 `993d7d0`](https://github.com/taeyoon0137/project-stellar/commit/993d7d0603b6ce857fec9d0032295dfe247bf95a "inspect 예시의 기준 커밋") 기준이며, 현재 명령 목록과
고정 Frame HTML+CSS 경로는 코드 기준입니다. 계획은
[ADR-0005 도구 계층](../adr/ADR-0005-agent-tool-layers.md "CLI와 MCP, 내장 에이전트의 역할")과 [구현 계획서 Phase XXIV](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxiv-로드맵--headless-cli와-git-driver "앱 없는 CLI와 Git 드라이버의 구현 작업")에서 옮긴 내용입니다.
두 부분을 섞지 않았습니다. 문서와 코드가 다르면 코드가 기준입니다.

## 목차

- [요약](#요약 "앱 없이 프로젝트를 읽고 쓰는 명령")
- [빌드와 실행](#빌드와-실행 "실행 파일을 빌드하고 호출하는 방법")
- [명령](#명령 "지원 명령, 인자와 별칭")
- [Target Profile·Context·Binding 편집](#target-profilecontextbinding-편집 "Target Profile과 Context, Binding의 명령과 식 입력")
- [신뢰된 프로젝트를 MCP로 읽기](#신뢰된-프로젝트를-mcp로-읽기 "신뢰된 프로젝트에서 MCP로 조회하는 절차")
- [지정 View의 고정 Frame HTML+CSS](#지정-view의-고정-frame-htmlcss "고정 Frame의 웹 내보내기 예시")
- [이미지 렌더와 내보내기 명령](#이미지-렌더와-내보내기-명령 "PNG·SVG 렌더링과 생성 코드 저장")
- [출력 계약](#출력-계약 "표준 출력과 오류, JSON 응답 구조")
- [종료 코드](#종료-코드 "명령 종료 상태와 숫자 코드")
- [inspect 오류 분류](#inspect-오류-분류 "프로젝트 검사 실패의 코드와 원인")
- [실행 예시](#실행-예시 "예제 프로젝트와 명령별 출력")
- [스크립트에서 쓰는 법](#스크립트에서-쓰는-법 "스크립트에서 JSON 응답을 읽는 방법")
- [계획: ADR-0005 L1](#계획-adr-0005-l1 "CLI의 역할과 향후 작업 범위")
- [관련 코드와 문서](#관련-코드와-문서 "구현 파일과 명령 설계 자료")

## 요약

- `stellar`는 [ADR-0005 도구 계층](../adr/ADR-0005-agent-tool-layers.md#1-3계층-구조와-의존-방향 "CLI와 MCP, 내장 에이전트의 역할")의 L1 도구입니다. AI와 무관한 headless 파일 도구이고, 실행 중인 앱 없이
  core crate로 프로젝트 파일을 직접 다룹니다.
- Cargo package와 library 이름은 `stellar-cli`이고, 실행 파일 이름만 `stellar`입니다
  (`tools/stellar-cli/Cargo.toml`의 `[[bin]] name = "stellar"`).
- 현재 명령은 아래 표와 `stellar --help`에서 확인합니다. `export-web`은 지정 View의 고정 Free Frame·
  Fragment·Rectangle의 HTML+CSS를 읽기 전용으로 만듭니다.
  다음 명령은 파일을 쓸 수 있습니다. `apply`, `migrate`, `flow-source`의 `put`·`notice`, `check`를 뺀 `component-source`, `text-source`의 `export`·`export-project`·`adopt`,
  `css paste`, `style-defaults set`, `git`의 `stage`·`unstage`·`commit`, `library`, `cache`, `assets`, `diagnostics`의 `export`·`consent`·`enqueue`,
  `merge-driver`, 그리고 출력 경로(`--output`, `--out-dir`)를 지정한 명령입니다.
  저장된 프로젝트를 여는 명령은 읽기 전용이어도 중단된 저장을 먼저 복구합니다.
- 앱 없이 동작하며 [직접 의존성](../../tools/stellar-cli/Cargo.toml "CLI 패키지의 빌드 설정과 의존성")은 내부 crate인 `stellar-ops`와 `stellar-diagnostics`입니다.
- 명령이 실행되면 stdout에는 결과 JSON 한 줄(schema `stellar-cli/result` v1)만, stderr에는 사람이
  읽는 진단만 씁니다. 텍스트 출력은 도움말뿐이고, 사용법 오류는 stderr에만 씁니다.

## 빌드와 실행

```sh
# 실행 파일 target/debug/stellar를 만듭니다.
cargo build -p stellar-cli

# 빌드와 실행을 한 번에 합니다.
cargo run -q -p stellar-cli -- --help
```

- 저장소 밖 디렉터리에서 실행하려면 `cargo run -q --manifest-path <저장소>/Cargo.toml -p stellar-cli -- <명령>`처럼
  workspace manifest를 지정하거나, 빌드된 `target/debug/stellar`를 직접 실행합니다.
- macOS 셸에 [명령 설치 로직](../../apps/macos/Stellar/StellarCommandInstaller.swift "macOS가 명령을 설치하는 코드")이 있습니다. 아래 예시는 `stellar`가 PATH에 있다고 가정합니다. [배포와 설치](#배포와-설치 "macOS 번들 배포와 명령 설치 계획")를 참고하세요.
- 인자는 UTF-8이어야 합니다. UTF-8이 아닌 인자는 panic 없이 사용법 오류(64)로 끝납니다.
- 도움말은 환경 변수를 모두 지우고(HOME, PATH, DISPLAY, TMPDIR 없음) 빈 작업 디렉터리와 닫힌 stdin으로 실행해도
  성공합니다.

## 명령

형식은 `stellar <명령> [인자]`입니다. 첫 인자가 명령이고, 전역 옵션은 없습니다.
명령별 옵션은 `stellar --help`에 표시합니다.

| 명령 | 같은 뜻의 인자 | 인자 | 출력 |
|---|---|---|---|
| `help` | `--help`, `-h` | 없음 | stdout에 텍스트 도움말, 종료 코드 0 |
| `version` | `--version`, `-V` | 없음 | stdout에 결과 JSON |
| `inspect` | 없음 | `<경로> [--structure]` | 프로젝트 검사, 구조·revision |
| `query` | 없음 | `<경로> <대상>`, `<design 폴더> --source-span <node id>` | project·tree·node·tokens·components, component ID별 정의와 [컴포넌트 사용처](#component-uses "컴포넌트 사용처 찾기") 조회. `--source-span`은 [node의 원본 줄 찾기](#query-source-span "텍스트 원본에서 node의 파일과 줄 범위") |
| `validate` | 없음 | `<경로>` | 저장 문서 검증 |
| `diagnose` | 없음 | `<경로> [--kind <종류>]... [--severity info\|warning\|error] [--document <id>\|--project] [--source <id>] [--limit <n>] [--cursor <c>]` | 종류·최소 심각도·문서·source로 거른 무결성 진단 한 페이지. 진단이 있어도 종료 코드는 0 |
| `semantic-diff` | 없음 | `<base> <target>` | 의미 차이와 [Flow 변경](#flow-changes "Flow 변경의 필드와 오류") |
| `semantic-merge` | 없음 | `<base> <ours> <theirs>` | 메모리 내 merge·conflict |
| `migrate` | 없음 | `<경로> [--check]` | 스키마 migration 또는 판정 |
| `diff-summary` | 없음 | `<base> <target> [--output <파일>] [--include-content]` | 요약 artifact와 [Flow 변경](#flow-changes "Flow 변경의 필드와 오류") |
| `ci` | 없음 | `<경로>` | lockfile·문서·migration 검사 |
| `apply` | 없음 | `<경로> <입력 파일 또는 -> [--dry-run]` | transaction 검증·저장 또는 diff |
| `css` | 없음 | `copy <경로> <문서 id> <node id>`, `paste <경로> <문서 id> <node id,…> <입력 파일 또는 -> [--dry-run]` | node 속성을 CSS longhand 선언으로 복사하거나 선언을 한 transaction으로 붙여넣기. 받지 못한 선언은 이유와 함께 건너뜀 |
| `style-defaults` | 없음 | `list <경로>`, `show <경로> [<세트>]`, `set <경로> <세트> [--base <revision>] [--dry-run]`, `resolve <경로> <문서 id> <node id>` | 기본값 세트 목록·값 조회, `stellar.yaml`의 활성 세트 변경, node layout 값의 출처 조회 |
| `context` | 없음 | `<경로> <문서 id> [--node <node id> [--instances <id,…>]]` | Component Context 선언과 진단. `--node`를 주면 그 node에서 해석한 값도 출력 |
| `guides` | 없음 | `<경로> <문서 id> [--node <Frame id>]` | Frame 가이드·레이아웃 그리드와 View 변수·Variant. `--node`는 Frame 하나만 출력 |
| `flow-source` | 없음 | `list <project>`, `show <project> <id>`, `compare <project> <id> <scenario> [visit]`, `compare <project> <id> <scenario>,<scenario>[,...]`, `edit-visit <project> <flow> <scenario> <visit> <revision> <scope> <text>`, `notice <project> <caller> <hash> <call> <outcome> <text>`, `put <project> <source> [expected-hash]` | [화면 없이 Flow 저장과 조회](#flow-source "기존 정의의 해시와 미정 상태") |
| `component-source` | 없음 | `create <폴더> <이름> <id> <root-id>`, `check <폴더>`, `resize <파일> <원본 hash> <너비> <높이>`, `set-fill <파일> <원본 hash> none \| <srgb\|display-p3> <r> <g> <b> <a>`, `add-frame <파일> <원본 hash> <parent-id> <새-id> <이름> <너비> <높이>`, `delete <파일> <원본 hash>` | 컴포넌트별 파일 생성·라이브러리 재조립·root Frame 크기 수정·root Frame 채우기 수정·중첩 Free Frame 추가·정의와 그 interface 파일 삭제. [컴포넌트 원본 형식](../spec/component-source-v1.md "컴포넌트 파일의 구조와 편집 규칙") |
| `text-source` | 없음 | `export <프로젝트> <새 파일>`, `check <파일>`, `export-project <프로젝트> <새 design 폴더>`, `check-project <design 폴더>`, `adopt <프로젝트>` | 단일 View 텍스트 원본 생성·읽기 전용 검사. [문법과 지원 범위](../spec/text-view-source-v1.md "단일 View 텍스트 형식과 제한"). `export-project`와 `check-project`는 프로젝트 전체의 다중 파일 원본에 같은 일을 함. `adopt`는 텍스트 원본이 없는 chunk 프로젝트를 `design/` 텍스트 원본으로 변환 |
| `git` | 없음 | `status <경로> [--cursor <c>] [--limit <n>]`, `stage\|unstage <경로> <대상>... [--with <대상>]...`, `commit <경로> -m <메시지>` | 신뢰한 프로젝트에서만 의미 단위 Git 상태 조회·stage·commit. 필수 동반 변경은 자동으로 넣지 않고 알림. push 없음 |
| `library` | 없음 | `add <경로> <이름> <repository> (--tag\|--branch\|--commit) <값> [--component <id>]...`, `update <경로> <이름> [(--tag\|--branch\|--commit) <값>] [--allow-orphans] [--dry-run]`, `fetch <경로>`, `import <경로> <이름> <component id>... [--remove]` | 외부 library 의존성 추가·갱신, lock의 library를 공용 cache에 받기, 외부 component 참조를 `stellar.yaml`에 저장 |
| `cache` | 없음 | `status <프로젝트>`, `rebuild [--discard-cache-edits] <프로젝트>`, `gc <프로젝트>`, `migrate [--convert] <프로젝트>`, `clean-journal <프로젝트> [--all \| <거래 ID>...]` | Git 밖 로컬 cache의 상태 조회·다시 만들기·정리, 옛 배치를 cache로 이동. `status`도 텍스트 원본이 있으면 옛 배치를 옮김. `migrate --convert`는 텍스트 원본이 없는 옛 chunk 프로젝트를 먼저 `design/` 텍스트 원본으로 변환하며, `--convert` 없는 `migrate`는 이런 프로젝트를 바꾸지 않고 거부. `clean-journal`은 보존한 저장 거래를 보여 주고, 지정한 것만 또는 `--all`이면 모두 삭제 |
| `assets` | 없음 | `gc <프로젝트> [--dry-run]`, `attributes <프로젝트>` | 참조 없는 이미지 record와 유예가 지난 에셋 파일 정리, 에셋의 줄 끝 변환을 끄는 `.gitattributes` 줄 추가 |
| `diagnostics` | 없음 | `preview`, `export --output <파일>`, `scan <파일>`, `consent [show\|grant\|decline\|revoke]`, `enqueue`, `schema`, 선택 `[--data-dir <디렉터리>] [--project <경로>]...` | 로컬 진단 미리 보기·내보내기·검사, 텔레메트리 동의 조회·변경, 동의한 경우 미리 보기를 대기열에 추가. `schema`는 옵션을 받지 않고, `scan`은 `--data-dir`를, `consent`는 `--project`를 거부. 네트워크 전송 없음 |
| `merge-driver` | 없음 | `<%O> <%A> <%B> <%P>`, `install <프로젝트>`, `resolve <프로젝트> [--resolve <번호>=<action>]... [--apply]` | Git merge driver로 실행, 신뢰한 프로젝트에 driver 등록, semantic conflict 조회·해결. driver가 semantic conflict를 찾으면 Git 밖 `.stellar/merge/`에 JSON 기록도 남기고, 나중에 같은 파일의 병합이 성공하면 지움. `resolve`는 `--apply`일 때만 쓰며 merge를 이어 가거나 commit하지 않음 |
| `export-web` | `export web` | `<경로> <문서 id> <View id> [--frame <Frame id>] [--variant <Variant id>]` | 고정 Free Frame·Rectangle HTML+CSS·revision·진단. `--frame`은 View 안 Frame 하나의 subtree만 투영 |
| `export-styles` | `export styles` | `<경로> <문서 id> <View id> [--frame <Frame id>] [--variant <Variant id>] [--target web\|react-native]` | layout 스타일. `web`은 CSS 규칙과 선언, `react-native`는 StyleSheet 모듈 |
| `render` | `export png`, `export svg` | `<경로> <문서 id> <View id> --output <파일> [--format png\|svg] [옵션]` | 저장 View를 PNG·SVG 파일로 저장. [이미지 렌더와 내보내기 명령](#이미지-렌더와-내보내기-명령 "렌더링 형식과 저장 옵션") |
| `export` | 없음 | `png\|svg\|web\|styles\|swiftui\|appkit\|compose <경로> <문서 id> <View id> [옵션]` | 내보내기 명령 체계. `--out-dir`로 생성 코드 파일 쓰기 |

명령이 없거나(`stellar`만 실행) 알 수 없는 명령이면 사용법 오류(64)입니다.

`library fetch`는 branch가 지워졌더라도 `stellar.lock.yaml`에 적힌 commit만 받습니다. 잠금과 `stellar.yaml`은 바꾸지 않습니다.
`stellar.yaml`의 의존성이 잠금과 다르면 `declaration-conflict`(1)를 돌려줍니다. 먼저 그 의존성에 `library update`를 실행합니다.
잠긴 hash와 다른 내용은 cache에 넣지 않습니다. 받지 못하면 주소를 바꾸거나 요청을 막을 수 있는 Git 설정의 이름을 오류에 적고, 이름 속 주소는 `*`로 가립니다.

<a id="query-source-span"></a>

저장된 화면의 속성이 왜 그 값인지 확인하려면 같은 문서·View·노드 ID로 기본 상태와 Variant를 비교합니다.

```sh
stellar query . values DOCUMENT_UUID VIEW_UUID NODE_UUID
stellar query . values DOCUMENT_UUID VIEW_UUID NODE_UUID --variant VARIANT_UUID
```

`rows`에서 속성 경로와 최종 값을 찾고, 토큰·바인딩·컴포넌트 정의·재정의의 출처를 확인합니다. 같은 정의가 여러 번 나타나면 `chain`으로 사용처를 구분합니다. `kind`가 `diagnostic`이면 변경이 적용되지 않은 이유와 원본 위치를 확인합니다. 위치를 확인할 수 없을 때는 줄 번호를 추측하지 않습니다.

앱 없이 실행한 MCP에서 `document.source_span`에 `node`만 주면 기존처럼 위치를 읽습니다. 값의 출처까지 읽을 때는 다음 인자를 사용합니다. ID를 실제 UUID로 바꾸고 기본 상태에서는 `variant`를 생략합니다.

```json
{"document":"DOCUMENT_UUID","view":"VIEW_UUID","node":"NODE_UUID","variant":"VARIANT_UUID","limit":20}
```

다음 페이지는 같은 인자에 `next_cursor` 값을 `cursor`로 추가해 요청합니다. 원본이 바뀌어 커서가 거부되면 첫 페이지부터 다시 읽습니다.

텍스트 원본에서 node가 적힌 위치를 찾으려면 프로젝트의 `design` 폴더와 node ID를 지정합니다.

```sh
stellar query /path/to/project/design --source-span NODE_UUID
```

`result`에는 `node`, `file`(`design` 폴더 기준 경로), `start_line`, `end_line`이 있습니다.
텍스트 원본에 그 node가 없으면 `source-span-not-found`(66)를 반환합니다.

`apply`의 `commands` 배열에는 Frame 크기를 JSON 숫자로 지정하는
`set-frame-size`(`node`, `width`, `height`)와 local 변환을 지정하는
`set-frame-transform`(`node`, `a`, `b`, `c`, `d`, `tx`, `ty`)를 넣을 수 있습니다.
`set-frame-transform`은 [IX.11.9 Frame 위치와 transform 분리](../task-reports/IX.11.9.md "위치와 변환 행렬을 분리하는 규칙") 이후 위치·`transform` longhand 명령으로 대체합니다.
한 축만 바꾸려면 `set-frame-width`(`node`, `width`) 또는 `set-frame-height`(`node`, `height`)를 사용합니다.
숫자는 모델의 `f32`로 변환하며 무한대가 되면 거부하고, `width`·`height`는 비음수여야 합니다. 변환은
`(x, y)`를 `(a*x + c*y + tx, b*x + d*y + ty)`로 보냅니다. Frame이 아닌 node에 적용하면 transaction 전체를 거부합니다.
Text 레이어 본문은 `replace-text`(`node`, Unicode scalar 정수 `start`와 `end`, 문자열 `text`)로 교체합니다.
같은 위치의 `start`·`end`는 삽입, 빈 `text`는 삭제이고, 잘못된 범위나 node 종류는 transaction 전체를 거부합니다.
프로젝트 컴포넌트는 `insert-component-instance`(`parent`, `component`, `source_hash`, `x`, `y`)로 배치합니다.
`component`와 `source_hash`는 `stellar query . components`가 보고한 정의 ID와 그 원본 파일의 hash입니다.
인스턴스는 `parent`의 마지막 자식이 되고, 위치 `(x, y)`는 부모 좌표계의 평행이동으로 저장됩니다.
적용할 때 정의가 없거나 원본 hash가 다르면 `component-source-changed`(65)로 거부하고 아무것도 쓰지 않습니다.
registry 속성 하나는 `set-property`(`node`, `property`, `value`)로 CSS 값 그대로 바꿉니다. `property`는 registry 이름
(`width`, `background-color`, `border-top-left-radius`) 또는 numeric key(`0x010a`)이고, `value`는 CSS 값 텍스트(`12px`,
`#ff0000`)입니다. `stellar css paste`와 같은 경로로 command가 되며, 받지 못한 값·속성은 이유 코드(`unsupported-unit`,
`not-applicable` 등)와 함께, 묶음 key(`0x0101` 등)는 `bundle-key-reference`와 함께 거부합니다. numeric key는 그 node의
속성이어야 합니다. Frame에 Shape의 `0x0301`(`width`)처럼 이름만 같은 다른 범위의 key를 보내면 `not-applicable`입니다.

`query node`의 `properties[].path`와 `semantic-diff`·`apply` 변경 항목의 `path`는 registry 이름(CSS longhand 또는
Stellar 이름)이고, `key`는 같은 경로의 numeric key(`0x0108`)입니다. registry에 없는 semantic 전용 key(`0xe001` 표시
여부 등)는 `path`도 numeric입니다.

잠긴 node는 앱과 같은 [D8 잠금 규칙](../adr/ADR-0070-inspector-css-property-surface.md#decision "잠긴 노드와 자손의 편집 제한")(잠긴 node·잠긴 조상 아래 수정 거부, 해제는 `set-locked`)으로 보호합니다.
root Frame·흐름 부모·숨긴 조상 처리는 앱과 다를 수 있습니다(아래 마지막 항목). 판정은 요청을 시작할 때의
문서와 적용 결과를 비교해 합니다.

- 자신이나 조상이 잠긴 node의 값(이름·표시·크기·변환·Text 본문·modifier 등)을 바꾸거나, 지우거나, 다른 부모로
  옮기는 command를 거부합니다. 잠기지 않은 node를 지워도 그 아래에 잠긴 node가 있으면 거부합니다.
- 잠긴 node나 잠긴 조상 아래 node를 새 부모로 하는 삽입(`insert-component-instance`, canonical `insert-node`·
  `duplicate-subtree` 등)과 이동(`move-node`)을 거부합니다.
- `set-locked`로 `locked`만 바꾸는 것은 조상이 잠기지 않은 node에만 허용합니다. 잠긴 조상 아래 node는 잠그거나 풀
  수 없습니다.
- 같은 요청에서 잠금을 풀고 그 node를 함께 바꾸는 것도 거부합니다. 해제(`set-locked`, `locked: false`)를 별도
  `apply`로 먼저 적용한 뒤 편집합니다.
- 어느 command가 걸려도 transaction 전체를 `rejected-command`(1)로 거부하고 아무것도 쓰지 않습니다. `--dry-run`도
  같은 판정을 합니다. 오류 message의 command 번호(`command #n`)는 잠금을 처음 어긴 command입니다.
- `component-source`의 잠금 거부(`resize`·`set-fill`의 잠긴 root, `add-frame`의 잠긴 부모·조상)는 같은 규칙이지만
  그 명령의 원본 오류 `text-source-invalid`(65)로 보고합니다. `apply`의 잠금 거부를 다른 command 거부와 같은 1로
  두는 것은 아래 계획 의미 표(1 = 거부된 command)를 따른 것입니다. 두 명령의 오류 코드를 하나로 맞출지는 종료
  코드 표를 소유한 [XXIV.1.2 종료 코드](../task-reports/XXIV.1.2.md "종료 코드와 JSON 출력 계약")에서 정합니다.
- 최초 잠금 정책은 네 곳의 판정 구현을 설명합니다. `apply`는 `stellar_ops::apply`의 결과 비교(`locked_change`), 앱 속성
  패널은 `stellar_commands::lock::NodeLock`, 캔버스는 runtime `editable_ancestry`, 앱 Layers·삭제·붙여넣기는 runtime
  검사를 씁니다. 위 [D8 잠금 규칙](../adr/ADR-0070-inspector-css-property-surface.md#decision "잠긴 노드와 자손의 편집 제한")은 같지만 root Frame·흐름 부모·숨긴 조상 처리는 서로 다릅니다. 예를 들어 root Frame의
  `locked` 토글은 `apply`와 속성 패널은 허용하고 Layers는 거부하므로, CLI로 잠근 root는 앱 Layers에서 풀 수
  없습니다. 캔버스는 숨긴 조상이나 흐름 부모 아래 node의 이동도 거부하지만 `apply`는 거부하지 않습니다.
  잠긴 자손을 가진 subtree의 복제(`duplicate-subtree`)는 앱의 ⌘D·Option 드래그와 같이 허용합니다([ADR-0070 결정 5 잠금 규칙](../adr/ADR-0070-inspector-css-property-surface.md#decision "잠긴 자손이 있는 경우 복제와 삭제의 차이")).
  판정을 하나로 모으는 일은 [UX.3.11 잠금 판정 통합](../adr/ADR-0070-inspector-css-property-surface.md#개정2026-11-18-ux311 "편집 권한을 공통 함수로 판정한 개정 기록")이고, user command validator 거부([XIX.4.3 잠금 검사](../task-reports/XIX.4.3.md "잠긴 하위 트리의 사용자 명령 검증"))도 그 판정을 씁니다.

<a id="flow-source"></a>

### 화면 없는 Flow

아직 화면이 없는 Stellar 프로젝트에서도 호출자가 정한 복귀 위치와 안내를 저장할 수 있습니다. 예를 들어 다음 가입 정의를 프로젝트 밖의 `signup.yaml`에 둡니다. `target`에는 공용 인증 Flow의 ID를 씁니다. 가상의 입력 이름만 사용합니다.

```yaml
format: stellar-flow
schema_version: "1"
id: 0195c530-3acd-7bc1-8414-c213f61cb952
name: 가입
feature: account
entry: joinForm
outcomes: {}
calls:
  - id: 0195c530-3acd-7bc1-8414-c213f61cb953
    at: joinForm
    target: 0195c530-3acd-7bc1-8414-c213f61cb951
    input: {purpose: signUp}
    on:
      verified: {to: joinNext}
      cancelled:
        to: joinForm
        retain: [alias]
        notice: 가입 인증을 취소했습니다
      expired:
        to: joinForm
        retain: [alias]
        notice: ""
        retry: same-call
```

```sh
stellar flow-source put . ../signup.yaml
stellar flow-source list .
stellar flow-source show . 0195c530-3acd-7bc1-8414-c213f61cb952
```

`put`은 새 ID를 만들 때만 해시를 생략합니다. 수정할 때는 `show`의 `result.hash` 전체를 마지막 인자로 붙입니다. 저장된 파일이 달라졌다면 쓰기를 거부합니다. `show`는 저장된 원본만 읽습니다. 앱에서 편집 중인 내용은 포함하지 않습니다.

- `put`은 Flow 하나만 쓰고 저장된 키 순서를 유지합니다. Git diff에는 고친 내용만 나옵니다. 바뀐 내용이 없으면 파일을 그대로 둡니다. 직접 서식을 바꾼 파일은 처음 고칠 때 표준 형식으로 다시 쓰고 주석은 남기지 않습니다.
- `screens`에 새로 넣거나 바꾼 화면은 저장된 프로젝트에 있어야 합니다. 전부터 끊겨 있던 연결은 다른 수정을 막지 않습니다.
- `outcomes`는 직접 내는 결과를 `completion` 또는 `failure`로 분류합니다. `cancelled`는 공통 실패입니다. 공용 정의에 직접 등록하지 않습니다.
- `on`의 `notice: ""`는 문구 미정입니다. `notice`를 생략하면 안내가 없습니다. `retry: same-call`은 재시도 시 같은 호출 위치를 가리킵니다.
- 인증 정의가 없으면 `issues`에 `missing-target`과 호출 ID가 남습니다. `not-directly-declared`는 그 정의와 아래에서 호출한 Flow 어디에서도 낼 수 없는 결과입니다.
- `design/flows/` 안에서 파일을 하위 폴더로 옮기거나 이름을 바꿔도 `id`는 유지합니다. `show`와 `put`의 `targets`는 직접 호출한 정의별로 현재 이름·파일·해시를 한 번씩 보여 줍니다. 참조가 끊기면 `issues`의 호출 ID와 `source_field`(`calls[0].target` 등)로 고칠 위치를 찾습니다. 인덱스는 0부터 시작합니다.
- headless MCP는 [저장된 Flow를 읽고 비교](#mcp-flows "MCP로 저장된 Flow 읽기")할 수 있습니다. 쓰기는 CLI에서만 합니다. 앱에 연결된 세션은 Flow를 읽거나 쓸 수 없습니다.
- [에이전트용 디자인 안내](../../skills/stellar-design/SKILL.ko.md "경로를 읽고 Scenario를 비교하며 디자인을 안전하게 바꾸는 방법")가 이 순서를 설명합니다. headless와 앱에 연결된 MCP 세션은 `initialize` 결과의 `instructions`로 같은 안내를 받습니다. 이 안내는 권한을 주지 않습니다.
- 다른 에이전트 도구에 안내를 주려면 macOS 앱에서 `Stellar → Agent Design Guide…`를 열고 `~/.claude/skills`나 `~/.agents/skills`를 고릅니다. 앱은 자신이 설치했고 아무도 고치지 않은 사본만 설치·갱신·제거합니다. 이전 사본은 휴지통으로 옮깁니다.

<a id="flow-contract"></a>

#### 인증 과정과 인계 대상 기록하기

위의 가입 Flow는 PASS를 호출합니다. PASS는 시트를 보여 준 뒤 별도 화면 없이 응답을 확인합니다. 인증 결과를 가입 Flow에 돌려주고, 같은 부모 아래에서 확인증 Flow를 시작할 수 있습니다. 아래 내용을 프로젝트의 상위 폴더에 `pass.yaml`로 저장하고 프로젝트에서 `stellar flow-source put . ../pass.yaml`을 실행합니다.

```yaml
format: stellar-flow
schema_version: "1"
id: 0195c530-3acd-7bc1-8414-c213f61cb951
name: PASS
feature: account
entry: 0195c530-3acd-7bc1-8414-c213f61cb971
inputs:
  purpose: {type: Purpose, description: 인증 목적}
outcomes:
  verified: {kind: completion, type: Confirmation}
  expired: {kind: failure, type: Expiry}
handoffs: [0195c530-3acd-7bc1-8414-c213f61cb975]
calls: []
actions:
  - id: 0195c530-3acd-7bc1-8414-c213f61cb971
    name: 인증 요청
    kind: view
    interaction: sheet
  - id: 0195c530-3acd-7bc1-8414-c213f61cb972
    name: 응답 확인
    kind: system
    interaction: network
    changes: {verification: checked}
routes:
  - id: 0195c530-3acd-7bc1-8414-c213f61cb973
    steps:
      - {action: 0195c530-3acd-7bc1-8414-c213f61cb971}
      - {action: 0195c530-3acd-7bc1-8414-c213f61cb972}
      - {handoff: 0195c530-3acd-7bc1-8414-c213f61cb975}
```

- `type`에 사용자가 제공하거나 받는 값의 형식을 짧은 이름으로 적습니다. 같은 실패 코드에 형식을 명시하면 Flow마다 같은 이름을 써야 합니다. 기존 `inputs`의 설명문과 `outcomes`의 `completion` 또는 `failure` 단일 값도 계속 읽습니다.
- 이 예에서 직접 실패는 `expired`뿐입니다. `cancelled`, `crash`와 중첩 호출에서 전파된 실패는 호출자의 `on`에서 처리합니다. 기존 원본에서 직접 선언한 `crash`는 읽을 수 있습니다. 저장하기 전에 `outcomes`에서 제거합니다.
- 선택 항목인 `interaction`에는 View Action이면 `screen`, `sheet`, `dialog`, System Action이면 `network`, `local`, `external`을 씁니다. `changes`에는 동작 후의 상태를 이름별로 적을 수 있습니다. 경로 비교는 확인 단계를 `events`에만 기록합니다. 실제로 실행하거나 보이는 방문을 추가하지 않습니다.
- `handoffs`에는 인계할 수 있는 후속 Flow의 ID를 적습니다. 빈 목록은 인계를 허용하지 않습니다. 생략하면 경로에 적힌 대상만 사용합니다. 경로의 마지막 `handoff` 단계에서 대상을 정합니다. 확인증 Flow를 만들기 전에는 `show`가 두 참조 위치에 `missing-target`을 표시합니다. PASS의 결과는 계속 원래 호출자가 받습니다.

<a id="flow-notice"></a>

#### 안내 문구 하나 고치기

`notice`는 호출 하나의 결과 하나에 표시할 안내만 바꿉니다. 호출하는 Flow의 ID와 `result.hash` 전체, 호출 ID, 결과 이름, 새 문구 순서로 적습니다.

```sh
stellar flow-source notice . 0195c530-3acd-7bc1-8414-c213f61cb952 <hash> \
  0195c530-3acd-7bc1-8414-c213f61cb953 cancelled "인증을 멈췄습니다. 이름은 그대로 있습니다."
```

- 다른 호출자, 같은 호출의 다른 결과, Scenario에 적은 기대는 바뀌지 않습니다.
- 결과에는 새 `hash`와 `undo_args`가 있습니다. `undo_args`는 `stellar` 뒤에 붙여 이전 문구로 되돌리는 인자입니다. 각각 별도의 인자로 넘깁니다. 그 사이 Flow가 바뀌었다면 되돌리지 않습니다.
- 빈 문구는 미정이라는 뜻입니다. `notice`가 없는 결과는 안내를 표시하지 않으므로 이 명령으로 고칠 수 없습니다. 처음 넣을 때는 `put`을 씁니다.

<a id="flow-compare"></a>

#### Scenario와 실제 경로 비교

Flow에는 Action과 이를 잇는 경로, 사용자가 겪어야 할 일을 적은 Scenario도 저장할 수 있습니다. `actions`, `routes`, `scenarios`, `inputs`는 모두 선택 항목입니다. Action이 있으면 `entry`, `at`, `to`에 Action ID를 씁니다.

```yaml
actions:
  - {id: 0195c530-3acd-7bc1-8414-c213f61cb960, name: 가입 화면, kind: view}
routes:
  - id: 0195c530-3acd-7bc1-8414-c213f61cb961
    steps: [{action: 0195c530-3acd-7bc1-8414-c213f61cb960}]
scenarios:
  - id: 0195c530-3acd-7bc1-8414-c213f61cb962
    name: 가입 화면 열기
    task: 가입하기
    route: 0195c530-3acd-7bc1-8414-c213f61cb961
    expected: [{action: 0195c530-3acd-7bc1-8414-c213f61cb960}]
```

```sh
stellar flow-source compare . 0195c530-3acd-7bc1-8414-c213f61cb952 0195c530-3acd-7bc1-8414-c213f61cb962
```

- 경로의 단계는 Action, 중간 완료인 `complete`, `outcome`을 정한 호출, 다른 Flow로 넘기는 마지막 `handoff` 중 하나입니다. 대상 Flow의 Action이 둘 이상이면 호출과 인계에 대상의 `route`를 적습니다.
- Scenario의 `task`에 과업을 적으면 Flow 이름이 바뀌어도 유지됩니다. 생략하면 Flow 이름을 사용합니다. `task_pointer`에서 어느 값을 읽었는지 확인합니다.
- 같은 화면으로 돌아올 때는 `expected`에 같은 Action을 한 번 더 적습니다. 예를 들어 두 번째 방문에 `retain: [alias]`와 `retry: same-call`을 적으면 별칭 유지와 같은 호출의 재시도를 확인합니다. 재시도를 막으려면 `retry: none`을 기대값으로 적습니다. 생략하면 재시도 여부는 비교하지 않습니다. 설계 의도가 바뀔 때만 기대값을 고칩니다.
- `expected`는 Scenario에 적은 기대이며 경로가 바뀌어도 그대로입니다. `actual`에는 반복 방문을 포함해 경로에서 보이는 Action이 모두 나옵니다. `events`에는 호출, 인계, 전파된 실패와 System Action이 나옵니다. 실제로 실행하는 것은 없습니다.
- `status`는 `match`, `different`, `undecided`, `unresolved` 중 하나입니다. `different`는 `first_difference`부터, `unresolved`는 `problem`부터 봅니다. 기대가 비었거나 안내 문구가 빈 값이면 미정입니다.
- 주소를 제출한 뒤 같은 실행에서 수정하려면 호출된 Flow의 두 주소 방문 사이에 `{complete: submitted, value: original}`을 넣습니다. 호출 단계에 `outcome: submitted`와 `value: corrected`를 적습니다. `submitted`를 완료로 선언하고 호출의 `on`에 처리기를 둡니다. 중간 완료는 마지막 단계에 올 수 없습니다.
- 인계할 때 원래 호출자는 먼저 이전 Flow의 완료를 받습니다. 후속 Flow를 열린 채로 두려면 `handoff` 단계에서 `outcome`을 생략합니다. 후속 완료를 전달하려면 그 단계에 `outcome: verified`와 `forward: verified`를 적고 원래 호출에 같은 이름의 처리기를 둡니다.
- 호출에서 처리하지 않은 실패는 코드와 선택 사항인 문자열 `value`를 유지해 위로 전달합니다(`propagation`). 인계 뒤에는 공통 부모가 원래 호출의 처리기를 확인합니다. 일치하는 처리기가 없으면 그 부모에서 멈춥니다(`stopped`).
- 방문 번호는 0부터 셉니다. 번호를 주면 `expected`와 `actual`에서 해당 방문만 표시합니다. 판정과 `branches`는 선택한 경로 전체를 기준으로 합니다. `branches`에는 실제로 적용한 처리기만 순서대로 나옵니다. `sources`에는 경로에 있는 각 Flow의 파일과 해시가 나옵니다.
- 실제 방문을 지정하면 `selection.properties`에서 해당 Flow의 속성별 원본 위치를 찾을 수 있습니다. 가입 양식 → 인증 → 가입 양식 경로에서 방문 `2`의 `notice`는 취소라면 `/calls/0/on/cancelled/notice`, 만료라면 `/calls/0/on/expired/notice`를 가리킵니다. 첫 방문에 안내가 없으면 이 키도 없습니다.
- `entered_by`는 현재 실행을 시작한 호출 또는 인계이고 `returned_from`은 복귀 처리기를 고른 원래 호출입니다. `call_execution`으로 같은 호출의 재시도를 구별합니다. `selection.state`에는 그 방문까지 관찰한 이름별 마지막 상태와 원본 위치가 Flow별로 나옵니다. 숨은 단계도 포함합니다.
- `show`의 `issues`에는 `missing-action`, `missing-call`, `missing-route`, `missing-target`도 나옵니다. `source_field`에 JSON 포인터로 위치를 적습니다.

<a id="flow-overlay"></a>

#### 같은 과업에서 선택한 경로 겹치기

가입 취소와 만료 경로를 비교하려면 같은 Flow에 저장한 두 Scenario ID를 쉼표로 이어 하나의 인자로 줍니다. 아래 예는 두 경로가 모두 저장된 경우입니다. `visit`는 개별 경로에서만 사용합니다. 헤드리스 MCP의 `document.flow_handoff`도 `scenario`에 같은 문자열을 받습니다.

```sh
stellar flow-source compare . 0195c530-3acd-7bc1-8414-c213f61cb952 0195c530-3acd-7bc1-8414-c213f61cb962,0195c530-3acd-7bc1-8414-c213f61cb965
```

각 `paths`의 `visits`를 차례로 읽습니다. `node`는 이번 응답의 `nodes`에서 0부터 센 위치입니다. 가입 양식과 인증이 같으면 앞의 두 위치를 공유합니다. 같은 양식으로 돌아와도 취소와 만료는 서로 다른 위치를 가리킵니다. 결과 사이에서 위치 번호를 재사용하지 않습니다.

현재 Flow에서 보이는 방문만 겹칩니다. 숨은 단계는 경로에 영향을 줄 수 있지만 화면으로 세지 않습니다. 기대에만 남은 재시도도 표시하지 않습니다. 같은 Scenario를 중복 선택하거나 과업이 다르거나 경로를 해석할 수 없으면 거부합니다. 원인을 찾을 때는 해당 Scenario만 비교해 `events`와 `problem`을 확인합니다.

<a id="flow-edit-visit"></a>

#### 방문에서 수정 범위 고르기

가입 양식 → 인증 → 가입 양식 순서로 돌아온 경우, 마지막 양식은 방문 `2`입니다. 먼저 이 방문을 비교합니다. `result.edit.scopes`에 나온 범위 중 하나를 선택하고 `result.edit.revision`을 아래 `revision`에 넣습니다. 원하는 범위가 불분명하면 선택할 때까지 저장하지 않습니다.

```sh
stellar flow-source --help
stellar flow-source compare . "$flow" "$scenario" 2
stellar flow-source edit-visit . "$flow" "$scenario" 2 "$revision" branch-notice "회원가입 인증을 취소했습니다."
```

- `branch-notice`는 이 호출과 결과가 함께 쓰는 기존 안내를 고칩니다. 같은 처리기를 거치는 방문에는 모두 반영됩니다. 다른 호출자와 만료 처리기, Scenario 기대는 그대로입니다.
- `action-name`은 공통 Action 이름을 바꿉니다. 인증 화면을 선택해 이름을 고치면 이 정의를 쓰는 가입과 계정 복구 양쪽에 반영됩니다.
- `edit`는 해석한 실제 방문에만 나옵니다. 방문 번호가 다르거나 경로에 쓰인 Flow가 바뀌면 저장을 거부합니다. 다시 비교해 범위를 확인합니다.
- 결과의 `undo_args`를 각각 별도 인자로 `stellar`에 주면 되돌립니다. 되돌린 결과의 `undo_args`로 다시 실행합니다. 헤드리스 MCP에서는 범위와 버전만 읽을 수 있고 저장은 CLI로 합니다.

#### Flow 원본 호환성

| 저장된 내용 | 조회 | 쓰기와 변환 |
| --- | --- | --- |
| Flow 없음 | 빈 목록을 읽으며 폴더를 만들지 않습니다. | 첫 저장 명령 때만 정의를 만듭니다. |
| `stellar-flow` 버전 1 | 지원하는 필드를 읽습니다. | 해당 정의의 해시가 맞아야 수정합니다. |
| 지원하지 않는 버전이나 키 | `flow-source`가 파일과 사유를 알리고 종료합니다. | Flow 쓰기와 원본 변환을 중단합니다. |

문서만 저장할 때는 독립 Flow를 다시 쓰거나 지우지 않습니다. 원본 변환을 거부했다면 해당 버전을 지원하는 도구에서 먼저 확인하세요.

### `help`

- 도움말 텍스트를 stdout에 쓰고 0으로 끝납니다. 내용이 바뀌면 `tools/stellar-cli/tests/fixtures/help.txt`도
  같게 고칩니다. `cargo xtask validate-crate-graph`가 이 파일에서 명령 목록을 읽습니다.
- 도움말에는 명령 목록, stdout·stderr 역할, 종료 코드 표가 들어 있습니다.
- 인자를 붙이면(`stellar help extra`) 사용법 오류(64)입니다.
- stdout 쓰기에 실패하면 74(`ioerr`)로 끝납니다.

### `version`

인자를 받지 않습니다. 성공하면 `result`는 다음 object입니다.

| key | 값 |
|---|---|
| `name` | package 이름. 현재 `"stellar-cli"`(`CARGO_PKG_NAME`) |
| `version` | package 버전. 현재 `"0.0.0"`(`CARGO_PKG_VERSION`) |
| `output_schema_version` | 결과 envelope schema 버전. 현재 `1` |

### `inspect`

`stellar inspect <경로>`는 경로의 프로젝트 root와 `stellar.yaml`을 읽기 전용으로 검사합니다.
`stellar_project::probe::probe_project`([IV.5.1 프로젝트 검사](../task-reports/IV.5.1.md "매니페스트와 Git 루트의 기본 검사"))를 호출하며, 문서 청크(`design/` 등)는
읽지 않습니다.

**인자 규칙**

- 경로가 정확히 하나 있어야 합니다. 없으면 사용법 오류(64)입니다.
- 인자가 하나이고 `-`로 시작하면 알 수 없는 옵션으로 보고 64로 끝납니다. 단 `-` 한 글자는
  표준 입력이 아니라 `-`라는 이름의 경로로 다룹니다.
- 인자가 둘 이상이면 "경로 하나만 받습니다"라는 사용법 오류(64)입니다. 그래서
  `stellar inspect --json demo-project`는 옵션 오류가 아니라 인자 개수 오류로 보고됩니다.

**검사 순서**

1. [경로의 metadata를 읽습니다](../../crates/ops/src/snapshot.rs "inspect 명령의 경로 처리"). 실패하면 io 오류 종류로 종료 코드를 정합니다. 경로가 없으면
   66 `no-input`, 권한이 없으면 77 `no-permission`, 그 밖에는 `io-error`입니다.
2. [경로가 디렉터리가 아니면](../../crates/ops/src/snapshot.rs "디렉터리 검사와 실패 응답") 1 `not-a-stellar-project`이고, 진단 코드는 `not-a-directory`입니다.
3. [root를 검증합니다](../../crates/project/src/root.rs "프로젝트 매니페스트와 Git 루트 확인")(`stellar_project::root::validate_project_root`).
   - 같은 경로에 일반 파일 `stellar.yaml`이 없으면 진단 `missing-manifest`입니다.
   - `stellar.yaml`이 있으면 `.git`을 봅니다. 디렉터리면 `git_link`가 `"directory"`, 파일(gitfile)이면
     `"gitfile"`입니다. 둘 다 아니면 진단 `missing-git`입니다.
   - `.git`이 있는지만 확인합니다. `.git`의 내용은 검사하지 않고 Git도 실행하지 않습니다.
   - 실패하면 종료 코드는 1, `error.code`는 `not-a-stellar-project`입니다.
4. [`stellar.yaml`을 최대 1 MiB](../../crates/project/src/probe.rs "메모리 사용량을 제한한 매니페스트 읽기")(`MAX_INPUT_BYTES` = 1024 × 1024 bytes)까지만 읽습니다.
   - 파일 크기가 상한을 넘으면 내용을 읽기 전에 거부합니다. 65 `manifest-syntax`, 진단
     `input-too-large`입니다.
   - 열기·읽기에 실패하면 `manifest-read`이고, 종료 코드는 io 오류 종류로 정합니다(권한 없음이면 77).
   - 내용이 UTF-8이 아니면 `manifest-read`이고 종료 코드는 65입니다(io 오류 종류 `InvalidData`).
5. [제한 YAML loader](../../crates/project/src/yaml/loader.rs "허용하는 YAML 문법과 오류 종류")로 parse합니다. 실패하면 65 `manifest-syntax`입니다. 진단 코드는 loader 오류
   종류이고, 메시지는 `<행>행 <열>열: <설명>` 형식입니다. 오류 종류는 `anchor`, `alias`,
   `custom-tag`, `merge-key`, `non-scalar-key`, `duplicate-key`, `multiple-documents`,
   `empty-document`, `parse`, `input-too-large`, `non-printable`, `nesting-too-deep`,
   `lookahead-too-large`입니다.
6. [매니페스트 스키마를 검증합니다](../../crates/project/src/manifest.rs "매니페스트의 필수 항목과 스키마 규칙"). 실패하면 65 `manifest-schema`, 진단 코드 `schema`입니다. 필수
   최상위 필드는 `schema_version`, `project`, `target_profiles`, `dependencies`이고, 알 수 없는 키는
   거부합니다.

**성공 결과**

| key | 값 |
|---|---|
| `manifest_schema_version` | `stellar.yaml`의 `schema_version` |
| `project` | `{"id", "name"}` |
| `git_link` | `"directory"` 또는 `"gitfile"` |
| `target_profiles` | `id`, `platform`, `minimum_os`, `baseline`, `legacy`, `default`, `profile_schema_version`, `registry_version`, `apple_platform`, `api_level`, `ui_system_version`, `capability_set_version`을 가진 객체 배열. `legacy`와 `default`는 bool. 값이 없는 선택 필드는 `null` |
| `dependencies` | `{"name", "source", "version"}` 배열 |

stdout JSON에는 입력 경로를 넣지 않습니다. 의존성의 `repository` URL과 `library_id`도 출력하지
않습니다. 입력 경로는 stderr 진단에만 나타납니다.

## Target Profile·Context·Binding 편집

이 절은 [ADR-0166](../adr/ADR-0166-binding-edit-command-formula-inputs-and-target-profile-writes.md)의 명령과 입력을
설명합니다.

### Target Profile(`target-profile`)

```sh
# 저장 순서의 목록. 옛 형식 항목마다 다시 만들기 안내가 stderr 진단(legacy-target-profile)으로 나옵니다.
stellar target-profile list ./MyProject
# 첫 profile은 기본 profile로 정해야 합니다(암시적 기본 없음). 값은 앱 내장 최신 registry 기본값에서 바꿉니다.
stellar target-profile add ./MyProject web-modern web baseline=2025 --default
stellar target-profile add ./MyProject phone apple apple_platform=ios minimum_os=26.1
# 종류별 값만 바꿉니다. 종류와 registry pin은 바꾸지 않습니다.
stellar target-profile set ./MyProject phone minimum_os=27
stellar target-profile default ./MyProject phone
stellar target-profile remove ./MyProject web-modern
```

- 키는 `stellar.yaml`과 같습니다. Web은 `baseline`·`capability_set_version`, Apple은 `apple_platform`·`minimum_os`, Android는
  `api_level`·`ui_system_version`입니다. Apple을 만들 때는 `apple_platform`이 필요합니다.
- 모든 쓰기 명령은 `--dry-run`을 받습니다. dry-run은 결과 목록과 `changed`(파일이 바뀌는지)만 내고 쓰지 않습니다.
- `changed`는 `stellar.yaml`의 뜻이 바뀌는지입니다. 뜻이 같은 편집(이미 기본인 profile을 기본으로 정하기, 같은 값으로 바꾸기)은
  파일 표기가 canonical이 아니어도 `false`이고 쓰지 않습니다. MCP 제안과 같은 답입니다.
- 쓰기는 프로젝트 저장 잠금 안에서 `stellar.yaml`을 다시 읽어 Target Profile 절만 편집한 뒤, 읽은 bytes가 그대로일 때만
  canonical 텍스트로 씁니다.
- `list`와 쓰기 명령 모두 Stellar 프로젝트 root(`stellar.yaml`과 `.git`이 있는 폴더)에서만 동작합니다. 아니면
  `not-a-stellar-project`(종료 코드 1)이고 파일을 쓰지 않습니다.
- 옛 형식 항목(ADR-0159 전 `id`·`platform`·`minimum_os`·`baseline`만 있는 항목)은 값을 지어낼 수 없어 바꾸거나 기본으로 정하지
  않습니다(`legacy-target-profile`, 종료 코드 1). 같은 id로 값을 모두 정해 `add … --recreate-legacy`로 다시 만들면 그 자리를
  현재 형식 profile로 바꿉니다.
- 규칙 위반(첫 profile에 `--default` 없음, 다른 profile이 남는데 기본 profile 지우기, 없는 id)은 종료 코드 1, 잘못된 키·값은
  65입니다. 실패하면 파일은 그대로입니다.
- MCP는 같은 편집의 dry-run `document.propose_target_platforms`(인자 `action`·`id`·`platform`·`fields`·`default`·`recreate_legacy`)를
  headless 세션(앱 없이 연 `stellar-mcp`)에만 제공합니다. 앱에 연결된 attached 세션에는 없고, MCP에서 쓰는 도구도 아직
  없습니다.

### 식 입력과 Context 조회

`stellar apply`의 식 필드(Context `default`·`value`, Binding `expression`)는 다음 가운데 하나입니다. root node id는 그 식을 가진
key·provision·binding의 StableId입니다.

| 형식 | 예 | 뜻 |
|---|---|---|
| `<타입> <리터럴>` | `length 12px`, `color #1e90ff` | 리터럴 하나(텍스트 원본 리터럴 문법) |
| `context <key StableId>` | `context 0195…` | key 읽기 하나(provision 값 전용) |
| `formula <식 문장>` | `formula {token 0195…} * 2` | 텍스트 원본과 같은 정규 식 문장(ADR-0161) |
| `ast <hex>` | | 옛 입력. 계속 받습니다 |

- `formula`는 정규형만 받습니다(연산자 양옆 공백 하나, 필요한 괄호만). 정규형이 아니면 몇 번째 문자인지와 함께
  `invalid-transaction`(65)입니다.
- `stellar context`와 MCP `document.context`의 `default`·`value`는 같은 형식으로 나옵니다. 리터럴·key 읽기가 아닌 식은
  `formula <식 문장>`이라 출력을 그대로 다시 입력할 수 있습니다. AST 깊이 64단계를 넘는 이전 버전의 식만 `ast <hex>`입니다.
- `canonical` 형식 command가 새로 들이는 식(Context·Binding 편집)도 식 문장으로 쓸 수 있어야 합니다. AST 깊이 64단계를
  넘으면 입력에서 거부합니다(받으면 다음 저장이 실패하기 때문).
- 외부 변경 반영(`apply-external-snapshot`)은 앱이 디스크 원본 변경으로 만드는 command라 `stellar apply` 입력으로 받지 않습니다
  (`invalid-transaction`, 65). 원본을 바꾸려면 편집 command를 쓰거나 텍스트 원본을 고칩니다.

### Binding(`create-binding`·`replace-binding`·`delete-binding`)

```json
{"kind":"create-binding","binding":"<새 binding StableId>","node":"<node StableId>","property":"0x010a","value_type":"length","expression":"formula {context <key StableId>} + 1px"}
{"kind":"replace-binding","binding":"<binding StableId>","value_type":"length","expression":"length 6px"}
{"kind":"delete-binding","binding":"<binding StableId>"}
```

- `property`와 `value_type`은 텍스트 원본 node 항목 `bindings`와 같은 문법입니다(속성 key 16진, 타입 이름).
- binding은 node 속성 하나에 하나이고 소유자는 그 node입니다. 묶음 key(`bundle-key-reference`), key 둘 이상·끝 index가 있는
  경로(`binding-target`), 그 속성 포트가 받지 않는 선언 타입(`binding-target-type`), 이미 binding이 있는 속성
  (`binding-target-taken`), cycle(`binding-cycle`), 식 type 오류와 결과 타입 불일치(`binding-type`)를 거부합니다. binding id는
  node·View 변수·Variant 등 문서의 다른 id와 겹칠 수 없습니다. token 참조는 프로젝트 token 원본(`design/tokens/`)의 타입으로
  적용 결과에 남는 binding을 검사합니다. 외부 library 의존성의 token과 해석하지 못한 token set 파일의
  token 자리는 아직 검사하지 않고, 텍스트 원본이 없는 프로젝트는 token 자리를 검사하지 않습니다. 앱에 연결된 MCP(attached)의
  제안도 아직 token 타입을 다시 검사하지 않습니다.
- 잠긴 node(또는 잠긴 조상 아래 node)의 binding은 만들고 바꾸고 지울 수 없습니다. 먼저 그 node의 `set-locked`로 잠금을 풉니다.
- `canonical` 형식의 `edit-binding`은 만들기·바꾸기·지우기만 받습니다. 되돌리기(tag 4)는 undo 전용이라 `invalid-transaction`
  (65)입니다.
- undo는 바꾸기·지우기 전 record를 그대로 돌려놓습니다. 내보내기·`render`·조회와 앱 캔버스는 저장한 binding 값을
  씁니다. 캔버스는 저장하지 않은 편집도 평가합니다.
- 모든 내보내기, `render`, 값 조회와 앱 캔버스는 binding이 직접 또는 Context 값을 거쳐 읽는 프로젝트 토큰의 값을 별칭까지 풀어 씁니다.
  `stellar context --node`와 MCP `document.context`도 토큰과 Target Profile 환경 값을 같은 방법으로 풉니다.
  없는 토큰, 두 번 정의된 토큰, 순환에 있는 토큰은 값이 없습니다. 이때 PNG·SVG 내보내기는 `--accept-issues` 확인을 요구하고 저장 값으로
  그립니다. web·native 내보내기는 `binding-evaluation-failed`로 실패하고 캔버스는 저장 값으로 그립니다.

## 신뢰된 프로젝트를 MCP로 읽기

`stellar-mcp`는 앱이 닫혀 있어도 디스크에 저장된 프로젝트 구조, 문서 노드, 프로젝트 안의 opt-in 컴포넌트 원본을 읽을 수 있습니다.
대상은 실행 인자로 준 프로젝트 루트(절대 경로) 하나이고, 그 폴더가 현재 OS 사용자의 신뢰 등록에 있어야 합니다.
같은 프로젝트 ID의 작업 폴더(Git worktree 등)가 여러 개 신뢰돼 있어도 루트마다 따로 고를 수 있습니다.
절대 경로가 아니면 종료 코드 64, 신뢰 등록이 없거나 매니페스트 ID가 등록과 다르면 77로 끝납니다.

저장소에서 빌드할 때는 `cargo build -p stellar-cli -p stellar-mcp`로 두 실행 파일을 만듭니다.
아래 명령에서 파일이 `PATH`에 없으면 `target/debug/stellar-mcp`를 사용합니다.

```sh
stellar-mcp --connection-info --project /path/to/project
```

외부 MCP 클라이언트의 stdio 서버 설정에서 `command`는 이 명령이 출력한 실행 경로를 사용합니다.
출력의 `args`에는 지정한 프로젝트의 절대 경로와 headless 모드 인자가 들어 있습니다.

```json
["--headless", "--project", "/path/to/project"]
```

다음은 클라이언트가 같은 stdio 세션에 보내는 JSON-RPC 메시지입니다. 요청 4의 응답에서
`result.contents[0].text`를 JSON으로 파싱하고, 원하는 `documents[].id`를 요청 5의 URI에 넣습니다.

```jsonl
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"fixture","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"resources/list","params":{}}
{"jsonrpc":"2.0","id":3,"method":"resources/templates/list","params":{}}
{"jsonrpc":"2.0","id":4,"method":"resources/read","params":{"uri":"stellar://project/structure"}}
{"jsonrpc":"2.0","id":5,"method":"resources/read","params":{"uri":"stellar://documents/00000000-0001-7000-8000-000000000001?limit=1"}}
```

[커밋 `bc5b2db2`](https://github.com/taeyoon0137/project-stellar/commit/bc5b2db2a5553f43a8fb7d6812920436a1a29eb8 "MCP 응답 예시의 기준 커밋")의 격리된 신뢰 프로젝트에서 받은 응답의 주요 필드입니다.

| 요청 ID | 응답 |
|---|---|
| 1 | `protocolVersion = "2025-11-25"`, `capabilities = {"resources":{}}` |
| 2 | `resources[0].uri = "stellar://project/structure"` |
| 3 | `resourceTemplates[0].uriTemplate = "stellar://documents/{document}{?cursor,limit}"` |
| 4 | 본문의 `documents[0].id = "00000000-0001-7000-8000-000000000001"`, `revision.generation = 1` |
| 5 | 본문의 `offset = 0`, `items` 1개, `revision.generation = 1`, 다음 페이지용 `next_cursor` 문자열 |

다음 페이지가 필요하면 같은 문서 URI의 `cursor`에 반환된 `next_cursor`를 넣습니다.
`next_cursor`가 `null`이면 마지막 페이지입니다. 이 모드는 저장된 데이터만 읽으며
에디터의 현재 선택이나 미저장 편집은 노출하지 않습니다.

<a id="flow-changes"></a>

### Flow 변경 검토

Git 상태와 비교 결과는 Flow에서 바뀐 위치를 정확히 알려 줍니다. 파일을 옮기거나 키 순서만 바꾼 것은 변경으로 보지 않습니다.

| 필드 | 의미 |
| --- | --- |
| `kind` | `add`(추가), `remove`(삭제), `change`(변경) |
| `caller`, `caller_name` | 필드가 속한 Flow |
| `call` | 그 Flow 안의 호출. 없으면 `null` |
| `outcome` | `cancelled` 같은 결과. 없으면 `null` |
| `property` | `notice`, `target`, `scenario.expected` 같은 필드 |
| `key` | 화면, 입력 이름 또는 액션·경로·Scenario의 ID. 없으면 `null` |
| `before`, `after` | 이전 값과 이후 값. `null`은 필드가 없었다는 뜻 |

- `semantic-diff`는 `flow_changes`에 담습니다. Flow를 읽지 못하면 `flow_changes`는 `null`이고 `flow-changes-unavailable` 경고에 이유가 있습니다.
- `diff-summary`에도 `flow_changes`가 있습니다. `total`과 `by_kind`는 문서·컴포넌트 변경만 셉니다. `--include-content`가 없으면 이름, 결과, 키와 값을 뺍니다.
- `git status`는 `semantic.flows`에 `area`(`staged` 또는 `unstaged`)와 함께 담고 값은 싣지 않습니다. 같은 페이지에서 문서 변경 다음에 이어집니다. `errors`는 읽지 못한 쪽을 알려 줍니다. 문서 변경은 그대로 보입니다.
- MCP `git.status`도 같은 `semantic.flows`를 돌려줍니다. MCP `document.semantic_diff`는 `items`에서 문서 변경 다음에 Flow 변경을 값과 함께 담고, Flow를 읽지 못하면 `flow_error`에 이유를 적습니다.

Flow를 스테이징하려면 `units`에 있는 원본 단위를 고릅니다. Flow 필드 하나만 스테이징할 수는 없습니다.

<a id="mcp-flows"></a>

### 저장된 Flow 읽기

같은 headless 세션의 `document.flow_handoff`는 `stellar flow-source`와 같은 파일을 읽습니다. 쓰지 않으며, 앱에 연결된 세션에는 없습니다.

```jsonl
{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"document.flow_handoff","arguments":{"limit":100}}}
{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"document.flow_handoff","arguments":{"flow":"0195c530-3acd-7bc1-8414-c213f61cb952"}}}
{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"document.flow_handoff","arguments":{"flow":"0195c530-3acd-7bc1-8414-c213f61cb952","scenario":"0195c530-3acd-7bc1-8414-c213f61cb962"}}}
{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"document.flow_handoff","arguments":{"flow":"0195c530-3acd-7bc1-8414-c213f61cb952","scenario":"0195c530-3acd-7bc1-8414-c213f61cb962,0195c530-3acd-7bc1-8414-c213f61cb965"}}}
```

- `flow`가 없으면 `flows`에 Flow별 ID, 이름, 파일, 해시가 나옵니다. 다음 페이지는 `next_cursor`를 `cursor`로 전달합니다. 목록의 Flow가 바뀌면 첫 페이지부터 다시 읽습니다.
- `flow`를 주면 원본 전체를 `source`에 더합니다.
- `flow`와 `scenario`를 주면 CLI와 같은 [비교 결과](#flow-compare "Scenario와 실제 경로 비교")가 나옵니다. `visit`를 지정하면 해당 방문과 속성별 원본 위치를 확인할 수 있습니다.
- 같은 방문을 다시 물을 때는 첫 비교 결과의 `sources`를 `expected_sources`로 전달합니다. 그 뒤 비교에 쓰인 Flow가 하나라도 바뀌었으면 `stale`을 돌려주고 해당 Flow의 ID를 `changed`에 적습니다. 방문 번호가 다른 단계를 가리킬 수 있으므로 `expected_sources` 없이 다시 비교합니다.
- 원본이나 비교 결과가 384 KiB를 넘으면 `too-large`를 돌려줍니다. 이때는 CLI로 읽습니다.

### 프로젝트 컴포넌트 조회

`stellar query . components`는 프로젝트의 `design/components/*.stellar.yaml`을 StableId 순서로 읽습니다. headless MCP에서 `resources/list`의 `stellar://components`를 선택하면 동일한 항목을 읽습니다. 각 `source_hash`는 현재 Git 작업 트리 파일의 실제 bytes에서 계산합니다. [컴포넌트 원본 형식과 조회 범위](../spec/component-source-v1.md "컴포넌트 원본과 상세 조회의 지원 범위")

```jsonl
{"jsonrpc":"2.0","id":6,"method":"resources/read","params":{"uri":"stellar://components"}}
```

목록의 `id`로 정의 자체를 읽습니다. 같은 이름의 정의가 여러 개여도 ID로 구분됩니다. 배치한 인스턴스에서는 `query node`의 컴포넌트 참조 속성(`0x0a01`)이 이 ID입니다.

```sh
stellar query . component 0195c530-3acd-7bc1-8414-c213f61cb965
```

```jsonl
{"jsonrpc":"2.0","id":7,"method":"resources/read","params":{"uri":"stellar://components/0195c530-3acd-7bc1-8414-c213f61cb965?limit=100"}}
```

양쪽의 `nodes`는 루트부터 부모 우선·형제 표시 순서로 나옵니다. 각 node에는 `id`, `parent`(루트는 null), `order_key`, `display_name`, `kind`, `visible`, `locked`, `payload`, `bindings`가 있습니다. `kind`는 `frame`, `fragment`, `rectangle`, `ellipse`, `line`, `polygon`, `path`, `text`, `image`, `component-instance` 중 하나이고, `payload`의 필드는 종류마다 다릅니다. Frame의 `width`·`height`는 단위 없는 논리 픽셀 수이고, 다른 종류는 `120px`처럼 원본의 단위 표기를 씁니다. Frame `transform`의 여섯 수 중 마지막 두 수는 부모 좌표계에서의 위치입니다. 채우기·테두리·모서리·클립도 원본의 값을 유지합니다. 중첩 인스턴스는 정의를 펼치지 않고 override를 나열합니다. `bindings`는 node에 저장된 식의 목록이고, 없으면 `null`입니다. `payload`는 저장된 값이며 그 식을 적용하지 않습니다. CLI는 단일 정의 전체를 반환합니다. headless MCP의 다음 페이지에는 같은 URI에 `cursor`로 응답의 `next_cursor`를 넣습니다. 프로젝트 revision이나 선택한 파일의 `source_hash`가 바뀐 경우 첫 페이지부터 다시 읽습니다.

<a id="component-uses"></a>

### 컴포넌트 사용처 찾기

컴포넌트를 바꾸기 전에 어디에서 쓰는지 확인합니다.

```sh
stellar query . component-uses 0195c530-3acd-7bc1-8414-c213f61cb965
```

```jsonl
{"jsonrpc":"2.0","id":8,"method":"resources/read","params":{"uri":"stellar://component-uses/0195c530-3acd-7bc1-8414-c213f61cb965?limit=100"}}
```

`entries`에는 정의, 공개 속성, 문서나 다른 컴포넌트에 직접 배치한 인스턴스가 차례로 나옵니다.

| `kind` | 필드 |
|---|---|
| `definition` | `name`과 루트 `node` |
| `public-property` | `property` ID와 저장된 `declaration` |
| `instance` | `node`, 인스턴스가 있는 `document` 또는 `owner_component`, `overrides` |

- `file`과 `line`은 `design/` 안의 위치입니다. `line`은 문자열입니다.
- 더 이상 맞지 않는 override에는 `diagnostic`이 붙습니다. 값은 `unknown-property`, `private-property`, `value-type-mismatch`, `nested-access` 중 하나입니다. 고칠 수 있도록 목록에 남깁니다.
- 예를 들어 Badge의 공개 속성을 비공개로 바꿨다면 Badge ID로 조회합니다. Card 안에서 이 속성을 재정의한 인스턴스의 `owner_component`, `file`, `line`과 `private-property`가 함께 나옵니다. 해당 재정의를 고친 뒤 원본을 다시 검증합니다. 이 진단 조회로 저장이나 내보내기가 허용되지는 않습니다.
- 다른 컴포넌트를 펼쳐서 생긴 인스턴스는 나오지 않습니다.
- 저장된 프로젝트와 일치하는 텍스트 원본이 필요합니다. 로컬 cache가 원본보다 새것이면 조회를 거부합니다.
- CLI는 항목을 모두 반환합니다. MCP는 headless 세션에서만 페이지로 나누어 반환합니다.

<a id="preview-variant"></a>

### View Variant 확인하기

저장 View에서 보이는 그대로 node 하나를 읽고, 같은 Variant를 내보냅니다.

```sh
stellar query . preview DOCUMENT_UUID VIEW_UUID NODE_UUID --variant VARIANT_UUID
stellar render . DOCUMENT_UUID VIEW_UUID --variant VARIANT_UUID --output /tmp/variant.png
stellar export web . DOCUMENT_UUID VIEW_UUID --frame FRAME_UUID --variant VARIANT_UUID
```

- 결과의 `visible`은 표시 여부, `paint_order`는 그리는 순서(클수록 나중), `bounds`는 View 좌표의 왼쪽·위·오른쪽·아래(클립 전)입니다. `--variant`가 없으면 기본 View를 설명합니다.
- Variant의 같음 조건이 변수 값을 정하고 나머지 변수는 기본값입니다. 그 값에 맞는 Variant를 모두 적용하며 `matched_variants`에 나열합니다.
- 우선순위가 같은 Variant들이 같은 항목을 다르게 바꾸거나 View에 없는 ID이면 실패합니다.
- `issues`는 화면에 반영하지 못한 값입니다. 이런 값이 있는 내보내기는 `--accept-issues`가 필요합니다.
- 텍스트 노드의 `text`와 `line_count`는 최종 문구와 줄 수입니다. PNG와 SVG는 미리보기와 같은 글꼴과 줄 배치를 사용합니다. SVG에는 글자 윤곽을 경로로 기록합니다.
- `web`, `styles`, `swiftui`, `appkit`, `compose`도 `--variant`를 받습니다. 선택한 상태만 출력합니다. `--frame`으로 범위를 좁혀도 숨긴 조상 아래의 내용은 보이지 않습니다. 컴포넌트 정의에서 Slot을 담는 노드나 그 조상을 숨긴 경우도 같습니다. 숨긴 루트를 지원하지 않는 대상은 진단을 반환합니다.
- 앱 없이 실행한 MCP의 `document.export_web_frame`에는 `{"document":"DOCUMENT_UUID","view":"VIEW_UUID","frame":"FRAME_UUID","variant":"VARIANT_UUID"}`를 전달합니다. 전체 View는 `frame`을 생략합니다. HTML에서 지원하지 않는 Text가 있으면 오류가 납니다. 문구와 줄바꿈은 PNG에서 대조합니다.
- `query preview`는 저장된 파일만 읽습니다. 같은 일을 하는 MCP 도구는 아직 없습니다.
- headless MCP 세션의 `document.export_png`는 같은 Variant ID를 `variant`로 받고 같은 규칙을 따릅니다. 결과에도 그 ID가 있으며 기본 View이면 `null`입니다.

### 저장된 문서의 진단 조회

현재 headless 서버는 `initialize`에서 `resources`와 `tools`를 광고합니다. `tools/list`에 있는 `document.validate`는 CLI `stellar validate`와 같은 validator를 사용합니다. `document`를 생략하면 이 세션의 프로젝트 전체, 지정하면 해당 문서만 검사합니다.

```jsonl
{"jsonrpc":"2.0","id":6,"method":"tools/list","params":{}}
{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"document.validate","arguments":{"document":"00000000-0001-7000-8000-000000000001","limit":100}}}
```

`result.content[0].text`를 JSON으로 읽습니다. `valid`, `errors`, `warnings`는 전체 검사 결과이고 `items`에는 이 페이지의 문서 ID·심각도·진단 코드·메시지가 있습니다. 미해결 참조는 경고입니다. `next_cursor`가 문자열이면 같은 대상의 다음 호출에서 `arguments.cursor`로 전달합니다. 개수는 기본 200개, 최대 1,000개이며 JSON 페이지 한도는 393,216 bytes(384 KiB)입니다. 저장했거나 다시 검사한 결과가 달라지면 이전 cursor는 거부되므로 첫 페이지부터 다시 읽습니다.

### Git HEAD와 저장 문서의 변경 조회

같은 headless 세션의 `document.semantic_diff`는 현재 브랜치의 HEAD에 커밋한 문서와 디스크에 저장된 문서와 `design/components/`의 공유 정의를 StableId로 비교합니다. 인자는 생략하거나 `base`에 `HEAD`를 지정합니다.

```jsonl
{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"document.semantic_diff","arguments":{"base":"HEAD","limit":100}}}
```

`result.content[0].text`에서 `base_commit`은 고정 HEAD의 commit ID, `revision`은 현재 저장 세대, `component_source_hash`는 현재 프로젝트의 컴포넌트 파일 집합 hash입니다. `items`에는 대상 객체, 속성 경로, 이전·이후 값 또는 이동 위치가 있습니다. 공유 컴포넌트 변경에는 `component`에 정의 ID, `document`에 `null`을 반환합니다. 다음 페이지는 `next_cursor`를 같은 도구의 `arguments.cursor`로 요청합니다. commit·저장 세대·컴포넌트 파일 중 하나라도 바뀌면 첫 페이지부터 다시 읽습니다. 양쪽의 프로젝트 ID가 같아야 합니다. HEAD에는 커밋된 텍스트 원본(`design/`)이 있어야 하며, 텍스트 원본 도입 전 커밋은 `design/current`를 읽습니다. 작업 폴더에는 로컬 cache도 필요하므로 새로 복제했다면 먼저 `stellar cache rebuild <프로젝트>`를 실행합니다. HEAD는 일반 파일로 커밋된 정의만 열고, 대상을 해석해야 하는 Git symlink는 거부합니다.

## 지정 View의 고정 Frame HTML+CSS

```sh
# 저장된 문서·View ID는 이 조회 결과의 documents[].pages[].views[]에서 얻습니다.
stellar query /path/to/project project

stellar export-web /path/to/project DOCUMENT_UUID VIEW_UUID > /tmp/view-result.json
# 종료 코드가 0일 때만 HTML을 추출합니다.
jq -jer '.result.html' /tmp/view-result.json > /tmp/view.html
```

저장된 문서의 선택 View를 CSS가 내장된 독립 HTML 문서로 출력합니다. 고정 크기 Free Frame·Fragment의
크기·affine·색공간/RGBA·solid 테두리·개별 radius·clipping을 투영합니다. root 캔버스 이동은 생략하고
자식은 부모 border를 보정한 좌표를 사용합니다. Fragment를 펼치며 숨김과 OrderKey paint 순서를 유지합니다.
Rectangle Shape는 크기·개별 radius와, 활성 Transform 0개 이상 뒤 단색 Fill 최대 1개인 modifier를 같은 CSS로
냅니다. 배치한 Free Frame 컴포넌트 인스턴스는 `design/components/`의 정의로 펼치고, `design/interfaces/`에 선언한
공개 속성의 override를 적용합니다. `render`도 같은 값을 그립니다.
미저장 active document나 앱의 활성 창은 읽지 않으므로 저장 후 문서 ID·View ID를 명시합니다.

Text·layout 참조·Frame의 modifier·Rectangle의 그 밖의 modifier(Stroke 포함)·Ellipse·Line·Polygon·Path·
Image·Path clip·해석할 수 없는 record/profile·지원 숫자 범위 밖 입력은 node ID
진단과 종료 코드 1, `html: null`로 실패합니다. 색 선언은 보존하지만 부분 투명 색의 브라우저 합성은
별도 경고를 냅니다. `result.format`은 `fixed-free-frame-html` 또는 `css-layout-html`입니다. 다른 출력·오류 계약은
[명세](../spec/web-frame-export.ko.md "고정 Frame 내보내기의 출력과 오류")에 있습니다. 이미지 렌더와 파일 내보내기는
[이미지 렌더와 내보내기 명령](#이미지-렌더와-내보내기-명령 "이미지 출력을 위한 명령과 옵션")을 봅니다.

브라우저 표시는 자동 검사하지 않습니다. 명세의 수동 확인 절차로 봅니다.

## 이미지 렌더와 내보내기 명령

이 절은 [ADR-0142 렌더링과 내보내기](../adr/ADR-0142-render-export-commands-writer-reconciliation-and-export-background-policy.md#decision "렌더링 명령과 생성 파일 저장 기준")의 구현 범위를 따릅니다. 코드는 `tools/stellar-cli/src/{render,export,export_png,export_svg}.rs`,
`crates/ops/src/{export_view,export_svg,export_files}.rs`입니다.

```sh
# 저장 View를 SVG로(형식은 확장자로 정함). 텍스트는 outline Path로만 씁니다.
stellar render /path/to/project DOCUMENT_UUID VIEW_UUID --output /tmp/view.svg --scale 2
# 같은 View를 PNG로. export png는 형식을 고정한 같은 명령입니다.
stellar export png /path/to/project DOCUMENT_UUID VIEW_UUID --output /tmp/view.png --profile display-p3
# 생성 코드를 파일로. 출력 디렉터리에 사용자 파일이 있으면 아무것도 쓰지 않습니다.
stellar export swiftui /path/to/project DOCUMENT_UUID VIEW_UUID --out-dir /tmp/ios-view
```

- `export` 하위 명령은 `png`, `svg`, `web`, `styles`, `swiftui`, `appkit`, `compose`입니다. `export png|svg`는
  `render --format png|svg`와 같은 인자 해석·같은 ops 함수입니다. `export web`은 `export-web`, `export styles`는
  `export-styles`와 같은 실행 경로이고 옛 이름도 그대로 동작합니다.
- PNG·SVG 준비(앱과 같은 scene 변환, 입력 고정, 사전 진단)는 `stellar_ops::export_view::prepare_view` 하나입니다.
  PNG는 CPU target으로 그리고, SVG는 export crate의 SVG writer로 씁니다. 저장은 둘 다 같은 디렉터리 temp → rename
  atomic 쓰기입니다. 같은 저장 generation과 옵션이면 같은 bytes입니다. `tools/stellar-cli/src/render/tests.rs`의
  `render_writes_the_golden_svg_and_png`가 두 형식을 golden 파일과 비교합니다.
- 빠진 노드(필요한 글꼴을 읽지 못한 텍스트 등)는 `--omit-skipped`, 확인할 사전 진단은 `--accept-issues` 없이 실패합니다.
  오류 code는 형식 접두어만 다릅니다(`png-skipped-nodes`, `svg-skipped-nodes` 등).
- headless 도구에는 래스터 경계 rasterizer가 없습니다. shadow·blur·Normal이 아닌 blend가 있는 View는 PNG가
  `png-unsupported`, SVG가 `svg-rejected`로 실패하고 파일을 쓰지 않습니다. 근사하거나 조용히 빼지 않습니다.
- `--variant <Variant id>`는 저장된 Variant 하나를 적용한 View를 그립니다. [View Variant 확인하기](#preview-variant "저장한 Variant의 node 조회와 내보내기")를 참고하세요.
- `--profile`은 PNG 색 profile(srgb·display-p3)입니다. SVG에 주면 사용법 오류입니다.
- 이미지 asset의 PNG는 신뢰하지 않은 프로젝트에서 기본으로 별도 worker process(`stellar-parser-worker`)가 먼저
  해석합니다([ADR-0160 해석 격리](../adr/ADR-0160-parser-isolation-call-sites-and-trust-default.md#decision "신뢰하지 않은 프로젝트의 이미지 해석 정책")). worker는 `stellar`와 같은 폴더에서 찾고, 환경 변수 `STELLAR_PARSER_WORKER`(절대 경로)로 바꿀 수
  있습니다. worker가 없거나 crash·시간 초과·메모리 상한으로 결과를 내지 못하면 `png-rejected`·`svg-rejected`(종료 1)로
  실패하고 파일을 쓰지 않습니다. worker 없음·시간·메모리 상한이면 메시지가 지금 설정 값에 맞는 해결 방법을 알립니다.
  `STELLAR_PARSER_ISOLATION`은 `auto`(기본: 신뢰한 프로젝트만 앱 안에서 해석), `worker`, `in-process`이고 그 밖의 값은
  `worker`로 읽습니다.
- 검사의 worker 메모리 상한은 PNG 해석 상한에서 계산합니다. 그래서 해석 상한 안의 이미지(최대 8192×8192 16-bit RGBA
  등)는 worker 메모리 상한으로 거부되지 않습니다.
- 최적화 없는(debug) build의 worker는 경계 크기 이미지(8192×8192 16-bit RGBA)의 검사가 시간 상한(10초)을 넘겨
  `png-rejected`가 될 수 있습니다. debug `stellar`를 쓸 때는 `STELLAR_PARSER_WORKER`에 release worker
  (`cargo build --release -p stellar-parser-worker`로 만든 `target/release/stellar-parser-worker`의 절대 경로)를 지정합니다.
  release `stellar`는 같은 폴더의 release worker를 씁니다.
- `web|styles|swiftui|appkit|compose`는 `--out-dir`이 없으면 지금처럼 JSON에 생성 결과를 담습니다. `--out-dir`이 있으면
  같은 생성 결과를 생성 파일(`index.html`, `styles.js`, `StellarView.swift`, `stellar/generated/StellarView.kt`)로 씁니다.
  `export styles --out-dir`는 `--target react-native`만 받습니다(Web CSS는 `export web`의 `index.html`에 있음).

## 출력 계약

출력 계약은 `tools/stellar-cli/src/output.rs`가 정의하고, JSON Schema는
`tools/stellar-cli/schema/cli-result.v1.schema.json`입니다.

### stdout과 stderr

- **stdout**: 명령이 실행되면(성공·실패 모두) 결과 envelope JSON 문서 정확히 한 개와 개행 하나만
  씁니다. 예외는 도움말뿐입니다.
- **JSON 표기**: writer는 공백 없는 결정론적 표기를 만들고, 문자열 안의 개행도 이스케이프합니다.
  그래서 결과는 항상 한 줄입니다.
- **사용법 오류(64)**: 명령이 실행되지 않은 상태라 stdout에는 아무것도 쓰지 않습니다. stderr에
  메시지와 `` `stellar --help`로 사용법을 확인하세요. `` 안내를 씁니다.
- **stderr**: 사람이 읽는 진단입니다. 형식은 계약이 아니며 입력 경로 같은 지역 정보를 담을 수
  있습니다. 현재 형식은 다음과 같습니다.
  - 실패: `stellar <명령>: 오류(<error.code>): <error.message> [<입력 경로>]`
  - 진단마다 한 줄: `stellar <명령>: <severity>(<code>): <message>`
  - 사용법 오류: `stellar: <메시지>` 다음 줄에 안내
- **schema 식별자**: `stellar-cli/result`는 실행 이름과 무관한 계약입니다. 실행 이름을 `stellar`로
  정한 [XXIV.4.1 명령 이름](../task-reports/XXIV.4.1.md "실행 명령 이름을 stellar로 정한 근거")에서도 바꾸지 않았습니다.

### envelope v1

모든 key가 항상 이 순서로 나옵니다. schema는 다른 key를 허용하지 않습니다(`additionalProperties: false`).

| key | 값 |
|---|---|
| `schema` | `"stellar-cli/result"` |
| `schema_version` | `1`. 호환되지 않는 변경에서만 올립니다 |
| `command` | 실행한 명령 이름(`"version"`, `"inspect"`). 별칭으로 실행해도 정규 이름입니다 |
| `ok` | 성공이면 `true` |
| `exit_code` | 프로세스 종료 코드와 같은 값 |
| `exit_name` | 종료 코드의 고정 이름(아래 표) |
| `result` | 명령별 결과 object. 실패하면 `null`이지만 `validate`, `ci`, `semantic-merge`, `export-web`처럼 판정 근거를 돌려주는 명령은 실패해도 object를 담습니다 |
| `error` | `{"code", "message"}`. 성공하면 `null` |
| `diagnostics` | `{"severity", "code", "message"}` 배열. 비어 있을 수 있습니다 |

- `severity`는 `"error"`, `"warning"`, `"info"` 중 하나입니다.
- `error.code`와 `diagnostics[].code`는 고정된 kebab-case 코드입니다. `message`는 사람이 읽는
  설명이며 입력 경로를 담지 않습니다. 텍스트 원본 파일과 줄·열처럼 프로젝트 안의 파일 이름은 들어갈 수 있습니다.
  중단된 저장을 복구하다 파일 시스템 오류가 나면 그 파일의 전체 경로가 들어갈 수 있습니다.
- `result`에는 사용자가 지정한 출력 위치(`path`, `out_dir`)와 명령이 보고하는 파일 이름이 들어갈 수 있고, 일부는
  절대 경로입니다. 공유하기 전에 확인합니다.
- 현재 `version`과 `inspect`는 성공할 때 진단을 만들지 않습니다. `inspect --structure`는 프로젝트를 열며 찾은 문제를 진단으로 낼 수 있습니다.

## 종료 코드

0은 성공, 1은 도메인 실패이고, 64 이상은 BSD `sysexits.h` 값을 그대로 씁니다
(`tools/stellar-cli/src/exit.rs`). 외부 스크립트와 CI가 의존하는 공개 계약이므로 값을 바꾸거나 다른
뜻으로 재사용하지 않습니다.

| 코드 | `exit_name` | 도움말 설명 | 현재 명령에서 나오는 경우 |
|---|---|---|---|
| 0 | `ok` | 성공 | 명령 성공. `diagnose`는 진단이 있어도 0 |
| 1 | `failure` | 도메인 실패(검증 진단 등) | 명령은 실행됐지만 판정이나 요청한 변경이 실패함: Stellar 프로젝트 root가 아님, 검증 오류, merge conflict, `ci` 실패, 거부된 `apply`, 끝내지 못한 내보내기·렌더 |
| 64 | `usage` | 사용법 오류 | 명령 없음, 알 수 없는 명령·옵션, 인자 개수·형식 오류, UTF-8이 아닌 인자 |
| 65 | `dataerr` | 입력 데이터 형식 오류 | `apply` JSON·CSS 선언·`component-source` 값 같은 입력 내용 오류, 읽을 수 없거나 서로 맞지 않는 프로젝트 데이터, base revision 불일치, `apply` 도중 다른 쓰기, `query tree`의 잘못되거나 오래된 cursor, `diagnose`의 오래된 cursor |
| 66 | `noinput` | 입력 없음·읽을 수 없음 | 경로, 저장된 프로젝트, 문서, View, node, 컴포넌트가 없음 |
| 69 | `unavailable` | 필요한 기능 사용 불가 | Git이나 library를 쓸 수 없음, 프로젝트를 열 때 다른 저장이 진행 중, 텍스트 원본으로 나타낼 수 없는 프로젝트, `merge-driver`가 지원하지 않는 파일, `diagnostics`가 사용자 데이터 폴더를 찾지 못함 |
| 70 | `software` | 내부 오류 | 투영·merge·PNG 렌더 오류 같은 내부 처리 실패. 실행 파일이 범위 밖 코드를 종료 byte로 바꿀 때의 대체 값이기도 함 |
| 73 | `cantcreat` | 출력 생성 불가 | 출력이나 프로젝트를 만들거나 저장하지 못함. io 오류 종류가 `AlreadyExists`인 경우 포함 |
| 74 | `ioerr` | 입출력 오류 | stdout 쓰기 실패, 그 밖의 io 오류 |
| 75 | `tempfail` | 일시적 실패(재시도 가능) | 저장 잠금 사용 중, 명령 도중 텍스트 원본이나 Git index가 바뀜, library 받기 실패, 오래된 `git status` cursor, 가득 찬 `diagnostics` 대기열, io 오류 종류가 `Interrupted`, `WouldBlock`, `TimedOut` |
| 76 | `protocol` | 프로토콜 오류 | 현재 쓰지 않음 |
| 77 | `noperm` | 권한 부족 | 파일 접근 권한 없음, 신뢰하지 않은 프로젝트, 동의 없는 `diagnostics enqueue` |
| 78 | `config` | 설정 오류 | 저장 잠금에 쓸 사용자 데이터 폴더, Git identity, library cache를 쓸 수 없음 |

io 오류 종류는 `ExitStatus::from_io_kind`가 다음처럼 분류합니다.

| `std::io::ErrorKind` | 종료 코드 |
|---|---|
| `NotFound` | 66 |
| `PermissionDenied` | 77 |
| `AlreadyExists` | 73 |
| `Interrupted`, `WouldBlock`, `TimedOut` | 75 |
| `InvalidData` | 65 |
| 그 밖 | 74 |

## inspect 오류 분류

| 상황 | 종료 코드 | `error.code` | `diagnostics[].code` |
|---|---|---|---|
| 경로가 없음 | 66 | `no-input` | 없음 |
| 경로에 접근 권한 없음 | 77 | `no-permission` | 없음 |
| 경로 metadata를 읽는 그 밖의 io 오류 | io 오류 종류에 따름 | `io-error` | 없음 |
| 경로가 디렉터리가 아님 | 1 | `not-a-stellar-project` | `not-a-directory` |
| `stellar.yaml`이 없음 | 1 | `not-a-stellar-project` | `missing-manifest` |
| `.git`이 없음 | 1 | `not-a-stellar-project` | `missing-git` |
| `stellar.yaml` 열기·읽기 실패 | io 오류 종류에 따름 | `manifest-read` | 없음 |
| `stellar.yaml`이 UTF-8이 아님 | 65 | `manifest-read` | 없음 |
| `stellar.yaml`이 1 MiB를 넘음 | 65 | `manifest-syntax` | `input-too-large` |
| YAML 문법 오류·제한 위반 | 65 | `manifest-syntax` | loader 오류 종류(예: `anchor`) |
| 스키마 오류 | 65 | `manifest-schema` | `schema` |

## 실행 예시

아래 출력은 [커밋 `993d7d0`](https://github.com/taeyoon0137/project-stellar/commit/993d7d0603b6ce857fec9d0032295dfe247bf95a "inspect 예시의 기준 커밋"), macOS에서 실제로 실행해 얻은 결과입니다. `$ stellar ...`는
`cargo run -q --manifest-path <저장소>/Cargo.toml -p stellar-cli -- ...`로 실행했습니다. 각 예시는
stdout, stderr, 종료 코드를 `[stdout]`, `[stderr]`, `[exit]`로 나눠 적었습니다.

### 연습용 프로젝트 준비

```sh
mkdir -p cli-demo/demo-project && cd cli-demo
(cd demo-project && git init -q)
cat > demo-project/stellar.yaml <<'EOF'
schema_version: 1
project:
  id: 0195c530-3acd-7bc1-8414-c213f61cb965
  name: Demo Project
target_profiles:
  - id: apple-desktop
    platform: apple
    minimum_os: "26.0"
dependencies: {}
EOF
```

`inspect`는 `.git`이 있는지만 확인하므로, 실패 사례용 디렉터리는 `mkdir -p <디렉터리>/.git`으로
만들었습니다.

### `version`

```text
$ stellar version
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"version","ok":true,"exit_code":0,"exit_name":"ok","result":{"name":"stellar-cli","version":"0.0.0","output_schema_version":1},"error":null,"diagnostics":[]}
[stderr]
[exit] 0
```

`stellar -V`도 같은 결과를 냈습니다.

### `inspect` 성공

```text
$ stellar inspect demo-project
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"inspect","ok":true,"exit_code":0,"exit_name":"ok","result":{"manifest_schema_version":1,"project":{"id":"0195c530-3acd-7bc1-8414-c213f61cb965","name":"Demo Project"},"git_link":"directory","target_profiles":[{"id":"apple-desktop","platform":"apple","minimum_os":"26.0","baseline":null}],"dependencies":[]},"error":null,"diagnostics":[]}
[stderr]
[exit] 0
```

실행 전후로 `demo-project` 아래 파일의 SHA-256과 `ls -laR` 출력이 같았습니다.

의존성이 있는 매니페스트입니다. `with-dep/stellar.yaml`에는
`repository: https://example.com/design-system.git`과 `library_id`가 있지만 출력에는 나오지
않습니다.

```yaml
schema_version: 1
project:
  id: 0195c530-3acd-7bc1-8414-c213f61cb965
  name: Demo Project
target_profiles:
  - id: web-modern
    platform: web
    baseline: modern
dependencies:
  design-system:
    source: git
    library_id: 0195c530-3acd-7bc1-8414-c213f61cb966
    repository: https://example.com/design-system.git
    version: v2.4.0
```

```text
$ stellar inspect with-dep | jq .
{
  "schema": "stellar-cli/result",
  "schema_version": 1,
  "command": "inspect",
  "ok": true,
  "exit_code": 0,
  "exit_name": "ok",
  "result": {
    "manifest_schema_version": 1,
    "project": {
      "id": "0195c530-3acd-7bc1-8414-c213f61cb965",
      "name": "Demo Project"
    },
    "git_link": "directory",
    "target_profiles": [
      {
        "id": "web-modern",
        "platform": "web",
        "minimum_os": null,
        "baseline": "modern"
      }
    ],
    "dependencies": [
      {
        "name": "design-system",
        "source": "git",
        "version": "v2.4.0"
      }
    ]
  },
  "error": null,
  "diagnostics": []
}
```

`.git`이 gitfile(`gitdir: ../demo-project/.git` 한 줄)인 프로젝트입니다.

```text
$ stellar inspect gitfile-project | jq -r .result.git_link
gitfile
```

### `inspect` 도메인 실패(1)

```text
$ stellar inspect plain-dir
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"inspect","ok":false,"exit_code":1,"exit_name":"failure","result":null,"error":{"code":"not-a-stellar-project","message":"Stellar 프로젝트 root가 아닙니다"},"diagnostics":[{"severity":"error","code":"missing-manifest","message":"같은 경로에 stellar.yaml이 없습니다"}]}
[stderr]
stellar inspect: 오류(not-a-stellar-project): Stellar 프로젝트 root가 아닙니다 [plain-dir]
stellar inspect: error(missing-manifest): 같은 경로에 stellar.yaml이 없습니다
[exit] 1
```

```text
$ stellar inspect no-git
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"inspect","ok":false,"exit_code":1,"exit_name":"failure","result":null,"error":{"code":"not-a-stellar-project","message":"Stellar 프로젝트 root가 아닙니다"},"diagnostics":[{"severity":"error","code":"missing-git","message":"같은 경로에 .git(디렉터리 또는 gitfile)이 없습니다"}]}
[stderr]
stellar inspect: 오류(not-a-stellar-project): Stellar 프로젝트 root가 아닙니다 [no-git]
stellar inspect: error(missing-git): 같은 경로에 .git(디렉터리 또는 gitfile)이 없습니다
[exit] 1
```

```text
$ stellar inspect demo-project/stellar.yaml
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"inspect","ok":false,"exit_code":1,"exit_name":"failure","result":null,"error":{"code":"not-a-stellar-project","message":"Stellar 프로젝트 root가 아닙니다"},"diagnostics":[{"severity":"error","code":"not-a-directory","message":"입력 경로가 디렉터리가 아닙니다"}]}
[stderr]
stellar inspect: 오류(not-a-stellar-project): Stellar 프로젝트 root가 아닙니다 [demo-project/stellar.yaml]
stellar inspect: error(not-a-directory): 입력 경로가 디렉터리가 아닙니다
[exit] 1
```

### `inspect` 입력 오류(65, 66)

`broken-yaml/stellar.yaml`은 anchor와 alias를 쓴 두 줄(`schema_version: &a 1`, `project: *a`)입니다.

```text
$ stellar inspect broken-yaml
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"inspect","ok":false,"exit_code":65,"exit_name":"dataerr","result":null,"error":{"code":"manifest-syntax","message":"stellar.yaml YAML 문법 오류"},"diagnostics":[{"severity":"error","code":"anchor","message":"1행 19열: anchor는 허용되지 않습니다"}]}
[stderr]
stellar inspect: 오류(manifest-syntax): stellar.yaml YAML 문법 오류 [broken-yaml]
stellar inspect: error(anchor): 1행 19열: anchor는 허용되지 않습니다
[exit] 65
```

`bad-schema/stellar.yaml`은 올바른 매니페스트에 최상위 키 `extra: 1`을 더한 파일입니다.

```text
$ stellar inspect bad-schema
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"inspect","ok":false,"exit_code":65,"exit_name":"dataerr","result":null,"error":{"code":"manifest-schema","message":"stellar.yaml 스키마 오류"},"diagnostics":[{"severity":"error","code":"schema","message":"알 수 없는 키: <root>.extra"}]}
[stderr]
stellar inspect: 오류(manifest-schema): stellar.yaml 스키마 오류 [bad-schema]
stellar inspect: error(schema): 알 수 없는 키: <root>.extra
[exit] 65
```

```text
$ stellar inspect does-not-exist
[stdout]
{"schema":"stellar-cli/result","schema_version":1,"command":"inspect","ok":false,"exit_code":66,"exit_name":"noinput","result":null,"error":{"code":"no-input","message":"입력 경로가 없습니다"},"diagnostics":[]}
[stderr]
stellar inspect: 오류(no-input): 입력 경로가 없습니다 [does-not-exist]
[exit] 66
```

`stellar inspect -`도 `-`라는 경로가 없어서 같은 66 결과를 냈습니다(stderr 끝은 `[-]`).

### 사용법 오류(64)

사용법 오류는 stdout에 아무것도 쓰지 않습니다.

```text
$ stellar inspect
[stdout]
[stderr]
stellar: inspect: inspect에는 프로젝트 경로가 필요합니다
`stellar --help`로 사용법을 확인하세요.
[exit] 64
```

```text
$ stellar inspect --json
[stdout]
[stderr]
stellar: inspect: 알 수 없는 옵션: --json
`stellar --help`로 사용법을 확인하세요.
[exit] 64
```

```text
$ stellar inspect --json demo-project
[stdout]
[stderr]
stellar: inspect: inspect는 경로 하나만 받습니다: demo-project
`stellar --help`로 사용법을 확인하세요.
[exit] 64
```

```text
$ stellar version extra
[stdout]
[stderr]
stellar: version: version은 인자를 받지 않습니다: extra
`stellar --help`로 사용법을 확인하세요.
[exit] 64
```

```text
$ stellar frobnicate
[stdout]
[stderr]
stellar: 알 수 없는 명령: frobnicate
`stellar --help`로 사용법을 확인하세요.
[exit] 64
```

```text
$ stellar
[stdout]
[stderr]
stellar: 명령이 필요합니다.
`stellar --help`로 사용법을 확인하세요.
[exit] 64
```

## 스크립트에서 쓰는 법

- 종료 코드를 먼저 확인합니다. 64면 stdout이 비어 있으므로 JSON을 parse하지 않습니다.
- 64가 아니면 stdout 한 줄이 envelope이고, `exit_code`는 프로세스 종료 코드와 같습니다.
- 분기에는 `error.code`와 `diagnostics[].code`를 씁니다. `message`는 사람용 설명이고, stderr 형식은
  계약이 아닙니다.
- stdout만 받으려면 stderr를 버립니다. 다음은 실제로 실행한 결과입니다.

```text
$ stellar inspect demo-project | jq -c .result.project
{"id":"0195c530-3acd-7bc1-8414-c213f61cb965","name":"Demo Project"}

$ stellar inspect plain-dir 2>/dev/null | jq -r '.exit_name, .error.code, .diagnostics[0].code'
failure
not-a-stellar-project
missing-manifest
```

## 계획: ADR-0005 L1

이 절은 [ADR-0005 §1 계층 구조](../adr/ADR-0005-agent-tool-layers.md#1-3계층-구조와-의존-방향 "세 도구 계층의 역할과 의존 방향"), [§2 CLI](../adr/ADR-0005-agent-tool-layers.md#2-l1-stellar-명령 "독립 실행 명령과 종료 코드"), [§7 배포와 설치](../adr/ADR-0005-agent-tool-layers.md#7-배포와-명령줄-설치 "명령 배포와 설치 동의 절차"), [§8 crate 배치](../adr/ADR-0005-agent-tool-layers.md#8-crate-배치 "도구별 crate와 허용 의존성")와 [구현 계획서 Phase XXIV](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxiv-로드맵--headless-cli와-git-driver "앱 없는 CLI와 Git 드라이버의 구현 작업")의 범위를 설명합니다. 조회·검증·apply·CI 등
현재 구현된 명령은 위 명령 표를 따릅니다. 설치는 별도 범위이며,
세부와 수치는 각 WBS 구현 작업에서 정합니다([ADR-0005 §9 구현 결정](../adr/ADR-0005-agent-tool-layers.md#9-구현-세부-결정-원칙 "구현 세부와 수치를 결정하는 시점")).

### 계층 경계

- L1(`stellar`, `stellar-ops`)에는 AI, MCP, 모델, 에이전트 관련 명령과 의존이 없습니다. L2
  (`stellar-mcp`)는 L1 library를 in-process로 호출하고, 아래 계층은 위 계층을 알지 못합니다.
- `stellar`는 실행 중 앱의 얇은 클라이언트가 아닙니다. 파일이 원본이고 CI와 merge driver가 앱 없이
  돌아야 하므로, 실행 중 앱은 프로젝트 파일을 쓰는 여러 writer 중 하나입니다.
- [XXIV.4.7 의존성 검사](../task-reports/XXIV.4.7.md "명령과 전이 의존성의 범위 확인")는 `stellar`에 AI·MCP·모델·에이전트 명령과 해당 crate로의 직접·전이 의존이 없음을 확인하는
  inventory 검사를 `cargo xtask validate-crate-graph`에 추가합니다.

### 명령 로드맵과 범위

| 명령 | 계획 내용 | WBS |
|---|---|---|
| `validate`, `semantic-diff`, `semantic-merge`, `migrate` | 기존 계획 명령 | [XXIV.1.3 검증과 병합](../task-reports/XXIV.1.3.md "검증·비교·병합·이전 명령 구현") |
| `render`/`export` | 구현됨: [이미지 렌더와 내보내기 명령](#이미지-렌더와-내보내기-명령 "지원하는 내보내기 명령과 제한"). 래스터 경계 rasterizer·headless Text layout은 아직 없음 | [XXIV.1.4 렌더와 내보내기](../task-reports/XXIV.1.4.md "렌더링과 파일 내보내기 명령 구현") |
| `inspect` 확장, `query` | 프로젝트 구조, 문서 트리(cursor 분할), 노드 속성, 토큰, 컴포넌트를 revision과 함께 JSON으로 출력. 기존 `inspect` 결과 필드는 호환을 유지하고 파일을 쓰지 않음 | [XXIV.4.3 프로젝트 조회](../task-reports/XXIV.4.3.md "프로젝트 구조와 노드 속성 조회") |
| `apply` | 파일이나 표준 입력으로 CommandTransaction JSON과 base revision을 받아 closed enum으로 검증하고 세대 전환 저장으로 원자적으로 기록. generation metadata에 writer 종류 headless CLI를 남김. `--dry-run`은 semantic diff만 출력 | [XXIV.4.4 변경 적용](../task-reports/XXIV.4.4.md "편집 요청 검증, 저장과 미리보기") |
| Git merge driver 모드 | base, ours, theirs, result 경로를 받아 Semantic Merge를 비대화형으로 실행. 해결되지 않은 semantic conflict가 있으면 원본을 보존하고 0이 아닌 코드로 끝남. `.gitattributes`·Git config 등록은 사용자 승인 명령으로만 하고 전역 config를 자동으로 바꾸지 않음 | [XXIV.2.1–XXIV.2.3 Git 병합 드라이버](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxiv2-git-custom-driver "비대화형 병합, 충돌 처리와 등록") |
| CI 모드 | lockfile resolve check, project validation, migration-required check. semantic diff summary artifact는 프로젝트 텍스트·이름·경로 redaction을 기본으로 함. performance replay CLI | [XXIV.3.1–XXIV.3.3 CI 도구](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxiv3-ci-도구 "CI 검증, 민감 정보 제거와 성능 재생") |

출력 원칙은 지금과 같습니다. 표준 출력에는 JSON 결과만, 표준 오류에는 진단만 씁니다.

### crate 구조

- `stellar-ops`가 headless 공용 library이며 `stellar-cli`는 ops에 직접 의존합니다. `export-web`의
  고정 Frame HTML+CSS 투영은 ops에서 codegen·accessibility·target-profile을 재사용합니다([ADR-0049 코드 생성](../adr/ADR-0049-codegen-crate.md#decision "단방향 코드 생성과 공통 중간 표현")).
  local-ipc·agent-protocol·mcp-core·agent-host·ffi로의 금지 경계는 유지합니다.
- [ADR-0020 외부 의존성 승인](../adr/ADR-0020-agent-tool-dependencies.md "JSON 입출력에 승인된 패키지")은 `stellar` JSON 입출력에 쓸 `serde`·`serde_json`을 승인했고, 도입 예정 행에 [XXIV.4.3 프로젝트 조회](../task-reports/XXIV.4.3.md "프로젝트 구조와 노드 속성 조회")와
  [XXIV.4.4 변경 적용](../task-reports/XXIV.4.4.md "편집 요청 검증, 저장과 미리보기")이 있습니다. 현재 JSON은 외부 crate 없는 자체 모듈(`src/json.rs`)입니다. 이 파일이나
  `crates/mcp-core/src/json.rs`를 고칠 때는 두 본문을 같게 유지합니다.

### 쓰기와 실행 중 앱과의 공존

- `stellar apply`와 앱 창의 Save Now는 같은 OS 사용자의 프로젝트 ID·canonical target별 잠금을 공유합니다.
  CLI는 잠금 사용 중이면 `save-lock-busy`(75), 앱은 미저장 편집을 유지한 채 저장 실패를 반환합니다.
  쓰기 전에 잠금 안에서 현재 세대를 확인합니다. CLI dry-run과 앱의 무변경 저장에는 잠금이 필요 없습니다.
  잠금 파일은 프로젝트·Git 밖의 OS 사용자 데이터에 둡니다([XXIV.4.5 저장 잠금](../task-reports/XXIV.4.5.md "프로세스 사이의 동시 저장 방지")).
- generation의 writer 종류 기록은 [XXIV.4.4 변경 적용](../task-reports/XXIV.4.4.md "편집 요청 검증, 저장과 미리보기")의 남은 작업입니다.
- merge driver 모드는 병합 결과를 Git이 넘긴 임시 경로에만, conflict 기록을 `.stellar/merge/`에만 쓰므로 저장 잠금과 앱 공존 검사 대상이 아닙니다.
- 앱이 같은 프로젝트를 열고 있어도 L1 쓰기를 허용합니다. CLI가 먼저 저장하면 옛 세대를 연 앱의
  저장은 stale로 실패합니다. 외부 세대의 semantic reconciliation은 [XXIV.4.6 외부 변경 반영](../task-reports/XXIV.4.6.md "CLI 저장과 앱 창의 변경 비교")의 후속 작업입니다.
- 변경이 에이전트 lease와 겹치면 그 에이전트 세션을 끝냅니다(자동 rollback 없음). L1 쓰기는 에이전트
  출처 표시 대상이 아닙니다.

### 종료 코드의 계획 의미

종료 코드 값과 이름은 지금 표 그대로이고, 표는 [XXIV.1.2 종료 코드 정의](../task-reports/XXIV.1.2.md "종료 코드와 JSON 출력 계약")를 따릅니다. [ADR-0005 §2 CLI](../adr/ADR-0005-agent-tool-layers.md#2-l1-stellar-명령 "명령별 종료 코드 초안") 초안은
다음 뜻을 제안했습니다. 현재 명령은 76을 뺀 이 표의 모든 코드를 이미 반환합니다. 반환하는 경우는 [종료 코드](#종료-코드 "현재 명령이 각 코드를 반환하는 경우")에 있습니다.

| 코드 | 계획 의미 |
|---|---|
| 1 | 검증 진단 있음, 미해결 semantic conflict, 거부된 command |
| 65 | 입력 schema 오류, base revision 불일치 |
| 66 | 프로젝트를 찾거나 열 수 없음 |
| 69 | 요청한 동작에 필요한 Stellar 구성 요소를 쓸 수 없음 |
| 73 | 저장 실패 |
| 75 | 저장 잠금 사용 중 |
| 76 | 내부 protocol 버전 불일치 |

Git merge driver 모드에서는 0이 아닌 코드를 모두 충돌로 취급한다는 점을 문서화합니다. 128 이상은
신호용으로 남겨 둡니다.

### 배포와 설치

macOS 앱의 [첫 출시 조건](../roadmap/acceptance.ko.md#policy "앱에서 사용하는 에이전트와 외부 호출")에는 `stellar-mcp` 브리지, 앱 내 세션과 작업 스킬도 포함됩니다. [후보 빌드에서의 확인](../roadmap/acceptance.ko.md#release-gap "이전 비노출 검사를 전환해야 하는 이유")은 남아 있습니다. 아래의 단독 CLI 배포는 별도 대상입니다.

- macOS 앱 번들에 `stellar`를 helper로 넣고, helper와 앱을 Apple 공식 코드 서명·공증 문서에 따라
  서명·공증합니다. helper에는 앱 entitlement를 주지 않습니다([XXIV.5.1 앱 번들](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxiv5-macos-번들-배포와-stellar-명령-설치 "macOS 앱에 포함할 CLI의 서명과 공증")).
- 앱이 없는 macOS headless·CI 머신용으로 `stellar` 단독 서명·공증 배포물을 만듭니다. `stellar-mcp`는
  넣지 않습니다([XXIV.5.2 단독 배포](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxiv5-macos-번들-배포와-stellar-명령-설치 "앱 없이 설치하는 macOS 명령 배포")).
- 앱 첫 실행 때 명령을 사용자 셸 PATH에 설치하는 화면을 제공하고, 사용자가 명시적으로 동의하기 전에는
  어떤 파일도 만들거나 바꾸지 않습니다([XXIV.5.3–XXIV.5.6 CLI 설치](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#xxiv5-macos-번들-배포와-stellar-명령-설치 "설치 위치, 사용자 동의, 설치와 제거")).
- 설치 이름은 기본 `stellar`입니다. PATH에서 `stellar`가 Stellar가 설치한 자기 링크가 아닌 다른
  프로그램으로 먼저 해석되면 그 파일을 덮어쓰지 않고 `stellar-cli`라는 이름으로 설치합니다. 그 이름도
  쓰이고 있으면 설치하지 않고 알립니다.
- 설치 상태는 앱 사용자 설정(OS 사용자 데이터)에만 두고 프로젝트, Git, 텔레메트리에는 남기지 않습니다.
- Windows 배포는 [ADR-0006 Windows 지원 보류](../adr/ADR-0006-windows-support-deferred.md "Windows 배포를 보류한 근거")에 따라 보류합니다.

## 관련 코드와 문서

- `tools/stellar-cli/src/cli.rs`: 명령 registry, 도움말, 인자 해석, 출력 dispatch
- `tools/stellar-cli/src/commands.rs`: `version`, `inspect` 구현
- `tools/stellar-cli/src/output.rs`: envelope, stdout·stderr 역할
- `tools/stellar-cli/src/exit.rs`: 종료 코드
- `tools/stellar-cli/src/json.rs`: 엄격한 JSON reader·writer
- `tools/stellar-cli/schema/cli-result.v1.schema.json`: envelope JSON Schema
- `tools/stellar-cli/tests/`: 편집 결과, Git 작업, 내보내기 테스트와 fixture
- [ADR-0005: 3계층 에이전트 도구 구조](../adr/ADR-0005-agent-tool-layers.md "CLI, MCP, 내장 에이전트의 역할과 의존 방향")
- [ADR-0020: 에이전트 도구 계층 외부 의존성 승인](../adr/ADR-0020-agent-tool-dependencies.md "에이전트 도구 계층에서 허용한 외부 패키지")
- [구현 계획서 Phase XXIV](../PROJECT_STELLAR_IMPLEMENTATION_PLAN.md#phase-xxiv-로드맵--headless-cli와-git-driver "앱 없는 CLI와 Git 드라이버의 구현 작업")
- [crate 지도](crate-map.ko.md "Stellar의 내부 crate와 역할")
