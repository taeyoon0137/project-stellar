# ADR-0194: Git 상태와 비교에서 Flow 변경을 필드 위치로 보여 줌

## Status

Accepted

## Context

Flow 파일이 바뀌어도 Git 상태는 파일이 바뀌었다는 사실만 보여 주었습니다. 비교 명령은 Flow를 아예 읽지 않았습니다. 같은 화면으로 돌아가는 취소 문구와 만료 문구 중 무엇이 바뀌었는지 알 수 없었습니다.

## Decision

- 변경 위치를 Flow, 호출, 결과, 필드로 나타냅니다. ID로 비교하므로 파일 이동과 키 순서는 변경이 아닙니다. 호출 순서는 별도 필드로 비교합니다.
- `git status`, `semantic-diff`, `diff-summary`와 MCP `git.status`, `document.semantic_diff`가 같은 비교를 씁니다.
- Flow를 문서와 따로 읽습니다. 읽지 못한 Flow는 이유만 알리고 문서 변경은 그대로 보여 줍니다. HEAD, index, 작업 트리 중 읽지 못한 쪽이 필요한 비교만 빠집니다.
- 저장이 끝나지 않은 상태에서는 Flow 변경을 내지 않습니다. 중단된 저장은 문서를 읽을 때 먼저 복구합니다.
- 기존 개수와 목록의 뜻은 바꾸지 않습니다. Flow 변경은 별도 필드에 둡니다. MCP `document.semantic_diff`만 페이지가 하나이므로 `items` 뒤에 이어 붙입니다.
- 기본 요약에는 이름과 값을 넣지 않습니다.

## Alternatives

- Flow 필드 하나씩 스테이징하는 안은 파일 단위 저장과 맞지 않아 쓰지 않았습니다.
- Flow 오류를 전체 오류로 돌려주는 안은 관계없는 화면 변경까지 숨기므로 쓰지 않았습니다.

## Consequences

검토할 때 어떤 결과의 안내가 바뀌었는지 바로 알 수 있습니다. 플러그인용 Git 상태에는 아직 Flow 변경이 없으며, 끝쪽 페이지가 비어 있을 수 있습니다.

## Compatibility

출력에 필드가 늘어납니다. 기존 필드의 값은 그대로입니다. `stellar://git/status`의 `staged`와 `unstaged`는 Flow 변경도 셉니다.

## Performance

상태를 읽을 때 Flow 폴더를 HEAD와 작업 트리에서 읽습니다. index는 HEAD와 다를 때만 읽습니다.

## Security

권한은 그대로입니다. 오류 이유에는 Flow 파일의 프로젝트 안 경로만 들어갑니다.

## Migration

필요 없습니다.
