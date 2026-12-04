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

publish_cmd=(npm publish "$target")
if [[ $# -gt 0 ]]; then
  publish_cmd+=("$@")
fi

max_attempts=3
backoff_seconds=(5 15)

for ((attempt = 1; attempt <= max_attempts; attempt++)); do
  if is_published; then
    echo "${pkg_name}@${pkg_version} is already published on npm; skipping."
    exit 0
  fi

  echo "Publishing ${pkg_name}@${pkg_version} (attempt ${attempt}/${max_attempts})"
  if "${publish_cmd[@]}"; then
    exit 0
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
