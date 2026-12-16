# One-way code generation

**English** · [한국어](generated-code.ko.md "Korean edition of the generated code guide")

This guide covers HTML, CSS, JavaScript, Swift and Kotlin output from `stellar export`. The policy comes from
[Architecture §17.3 on code generation](../PROJECT_STELLAR_TECHNICAL_ARCHITECTURE.en.md#173-code-generation "Scope of one-way code generation") and
[ADR-0142 decision 3 on writing generated files](../adr/ADR-0142-render-export-commands-writer-reconciliation-and-export-background-policy.md#결정-3---out-dir는-같은-생성-결과를-생성-파일-집합으로-씁니다 "Output directories and protection of user files") and [decision 4 on one-way export notices](../adr/ADR-0142-render-export-commands-writer-reconciliation-and-export-background-policy.md#결정-4-생성-코드는-다시-가져오지-않으며-그-사실을-파일-머리결과문서로-알립니다xxii53 "How generated files explain the import restriction").
Implementation references include `crates/codegen/src/output.rs`, `crates/ops/src/export_files.rs`,
`crates/ops/src/export_web_write.rs` and `tools/stellar-cli/src/export.rs`.

## Overview

- The Stellar document is the source of truth. Changes to generated code never flow back into the document.
- Importing generated code through the CLI, MCP or app is outside the roadmap. Automatic synchronization is also out of scope.
- To change the appearance, edit the document and export it again. The app, `stellar apply` and MCP editing tools work on the same document files.

## Notice in generated files

Files written by `stellar export <target> … --out-dir <directory>` start with the following comment. In HTML it follows the `<!doctype html>` line.

```text
stellar:generated 이 파일은 Stellar가 생성합니다. 직접 고친 내용은 다음 생성 때 사라지고 Stellar로 가져오지 않습니다.
```

The notice says that Stellar generated the file, that the next export will overwrite manual edits and that Stellar will never import them.

| Format | Comment |
| --- | --- |
| HTML | `<!-- … -->` |
| CSS | `/* … */` |
| JavaScript, Swift, Kotlin | `// …` |

When you use `--out-dir`, the JSON response also carries this message in `result.notice`. JSON-only output omits the file header.

## Output directories and user files

- The output directory contains a manifest named `.stellar-generated`. On the next export, Stellar replaces only the files listed there. It writes to a temporary directory before renaming it.
- If the directory contains any files outside the manifest, the export fails with `export-user-files` and leaves the directory untouched. Keep handwritten code in another directory.
- To keep custom behavior across exports, wrap or extend generated types outside the output directory.

## Why the export is one-way

The same design and options produce identical bytes ([XXII.5.1 Deterministic output](../task-reports/XXII.5.1.md "Stable ordering and formatting for generated files")). A change to those bytes can have several possible meanings in the design. Importing an arbitrary edit would create a second source of truth and bypass the semantic diff and merge rules used for Git collaboration.

## Verification references

- `no_command_imports_generated_code_back` in `tools/stellar-cli/src/export/tests.rs` checks that the CLI has no import command and that `stellar apply` rejects a generated file without changing the document.
- `every_generated_file_starts_with_the_one_way_notice` in `crates/ops/src/export_files/tests.rs` checks the notice for every output target.
