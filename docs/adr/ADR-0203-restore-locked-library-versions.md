# ADR-0203: 잠긴 라이브러리는 그 commit만 받고 공개하기 전에 확인함

## Status

Accepted

## Context

`stellar library fetch`는 저장소의 branch와 tag를 모두 받은 뒤 잠긴 commit을 찾았습니다. branch가 지워지거나 다시 쓰이면 잠긴 버전을 복원하지 못했습니다. content hash는 cache에 기록한 뒤에 비교했고, `stellar.yaml`을 바꾸고 잠금을 갱신하지 않아도 이전 버전을 알림 없이 받았습니다. Git 설정 때문에 실패해도 어떤 설정인지 알 수 없었습니다.

## Decision

- 잠금에 적힌 commit만 요청합니다. 서버가 거부하면 이전처럼 branch와 tag를 모두 받아 다시 찾습니다. 제한 시간을 넘긴 요청은 다시 시도하지 않습니다.
- content hash가 잠금과 다르면 cache entry와 index를 바꾸기 전에 실패합니다.
- `stellar.yaml`의 직접 의존성마다 이름, library id, 저장소, 버전이 같은 잠금 항목이 있어야 받습니다. 없으면 이름을 알리고 `library update`를 안내합니다.
- 받기에 실패했을 때 주소 치환, 프록시, 프로토콜 제한, SSH 명령, hook 경로 설정이 있으면 이름을 오류에 적습니다. 이름 가운데에는 주소가 들어갈 수 있어 `url.*.insteadof`처럼 가립니다.

## Alternatives

- 이런 Git 설정이 있으면 받기를 거부하는 안은 `https`를 `ssh`로 바꿔 쓰는 정상 환경까지 막아 쓰지 않았습니다.
- 받은 뒤 저장된 배치와 재정의를 함께 검사하는 안은 쓰지 않았습니다. Slot과 중첩 재정의는 올바른 저장 값이라 복원을 막을 이유가 없고, 참조 검사는 `validate`가 맡습니다.

## Consequences

지워진 branch의 commit도 서버가 제공하면 복원합니다. commit 요청을 거부하는 서버에서는 요청이 한 번 늘어납니다. 전이 의존성의 선언은 부모 라이브러리와 다시 대조하지 않습니다.

## Compatibility

명령 인자와 성공 결과는 같습니다. 잠금이 선언보다 오래되었으면 이제 `declaration-conflict`로 실패합니다. 파일 형식은 바뀌지 않습니다.

## Performance

첫 복원에서 다른 branch와 tag를 받지 않습니다. 시간은 측정하지 않았습니다.

## Security

저장소 주소를 오류에 적지 않습니다. 네트워크 권한과 인증 방식은 이전과 같습니다.

## Migration

필요 없습니다.
