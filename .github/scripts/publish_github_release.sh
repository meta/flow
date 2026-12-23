#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

set -euo pipefail
set +x

mode="${1:-}"
if [[ "$mode" != "stage" && "$mode" != "finalize" ]]; then
  echo "Usage: $0 <stage|finalize>" >&2
  exit 2
fi

REPO="${REPO:-${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is required}}"
tag="${RELEASE_TAG:?RELEASE_TAG is required}"
is_prerelease="${IS_PRERELEASE:?IS_PRERELEASE is required}"
export GH_TOKEN="${GH_TOKEN:-${GITHUB_TOKEN:-}}"

REPO_RE='^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$'
TAG_RE='^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+([.-][0-9A-Za-z]+)*)?$'
STABLE_TAG_RE='^v[0-9]+\.[0-9]+\.[0-9]+$'
SHA_RE='^[0-9a-f]{40}$'

if [[ -z "$GH_TOKEN" ]]; then
  echo "Error: GH_TOKEN or GITHUB_TOKEN is required" >&2
  exit 1
fi

if [[ ! "$REPO" =~ $REPO_RE ]]; then
  echo "Error: invalid REPO: '${REPO}'" >&2
  exit 1
fi

if [[ ! "$tag" =~ $TAG_RE ]]; then
  echo "Error: invalid RELEASE_TAG: '${tag}'" >&2
  exit 1
fi

version="${tag#v}"
expected_prerelease="false"
if [[ "$version" == *-* ]]; then
  expected_prerelease="true"
fi
if [[ "$is_prerelease" != "$expected_prerelease" ]]; then
  echo "Error: IS_PRERELEASE (${is_prerelease}) does not match tag ${tag} (expected ${expected_prerelease})" >&2
  exit 1
fi

stage_dir=
rc=
for sig in 1 2 3 13 15; do eval "trap 'exit $((sig + 128))' $sig"; done
trap 'rc=$?; set +e; if [[ -n "$stage_dir" ]]; then rm -rf "$stage_dir"; fi; exit $rc' EXIT
stage_dir="$(mktemp -d)"

peel_remote_tag_sha() {
  local tag_ref_json="$1"
  local obj_type obj_sha depth=0
  obj_type="$(jq -er '.object.type' <<<"$tag_ref_json")"
  obj_sha="$(jq -er '.object.sha' <<<"$tag_ref_json")"
  while [[ "$obj_type" == "tag" ]]; do
    depth=$((depth + 1))
    if ((depth > 5)); then
      echo "Error: tag ${tag} has too many nested tag objects" >&2
      exit 1
    fi
    local tag_obj_json
    tag_obj_json="$(gh api "repos/${REPO}/git/tags/${obj_sha}")"
    obj_type="$(jq -er '.object.type' <<<"$tag_obj_json")"
    obj_sha="$(jq -er '.object.sha' <<<"$tag_obj_json")"
  done
  if [[ "$obj_type" != "commit" || ! "$obj_sha" =~ $SHA_RE ]]; then
    echo "Error: tag ${tag} resolved to unexpected object (${obj_type} ${obj_sha})" >&2
    exit 1
  fi
  printf '%s\n' "$obj_sha"
}

verify_remote_tag_points_to_sha() {
  local expected_sha="$1"
  local tag_ref_json resolved_sha
  tag_ref_json="$(gh api "repos/${REPO}/git/ref/tags/${tag}")"
  resolved_sha="$(peel_remote_tag_sha "$tag_ref_json")"
  if [[ "$resolved_sha" != "$expected_sha" ]]; then
    echo "Error: existing tag ${tag} points to ${resolved_sha}, expected ${expected_sha}" >&2
    exit 1
  fi
}

query_release() {
  local owner="${REPO%%/*}"
  local name="${REPO#*/}"
  # shellcheck disable=SC2016
  gh api graphql \
    -f owner="$owner" \
    -f name="$name" \
    -f tag="$tag" \
    -f query='query($owner: String!, $name: String!, $tag: String!) {
      repository(owner: $owner, name: $name) {
        release(tagName: $tag) {
          databaseId
          isDraft
          isPrerelease
        }
      }
    }' \
    --jq '.data.repository.release'
}

stage_release() {
  local release_sha="${RELEASE_SHA:?RELEASE_SHA is required}"
  local head_sha="${GITHUB_SHA:?GITHUB_SHA is required}"

  if [[ ! "$release_sha" =~ $SHA_RE ]]; then
    echo "Error: invalid RELEASE_SHA: '${release_sha}'" >&2
    exit 1
  fi
  if [[ ! "$head_sha" =~ $SHA_RE ]]; then
    echo "Error: invalid GITHUB_SHA: '${head_sha}'" >&2
    exit 1
  fi

  local head_commit
  head_commit="$(git rev-parse "${head_sha}^{commit}")"
  if ! git merge-base --is-ancestor "$release_sha" "$head_commit"; then
    echo "Error: RELEASE_SHA (${release_sha}) is not an ancestor of ${head_commit}" >&2
    exit 1
  fi

  local flow_version
  flow_version="$(
    git show "${release_sha}:crates/flow_common/src/flow_version.rs" \
      | sed -n 's/^const RELEASE_VERSION: &str = "\([^"]*\)";$/\1/p'
  )"
  if [[ "$flow_version" != "$version" ]]; then
    echo "Error: crates/flow_common/src/flow_version.rs contains '${flow_version}', expected '${version}'" >&2
    exit 1
  fi

  local flow_bin_version
  flow_bin_version="$(git show "${release_sha}:packages/flow-bin/package.json" | jq -er '.version')"
  if [[ "$flow_bin_version" != "$version" ]]; then
    echo "Error: packages/flow-bin/package.json version '${flow_bin_version}' does not match '${version}'" >&2
    exit 1
  fi

  local -a asset_pairs=(
    "dist/flow-linux64.zip:flow-linux64-${tag}.zip"
    "dist/flow-linux64-arm64.zip:flow-linux-arm64-${tag}.zip"
    "dist/flow-osx-arm64.zip:flow-osx-arm64-${tag}.zip"
    "dist/flow-win64.zip:flow-win64-${tag}.zip"
  )
  local -a staged_assets=()
  local -a expected_zip_names=()
  local pair src dst_name dst_path
  for pair in "${asset_pairs[@]}"; do
    src="${pair%%:*}"
    dst_name="${pair#*:}"
    if [[ ! -s "$src" ]]; then
      echo "Error: missing or empty build artifact '${src}'" >&2
      exit 1
    fi
    if ! unzip -tqq "$src"; then
      echo "Error: invalid zip archive '${src}'" >&2
      exit 1
    fi
    dst_path="${stage_dir}/${dst_name}"
    cp "$src" "$dst_path"
    staged_assets+=("$dst_path")
    expected_zip_names+=("$dst_name")
  done

  local notes_file="${stage_dir}/notes.md"
  local changelog_content changelog_version
  changelog_content="$(git show "${release_sha}:Changelog.md")"
  changelog_version="$(awk '!found && /^### / { sub(/^v/, "", $2); print $2; found=1 }' <<<"$changelog_content")"
  if [[ "$changelog_version" == "$version" ]]; then
    awk '/^### / { seen++; next } seen == 1 { print }' <<<"$changelog_content" \
      | sed -e '/./,$!d' > "$notes_file"
    if [[ "$is_prerelease" == "false" && ! -s "$notes_file" ]]; then
      echo "Error: extracted release notes for ${version} from Changelog.md are empty" >&2
      exit 1
    fi
  elif [[ "$is_prerelease" == "true" ]]; then
    : > "$notes_file"
  else
    echo "Error: Changelog.md starts with '${changelog_version}', expected '${version}'" >&2
    exit 1
  fi

  local release_json
  release_json="$(query_release)"

  if [[ -z "$release_json" || "$release_json" == "null" ]]; then
    local tag_err_file="${stage_dir}/tag_err"
    local tag_ref_json resolved_sha
    if tag_ref_json="$(gh api "repos/${REPO}/git/ref/tags/${tag}" 2>"$tag_err_file")"; then
      resolved_sha="$(peel_remote_tag_sha "$tag_ref_json")"
      if [[ "$resolved_sha" != "$release_sha" ]]; then
        echo "Error: existing tag ${tag} points to ${resolved_sha}, expected ${release_sha}" >&2
        exit 1
      fi
      gh release create "$tag" \
        --repo "$REPO" \
        --verify-tag \
        --prerelease \
        --title "$tag" \
        --notes-file "$notes_file" \
        "${staged_assets[@]}"
    elif grep -q 'HTTP 404' "$tag_err_file"; then
      gh release create "$tag" \
        --repo "$REPO" \
        --target "$release_sha" \
        --prerelease \
        --title "$tag" \
        --notes-file "$notes_file" \
        "${staged_assets[@]}"
    else
      cat "$tag_err_file" >&2
      exit 1
    fi
    echo "Created pre-release ${tag} with binary assets and release notes"
    return
  fi

  local is_draft
  is_draft="$(jq -r '.isDraft' <<<"$release_json")"
  if [[ "$is_draft" != "true" && "$is_draft" != "false" ]]; then
    echo "Error: unexpected isDraft value from GitHub API: '${is_draft}'" >&2
    exit 1
  fi
  if [[ "$is_draft" == "true" ]]; then
    local draft_tag_err_file="${stage_dir}/draft_tag_err"
    local draft_tag_ref_json draft_resolved_sha
    if draft_tag_ref_json="$(gh api "repos/${REPO}/git/ref/tags/${tag}" 2>"$draft_tag_err_file")"; then
      draft_resolved_sha="$(peel_remote_tag_sha "$draft_tag_ref_json")"
      if [[ "$draft_resolved_sha" != "$release_sha" ]]; then
        echo "Error: existing tag ${tag} points to ${draft_resolved_sha}, expected ${release_sha}" >&2
        exit 1
      fi
    elif ! grep -q 'HTTP 404' "$draft_tag_err_file"; then
      cat "$draft_tag_err_file" >&2
      exit 1
    fi

    local draft_existing_assets existing_asset keep expected_name
    draft_existing_assets="$(gh release view "$tag" --repo "$REPO" --json assets --jq '.assets[].name')"
    while IFS= read -r existing_asset; do
      [[ -n "$existing_asset" ]] || continue
      keep=false
      for expected_name in "${expected_zip_names[@]}"; do
        if [[ "$existing_asset" == "$expected_name" ]]; then
          keep=true
          break
        fi
      done
      if [[ "$keep" == "false" ]]; then
        gh release delete-asset --repo "$REPO" --yes -- "$tag" "$existing_asset"
      fi
    done <<<"$draft_existing_assets"

    gh release upload "$tag" --repo "$REPO" --clobber "${staged_assets[@]}"
    gh release edit "$tag" \
      --repo "$REPO" \
      --tag "$tag" \
      --target "$release_sha" \
      --title "$tag" \
      --notes-file "$notes_file" \
      --draft=false \
      --prerelease
    echo "Converted draft release ${tag} to pre-release with binary assets and release notes"
    return
  fi

  local is_existing_prerelease
  is_existing_prerelease="$(jq -r '.isPrerelease' <<<"$release_json")"
  if [[ "$is_existing_prerelease" != "true" && "$is_existing_prerelease" != "false" ]]; then
    echo "Error: unexpected isPrerelease value from GitHub API: '${is_existing_prerelease}'" >&2
    exit 1
  fi

  verify_remote_tag_points_to_sha "$release_sha"

  local uploaded_assets
  uploaded_assets="$(gh release view "$tag" --repo "$REPO" --json assets --jq '.assets[] | select(.state == "uploaded") | .name')"
  local has_binary_asset=false
  local has_all_assets=true
  local expected_name
  for expected_name in "${expected_zip_names[@]}"; do
    if grep -qxF "$expected_name" <<<"$uploaded_assets"; then
      has_binary_asset=true
    else
      has_all_assets=false
    fi
  done
  if ! grep -qxF 'flow' <<<"$uploaded_assets"; then
    has_all_assets=false
  fi

  if [[ "$is_existing_prerelease" == "false" && "$has_binary_asset" == "true" ]]; then
    echo "Error: release ${tag} is already published with binary assets; refusing to overwrite published assets" >&2
    exit 1
  fi
  if [[ "$is_prerelease" == "true" && "$has_all_assets" == "true" ]]; then
    echo "Error: pre-release ${tag} already has all release assets; refusing to overwrite published assets" >&2
    exit 1
  fi

  gh release upload "$tag" --repo "$REPO" --clobber "${staged_assets[@]}"
  gh release edit "$tag" \
    --repo "$REPO" \
    --title "$tag" \
    --notes-file "$notes_file"

  local existing_assets
  existing_assets="$(gh release view "$tag" --repo "$REPO" --json assets --jq '.assets[].name')"
  if grep -qxF 'flow' <<<"$existing_assets"; then
    gh release delete-asset --repo "$REPO" --yes -- "$tag" flow
  fi
  echo "Updated existing release ${tag} with binary assets and release notes"
}

finalize_release() {
  local release_sha="${RELEASE_SHA:?RELEASE_SHA is required}"
  if [[ ! "$release_sha" =~ $SHA_RE ]]; then
    echo "Error: invalid RELEASE_SHA: '${release_sha}'" >&2
    exit 1
  fi
  verify_remote_tag_points_to_sha "$release_sha"

  local uploaded_assets
  uploaded_assets="$(gh release view "$tag" --repo "$REPO" --json assets --jq '.assets[] | select(.state == "uploaded") | .name')"

  local expected
  for expected in \
    "flow-linux64-${tag}.zip" \
    "flow-linux-arm64-${tag}.zip" \
    "flow-osx-arm64-${tag}.zip" \
    "flow-win64-${tag}.zip" \
    "flow"; do
    if ! grep -qxF "$expected" <<<"$uploaded_assets"; then
      echo "Error: expected uploaded release asset '${expected}' is missing from ${tag}" >&2
      exit 1
    fi
  done

  if [[ "$is_prerelease" == "true" ]]; then
    echo "Keeping ${tag} marked as a pre-release"
    return
  fi

  local latest_flag="--latest"
  local latest_err_file="${stage_dir}/latest_err"
  local current_latest_tag
  if current_latest_tag="$(gh api "repos/${REPO}/releases/latest" --jq '.tag_name' 2>"$latest_err_file")"; then
    if [[ "$current_latest_tag" =~ $STABLE_TAG_RE ]]; then
      local current_latest_version="${current_latest_tag#v}"
      local highest
      highest="$(printf '%s\n%s\n' "$current_latest_version" "$version" | sort -V | tail -n 1)"
      if [[ "$highest" != "$version" ]]; then
        latest_flag="--latest=false"
      fi
    fi
  elif ! grep -q 'HTTP 404' "$latest_err_file"; then
    cat "$latest_err_file" >&2
    exit 1
  fi

  gh release edit "$tag" --repo "$REPO" --prerelease=false "$latest_flag"
  echo "Published final release ${tag} (${latest_flag})"
}

if [[ "$mode" == "stage" ]]; then
  stage_release
else
  finalize_release
fi
