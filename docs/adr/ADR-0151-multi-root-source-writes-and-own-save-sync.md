# ADR-0151: root 문서가 여럿인 원본의 CLI·MCP 쓰기, 저장 뒤 base, 자기 저장 뒤 외부 변경 확인

## Status

Accepted (2026-12-01). 작업 묶음 "저장 경로 증분화와 손 편집 보존"의 결정입니다. ADR-0113 결정 3의 "root 문서가 둘
이상인 프로젝트는 generation만 씀"과 ADR-0131 결정 3의 "CLI·MCP는 첫 문서만 다루고 추가 문서는 바꾸지 않음"을 개정하고
(각 ADR의 개정 절), ADR-0088 결정 5·6의 외부 변경 확인 비용을 줄입니다.

## Context

- ADR-0113 결정 3은 원본이 있는데 chunk 전용으로 물러서지 않는다고 하면서, root 문서가 둘 이상이면 generation만 쓴다고도
  적었습니다. 뒤 문장은 여러 root 문서 프로젝트에 원본이 없던 때의 것입니다. ADR-0131 결정 3이 추가 root 문서
  (`design/documents/`)를 원본에 담게 한 뒤 두 결정이 맞지 않았습니다. 그래서 여러 root 문서 원본에서 `stellar apply`·
  `css paste`는 `ok`를 돌려주면서 cache만 썼고(원본 그대로, 계획 Forward), 그 뒤 원본이 바뀌면 편집이 사라졌습니다.
- 원본 저장 뒤 base를 인코딩한 파일 집합으로 만들었습니다(`SourceBase::of(files)`). 첫 문서만 인코딩하므로 디스크에 남은
  추가 root 문서 파일이 base에서 빠졌고, stamp의 원본 digest가 실제 원본과 영원히 맞지 않아 열 때마다 원본 전체를
  읽었습니다(FromText). 앱 창 저장도 같았습니다.
- 원본에서 읽은 snapshot(FromText)의 CLI 쓰기는 cache에 첫 문서만 담았고, 앱 창의 맞춤 쓰기는 옛 cache의 추가 root 문서를
  그대로 이었습니다. 원본의 추가 root 문서가 바뀌었으면(Git pull) stamp가 원본과 다른 cache를 짝으로 기록했습니다.
- 감시는 자기 저장에도 반영 job을 보냅니다. 반영은 원본 전체를 두 번(문서 밖 의미 판정, 문서 판정) 읽고 SHA-256으로
  해시했습니다(5만 node 약 210 ms 계산). 결과는 Unchanged인데도 문서 thread를 점유해 §6.3 단일 점유 2 ms를 크게 넘었습니다.

## Decision

### 1. 저장 뒤 base는 저장 전 base에 이번 변경을 적용한 것이다

`SourceBase::applied`로 저장 전 base에 쓴 파일의 새 hash와 지운 파일을 적용합니다. `session::commit_files`·
`plan_source_save`가 그 값을 돌려주고 stamp, 앱 창의 저장 뒤 base, writer 출처 기록(`record_app_window_save`)이 같은 값을
씁니다. 쓰지 않은 추가 root 문서 파일과 손 편집으로 남긴 파일(ADR-0150 결정 4)이 그대로 담깁니다.

### 2. CLI·MCP는 원본이 있으면 root 문서 수와 관계없이 원본에 쓴다

- 원본 첫 문서는 `document.stellar.yaml`의 문서입니다(`session::source_primary`). 저장할 root 문서 목록에 그 문서가 없으면
  아무것도 쓰지 않고 원본 오류입니다.
- 첫 문서가 바뀌었으면 그 파일들을 씁니다(ADR-0150). 추가 root 문서는 바꾼 문서가 추가 문서이면, 또는 무엇을 바꿨는지
  모르면(Merge Composer) 원본의 추가 문서와 의미가 다를 때 `documents/` 전체를 다시 인코딩하고(`documents::encode`, 다시
  읽은 의미가 같을 때만) 그 폴더에서 결과에 없는 파일을 지웁니다. 바뀌지 않은 문서의 파일은 쓰지 않습니다.
- cache가 원본보다 앞선 snapshot(Forward)은 바꾸지 않은 문서도 원본과 다를 수 있으므로 모든 문서를 원본과 비교합니다.
- chunk 전용 쓰기(`SourceWrite::ChunkOnly`)는 원본이 없는 chunk 프로젝트뿐입니다.

### 3. 원본에서 읽은 상태를 맞추는 쓰기는 cache를 원본의 모든 root 문서로 새로 만든다

원본에서 읽은 snapshot(FromText)의 CLI·MCP 쓰기와, 원본에서 연 앱 창의 첫 맞춤 쓰기는 옛 cache chunk를 잇지 않고
`stellar cache rebuild`(`cache::rebuild_from_text`)와 같이 새로 만듭니다: 편집한 첫 문서, 원본의 추가 root 문서(원본 목록
순서), 문서들이 참조하는 이미지 record. 그 뒤의 저장은 지금처럼 cache chunk를 잇습니다.

### 4. 자기 저장 뒤 외부 변경 확인은 원본을 다시 읽지 않는다

- 반영(`sync_external`)은 원본을 한 번만 읽고 문서 밖 의미 판정과 문서 판정이 그 결과를 나눠 씁니다.
- 감시 job은 지난 job 뒤 event가 알린 원본 파일 목록(`design/` 기준)을 함께 보냅니다. 창이 마지막으로 확인한 디스크가 자기
  base와 같았고(열기·반영·전체 판정 Unchanged 뒤, 저장은 이 상태를 바꾸지 않음), current pointer가 그대로이며 알린 파일이
  모두 base와 같으면 원본 전체를 읽지 않고 Unchanged입니다(`sync_external_hinted`). 자기 저장의 event는 자기가 쓴 파일만
  알리므로 그 파일만 읽습니다.
- 목록을 모르는 경우: 넘침 event, `design` 폴더 자체나 그 아래 `.stellar.yaml`이 아닌 항목(폴더 이동 등)의 event, 감시 시작
  직후, 감시기가 없는 플랫폼의 metadata 지문 경로, job을 대기열에 넣지 못한 뒤. 이때와 디스크가 base와 다르다고 알려진
  뒤에는 원본 전체를 한 번 읽어 판정합니다.

## Alternatives

- **여러 root 문서면 쓰기를 거부**: 편집은 사라지지 않지만 추가 문서를 CLI·MCP로 고칠 수 없습니다. 원본에 쓸 수 있으므로
  씁니다.
- **추가 root 문서를 언제나 다시 인코딩**: 바뀌지 않은 문서도 저장마다 인코딩하고, Forward가 아닌데도 cache의 옛 상태를
  원본에 쓸 위험이 있습니다. 바꾼 문서만 씁니다.
- **원본 metadata(경로·크기·수정 시각) 지문으로 해시 생략**: 같은 크기·같은 시각의 외부 편집을 놓칠 수 있습니다. 감시 event
  목록은 이미 반영 job을 보낼지 정하는 근거이므로 같은 근거로 어느 파일을 읽을지 정합니다.
- **자기 저장 직후 job을 무조건 Unchanged로 처리**: 저장 직후 다른 writer의 변경을 놓칩니다.

## Consequences

- 여러 root 문서 원본에서 CLI·MCP 쓰기가 원본에 들어가고 stamp가 실제 원본과 짝이라 다음 열기가 cache입니다.
- 자기 저장 뒤 반영은 쓴 파일만 읽습니다(5만 node 원본에서 파일 하나). 원본 전체 판정은 한 번 읽습니다.
- 감시 event가 바뀐 파일을 빠뜨리면 그 변화는 다음 전체 판정(목록을 모르는 job, 다음 열기) 때 보입니다. job을 보낼지
  자체를 event로 정하는 지금 설계와 같은 전제입니다.
- 추가 root 문서를 다시 인코딩하면 폴더 이름은 정규 이름(문서 표시 이름의 slug, `documents::encode`)입니다. 손으로 정한
  폴더 이름(예: 표시 이름이 한국어인 문서의 `documents/second/`)은 그 문서를 CLI·MCP로 고칠 때 정규 이름 폴더로 옮겨집니다
  (의미는 같음). 이름을 보존하려면 경로 규칙 결정이 필요합니다(ADR-0150 결정 4의 한계와 같음).

## Compatibility

- 원본·cache·stamp 형식은 그대로입니다.
- CLI·MCP 결과: 여러 root 문서 원본의 쓰기가 `SourceWrite::Text`입니다(이전 `ChunkOnly`). 명령 결과 JSON 키는 그대로입니다.
- 공개 Rust API 추가: `SourceBase::applied`, `session::source_primary`. runtime 내부 `sync_external_hinted`.

## Performance

- 자기 저장 뒤 반영(Unchanged)은 알린 파일만 읽습니다. 측정은 ADR-0150 측정과 같은 실행에 있습니다.
- 성능 예산은 바꾸지 않았습니다.

## Security

- 알린 파일 경로는 감시 event의 프로젝트 상대 경로에서 `design/` 아래 `.stellar.yaml`만 받습니다. 읽기는 1 MiB 상한의
  정규 파일 읽기이고, base에 없는 파일이 있으면 원본 전체 판정으로 돌아갑니다.

## Migration

없습니다. 이미 stamp가 어긋난 여러 root 문서 프로젝트는 다음 쓰기(또는 `stellar cache rebuild`)가 맞춥니다.

## 개정(2026-12-01, ADR-0152와 함께 적용)

- 결정 3의 "원본에서 연 앱 창의 첫 맞춤 쓰기"는 ADR-0152 결정 6이 저장 경로 밖에서 합니다(같은 결과). 이 결정의 저장 경로
  다시 만들기는 원본에서 읽은 다시 불러오기·외부 변경 반영 뒤의 첫 저장과, 열기 맞춤 쓰기가 실패한 뒤의 저장에 남습니다
  (ADR-0152 개정).
