# ADR-0215: 검토한 파일만 커밋하고 사용자의 Git hook을 그대로 실행함

## Status

Accepted (2026-12-23)

## Context

지금의 commit은 index를 검사한 뒤 `git commit`을 실행합니다. 검사와 실행 사이에 다른 도구가 파일을 stage하면 그 파일도 커밋에 들어가고,
hook이 stage한 파일도 결과를 읽은 뒤에야 알 수 있습니다. 앱에서 사용자가 목록을 보고 승인하려면 그 목록과 커밋이 같아야 합니다.
hook이 있는 프로젝트를 모두 거부하면 `post-commit` hook을 설치하는 Git LFS 프로젝트는 앱에서 커밋할 수 없습니다.

## Decision

- 검토는 디자인과 관계없는 파일까지 stage된 전체를 보여 줍니다. index를 비공개 임시 폴더에 복사하고, 그 사본으로 만든 tree를 부모 commit과
  비교합니다. 검토 번호는 branch, 부모 commit, tree로 만듭니다.
- 커밋은 검토 번호가 같을 때만 새 사본으로 `git commit`을 실행합니다. 검토 뒤 stage한 파일은 커밋에 들어가지 않고 stage된 채 남습니다.
- 사용자의 hook은 모두 Git이 실행하며 건너뛰지 않습니다. hook이 거부하면 그 이유를 자격 증명을 가려 보여 줍니다. hook이 메시지를
  바꾸는 것은 허용하고 결과에 알립니다.
- hook이 stage된 파일을 바꾸면 커밋하지 않습니다. `pre-commit`이 끝난 뒤 commit을 만들기 전에 Git이 메시지 편집기를 부르는 단계에서
  tree, 부모, branch를 검토한 값과 비교합니다. 다르면 중단합니다.
- 끝나면 branch가 가리키는 commit의 tree와 부모를 다시 확인합니다. 다르면 되돌리거나 다시 시도하지 않고 알립니다.
- 병합 중이거나 branch가 없는 상태, 검사 오류가 있는 프로젝트는 거부합니다. push하지 않습니다.

## Alternatives

- hook이 있으면 거부하기: Git LFS와 흔한 검사 도구를 쓰는 프로젝트를 막습니다.
- `commit-tree`와 `update-ref`로 직접 만들기: hook과 서명 설정을 Stellar가 다시 구현해야 합니다.
- hook이 바꾼 파일도 커밋하기: 사용자가 보지 않은 내용이 들어갑니다.

## Consequences

파일을 고쳐 다시 stage하는 hook을 쓰는 프로젝트는 첫 커밋이 멈출 수 있습니다. 고친 파일을 stage하고 다시 검토하면 됩니다. CLI의
`git commit`은 지금 동작을 유지합니다. push는 아직 없습니다.

## Compatibility

C ABI에 `stellar_window_git_commit_review`와 `stellar_window_git_commit`을 더합니다. 파일 형식과 기존 함수는 그대로입니다.

## Performance

검토와 커밋마다 index를 한 번 복사하고 stage된 프로젝트를 한 번 검사합니다. hook이 오래 걸릴 수 있어 커밋 명령의 제한 시간은 10분입니다.

## Security

신뢰한 프로젝트에서만 실행하고, 커밋 직전에 창과 신뢰를 다시 확인합니다. 임시 사본은 작업 폴더 밖에 두고 끝나면 지웁니다. 에이전트가 부를
수 있는 도구는 만들지 않습니다.

## Migration

필요 없습니다.
