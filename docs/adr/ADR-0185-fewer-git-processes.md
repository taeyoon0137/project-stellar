# ADR-0185: 같은 내용을 묻는 Git 실행 줄이기

## Status

Accepted (2026-12-23)

## Context

stage·상태 조회·commit 한 번씩에 Git을 47·22·31번, 모두 100번 시작했습니다. 저장소 위치를 네 번에 나누어 세 차례 묻고,
stage 한 번에 바뀌지 않은 index를 열두 번 다시 해석했습니다.

macOS의 `/usr/bin/git`은 선택한 개발 도구의 Git을 찾아 실행하는 중계 프로그램입니다. 부하가 있는 같은 기기에서 `--version`을
20번씩 실행하면 중계 프로그램은 2.8초, 실제 Git은 0.6초가 걸렸습니다.

## Decision

1. 여러 값을 묻는 `rev-parse`와 `config`는 한 번에 실행합니다. 출력이 기대한 줄 수가 아니면(실패, 개행을 포함한 경로) 기존처럼
   하나씩 묻습니다. 그래서 오류 종류와 경로 해석은 그대로입니다.
2. index 목록은 index 파일의 bytes 전체가 앞서 읽은 때와 같을 때만 다시 씁니다. 검사 위치와 횟수는 줄이지 않습니다. 매번 index
   파일을 읽어 비교하고, 다르면 Git을 다시 실행합니다. index 형식은 해석하지 않습니다.
3. 상태 조회와 revision의 HEAD는 같은 `git status` 결과에서 읽습니다. commit 뒤 확인은 한 번 읽은 HEAD를 끝까지 씁니다.
4. hook·filter를 부르지 않는 명령(`rev-parse`, `ls-tree`, `cat-file`, `hash-object`, `config`, `remote`)은
   `/var/db/xcode_select_link`가 가리키는 Git을 바로 실행합니다. commit·update-index와, fsmonitor hook을 부를 수 있는 status·ls-files 등 나머지는
   `/usr/bin/git`으로 실행합니다. 중계 프로그램이 넣는 `SDKROOT` 등을 hook과 filter가 볼 수 있기 때문입니다. 링크나 파일이 없거나 `DEVELOPER_DIR`을 전달하면 `/usr/bin/git`을 씁니다.

index를 적용할 때 잠금 소유, split·sparse index, flags 확인은 바꾸지 않습니다.

## Alternatives

- 검사 횟수 줄이기: 다른 프로그램이 index를 바꾼 것을 놓칠 수 있어 채택하지 않았습니다.
- index 파일을 직접 해석: Git 형식을 다시 구현해야 하고 extension과 어긋날 수 있어 채택하지 않았습니다.
- blob 내용 보관: 저장된 결과를 다시 여는 검증이 실제 object를 읽지 않게 되어 채택하지 않았습니다.
- Git 라이브러리 연결: 시스템 Git을 쓰는 기존 결정과 맞지 않습니다.

## Consequences

- 실행기마다 최근 index 하나(최대 16MiB)와 그 목록을 메모리에 둡니다.
- 개발 도구 사용 조건에 동의하지 않은 기기에서는 조회가 되고 commit에서 안내가 나올 수 있습니다.

## Compatibility

파일 포맷, 공개 명령의 출력, FFI는 바뀌지 않습니다.

## Performance

컴포넌트를 함께 포함하는 같은 시험에서 Git 시작 횟수가 stage 47→25, 상태 조회 22→10, commit 31→13으로, 합계 100→48로
줄었습니다.

## Security

신뢰하지 않은 프로젝트에서는 전과 같이 프로세스를 만들지 않습니다. 실행 파일은 중계 프로그램과 같은 링크로 정합니다. 저장소가 이
경로를 바꿀 수 없습니다.

## Migration

없음.
