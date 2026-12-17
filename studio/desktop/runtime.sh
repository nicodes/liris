#!/usr/bin/env bash
set -euo pipefail

desktop_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
read -r _ runtime_file < "$desktop_dir/electron.sha256"
electron_version="${runtime_file#electron-}"
electron_version="${electron_version%%-*}"
if [[ -n "${LIRIS_ELECTRON_VERSION:-}" && "v$LIRIS_ELECTRON_VERSION" != "$electron_version" ]]; then
  echo "The pinned Electron version and the checksum list disagree." >&2
  exit 1
fi

runtime_name() {
  case "$1" in
    linux-x64|darwin-arm64|win32-x64)
      printf 'electron-%s-%s.zip\n' "$electron_version" "$1"
      ;;
    *)
      printf 'Unsupported desktop target %s\n' "$1" >&2
      return 1
      ;;
  esac
}

verify_runtime() {
  local filename="$1" artifact="$2" expected actual
  expected="$(awk -v name="$filename" '$2 == name { print $1 }' "$desktop_dir/electron.sha256")"
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$artifact" | awk '{ print $1 }')"
  else
    actual="$(shasum -a 256 "$artifact" | awk '{ print $1 }')"
  fi
  if [[ -z "$expected" || "$actual" != "$expected" ]]; then
    printf 'Electron runtime checksum mismatch for %s\n' "$filename" >&2
    return 1
  fi
}
