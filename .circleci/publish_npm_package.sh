#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

set -euo pipefail

if [[ $# -lt 1 ]]; then
  echo "Usage: $0 <tarball-or-dir> [npm-publish-args...]" >&2
  exit 1
fi

target="$1"
shift

read_pkg_json() {
  if [[ -d "$target" ]]; then
    cat "$target/package.json"
  elif [[ -f "$target" ]]; then
    tar -xOzf "$target" package/package.json
  else
    echo "Package target not found: $target" >&2
    exit 1
  fi
}

pkg_json="$(read_pkg_json)"
pkg_meta="$(
  node -e '
    const p = JSON.parse(require("fs").readFileSync(0, "utf8"));
    if (!p.name || !p.version) {
      console.error("Missing name or version in package.json");
      process.exit(1);
    }
    process.stdout.write(`${p.name}\t${p.version}\n`);
  ' <<< "$pkg_json"
)"
IFS=$'\t' read -r pkg_name pkg_version <<< "$pkg_meta"
if [[ -z "$pkg_name" || -z "$pkg_version" ]]; then
  echo "Could not determine package name and version from $target" >&2
  exit 1
fi

is_published() {
  local published
  published="$(npm view --prefer-online --loglevel=error "${pkg_name}@${pkg_version}" version 2>/dev/null || true)"
  [[ "$published" == "$pkg_version" ]]
}

has_explicit_tag=false
explicit_tag=""
prev_was_tag=false
for arg in "$@"; do
  if [[ "$prev_was_tag" == "true" ]]; then
    explicit_tag="$arg"
    prev_was_tag=false
  elif [[ "$arg" == "--tag" ]]; then
    has_explicit_tag=true
    prev_was_tag=true
  elif [[ "$arg" == --tag=* ]]; then
    has_explicit_tag=true
    explicit_tag="${arg#--tag=}"
  fi
done

if [[ "$pkg_version" == *-* && "$explicit_tag" == "latest" ]]; then
  echo "Refusing to publish prerelease ${pkg_name}@${pkg_version} to npm dist-tag 'latest'." >&2
  exit 1
fi

resolve_default_tag_args() {
  default_tag_args=()
  if [[ "$has_explicit_tag" == "true" ]]; then
    return 0
  fi
  if [[ "$pkg_version" == *-* ]]; then
    default_tag_args=(--tag next)
    return 0
  fi
  if [[ "$pkg_version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    local latest_out current_latest highest
    if latest_out="$(npm view --prefer-online --loglevel=error "${pkg_name}" dist-tags.latest 2>&1)"; then
      current_latest="$(printf '%s' "$latest_out" | tr -d '[:space:]')"
      if [[ "$current_latest" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
        highest="$(printf '%s\n%s\n' "$current_latest" "$pkg_version" | sort -V | tail -n 1)"
        if [[ "$highest" != "$pkg_version" ]]; then
          default_tag_args=(--tag "v${pkg_version%.*}")
        fi
      fi
      return 0
    elif grep -q 'E404' <<<"$latest_out"; then
      return 0
    else
      echo "Failed to look up dist-tags.latest for ${pkg_name}: ${latest_out}" >&2
      return 1
    fi
  fi
  return 0
}

max_attempts=3
backoff_seconds=(5 15)

for ((attempt = 1; attempt <= max_attempts; attempt++)); do
  if is_published; then
    echo "${pkg_name}@${pkg_version} is already published on npm; skipping."
    exit 0
  fi

  if resolve_default_tag_args; then
    publish_cmd=(npm publish "$target" "${default_tag_args[@]}")
    if [[ $# -gt 0 ]]; then
      publish_cmd+=("$@")
    fi

    echo "Publishing ${pkg_name}@${pkg_version} (attempt ${attempt}/${max_attempts})"
    if "${publish_cmd[@]}"; then
      exit 0
    fi
  fi

  if ((attempt < max_attempts)); then
    delay="${backoff_seconds[attempt - 1]}"
    echo "Publish failed for ${pkg_name}@${pkg_version}; retrying in ${delay}s..." >&2
    sleep "$delay"
  fi
done

# One final check after a brief pause in case the last attempt succeeded on the registry before failing locally.
sleep 5
if is_published; then
  echo "${pkg_name}@${pkg_version} is published on npm after retry; continuing."
  exit 0
fi

echo "Failed to publish ${pkg_name}@${pkg_version} after ${max_attempts} attempts." >&2
exit 1
