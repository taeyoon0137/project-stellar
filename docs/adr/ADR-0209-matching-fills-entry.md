# ADR-0209: 같은 채우기 바꾸기를 앱에서 부를 수 있게 함

## Status

Accepted (2026-12-23)

## Context

[ADR-0204](ADR-0204-replace-matching-direct-fills.md)의 동작은 Rust 함수만 있어 앱 셸이 부를 수 없었습니다.

## Decision

- `stellar_window_replace_matching_fills`는 표시한 선택, 기준 도형 하나, 새 색의 CSS 텍스트를 받습니다. 규칙은 ADR-0204 그대로입니다.
- 색 문법은 속성 패널의 채우기와 같습니다. `none`처럼 색이 아닌 값은 요청을 만들지 않고 거부합니다.
- 완료와 실패는 다른 편집처럼 event로 알립니다.

## Alternatives

- 속성 편집 요청에 새 mode를 더하기: 기준 도형을 넘길 자리가 없고, 다른 속성에는 뜻이 없는 mode가 됩니다.

## Consequences

이 동작을 부르는 화면은 아직 없습니다.

## Compatibility

FFI 함수 하나가 늘어납니다. 파일 형식은 그대로입니다.

## Performance

ADR-0204와 같습니다.

## Security

기존 잠금과 에이전트 편집 범위 검사를 그대로 거칩니다.

## Migration

필요 없습니다.
