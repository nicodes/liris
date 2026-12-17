#!/usr/bin/env bash
set -euo pipefail
# shellcheck source=studio/desktop/runtime.sh
source "$(dirname -- "${BASH_SOURCE[0]}")/runtime.sh"

if [[ $# == 1 && "$1" == --help ]]; then
  printf 'Usage: %s TARGET CACHE_DIR\n' "$0"
  printf '%s\n' 'Download the pinned Electron runtime for linux-x64, darwin-arm64, or win32-x64.'
  exit 0
fi
if [[ $# != 2 ]]; then
  printf 'Usage: %s TARGET CACHE_DIR\n' "$0" >&2
  exit 2
fi
filename="$(runtime_name "$1")"
mkdir -p -- "$2"
cache_dir="$(cd -- "$2" && pwd -P)"
artifact="$cache_dir/$filename"
if [[ -f "$artifact" ]]; then
  verify_runtime "$filename" "$artifact"
else
  partial="$(mktemp "$cache_dir/.electron.XXXXXX")"
  trap 'rm -f -- "$partial"' EXIT
  curl --fail --location --silent --show-error --retry 2 \
    "https://github.com/electron/electron/releases/download/$electron_version/$filename" \
    --output "$partial"
  verify_runtime "$filename" "$partial"
  mv -n -- "$partial" "$artifact"
  verify_runtime "$filename" "$artifact"
fi
printf '%s\n' "$artifact"
