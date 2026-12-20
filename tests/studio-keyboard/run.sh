#!/usr/bin/env bash
set -euo pipefail

if (( $# < 1 || $# > 3 )); then
  printf 'Usage: %s BUILT_LIRIS [ARTIFACT_DIRECTORY] [PLAYWRIGHT_CONFIG]\n' "$0" >&2
  exit 2
fi

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo_dir=$(cd -- "$script_dir/../.." && pwd)
binary=$(cd -- "$(dirname -- "$1")" && pwd)/$(basename -- "$1")
[[ -x "$binary" ]]
artifact_dir=${2:-"$repo_dir/.artifacts/studio-keyboard"}
config=()
if (( $# == 3 )); then
  config=(--config "$(cd -- "$(dirname -- "$3")" && pwd)/$(basename -- "$3")")
fi
mkdir -p -- "$artifact_dir"
output=$(mktemp -d "$(cd -- "$artifact_dir" && pwd)/run.XXXXXX")
printf 'Artifacts in %s\n' "$output"
export XDG_CACHE_HOME="$output/cache"
python3 "$script_dir/seed.py" "$binary" "$output"
port=${LIRIS_KEYBOARD_PORT:-4508}
origin="http://127.0.0.1:$port"
session="liris-keyboard-${output##*.}"
"$binary" studio "$output/project.json" --port "$port" --progress-port 4390 --library "$output/library" > "$output/studio.log" &
server=$!
cleanup() {
  playwright-cli -s="$session" close >/dev/null 2>&1 || true
  kill "$server" 2>/dev/null || true
  wait "$server" 2>/dev/null || true
}
trap cleanup EXIT

for (( attempt=0; attempt<80; attempt++ )); do
  kill -0 "$server"
  if curl --fail --silent "$origin/setup" >/dev/null; then break; fi
  sleep .1
done
curl --fail --silent "$origin/setup" >/dev/null
cd -- "$output"
playwright-cli -s="$session" open "$origin/" "${config[@]}" | tee browser.log
playwright-cli -s="$session" run-code --filename "$script_dir/replay.js" | tee -a browser.log
python3 "$script_dir/verify.py" "$output"
