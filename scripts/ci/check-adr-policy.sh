#!/usr/bin/env bash
#
# check-adr-policy.sh (I.4.4)
#   변경된 경로 집합에 ADR 보호 경로 정책(`cargo xtask validate-adr`)을 적용합니다.
#
#   범위 결정:
#     - PR: origin/<base>..HEAD
#     - BASELINE_REF 설정 시: <BASELINE_REF>..HEAD
#     - 그 외: 직전 commit 1개
#
set -euo pipefail

if [ -n "${GITHUB_BASE_REF:-}" ]; then
  git fetch --no-tags --depth=200 origin "$GITHUB_BASE_REF" >/dev/null 2>&1 || true
  base="origin/${GITHUB_BASE_REF}"
elif [ -n "${BASELINE_REF:-}" ]; then
  base="${BASELINE_REF}"
else
  base="HEAD~1"
fi

# 이름 변경은 옛 경로도 함께 보고, 비 ASCII 경로는 그대로 받습니다. git이 실패하면 여기서 중단합니다.
diff_names() { git -c core.quotePath=false diff --no-renames --name-only "$@" "${base}..HEAD"; }
changed="$(diff_names)"
# 지운 ADR은 변경을 설명하지 못하므로 뺍니다.
deleted="$(diff_names --diff-filter=D)"

paths=()
while IFS= read -r path; do
  [ -n "$path" ] || continue
  if [[ "$path" == docs/adr/* ]] && grep -Fxq -- "$path" <<< "$deleted"; then continue; fi
  paths+=("$path")
done <<< "$changed"

if [ "${#paths[@]}" -eq 0 ]; then
  echo "✓ 변경 경로 없음 — ADR 정책 통과"
  exit 0
fi

cargo xtask validate-adr "${paths[@]}"
