#!/usr/bin/env bash
set -euo pipefail
# shellcheck source=studio/desktop/runtime.sh
source "$(dirname -- "${BASH_SOURCE[0]}")/runtime.sh"

if [[ $# == 1 && "$1" == --help ]]; then
  printf 'Usage: %s TARGET ELECTRON_ZIP LIRIS_BINARY NEW_OUTPUT_DIR\n' "$0"
  printf '%s\n' 'Package the verified Electron runtime and an already-built Rust binary for the same target.'
  exit 0
fi
if [[ $# != 4 || ! -f "${2:-}" || ! -f "${3:-}" ]]; then
  printf 'Usage: %s TARGET ELECTRON_ZIP LIRIS_BINARY NEW_OUTPUT_DIR\n' "$0" >&2
  exit 2
fi
target="$1"
filename="$(runtime_name "$target")"
verify_runtime "$filename" "$2"
destination="$4"
mkdir -- "$destination"
complete=false
trap 'if [[ "$complete" == false ]]; then rm -rf -- "$destination"; fi' EXIT
if [[ "$target" == win32-x64 ]] && ! command -v unzip >/dev/null 2>&1; then
  # Git for Windows may omit unzip. Keep both paths out of PowerShell source.
  # shellcheck disable=SC2016
  LIRIS_ARCHIVE="$(cygpath -aw "$2")" LIRIS_EXTRACT="$(cygpath -aw "$destination")" \
    powershell.exe -NoProfile -NonInteractive -Command '
      $ErrorActionPreference = "Stop"
      Add-Type -AssemblyName System.IO.Compression.FileSystem
      [System.IO.Compression.ZipFile]::ExtractToDirectory($env:LIRIS_ARCHIVE, $env:LIRIS_EXTRACT)
    '
else
  unzip -q "$2" -d "$destination"
fi
case "$target" in
  darwin-arm64)
    mv -- "$destination/Electron.app" "$destination/Liris Studio.app"
    resources="$destination/Liris Studio.app/Contents/Resources"
    executable="$destination/Liris Studio.app/Contents/MacOS/Electron"
    engine=liris
    ;;
  win32-x64)
    mv -- "$destination/electron.exe" "$destination/Liris Studio.exe"
    resources="$destination/resources"
    executable="$destination/Liris Studio.exe"
    engine=liris.exe
    ;;
  linux-x64)
    mv -- "$destination/electron" "$destination/liris-studio"
    resources="$destination/resources"
    executable="$destination/liris-studio"
    engine=liris
    ;;
esac
mkdir -p -- "$resources/app" "$resources/engine"
cp -- "$desktop_dir/package.json" "$desktop_dir/main.cjs" "$desktop_dir/stdio.cjs" "$resources/app/"
cp -- "$3" "$resources/engine/$engine"
chmod +x "$resources/engine/$engine"
complete=true
printf '%s\n' "$executable"
