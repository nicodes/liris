#!/usr/bin/env bash
set -euo pipefail

# Run from the repository root. Use a new directory for every packaged build.
source studio/desktop/runtime.sh
case "$(uname -sm)" in
  'Linux x86_64') target=linux-x64 ;;
  'Darwin arm64') target=darwin-arm64 ;;
  MINGW*' x86_64'|MSYS*' x86_64') target=win32-x64 ;;
  *) echo 'A desktop build needs x86-64 Linux, Apple silicon or x86-64 Windows.' >&2; exit 1 ;;
esac

output=.artifacts/desktop
cache=$output/runtime
current="$output/$target.current"
binary=.artifacts/build/liris
if [[ "$target" == win32-x64 ]]; then binary+=.exe; fi
case "$1" in
  setup)
    bash studio/desktop/setup.sh "$target" "$cache"
    ;;
  build)
    if [[ ! -f "$binary" ]]; then
      echo 'Run mise run build to compile the native engine first.' >&2
      exit 1
    fi
    runtime="$cache/$(runtime_name "$target")"
    if [[ ! -f "$runtime" ]]; then
      echo 'Run mise run setup:desktop to prepare the pinned runtime first.' >&2
      exit 1
    fi
    mkdir -p "$output"
    directory=$(mktemp -d "$output/$target.XXXXXXXX")
    bash studio/desktop/package.sh "$target" "$runtime" "$binary" "$directory/editor"
    if [[ "$target" == darwin-arm64 ]]; then
      codesign --force --deep --sign - "$directory/editor/Liris Studio.app"
      codesign --verify --deep --strict "$directory/editor/Liris Studio.app"
    fi
    basename "$directory" > "$directory/current"
    mv "$directory/current" "$current"
    ;;
  smoke)
    if [[ ! -s "$current" ]]; then
      echo 'Run mise run build:desktop before testing the packaged editor.' >&2
      exit 1
    fi
    name=$(<"$current")
    [[ "$name" =~ ^[a-z0-9-]+\.[[:alnum:]]{8}$ && "$name" == "$target".* ]]
    editor="$output/$name/editor"
    case "$target" in
      darwin-arm64) resources="$editor/Liris Studio.app/Contents/Resources" ;;
      *) resources="$editor/resources" ;;
    esac
    for source in main.cjs stdio.cjs package.json; do
      cmp "studio/desktop/$source" "$resources/app/$source"
    done
    cmp "$binary" "$resources/engine/$(basename "$binary")"
    bash tests/studio-desktop/smoke.sh "$target" "$editor" "$output/checks"
    ;;
  keyboard)
    args=("$binary" .artifacts/studio-keyboard)
    if [[ -n "${LIRIS_PLAYWRIGHT_CONFIG:-}" ]]; then args+=("$LIRIS_PLAYWRIGHT_CONFIG"); fi
    bash tests/studio-keyboard/run.sh "${args[@]}"
    ;;
  *) echo 'Use setup, build, smoke or keyboard.' >&2; exit 2 ;;
esac
