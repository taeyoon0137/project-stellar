# ADR-0193: headless MCP에서 저장된 Flow를 읽고 비교함

## Status

Accepted

## Context

외부 에이전트가 설계 의도를 확인하려면 CLI를 따로 실행해야 했습니다. MCP에는 Flow를 읽는 방법이 없었습니다.

## Decision

- `document.flow_handoff` 하나로 Flow 목록, Flow 하나의 원본, Scenario 비교를 읽습니다. 비교 결과는 CLI와 같은 함수가 만듭니다.
- 읽기 권한만 쓰며 쓰기 도구는 더하지 않습니다.
- 앱에 연결된 세션에는 없습니다. 저장된 파일만 읽어서 편집 중인 내용과 섞일 수 있기 때문입니다. 이를 위해 제공 범위에 `headless-only`를 더합니다.
- 목록은 다른 목록처럼 페이지로 나눕니다. Flow 파일은 프로젝트 revision에 들어 있지 않으므로 cursor에 목록 내용의 digest를 더합니다.
- 원본이나 비교 결과가 페이지 크기 한도를 넘으면 자르지 않고 `too-large`로 알립니다.

## Alternatives

- resource로 제공하는 안은 Scenario와 방문 번호를 인자로 받기 어려워 쓰지 않았습니다.
- 원본을 나누어 돌려주는 안은 호출과 경로가 서로를 가리켜 일부만으로는 뜻을 알 수 없으므로 쓰지 않았습니다.

## Consequences

앱 없이도 에이전트가 기대와 실제 경로를 확인할 수 있습니다. 384 KiB를 넘는 Flow는 CLI로 읽어야 합니다.

## Compatibility

도구가 하나 늘어납니다. 기존 도구와 결과는 그대로입니다.

## Performance

호출할 때만 Flow 폴더를 읽습니다. 캐시는 두지 않습니다.

## Security

신뢰한 프로젝트만 읽습니다. 원본을 읽지 못한 이유에는 파일 경로가 들어 있어 응답에 싣지 않고 CLI로 확인하게 합니다.

## Migration

필요 없습니다.
