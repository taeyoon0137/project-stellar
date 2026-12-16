# 예제 플러그인

[English](README.md "Read this guide in English") · **한국어**

검증용 예제 패키지입니다. [플러그인 SDK 설계(ADR-0140)](../../docs/adr/ADR-0140-plugin-sdk-wasm-and-collaboration-api.md "플러그인 SDK 설계(ADR-0140) 살펴보기")에서 설계 근거를 확인하세요.

```plaintext
examples/plugins/
├── wasm-batch.stellar-plugin/    JS↔WASM batch buffer 예제(DOM은 ui/main.js, 계산 연결은 ui/compute.js)
└── collab-sample.stellar-plugin/ 협업 provider 예제(Stellar 공식 service 없음)
```

- 각 package의 `ui/sdk/`와 `wasm/compute.wasm`은 `sdk/plugin/`에서 생성한 사본입니다. 손으로 고치지 않고
  `cargo run -p stellar-plugin-host --bin stellar-plugin-bindgen`으로 다시 씁니다(package 안 symlink는 금지).
- `collab-sample`은 검증용입니다. 원격 전달은 `relay`(send·onMessage)이고 WebView에서는 같은 origin BroadcastChannel을
  씁니다. 실제 provider는 자기 service를 `network` 권한으로 연결합니다. 협업 metadata는 `plugins/<plugin-id>/session.json`에만
  씁니다.
- `collab-sample`의 diff→command 표는 semantic-diff 공통 key(`VISIBLE`·`LOCKED`·`DISPLAY_NAME`)만 다룹니다.

검증:

- `cargo test -p stellar-plugin-host --test boundary_lint`: package 검증, 책임 경계 lint 지적 0, WASM batch 계산 실행.
- `cargo test -p stellar-plugin-host --test collab_two_instance`: 두 사본 two-instance smoke와 provider 형식 검사.
