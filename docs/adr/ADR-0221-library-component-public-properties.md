# ADR-0221: 배치한 library 컴포넌트의 공개 속성을 읽고 색을 바꿈

## Status

Accepted (2026-12-23)

## Context

다른 library의 컴포넌트를 배치한 instance는 property override를 저장할 수 있고 [ADR-0119](ADR-0119-library-entry-validation-and-read-only-guard.md)의
읽기 전용 검사가 편집을 판정합니다. 하지만 앱은 어떤 속성이 공개인지 읽거나 그 값을 바꿀 수 없었습니다.

## Decision

- 선택한 instance 하나의 공개 속성을 이름, 타입, 이 instance가 정한 값과 함께 정의 순서로 돌려줍니다. 비공개 속성과 정의 내용은
  돌려주지 않습니다.
- 타입이 색인 공개 속성은 CSS 색으로 정하거나 library 값으로 되돌릴 수 있습니다. 변경은 이 문서의 instance에만 저장하고 Undo 한
  번으로 되돌립니다. library 원본은 바뀌지 않습니다.
- 어느 library의 컴포넌트인지는 기존 출처 판정을 씁니다. 여러 library에 있거나, lock과 cache에서 읽을 수 없으면 속성이 없습니다.
- 잠긴 node, 다른 편집이 진행 중인 창, 표시한 뒤 바뀐 선택은 거부합니다.

## Alternatives

- 원본 정의를 함께 돌려주기: 공개하지 않은 내용이 사용 프로젝트에 드러납니다.
- 모든 타입의 편집: 타입마다 입력 방법이 필요합니다. 다른 타입은 읽기만 합니다.

## Consequences

캔버스와 내보내기는 외부 library의 정의를 아직 그리지 않습니다. 바꾼 색은 저장되지만 화면에서 확인할 수 없습니다. library의 기본값도
내보낸 색인에 값이 없어 알려 주지 않습니다.

## Compatibility

FFI 함수 둘을 추가합니다. 저장 형식은 바뀌지 않습니다.

## Performance

속성 조회와 변경은 선택한 instance 하나만 읽습니다.

## Security

`stellar_window_library_properties`는 공개 속성의 이름과 타입만 담고 library 위치와 정의는 담지 않습니다. 적용할 때 기존 읽기 전용
검사를 한 번 더 거칩니다.

## Migration

필요 없습니다.
