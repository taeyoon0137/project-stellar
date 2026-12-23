# ADR-0186: 파일 잠금을 명시적으로 풀기

## Status

Accepted (2026-12-23)

## Context

저장 잠금, 저장 journal, 복구본 잠금은 파일을 닫아 `flock`을 풀었습니다. 같은 프로세스의 다른 thread가 Git 같은 자식 프로세스를
만드는 순간에는 자식이 exec 전까지 fd 사본을 가집니다. 그동안 잠금이 남아, 앞 저장이 끝난 직후의 저장이 `Busy`로 실패할 수
있습니다. [ADR-0072](ADR-0072-autosave-trigger.md)는 이 현상을 실험으로 확인하고 그대로 두었습니다.

창을 닫을 때의 자동 저장 시험이 저장 잠금 오류로 한 번 실패했습니다. 그 실패가 이 현상 때문이었는지는 직접 확인하지 못했습니다.

## Decision

1. 세 잠금은 `stellar_core_types::held_lock::HeldLock`을 씁니다. drop할 때 `File::unlock`으로 풉니다. `flock`은 open file
   description에 붙으므로 fd 사본이 남아 있어도 모두에게 바로 풀립니다.
2. 이미 잡힌 잠금은 지금처럼 기다리지 않고 `Busy`로 알립니다. 프로세스가 비정상 종료하면 OS가 풉니다.
3. 시험에서 자식 프로세스 생성과 저장을 떼어 놓던 장치는 없앱니다.

## Alternatives

- `Busy`에서 잠깐 기다리기: Save Now는 document thread에서 잠금을 잡으므로 기다리는 동안 편집과 그리기가 멈춥니다.

## Consequences

에이전트 lease 조정자는 놓을 때 항목 파일을 지우고, 공용 잠금은 기다려서 잡으므로 바꾸지 않았습니다.
