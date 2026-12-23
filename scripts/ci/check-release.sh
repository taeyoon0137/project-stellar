#!/usr/bin/env bash
# Prints tag=v<version> when HEAD can be released. Changes nothing.
set -euo pipefail

fail() {
  echo "::error::$1" >&2
  exit 1
}

project=apps/macos/Stellar.xcodeproj/project.pbxproj
versions=$(sed -nE 's/^[[:space:]]*MARKETING_VERSION = ([^;]+);$/\1/p' "$project" | sort -u)
[[ "$versions" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "MARKETING_VERSION must be one x.y.z value in every configuration."
[[ "$versions" != 0.0.0 ]] || fail "Set the first release version in MARKETING_VERSION before a release."

git merge-base --is-ancestor origin/main HEAD ||
  fail "main has commits that are not on develop; cannot fast-forward."

tag="v$versions"
if tagged=$(git rev-parse --quiet --verify "refs/tags/$tag^{commit}") && [[ "$tagged" != "$(git rev-parse HEAD)" ]]; then
  fail "$tag is already released from $tagged."
fi
echo "tag=$tag"
