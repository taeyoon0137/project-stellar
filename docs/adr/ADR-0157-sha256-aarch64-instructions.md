# ADR-0157: 저장소 SHA-256의 aarch64 SHA2 명령 경로

## Status

Accepted

## Context

저장소의 content hash는 SHA-256이고, 외부 의존성 없이 `crates/storage` 안에 일반 정수 연산으로 구현했습니다(ADR-0004).
ADR-0004는 "성능 요구가 확인되면 새 ADR로 교체"한다고 적었습니다.

텍스트 원본 저장(ADR-0059·ADR-0088)이 기본이 된 뒤 이 해시는 열기와 저장의 큰 몫이 되었습니다.

- 따뜻한 열기(cache 사용)도 stamp를 비교하려고 원본 전체를 읽고 해시합니다(`read_source` → `SourceBase::of`).
- 저장 한 번에 원본 전체 해시를 여러 번 합니다(저장 계획, 파일 쓰기 확인, stamp). 외부 변경 확인, chunk 읽기 검증,
  의미 Git도 같은 해시를 씁니다.

성능 점검(이번 작업의 지적 P12)이 잰 값입니다(Apple M3 Max, release). 50,000 node 합성 프로젝트(원본 약 36 MB)를
따뜻하게 열 때 246\~253 ms가 걸렸고, 그 가운데 `read_source`(원본 전체 읽기와 해시)가 104\~108 ms였습니다. 저장소 구현은
365\~368 MB/s였고, 같은 기계에서 aarch64 SHA2 명령으로 짠 구현은 2,257\~2,269 MB/s였습니다. 두 구현의 digest는 8가지
길이에서 같았습니다.

지원 CPU는 Apple silicon `arm64`뿐입니다(아키텍처 §5.1). Rust 표준 라이브러리 `core::arch::aarch64`에 SHA2 명령
intrinsic(`vsha256hq_u32`·`vsha256h2q_u32`·`vsha256su0q_u32`·`vsha256su1q_u32`)과 실행 중 기능 확인
(`std::arch::is_aarch64_feature_detected!`)이 있어 외부 crate 없이 쓸 수 있습니다.

## Decision

1. `crates/storage/src/hash/sha256.rs`의 512bit block 압축을 두 구현으로 둡니다.
   - **aarch64 SHA2 명령**: `#[target_feature(enable = "sha2")]` 함수 하나가 64 bytes 배수 입력의 block을 차례로
     압축합니다. state는 레지스터 두 개(ABCD·EFGH)에 두고 block마다 4 라운드씩 16번 처리합니다.
   - **일반 정수 연산 구현**: 지금 구현 그대로입니다.
2. 고르기는 실행 중에 합니다. `target_arch = "aarch64"`이고 `is_aarch64_feature_detected!("sha2")`가 참일 때만 명령
   경로를 쓰고, 그 밖에는 일반 구현을 씁니다. 명령 경로 값(`Engine::Aarch64Sha2`)은 이 확인을 통과해야만 만들어지므로
   `unsafe` 호출의 전제가 타입으로 지켜집니다. Apple silicon build는 `sha2`가 컴파일 때 켜져 있어 확인이 상수입니다.
3. 패딩·길이 처리는 한 벌이고 압축만 다릅니다. 그래서 공개 API(`ContentHash::compute`, `sha256:<hex>` 형식)와 결과
   bytes는 그대로입니다.
4. 두 구현을 함께 고정하는 시험을 둡니다.
   - FIPS 180-4 공식 test vector(빈 문자열, `abc`, 448·896 bit 메시지, `a` 1,000,000개)와 패딩 경계(55·56·63·64 bytes)를
     두 구현 모두에 적용합니다.
   - 0\~300 bytes 모든 길이와 1 MiB 이하 무작위 길이 40개(무작위 내용)에서 두 구현의 digest가 같은지 봅니다.
   - SHA2 명령이 있는 aarch64 build는 명령 경로를 고르는지 확인합니다(교차 시험이 실제로 두 구현을 비교한다는 확인).

## Alternatives

- **외부 crate(`sha2` 등)**: 승인 의존성을 늘립니다(ADR-0004의 의존성 0 원칙). 쓰는 명령은 같고 얻는 것이 없어
  고르지 않았습니다.
- **BLAKE3 등 다른 알고리즘**: 저장 형식(`sha256:` prefix)과 기존 데이터의 hash가 바뀌어 migration이 필요합니다
  (ADR-0004 Migration). 해시 비용은 명령 경로로 충분히 줄어 고르지 않았습니다.
- **metadata 지문(크기·수정 시각)으로 해시 건너뛰기**: 해시 비용 자체를 없애지만 같은 크기·시각의 다른 내용을 놓칠 수
  있어 정확성 위험이 있습니다. 외부 변경 확인과 함께 따로 판단할 일이라 이 결정에 넣지 않았습니다.
- **compile 때만 고르기(`cfg(target_feature = "sha2")`)**: Apple silicon만 보면 같지만, 같은 코드를 SHA2 명령이 없는
  aarch64 CPU용으로 build하면 일반 구현만 쓰게 됩니다. 실행 중 확인은 비용이 상수라 더 넓게 맞습니다.
- **다른 CPU 명령 경로**: 지원 CPU가 Apple silicon뿐이라(§5.1) 지금은 두지 않습니다. 다른 CPU는 일반 구현을 씁니다.

## Consequences

- 긍정: 해시 처리량이 약 6배가 되어 따뜻한 열기와 저장이 빨라집니다(Performance). 결과 bytes가 같아 기존 프로젝트,
  cache, stamp, golden 값이 그대로 맞습니다.
- 부정: `crates/storage`에 처음으로 `unsafe`가 들어갑니다. pointer load·store 네 곳과 명령 경로 호출 한 곳이고, 모두
  `SAFETY` 설명을 붙였습니다(`unsafe_op_in_unsafe_fn` lint 유지). 명령 경로가 틀리면 교차 시험과 공식 vector가 바로
  실패합니다.

## Compatibility

- 저장 형식, `ContentHash` 문자열, 공개 API, FFI가 바뀌지 않습니다. 같은 입력의 digest가 bit 단위로 같습니다(시험).
- 이 기계에서 변경 전 build가 만든 cache·stamp를 변경 뒤 build가 그대로 `Cache` 계획으로 열었습니다(측정 중 확인).

## Performance

Apple M3 Max(Mac15,11), macOS 27.2, release, 다른 작업이 함께 돌아 load average 10\~25인 상태에서 변경 전·후 build를 번갈아
같은 명령으로 쟀습니다(REF-MAC 판정 아님). 측정 도구는 저장소 밖 scratch harness이고, 변경 전은 기준 commit
`f678705f` 소스, 변경 후는 그 소스에 이 해시 변경만 더한 소스입니다.

| 항목 | 변경 전 | 변경 후 |
|---|---:|---:|
| `ContentHash::compute` 64 MiB 처리량 | 274\~365 MB/s | 2,090\~2,134 MB/s |
| `read_source` 50,000 node(원본 약 36 MB) | 107\~125 ms | 27\~31 ms |
| 앱 창 따뜻한 열기 50,000 node | 262\~304 ms | 159\~170 ms |
| 앱 창 따뜻한 열기 10,000 node(1회) | 59\~108 ms | 32\~33 ms |
| 이름 하나 바꾼 뒤 저장 10,000 node(반복 3번째부터) | 753\~817 ms | 634\~658 ms |

digest는 변경 전·후 모두 `sha256:e86ae9df…feecfa`(64 MiB + 37 bytes 입력)로 같았습니다.

## Security

- 해시는 무결성 확인용이고 비밀 값이 아니며, 알고리즘과 결과가 같아 보안 성질이 바뀌지 않습니다.
- `unsafe`는 길이를 미리 아는 범위 안의 load·store와, 기능 확인을 통과한 경우에만 하는 명령 경로 호출뿐입니다.

## Migration

필요 없습니다. 저장된 데이터의 hash 값과 형식이 같습니다.
