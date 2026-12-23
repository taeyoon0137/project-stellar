# ADR-0212: 열린 창에서 Flow의 Git 변경을 검토함

## Status

Accepted

## Context

CLI와 MCP는 [Flow 변경을 결과별로](ADR-0194-review-flow-changes-by-field.md "Flow 변경을 필드별로 검토함") 보여 주지만 앱에는 읽을 방법이 없었습니다.

## Decision

- `stellar_window_flow_changes`가 스테이징한 변경과 스테이징하지 않은 변경을 한 번에 돌려줍니다. 필드 이름은 `stellar semantic-diff`와 같습니다.
- Git을 실행하므로 신뢰한 프로젝트에서만 읽습니다. 결과를 돌려주기 전에 신뢰와 열린 창을 다시 확인합니다.
- Flow를 읽지 못한 쪽은 `errors`에 이유를 담습니다. 변경이 없다고 답하지 않습니다.
- Git 실행 실패는 정해진 문장으로만 알립니다.

## Alternatives

- 스테이징과 커밋까지 넣는 안은 앱의 Git 작업과 겹치므로 넣지 않았습니다.
- 앱이 페이지를 이어 읽는 안은 도중에 프로젝트가 바뀐 경우를 앱이 처리해야 해 쓰지 않았습니다.

## Consequences

앱 화면은 아직 이 함수를 부르지 않습니다. 결과가 32 MiB를 넘으면 거부하고 `stellar git status`를 안내합니다.

## Compatibility

C ABI에 함수 하나를 더합니다. 기존 함수는 그대로입니다.

## Performance

Git 상태와 문서 비교를 함께 계산하므로 worker thread에서 부릅니다.

## Security

Git 출력에는 경로나 자격 증명이 들어갈 수 있으므로 그대로 보여 주지 않습니다. 신뢰하지 않은 프로젝트에서는 Git을 실행하지 않습니다.

## Migration

필요 없습니다.
