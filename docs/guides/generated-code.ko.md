# 생성 코드는 단방향입니다

[English](generated-code.md "생성 코드 사용 안내 영문판") · **한국어**

이 문서는 `stellar export`가 만드는 생성 코드(HTML·CSS·JavaScript·Swift·Kotlin)를 어떻게 다뤄야 하는지 설명합니다. 기준은
[기술 아키텍처 §17.3 코드 생성](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.md#173-코드-생성 "단방향 코드 생성의 지원 범위")과
[ADR-0142 결정 3 생성 파일 저장](../adr/ADR-0142-render-export-commands-writer-reconciliation-and-export-background-policy.md#결정-3---out-dir는-같은-생성-결과를-생성-파일-집합으로-씁니다 "출력 디렉터리와 사용자 파일 보호 규칙") 및 [결정 4 단방향 경고](../adr/ADR-0142-render-export-commands-writer-reconciliation-and-export-background-policy.md#결정-4-생성-코드는-다시-가져오지-않으며-그-사실을-파일-머리결과문서로-알립니다xxii53 "생성 코드에 역수입 제한을 표시하는 방법")입니다.
코드에서 확인한 내용은 `crates/codegen/src/output.rs`, `crates/ops/src/export_files.rs`,
`crates/ops/src/export_web_write.rs`, `tools/stellar-cli/src/export.rs` 기준입니다.

## 요약

- Stellar 문서가 원본입니다. 생성 코드는 결과물이고, 생성 코드를 고친 내용은 Stellar 문서로 돌아가지 않습니다.
- 생성 코드를 다시 읽어 문서로 바꾸는 명령·MCP 도구·앱 기능은 없습니다. 앞으로도 만들지 않습니다.
- 모습을 바꾸려면 Stellar 문서를 고친 뒤 다시 내보냅니다. 앱, `stellar apply`, MCP 편집 도구가 같은 문서 파일을 고칩니다.

## 생성 파일 머리 경고

`stellar export <대상> … --out-dir <디렉터리>`로 쓴 파일은 첫 줄(HTML은 `<!doctype html>` 다음 줄)에 형식별 주석으로 다음
문장을 담습니다.

```text
stellar:generated 이 파일은 Stellar가 생성합니다. 직접 고친 내용은 다음 생성 때 사라지고 Stellar로 가져오지 않습니다.
```

| 형식 | 주석 |
|---|---|
| HTML | `<!-- … -->` |
| CSS | `/* … */` |
| JavaScript·Swift·Kotlin | `// …` |

`--out-dir` 결과 JSON의 `result.notice`에도 같은 문장이 들어갑니다. JSON으로만 받는 결과(`--out-dir` 없음)는 파일이 아니라서
머리 경고를 넣지 않습니다.

## 출력 디렉터리와 사용자 파일

- 출력 디렉터리에는 생성 manifest(`.stellar-generated`)가 함께 쓰입니다. 다시 내보내면 manifest 목록의 파일만 새 결과로
  교체합니다(임시 디렉터리에 다 쓴 뒤 rename).
- 출력 디렉터리에 manifest 목록 밖 파일(사용자 코드)이 있으면 아무것도 바꾸지 않고 `export-user-files`로 실패합니다. 생성
  코드와 직접 쓴 코드는 다른 디렉터리에 둡니다.
- 생성 파일을 직접 고쳤다면 다음 내보내기 때 그 수정이 사라집니다. 고친 내용을 지키려면 생성 디렉터리 밖에서 생성 타입을
  감싸거나 확장합니다.

## 왜 다시 가져오지 않습니까

- 생성 코드는 문서의 투영입니다. 같은 문서와 옵션이면 같은 bytes가 나오지만([XXII.5.1 결정론적 출력](../task-reports/XXII.5.1.md "생성 파일의 순서와 형식을 고정하는 규칙")), 반대 방향은 하나로 정해지지
  않습니다. 생성 코드의 임의 수정을 문서 의미로 되돌리면 문서 원본과 생성 코드가 서로 다른 원본이 됩니다.
- Stellar의 Git 협업은 문서 파일의 semantic diff·merge를 기준으로 합니다. 생성 코드에서 온 변경은 그 기준 밖에서 들어오는
  두 번째 쓰기 경로가 됩니다.

## 확인 방법

- `tools/stellar-cli/src/export/tests.rs`의 `no_command_imports_generated_code_back`: 명령 목록에 생성 코드 가져오기
  명령이 없고, 생성 파일을 `stellar apply` 입력으로 주면 거부하며 문서가 바뀌지 않습니다.
- `crates/ops/src/export_files/tests.rs`의 `every_generated_file_starts_with_the_one_way_notice`: 모든 대상의 생성 파일
  머리에 경고가 있습니다.
