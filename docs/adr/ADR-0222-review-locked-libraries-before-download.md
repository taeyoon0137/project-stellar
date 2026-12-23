# ADR-0222: library를 받기 전에 목록을 확인함

## Status

Accepted (2026-12-23)

## Context

[ADR-0203](ADR-0203-restore-locked-library-versions.md)의 `stellar library fetch`는 lock에 있는 commit을 그대로 받습니다. 앱에서
같은 일을 하려면 사용자가 어느 저장소의 어느 commit을 받는지 먼저 보고 승인할 수 있어야 합니다.

## Decision

- 앱은 lock의 모든 library를 경로, 저장소 주소, commit, 이미 받았는지와 함께 보여 줍니다. 이 조회는 연결하지 않고 파일을 쓰지
  않습니다. 주소에 든 사용자 이름과 비밀번호는 `***`로 가리고 query는 뺍니다.
- 받기 요청은 확인한 목록의 revision을 넘깁니다. lock이 바뀌었으면 아무것도 받지 않습니다. 받는 단계와 검사는 CLI와 같은
  함수입니다.
- 확인한 주소를 바꿀 수 있는 Git 설정(`url.*.insteadOf`, `core.sshCommand`, `http.*.followRedirects`)이 있으면 받기 전에
  설정 이름을 알리고 멈춥니다. Git 설정을 읽지 못해도 받지 않습니다. CLI는 이 설정을 그대로 씁니다.
- 두 요청 모두 신뢰한 프로젝트에서만 동작합니다.

## Alternatives

- 설정으로 바뀐 주소를 계산해 보여 주기: SSH 명령과 redirect의 실제 목적지는 연결하기 전에 알 수 없습니다.
- 받은 뒤 문서의 사용처를 다시 검사해 실패로 알리기: 유효한 slot·중첩 override가 있는 문서도 실패합니다. 사용처 진단은 이미 창이
  library를 다시 읽을 때 만듭니다.

## Consequences

주소를 바꾸는 Git 설정을 쓰는 사용자는 앱 대신 CLI로 받아야 합니다. 저장소 서버가 첫 요청을 다른 주소로 넘기면 Git은 기본으로
따라갑니다. 이때도 받은 내용은 lock의 commit과 content hash로 검사합니다.

## Compatibility

FFI 함수 둘을 추가합니다. lock, `stellar.yaml`, cache 형식과 CLI 동작은 바뀌지 않습니다.

## Performance

조회는 lock과 cache를 한 번 읽습니다. 이미 받은 commit은 Git을 실행하지 않습니다.

## Security

`stellar_window_library_review`는 자격 증명을 뺀 주소만 돌려줍니다. 받은 내용은 기존 content hash와 library 검사를 통과해야 cache에
들어갑니다.

## Migration

필요 없습니다.
