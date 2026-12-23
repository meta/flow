#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

set -euo pipefail
set +x

EVENT_NAME="${EVENT_NAME:?EVENT_NAME is required}"
GITHUB_REF="${GITHUB_REF:?GITHUB_REF is required}"
GITHUB_REF_NAME="${GITHUB_REF_NAME:-}"
GITHUB_SHA="${GITHUB_SHA:?GITHUB_SHA is required}"
GITHUB_OUTPUT="${GITHUB_OUTPUT:?GITHUB_OUTPUT is required}"
INPUT_RELEASE="${INPUT_RELEASE:-false}"
INPUT_COMMIT="${INPUT_COMMIT:-}"

SEMVER_RE='^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+([.-][0-9A-Za-z]+)*)?$'
TAG_RE='^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+([.-][0-9A-Za-z]+)*)?$'
SHA_RE='^[0-9a-f]{40}$'

write_outputs() {
  local is_release="$1"
  local checkout_ref="$2"
  local tag="$3"
  local sha="$4"
  local is_prerelease="$5"
  {
    printf 'is_release=%s\n' "$is_release"
    printf 'checkout_ref=%s\n' "$checkout_ref"
    printf 'tag=%s\n' "$tag"
    printf 'sha=%s\n' "$sha"
    printf 'is_prerelease=%s\n' "$is_prerelease"
  } >> "$GITHUB_OUTPUT"
}

validate_commit_version() {
  local commit_sha="$1"
  local expected_version="$2"

  local flow_version
  flow_version="$(
    git show "${commit_sha}:crates/flow_common/src/flow_version.rs" \
      | sed -n 's/^const RELEASE_VERSION: &str = "\([^"]*\)";$/\1/p'
  )"
  if [[ ! "$flow_version" =~ $SEMVER_RE ]]; then
    echo "Error: invalid RELEASE_VERSION in crates/flow_common/src/flow_version.rs at ${commit_sha}: '${flow_version}'" >&2
    exit 1
  fi
  if [[ -n "$expected_version" && "$flow_version" != "$expected_version" ]]; then
    echo "Error: crates/flow_common/src/flow_version.rs contains '${flow_version}', expected '${expected_version}'" >&2
    exit 1
  fi

  local flow_bin_version
  flow_bin_version="$(git show "${commit_sha}:packages/flow-bin/package.json" | jq -er '.version')"
  if [[ "$flow_bin_version" != "$flow_version" ]]; then
    echo "Error: packages/flow-bin/package.json version '${flow_bin_version}' does not match flow_version.rs '${flow_version}'" >&2
    exit 1
  fi

  if [[ "$flow_version" != *-* ]]; then
    local changelog_content changelog_version changelog_notes
    changelog_content="$(git show "${commit_sha}:Changelog.md")"
    changelog_version="$(
      awk '!found && /^### / { sub(/^v/, "", $2); print $2; found=1 }' <<<"$changelog_content"
    )"
    if [[ "$changelog_version" != "$flow_version" ]]; then
      echo "Error: Changelog.md starts with '${changelog_version}', expected '${flow_version}'" >&2
      exit 1
    fi
    changelog_notes="$(
      awk '/^### / { seen++; next } seen == 1 { print }' <<<"$changelog_content" \
        | sed -e '/./,$!d'
    )"
    if [[ -z "$changelog_notes" ]]; then
      echo "Error: Changelog.md section for '${flow_version}' is empty" >&2
      exit 1
    fi
  fi

  printf '%s\n' "$flow_version"
}

if [[ "$EVENT_NAME" == "workflow_dispatch" ]]; then
  if [[ "$INPUT_RELEASE" != "true" ]]; then
    if [[ -n "$INPUT_COMMIT" ]]; then
      echo "Error: 'commit' input is only allowed when 'release' is true" >&2
      exit 1
    fi
    write_outputs false "" "" "" false
    exit 0
  fi

  if [[ "$GITHUB_REF" != "refs/heads/main" ]]; then
    echo "Error: workflow_dispatch releases are only allowed from refs/heads/main (got ${GITHUB_REF})" >&2
    exit 1
  fi

  if [[ ! "$GITHUB_SHA" =~ $SHA_RE ]]; then
    echo "Error: invalid GITHUB_SHA: '${GITHUB_SHA}'" >&2
    exit 1
  fi

  if [[ -z "$INPUT_COMMIT" ]]; then
    target_sha="$GITHUB_SHA"
  else
    if [[ ! "$INPUT_COMMIT" =~ $SHA_RE ]]; then
      echo "Error: 'commit' must be a full 40-character lowercase hex commit SHA" >&2
      exit 1
    fi
    if [[ "$(git cat-file -t "$INPUT_COMMIT" 2>/dev/null || true)" != "commit" ]]; then
      echo "Error: commit ${INPUT_COMMIT} was not found in repository history" >&2
      exit 1
    fi
    if ! git merge-base --is-ancestor "$INPUT_COMMIT" "$GITHUB_SHA"; then
      echo "Error: commit ${INPUT_COMMIT} is not an ancestor of main (${GITHUB_SHA})" >&2
      exit 1
    fi
    target_sha="$INPUT_COMMIT"
  fi

  version="$(validate_commit_version "$target_sha" "")"
  tag="v${version}"

  if git show-ref --verify --quiet "refs/tags/${tag}"; then
    echo "Error: tag ${tag} already exists; refusing to re-release" >&2
    exit 1
  fi

  if [[ "$version" == *-* ]]; then
    is_prerelease="true"
  else
    is_prerelease="false"
  fi

  echo "Prepared workflow_dispatch release ${tag} at ${target_sha} (prerelease=${is_prerelease})"
  write_outputs true "$target_sha" "$tag" "$target_sha" "$is_prerelease"
  exit 0
fi

if [[ "$EVENT_NAME" == "push" && "$GITHUB_REF" == refs/tags/v* ]]; then
  if [[ "$GITHUB_REF" != "refs/tags/${GITHUB_REF_NAME}" ]]; then
    echo "Error: GITHUB_REF (${GITHUB_REF}) does not match GITHUB_REF_NAME (${GITHUB_REF_NAME})" >&2
    exit 1
  fi
  if [[ ! "$GITHUB_REF_NAME" =~ $TAG_RE ]]; then
    echo "Skipping non-release tag: ${GITHUB_REF_NAME}"
    write_outputs false "" "" "" false
    exit 0
  fi

  target_sha="$(git rev-parse "${GITHUB_SHA}^{commit}")"
  if [[ ! "$target_sha" =~ $SHA_RE ]]; then
    echo "Error: failed to resolve commit SHA from GITHUB_SHA (${GITHUB_SHA})" >&2
    exit 1
  fi

  expected_version="${GITHUB_REF_NAME#v}"
  version="$(validate_commit_version "$target_sha" "$expected_version")"
  if [[ "$version" == *-* ]]; then
    is_prerelease="true"
  else
    is_prerelease="false"
  fi

  echo "Prepared tag release ${GITHUB_REF_NAME} at ${target_sha} (prerelease=${is_prerelease})"
  write_outputs true "$target_sha" "$GITHUB_REF_NAME" "$target_sha" "$is_prerelease"
  exit 0
fi

write_outputs false "" "" "" false
