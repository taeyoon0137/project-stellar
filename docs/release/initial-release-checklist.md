# 초기 릴리스 수용 기준 체크리스트

- 생성 결과물입니다. 직접 고치지 않습니다. 원본은 아키텍처 §41(항목)과 [`acceptance-evidence.yaml`](acceptance-evidence.yaml)(증빙 연결)이고 `cargo xtask release-checklist`로 다시 만듭니다(XVI.11.9, ADR-0144).
- 증빙 종류: 자동(테스트 artifact 링크가 모두 유효), 수동(owner·증거·절차. `권장:` 절차는 선택 사항), 보류(ADR 결정), 미증빙(연결 없음 또는 링크 무효).
- 연결 행은 그 항목을 구현한 계획서 행이고 모두 원장(`planning/task-status.yaml`)에 있습니다. 행 상태는 원장이 기준이며 `cargo xtask release-checklist`가 verified가 아닌 행을 출력합니다. 이 체크리스트는 증빙 연결을 확인하며, 테스트 통과와 기준 장비 실행 판정은 G8 release report(XVI.11.7)가 합니다.

## 요약

| 항목 | 자동 | 수동 | 보류 | 미증빙 |
|---:|---:|---:|---:|---:|
| 30 | 25 | 4 | 1 | 0 |

## 플랫폼

| 항목 | 증빙 | 테스트 artifact | 연결 행 | 환경 |
|---|---|---|---|---|
| macOS 26 arm64 | 자동 | [`scripts/macos/release_build.sh`](../../scripts/macos/release_build.sh) · [`scripts/macos/rust_core_phase_check.sh`](../../scripts/macos/rust_core_phase_check.sh) | XVI.9.1 | DEV-MAC |
| Windows 11 x64 | 보류 | 보류: [`docs/adr/ADR-0006-windows-support-deferred.md`](../../docs/adr/ADR-0006-windows-support-deferred.md) — 2026-11-14 사용자 결정으로 Windows 지원을 보류했습니다. 초기 릴리스는 macOS만 냅니다. | XVI.10.1 | DEV-MAC |
| 네이티브 설치·서명·업데이트 | 자동 + 수동 | [`scripts/macos/bundle_check.sh`](../../scripts/macos/bundle_check.sh) · [`scripts/macos/release_build.sh`](../../scripts/macos/release_build.sh) · [`scripts/macos/smoke.sh`](../../scripts/macos/smoke.sh) · 수동: owner `product-owner`, 증거 [`docs/task-reports/XVI.9.4.md`](../../docs/task-reports/XVI.9.4.md), 절차: Developer ID 인증서와 notarization 자격 증명으로 scripts/macos/sign_release.sh, scripts/macos/notarize.sh를 실행하고 stapled ticket과 Gatekeeper 평가 결과를 릴리스 보고서에 기록합니다. 자격 증명은 저장소에 두지 않습니다. | XVI.9.2, XVI.9.3, XVI.9.4, XVI.9.5, XVI.9.6 | DEV-MAC |

## 성능

| 항목 | 증빙 | 테스트 artifact | 연결 행 | 환경 |
|---|---|---|---|---|
| 기준 하드웨어와 문서 규모에서 인터랙션 성능 게이트 통과 | 수동 | 수동: owner `product-owner`, 증거 [`docs/task-reports/XVI.4.4.md`](../../docs/task-reports/XVI.4.4.md), 절차: 권장: 기준 장비에서 다른 작업을 끝내고 cargo run --release -p xtask -- replay record-suite --dir <임시 폴더>로 재생 파일을 만든 뒤, 모든 파일을 cargo run --release -p xtask -- replay run <파일>... --gate --out <결과 파일>로 실행합니다. 종료 코드 0이면 통과입니다. 장비, 커밋, 결과 JSON을 릴리스 보고서에 기록합니다. | XVI.4.4, XVI.4.6, XVI.11.7 | REF-MAC |
| 10ms 통제 가능 상한 충족 | 수동 | 수동: owner `product-owner`, 증거 [`docs/task-reports/XVI.4.2.md`](../../docs/task-reports/XVI.4.2.md), 절차: 권장: 인터랙션 성능 게이트의 같은 실행이 확인합니다. 결과 JSON에서 모든 시나리오의 max_ns가 10000000 이하이고 over_limit가 0이면 됩니다. | XVI.4.2, XVI.4.4, XVI.11.7 | REF-MAC |
| 메모리 압박 시 크래시 없이 단계적 캐시 제거 | 수동 | 수동: owner `product-owner`, 증거 [`docs/task-reports/XVI.5.4.md`](../../docs/task-reports/XVI.5.4.md), 절차: 권장: 릴리스 후보 앱에서 이미지와 텍스트가 많은 프로젝트를 열고 여러 View를 오가며 캐시를 채웁니다. macOS의 memory_pressure 도구로 경고 단계와 위험 단계를 차례로 만들고, 활동 상태 보기에서 앱의 메모리가 단계마다 줄어드는지 봅니다. 앱이 종료되지 않고 화면과 저장하지 않은 편집이 그대로여야 합니다. | XI.8.7, XVI.5.4 | DEV-MAC |

## 문서

| 항목 | 증빙 | 테스트 artifact | 연결 행 | 환경 |
|---|---|---|---|---|
| StableId 기반 모델 | 자동 | [`crates/project/src/create.rs::editable_project_is_openable_and_original_files_survive_every_outcome`](../../crates/project/src/create.rs) · [`tests/integration/tests/e2e_new_project_reopen.rs::new_project_edit_save_close_reopen_keeps_semantic_snapshot`](../../tests/integration/tests/e2e_new_project_reopen.rs) | III.1.1 | DEV-MAC |
| 결정론적 레이아웃·텍스트·표현식 | 자동 | [`crates/layout/tests/css_conformance.rs::css_fixtures_match_browser_border_boxes`](../../crates/layout/tests/css_conformance.rs) · [`crates/text/src/golden.rs::logical_layout_matches_golden`](../../crates/text/src/golden.rs) · [`crates/expressions/tests/evaluator_golden_corpus.rs::every_result_matches_golden_bytes`](../../crates/expressions/tests/evaluator_golden_corpus.rs) | X.11.1, X.10.7, VIII.4.6 | DEV-MAC |
| Frame·Fragment·Shape·Path·Text·Image·ComponentInstance | 자동 | [`crates/document/src/record_codec.rs::node_record_round_trips_every_payload_kind`](../../crates/document/src/record_codec.rs) · [`crates/project/tests/text_project.rs::full_semantic_corpus_round_trips_through_text_files`](../../crates/project/tests/text_project.rs) | VI.2.1, IX.2.1 | DEV-MAC |
| Button·TextInput·Modal·List Control 계약 | 자동 | [`crates/codegen/src/web/tests.rs::site_profile_maps_to_golden_html_and_passes_static_check`](../../crates/codegen/src/web/tests.rs) | IX.6.2, IX.6.3, IX.6.4, IX.8.4 | DEV-MAC |
| Component Property·Slot·Binding·View Variant | 자동 | [`crates/project/src/document_io/source_v4/freeze_tests.rs::schema_four_hex_files_still_read_and_rewrite_as_formulas`](../../crates/project/src/document_io/source_v4/freeze_tests.rs) · [`crates/project/src/document_io/source_v4/incremental_tests.rs::incremental_encoding_of_a_mixed_document_equals_the_full_encoding_after_each_kind_of_edit`](../../crates/project/src/document_io/source_v4/incremental_tests.rs) · [`tests/integration/tests/e2e_new_project_reopen.rs::new_project_edit_save_close_reopen_keeps_semantic_snapshot`](../../tests/integration/tests/e2e_new_project_reopen.rs) | IX.1.2, IX.3.1, VIII.6.1, IX.10.7 | DEV-MAC |
| 접근성 의미 트리 | 자동 | [`crates/accessibility/src/generate.rs::expected_tree_fixture_passes`](../../crates/accessibility/src/generate.rs) | IX.8.1, IX.8.4 | DEV-MAC |

## 저장

| 항목 | 증빙 | 테스트 artifact | 연결 행 | 환경 |
|---|---|---|---|---|
| 프로젝트 폴더 열기 | 자동 | [`tests/integration/tests/e2e_new_project_reopen.rs::new_project_edit_save_close_reopen_keeps_semantic_snapshot`](../../tests/integration/tests/e2e_new_project_reopen.rs) · [`crates/ffi/src/lib.rs::create_via_abi_reopens_in_an_editable_window_and_preserves_existing_folder`](../../crates/ffi/src/lib.rs) | V.4.4, XII.6.2 | DEV-MAC |
| YAML 매니페스트와 Lock | 자동 | [`tests/integration/tests/library_lock_integrity.rs::lock_records_entry_hash_and_tampered_cache_is_corruption_without_other_commit`](../../tests/integration/tests/library_lock_integrity.rs) · [`tests/integration/tests/library_product_open.rs::window_and_headless_open_report_the_same_missing_library_diagnostic`](../../tests/integration/tests/library_product_open.rs) | IV.1.1, IV.1.6 | DEV-MAC |
| 세대 기반 원자적 저장 | 자동 | [`crates/storage/src/journal/tests.rs::fault_matrix_recovers_exactly_one_generation`](../../crates/storage/src/journal/tests.rs) | V.2.5, V.4.3, V.5.3 | DEV-MAC |
| 지연 자동 저장 | 자동 | [`crates/runtime/src/app/autosave/pipeline_tests.rs::edits_are_saved_once_after_the_debounce`](../../crates/runtime/src/app/autosave/pipeline_tests.rs) · [`crates/runtime/src/app/autosave/pipeline_tests.rs::external_change_over_a_dirty_window_is_reconciled_and_autosave_resumes`](../../crates/runtime/src/app/autosave/pipeline_tests.rs) | XIII.1.1, XIII.1.3, XIII.1.5 | DEV-MAC |
| 복구 스냅샷 | 자동 | [`tests/integration/tests/e2e_autosave_crash_recovery.rs::crash_after_checkpoint_relaunch_restore_and_working_tree`](../../tests/integration/tests/e2e_autosave_crash_recovery.rs) · [`crates/runtime/src/app/recovery/lifecycle_tests.rs::startup_probe_offers_the_newest_checkpoint_and_both_choices_apply`](../../crates/runtime/src/app/recovery/lifecycle_tests.rs) | XIII.8.1, XIII.8.7, XVI.11.5 | DEV-MAC |
| 손상 시 정상 세대 복구 | 자동 | [`crates/project/src/cache_tests.rs::a_damaged_cache_is_rebuilt_from_the_text_source`](../../crates/project/src/cache_tests.rs) | V.4.5, V.4.6 | DEV-MAC |

## Git

| 항목 | 증빙 | 테스트 artifact | 연결 행 | 환경 |
|---|---|---|---|---|
| 시스템 Git 탐지 | 자동 | [`crates/project/src/create.rs::editable_project_is_openable_and_original_files_survive_every_outcome`](../../crates/project/src/create.rs) | IV.3.1, IV.3.8 | DEV-MAC |
| 프로젝트 init·Clone | 자동 | [`crates/project/src/create.rs::editable_project_is_openable_and_original_files_survive_every_outcome`](../../crates/project/src/create.rs) · [`crates/project/src/clone.rs::clone_runs_inside_an_owner_only_staging_directory`](../../crates/project/src/clone.rs) | IV.4.4, IV.6.2 | DEV-MAC |
| `main` 브랜치와 최초 commit | 자동 | [`crates/ffi/src/lib.rs::create_via_abi_reopens_in_an_editable_window_and_preserves_existing_folder`](../../crates/ffi/src/lib.rs) · [`crates/project/src/create.rs::editable_project_is_openable_and_original_files_survive_every_outcome`](../../crates/project/src/create.rs) | IV.4.4, IV.4.6 | DEV-MAC |
| Status·Semantic Diff | 자동 | [`tools/stellar-cli/tests/git.rs::status_stage_commit_then_git_log_shows_commit`](../../tools/stellar-cli/tests/git.rs) | XIV.4.1, XIV.4.2 | DEV-MAC |
| 객체·속성 Stage·Unstage | 자동 | [`tools/stellar-cli/tests/git.rs::status_stage_commit_then_git_log_shows_commit`](../../tools/stellar-cli/tests/git.rs) · [`crates/semantic-diff/src/stage.rs::unstaging_one_of_two_staged_changes_inverts_it_on_the_index`](../../crates/semantic-diff/src/stage.rs) | XIV.5.1, XIV.6.2, XIV.6.5 | DEV-MAC |
| Commit·Push | 자동 + 수동 | [`tools/stellar-cli/tests/git.rs::status_stage_commit_then_git_log_shows_commit`](../../tools/stellar-cli/tests/git.rs) · 수동: owner `product-owner`, 증거 [`docs/task-reports/XIV.9.5.md`](../../docs/task-reports/XIV.9.5.md), 절차: 권장: Commit은 위 테스트가 확인하고 Push는 직접 확인합니다. 원격이 연결된 시험 프로젝트에서 commit을 만든 뒤 릴리스 후보의 Push 기능을 실행합니다. git ls-remote가 보여 주는 원격 브랜치의 commit이 로컬 HEAD와 같아야 합니다. 원격에만 있는 commit을 만든 뒤 다시 Push하면 거부되고 원격이 그대로여야 합니다. | XIV.8.4, XIV.9.5, XVI.11.2 | DEV-MAC |
| 기존 빈 GitHub 원격 연결 | 수동 | 수동: owner `product-owner`, 증거 [`docs/task-reports/XIV.9.3.md`](../../docs/task-reports/XIV.9.3.md), 절차: 권장: GitHub에 빈 시험 저장소 하나와 commit이 있는 시험 저장소 하나를 만듭니다. 릴리스 후보에서 빈 저장소를 원격으로 연결하면 성공하고 git remote -v에 그 주소가 나와야 합니다. commit이 있는 저장소를 연결하면 거부하고 Clone을 안내해야 하며 원격 설정이 바뀌지 않아야 합니다. | XIV.9.2, XIV.9.3, XVI.11.2 | DEV-MAC |
| Semantic Conflict 해결 | 자동 | [`tools/stellar-cli/tests/text_source_git.rs::a_real_text_source_conflict_is_listed_and_resolved_to_theirs`](../../tools/stellar-cli/tests/text_source_git.rs) · [`crates/semantic-merge/src/merge.rs::conflict_matrix`](../../crates/semantic-merge/src/merge.rs) | XIV.12.3, XIV.14.4, XVI.11.3 | DEV-MAC |

## 라이브러리

| 항목 | 증빙 | 테스트 artifact | 연결 행 | 환경 |
|---|---|---|---|---|
| Git 의존성 선언·잠금 | 자동 | [`tests/integration/tests/library_lock_integrity.rs::lock_records_entry_hash_and_tampered_cache_is_corruption_without_other_commit`](../../tests/integration/tests/library_lock_integrity.rs) | XV.1.1, XV.4.2, XV.4.4 | DEV-MAC |
| 외부 공용 캐시 | 자동 | [`tests/integration/tests/library_lock_integrity.rs::lock_records_entry_hash_and_tampered_cache_is_corruption_without_other_commit`](../../tests/integration/tests/library_lock_integrity.rs) | XV.3.1, XV.3.6 | DEV-MAC |
| 읽기 전용 로드 | 자동 | [`crates/dependencies/src/read_only.rs::library_definitions_are_read_only_and_only_public_overrides_pass`](../../crates/dependencies/src/read_only.rs) | XV.5.3 | DEV-MAC |
| 여러 버전 동시 로드와 경고 | 자동 | [`crates/dependencies/src/graph.rs::two_versions_of_one_library_yield_exactly_one_warning`](../../crates/dependencies/src/graph.rs) | XV.2.1, XV.2.5, XVI.11.4 | DEV-MAC |
