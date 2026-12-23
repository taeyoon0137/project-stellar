# ADR-0220: 저장된 View Variant를 골라 확인하고 내보냄

## Status

Accepted (2026-12-23)

## Context

저장 View의 내보내기는 언제나 기본 화면만 만들었습니다. View Variant를 저장해도 앱을 열지 않고는 결과를 확인하거나 이미지로
낼 수 없었습니다.

## Decision

- 이미지 내보내기 명령은 `--variant <id>`를 받고, `query preview`는 같은 화면에서 node 하나의 표시 여부, 위치, 그리는 순서를
  읽습니다. 둘은 같은 장면을 씁니다(`ops::export_view`).
- 고른 Variant의 같음 조건으로 변수 값을 정하고 나머지 변수는 기본값을 씁니다. 그 값에 맞는 Variant를 기존 우선순위 규칙으로 모두
  적용합니다. 더 구체적인 Variant가 함께 맞으면 앱에서처럼 그 값이 이깁니다.
- 우선순위가 같은 Variant들이 같은 항목을 다르게 바꾸면 하나를 고르지 않고 거부합니다.
- Variant가 바꾼 Context 값을 먼저 정한 뒤 binding을 평가합니다. 화면에 반영하지 못한 변경은 `--accept-issues` 확인을 요구합니다.

## Alternatives

- 고른 Variant의 변경만 적용: 앱이 보여 주는 화면과 달라질 수 있습니다.
- 변수 값을 하나씩 입력: 저장된 상태를 확인하는 데 필요 없는 입력이 늘어납니다.

## Consequences

MCP `document.export_png`도 같은 요청으로 `variant`를 받습니다. `query preview`에 해당하는 MCP 도구는 아직 없습니다.

## Compatibility

저장 형식은 바뀌지 않습니다. `--variant`가 없으면 결과가 이전과 같습니다.

## Performance

Variant를 고를 때만 그 View의 규칙을 한 번 해석합니다.

## Security

저장된 프로젝트만 읽고 `query preview`는 파일을 쓰지 않습니다.

## Migration

필요 없습니다.
