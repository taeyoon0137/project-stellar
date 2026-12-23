# ADR-0213: 바뀐 Flow의 비교 근거를 다시 쓰지 않음

## Status

Accepted

## Context

에이전트는 `document.flow_handoff`로 Scenario를 비교한 뒤 방문 번호로 같은 단계를 다시 묻습니다. 그사이 Flow가 바뀌면 같은 번호가 다른 단계를 가리켜도 알 수 없었습니다.

## Decision

- 비교를 요청할 때 앞선 결과의 `sources`를 `expected_sources`로 전달할 수 있습니다.
- 비교에 쓰인 Flow의 집합과 해시가 모두 같을 때만 결과를 돌려줍니다. 다르면 `stale`로 거부하고 바뀐 Flow의 ID를 `changed`에 적습니다.
- 경로에서 빠지거나 새로 들어온 Flow, 지워진 Scenario도 바뀐 것으로 봅니다.
- 프로젝트의 다른 Flow가 바뀐 것은 거부하지 않습니다.

## Alternatives

- 방문 하나의 근거를 읽는 도구를 따로 만드는 안은 기존 비교 결과와 내용이 같아 쓰지 않았습니다.
- 프로젝트 전체 revision을 비교하는 안은 관련 없는 수정에도 거부하고 Flow 파일은 포함하지 않아 쓰지 않았습니다.

## Consequences

`expected_sources`를 전달하지 않으면 전처럼 현재 상태를 비교합니다.

## Compatibility

선택 인자 하나를 더합니다. 기존 호출의 결과는 그대로입니다.

## Performance

인자를 전달하면 같은 비교를 한 번 더 계산합니다. 파일은 다시 읽지 않습니다.

## Security

읽기만 합니다. 거부 문구는 고정이고 바뀐 Flow의 ID만 더합니다.

## Migration

필요 없습니다.
