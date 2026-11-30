# 초기 릴리스 수용 기준 체크리스트

- 생성 결과물입니다. 직접 고치지 않습니다. 원본은 아키텍처 §41(항목)과 [`acceptance-evidence.yaml`](acceptance-evidence.yaml)(증빙 연결)이고 `cargo xtask release-checklist`로 다시 만듭니다(XVI.11.9, ADR-0144).
- 증빙 종류: 자동(테스트 artifact 링크가 모두 유효), 수동(owner·증거·절차), 보류(ADR 결정), 미증빙(연결 없음 또는 링크 무효).
- 연결 행은 그 항목을 구현한 계획서 행이고 모두 원장(`planning/task-status.yaml`)에 있습니다. 행 상태는 원장이 기준이며 `cargo xtask release-checklist`가 verified가 아닌 행을 출력합니다. 이 체크리스트는 증빙 연결을 확인하며, 테스트 통과와 기준 장비 실행 판정은 G8 release report(XVI.11.7)가 합니다.

## 요약

| 항목 | 자동 | 수동 | 보류 | 미증빙 |
|---:|---:|---:|---:|---:|
| 30 | 29 | 0 | 1 | 0 |

## 플랫폼

| 항목 | 증빙 | 테스트 artifact | 연결 행 | 환경 |
|---|---|---|---|---|
| macOS 26 arm64 | 자동 | [`scripts/macos/release_build.sh`](../../scripts/macos/release_build.sh) · [`scripts/macos/rust_core_phase_check.sh`](../../scripts/macos/rust_core_phase_check.sh) | XVI.9.1 | DEV-MAC |
| Windows 11 x64 | 보류 | 보류: [`docs/adr/ADR-0006-windows-support-deferred.md`](../../docs/adr/ADR-0006-windows-support-deferred.md) — 2026-11-14 사용자 결정으로 Windows 지원을 보류했습니다. 초기 릴리스는 macOS만 냅니다. | XVI.10.1 | DEV-MAC |
| 네이티브 설치·서명·업데이트 | 자동 + 수동 | [`scripts/macos/bundle_check.sh`](../../scripts/macos/bundle_check.sh) · [`scripts/macos/sign_release.sh`](../../scripts/macos/sign_release.sh) · [`scripts/macos/release_build.sh`](../../scripts/macos/release_build.sh) · [`scripts/macos/smoke.sh`](../../scripts/macos/smoke.sh) · 수동: owner `product-owner`, 증거 [`docs/task-reports/XVI.9.4.md`](../../docs/task-reports/XVI.9.4.md), 절차: Developer ID 인증서와 notarization 자격 증명으로 scripts/macos/sign_release.sh, scripts/macos/notarize.sh를 실행하고 stapled ticket과 Gatekeeper 평가 결과를 릴리스 보고서에 기록합니다. 자격 증명은 저장소에 두지 않습니다. | XVI.9.2, XVI.9.3, XVI.9.4, XVI.9.5, XVI.9.6 | DEV-MAC |

## 성능

| 항목 | 증빙 | 테스트 artifact | 연결 행 | 환경 |
|---|---|---|---|---|
| 기준 하드웨어와 문서 규모에서 인터랙션 성능 게이트 통과 | 자동 | [`tools/xtask/src/replay/tests.rs::every_supported_scenario_yields_the_requested_samples`](../../tools/xtask/src/replay/tests.rs) · [`tools/xtask/src/replay/tests.rs::scenarios_exercise_their_engine_paths`](../../tools/xtask/src/replay/tests.rs) · [`crates/diagnostics/src/analyzer.rs::gate_threshold_boundaries`](../../crates/diagnostics/src/analyzer.rs) | XVI.4.4, XVI.4.6, XVI.11.7 | REF-MAC |
| 10ms 통제 가능 상한 충족 | 자동 | [`crates/diagnostics/src/analyzer.rs::thousand_sample_reference_and_limit_boundary`](../../crates/diagnostics/src/analyzer.rs) · [`crates/diagnostics/src/analyzer.rs::only_predefined_codes_exclude_samples`](../../crates/diagnostics/src/analyzer.rs) | XVI.4.2, XVI.4.4, XVI.11.7 | REF-MAC |
| 메모리 압박 시 크래시 없이 단계적 캐시 제거 | 자동 | [`crates/renderer-core/src/glyph/atlas/tests.rs::memory_pressure_keeps_protected_pages_then_converges`](../../crates/renderer-core/src/glyph/atlas/tests.rs) · [`crates/renderer-metal/src/tests/errors.rs::memory_pressure_rejects_allocations_with_events`](../../crates/renderer-metal/src/tests/errors.rs) | XI.8.7, XVI.5.4 | DEV-MAC |

## 문서

| 항목 | 증빙 | 테스트 artifact | 연결 행 | 환경 |
|---|---|---|---|---|
| StableId 기반 모델 | 자동 | [`crates/core-types/src/ids.rs::generated_ids_are_v7_and_time_ordered`](../../crates/core-types/src/ids.rs) · [`crates/document/src/model.rs::to_records_replaces_parent_handles_with_stable_ids`](../../crates/document/src/model.rs) | III.1.1 | DEV-MAC |
| 결정론적 레이아웃·텍스트·표현식 | 자동 | [`crates/layout/tests/css_conformance.rs::css_fixture_inputs_are_deterministic`](../../crates/layout/tests/css_conformance.rs) · [`crates/text/src/golden.rs::logical_layout_bytes_are_identical_across_independent_runs`](../../crates/text/src/golden.rs) · [`crates/expressions/src/vm.rs::ast_and_bytecode_results_match_on_fixture_corpus`](../../crates/expressions/src/vm.rs) | X.11.1, X.10.7, VIII.4.6 | DEV-MAC |
| Frame·Fragment·Shape·Path·Text·Image·ComponentInstance | 자동 | [`crates/document/src/record_codec.rs::node_record_round_trips_every_payload_kind`](../../crates/document/src/record_codec.rs) · [`crates/document/src/record_codec.rs::component_instance_conformance_corpus`](../../crates/document/src/record_codec.rs) | VI.2.1, IX.2.1 | DEV-MAC |
| Button·TextInput·Modal·List Control 계약 | 자동 | [`crates/document/src/control/button.rs::complete_button_has_no_issues`](../../crates/document/src/control/button.rs) · [`crates/document/src/control/modal.rs::complete_modal_has_no_issues`](../../crates/document/src/control/modal.rs) · [`crates/document/src/control/list.rs::complete_list_has_no_issues`](../../crates/document/src/control/list.rs) · [`crates/accessibility/src/control.rs::text_input_golden_tree`](../../crates/accessibility/src/control.rs) | IX.6.2, IX.6.3, IX.6.4, IX.8.4 | DEV-MAC |
| Component Property·Slot·Binding·View Variant | 자동 | [`crates/document/src/component/property.rs::property_round_trips_and_default_is_required_in_bytes`](../../crates/document/src/component/property.rs) · [`crates/document/src/component/slot.rs::slot_and_library_round_trip`](../../crates/document/src/component/slot.rs) · [`crates/bindings/src/binding.rs::bindings_round_trip_through_canonical_bytes`](../../crates/bindings/src/binding.rs) · [`crates/document/src/view_variant/resolver.rs::specific_overrides_general_and_missing_combinations_use_general_only`](../../crates/document/src/view_variant/resolver.rs) | IX.1.2, IX.3.1, VIII.6.1, IX.10.7 | DEV-MAC |
| 접근성 의미 트리 | 자동 | [`crates/accessibility/src/generate.rs::expected_tree_fixture_passes`](../../crates/accessibility/src/generate.rs) · [`crates/accessibility/src/snapshot.rs::snapshot_bytes_match_cross_platform_golden`](../../crates/accessibility/src/snapshot.rs) | IX.8.1, IX.8.4 | DEV-MAC |

## 저장

| 항목 | 증빙 | 테스트 artifact | 연결 행 | 환경 |
|---|---|---|---|---|
| 프로젝트 폴더 열기 | 자동 | [`crates/project/src/probe.rs::normal_project_probes_successfully`](../../crates/project/src/probe.rs) · [`crates/runtime/tests/app_runtime.rs::opens_a_valid_project_and_publishes_state_before_the_event`](../../crates/runtime/tests/app_runtime.rs) | V.4.4, XII.6.2 | DEV-MAC |
| YAML 매니페스트와 Lock | 자동 | [`crates/project/src/manifest.rs::full_round_trips`](../../crates/project/src/manifest.rs) · [`crates/project/src/lock.rs::lock_text_round_trips_through_writer_and_loader`](../../crates/project/src/lock.rs) · [`tools/xtask/src/conformance/tests.rs::on_disk_corpus_drift_is_exactly_known`](../../tools/xtask/src/conformance/tests.rs) | IV.1.1, IV.1.6 | DEV-MAC |
| 세대 기반 원자적 저장 | 자동 | [`crates/storage/src/save/fault_matrix.rs::every_fault_point_leaves_exactly_one_openable_generation`](../../crates/storage/src/save/fault_matrix.rs) · [`crates/storage/src/generation/current.rs::replace_is_atomic_under_fault_injection`](../../crates/storage/src/generation/current.rs) | V.2.5, V.4.3, V.5.3 | DEV-MAC |
| 지연 자동 저장 | 자동 | [`crates/runtime/src/app/autosave.rs::edits_are_saved_once_after_the_debounce`](../../crates/runtime/src/app/autosave.rs) · [`crates/runtime/src/app/autosave.rs::save_now_merges_the_pending_autosave`](../../crates/runtime/src/app/autosave.rs) | XIII.1.1, XIII.1.3, XIII.1.5 | DEV-MAC |
| 복구 스냅샷 | 자동 | [`tests/integration/tests/e2e_autosave_crash_recovery.rs::crash_after_checkpoint_relaunch_restore_and_working_tree`](../../tests/integration/tests/e2e_autosave_crash_recovery.rs) · [`crates/runtime/src/app/recovery/lifecycle_tests.rs::checkpoint_is_debounced_into_app_data_and_never_into_the_project_folder`](../../crates/runtime/src/app/recovery/lifecycle_tests.rs) | XIII.8.1, XIII.8.7, XVI.11.5 | DEV-MAC |
| 손상 시 정상 세대 복구 | 자동 | [`crates/storage/src/generation/scanner.rs::two_newest_corrupted_falls_back_to_third`](../../crates/storage/src/generation/scanner.rs) · [`crates/storage/src/generation/open.rs::corrupt_current_falls_back_read_only_without_disk_change`](../../crates/storage/src/generation/open.rs) | V.4.5, V.4.6 | DEV-MAC |

## Git

| 항목 | 증빙 | 테스트 artifact | 연결 행 | 환경 |
|---|---|---|---|---|
| 시스템 Git 탐지 | 자동 | [`crates/git-porcelain/src/discovery.rs::priority_order_user_then_known_then_path`](../../crates/git-porcelain/src/discovery.rs) · [`crates/git-porcelain/src/capability.rs::real_system_git_probe_matches_direct_outputs`](../../crates/git-porcelain/src/capability.rs) | IV.3.1, IV.3.8 | DEV-MAC |
| 프로젝트 init·Clone | 자동 | [`crates/project/src/create.rs::git_init_failure_before_commit_rolls_back_folder`](../../crates/project/src/create.rs) · [`crates/project/src/clone.rs::clone_success_renames_to_final`](../../crates/project/src/clone.rs) | IV.4.4, IV.6.2 | DEV-MAC |
| `main` 브랜치와 최초 commit | 자동 | [`crates/git-porcelain/src/repo.rs::git_init_creates_main_branch`](../../crates/git-porcelain/src/repo.rs) · [`crates/git-porcelain/src/repo.rs::initial_commit_has_exact_message_and_clean_tree`](../../crates/git-porcelain/src/repo.rs) | IV.4.4, IV.4.6 | DEV-MAC |
| Status·Semantic Diff | 자동 | [`crates/semantic-diff/src/status.rs::partial_staged_fixture_is_classified_exactly`](../../crates/semantic-diff/src/status.rs) · [`tests/integration/tests/git_snapshot_diff.rs::head_index_and_working_tree_snapshots_diff_and_round_trip`](../../tests/integration/tests/git_snapshot_diff.rs) | XIV.4.1, XIV.4.2 | DEV-MAC |
| 객체·속성 Stage·Unstage | 자동 | [`crates/semantic-diff/src/stage.rs::staging_every_change_reproduces_the_working_tree`](../../crates/semantic-diff/src/stage.rs) · [`crates/runtime/src/staging/engine_tests.rs::partial_same_chunk_property_stage_unstage_commit`](../../crates/runtime/src/staging/engine_tests.rs) | XIV.5.1, XIV.6.2, XIV.6.5 | DEV-MAC |
| Commit·Push | 자동 | [`tests/integration/tests/e2e_partial_stage_push.rs::partial_property_stage_commit_connect_empty_github_remote_and_push`](../../tests/integration/tests/e2e_partial_stage_push.rs) · [`crates/git-porcelain/src/remote/push.rs::normal_push_fixture`](../../crates/git-porcelain/src/remote/push.rs) | XIV.8.4, XIV.9.5, XVI.11.2 | DEV-MAC |
| 기존 빈 GitHub 원격 연결 | 자동 | [`crates/git-porcelain/src/remote/connect.rs::empty_and_non_empty_bare_repo_fixture`](../../crates/git-porcelain/src/remote/connect.rs) · [`tests/integration/tests/e2e_partial_stage_push.rs::github_url_validation_is_a_pure_unit_without_git`](../../tests/integration/tests/e2e_partial_stage_push.rs) | XIV.9.2, XIV.9.3, XVI.11.2 | DEV-MAC |
| Semantic Conflict 해결 | 자동 | [`tests/integration/tests/e2e_branch_conflict_resolve.rs::two_branch_conflict_is_resolved_semantically_and_added`](../../tests/integration/tests/e2e_branch_conflict_resolve.rs) · [`crates/semantic-merge/tests/conformance_corpus.rs::official_implementation_passes_the_corpus`](../../crates/semantic-merge/tests/conformance_corpus.rs) | XIV.12.3, XIV.14.4, XVI.11.3 | DEV-MAC |

## 라이브러리

| 항목 | 증빙 | 테스트 artifact | 연결 행 | 환경 |
|---|---|---|---|---|
| Git 의존성 선언·잠금 | 자동 | [`crates/project/src/lock.rs::multi_version_same_library_round_trips`](../../crates/project/src/lock.rs) · [`tests/integration/tests/library_lock_integrity.rs::lock_records_entry_hash_and_tampered_cache_is_corruption_without_other_commit`](../../tests/integration/tests/library_lock_integrity.rs) | XV.1.1, XV.4.2, XV.4.4 | DEV-MAC |
| 외부 공용 캐시 | 자동 | [`crates/dependencies/src/cache_index.rs::cache_lives_in_app_data_and_project_git_status_is_unchanged`](../../crates/dependencies/src/cache_index.rs) · [`crates/dependencies/src/cache_index.rs::cache_root_inside_project_is_rejected`](../../crates/dependencies/src/cache_index.rs) | XV.3.1, XV.3.6 | DEV-MAC |
| 읽기 전용 로드 | 자동 | [`tests/integration/tests/library_read_only_commands.rs::editing_library_definition_is_rejected_and_public_override_succeeds`](../../tests/integration/tests/library_read_only_commands.rs) · [`crates/dependencies/src/library_snapshot.rs::cached_snapshot_is_read_under_shared_lock_and_detached_after`](../../crates/dependencies/src/library_snapshot.rs) | XV.5.3 | DEV-MAC |
| 여러 버전 동시 로드와 경고 | 자동 | [`crates/dependencies/src/graph.rs::two_versions_of_one_library_yield_exactly_one_warning`](../../crates/dependencies/src/graph.rs) · [`tests/integration/tests/e2e_library_versions_update.rs::two_versions_warning_update_and_removed_override_property`](../../tests/integration/tests/e2e_library_versions_update.rs) | XV.2.1, XV.2.5, XVI.11.4 | DEV-MAC |
