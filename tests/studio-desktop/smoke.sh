#!/usr/bin/env bash
set -euo pipefail

usage() {
  printf 'Usage: %s TARGET PACKAGED_DIR ARTIFACT_DIR\n' "$0"
  printf '%s\n' 'Run an already packaged editor against an original disposable project.'
  printf '%s\n' 'Targets: linux-x64, darwin-arm64, win32-x64.'
  printf '%s\n' 'Linux needs a display (for example xvfb-run -a), ps, and ss.'
  printf '%s\n' 'macOS needs a GUI session, codesign, ps, and lsof.'
  printf '%s\n' 'Windows needs Git Bash and PowerShell.'
}

if [[ $# == 1 && "$1" == --help ]]; then
  usage
  exit 0
fi
if [[ $# != 3 || ! -d "${2:-}" ]]; then
  usage >&2
  exit 2
fi

target="$1"
case "$target" in
  linux-x64)
    executable=liris-studio
    resources=resources
    engine=liris
    ;;
  darwin-arm64)
    executable='Liris Studio.app/Contents/MacOS/Electron'
    resources='Liris Studio.app/Contents/Resources'
    engine=liris
    ;;
  win32-x64)
    executable='Liris Studio.exe'
    resources=resources
    engine=liris.exe
    ;;
  *)
    usage >&2
    exit 2
    ;;
esac

source_dir="$(cd -- "$2" && pwd -P)"
[[ -f "$source_dir/$executable" && -f "$source_dir/$resources/engine/$engine" &&
   -f "$source_dir/$resources/app/main.cjs" && -f "$source_dir/$resources/app/package.json" ]] || {
  printf 'No packaged Studio editor for %s in %s\n' "$target" "$source_dir" >&2
  exit 2
}
mkdir -p -- "$3"
artifact_root="$(cd -- "$3" && pwd -P)"
output="$(mktemp -d "$artifact_root/studio-desktop.$target.XXXXXX")"
app_pid=
stop_app() {
  kill "$app_pid" 2>/dev/null || return 0
  for _ in {1..12}; do
    kill -0 "$app_pid" 2>/dev/null || return 0
    sleep .25
  done
  kill -KILL "$app_pid" 2>/dev/null || true
}
cleanup() {
  if [[ -n "$app_pid" ]]; then
    stop_app
    wait "$app_pid" 2>/dev/null || true
  fi
  rm -rf -- "$output/package" "$output/profile"
}
trap cleanup EXIT
printf 'Desktop smoke artifacts: %s\n' "$output"
mkdir -- "$output/package" "$output/profile" "$output/library"
cp -pPR -- "$source_dir/." "$output/package/"

if [[ "$target" == linux-x64 && -n "${LIRIS_DESKTOP_TEST_SANDBOX:-}" ]]; then
  helper="$LIRIS_DESKTOP_TEST_SANDBOX"
  if [[ "$helper" != /* || -L "$helper" || ! -f "$helper" || ! -x "$helper" \
      || "$(stat -c '%u:%a' "$helper")" != 0:4755 ]]; then
    printf 'Expected a root-owned Linux sandbox helper at %s\n' "$helper" >&2
    exit 1
  fi
  cmp "$source_dir/chrome-sandbox" "$helper"
  ln -sfn -- "$helper" "$output/package/chrome-sandbox"
fi

app_dir="$output/package/$resources/app"
test_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
cp -- "$test_dir/smoke.cjs" "$app_dir/smoke.cjs"
cp -- "$test_dir/stdio-test.cjs" "$app_dir/stdio-test.cjs"
sed 's/"main"[[:space:]]*:[[:space:]]*"main\.cjs"/"main":"smoke.cjs"/' \
  "$app_dir/package.json" > "$output/instrumented-package.json"
if [[ $(<"$output/instrumented-package.json") != *'"main":"smoke.cjs"'* ]]; then
  printf '%s\n' 'Could not locate the packaged main entry.' >&2
  exit 1
fi
cp -- "$output/instrumented-package.json" "$app_dir/package.json"
cmp "$source_dir/$resources/app/main.cjs" "$app_dir/main.cjs"
cmp "$source_dir/$resources/app/stdio.cjs" "$app_dir/stdio.cjs"

if [[ "$target" == darwin-arm64 ]]; then
  # The copy has different resources. Signing it here does not change the input package.
  codesign --force --deep --sign - "$output/package/Liris Studio.app" > "$output/codesign.log" 2>&1
  codesign --verify --deep --strict "$output/package/Liris Studio.app" >> "$output/codesign.log" 2>&1
fi

native_path() {
  if [[ "$target" == win32-x64 ]]; then cygpath -aw "$1"
  else printf '%s\n' "$1"; fi
}
native_stdio_tests="$(native_path "$app_dir/stdio-test.cjs")"
if ! env -u NODE_OPTIONS ELECTRON_RUN_AS_NODE=1 \
  "$output/package/$executable" --test "$native_stdio_tests" > "$output/stdio.log" 2>&1; then
  cat "$output/stdio.log" >&2
  printf '%s\n' 'Desktop request burst tests failed.' >&2
  exit 1
fi

native_preview_tests="$(native_path "$test_dir/../studio-slide-previews.cjs")"
if ! env -u NODE_OPTIONS ELECTRON_RUN_AS_NODE=1 \
  "$output/package/$executable" --test "$native_preview_tests" > "$output/slide-previews.log" 2>&1; then
  cat "$output/slide-previews.log" >&2
  printf '%s\n' 'Desktop slide preview tests failed.' >&2
  exit 1
fi

native_output="$(native_path "$output")"
native_project="$(native_path "$output/project.json")"
native_library="$(native_path "$output/library")"
binary="$output/package/$resources/engine/$engine"
"$binary" draw new "$native_project" --width 640 --height 400 > "$output/project-create.json"
"$binary" draw create "$native_project" rectangle sample --x 40 --y 30 --width 200 --height 110 --fill '#3388cc' > "$output/project-fixture.json"

for round in edit reopen; do
  printf 'Starting packaged editor for %s\n' "$round"
  LIRIS_DESKTOP_SMOKE_RUN="$native_output" LIRIS_DESKTOP_SMOKE_ROUND="$round" \
    "$output/package/$executable" "$native_project" --library "$native_library" > "$output/$round.log" 2>&1 &
  app_pid=$!
  # The two Windows listener checks can each take a minute on a cold host.
  limit=70
  if [[ "$target" == win32-x64 ]]; then limit=180; fi
  deadline=$((SECONDS + limit))
  while kill -0 "$app_pid" 2>/dev/null; do
    if (( SECONDS >= deadline )); then
      printf 'Timed out in desktop %s\n' "$round" >&2
      stop_app
      break
    fi
    sleep .25
  done
  result=0
  wait "$app_pid" || result=$?
  app_pid=
  if [[ "$result" != 0 || ! -s "$output/$round.json" ]]; then
    cat "$output/$round.log" >&2
    printf 'Desktop smoke %s failed (exit %s).\n' "$round" "$result" >&2
    exit 1
  fi
  cat "$output/$round.json"
done
