#!/usr/bin/env bash
# Run the runtime. Finds dartaotruntime next to `dart` unless RUNTIME_AOT_BIN is set.
set -euo pipefail
cd "$(dirname "$0")"
if [[ -z "${RUNTIME_AOT_BIN:-}" ]]; then
  dart_bin=$( (command -v asdf >/dev/null && asdf which dart 2>/dev/null) || command -v dart )
  dart_bin=$(readlink -f "$dart_bin")
  dir=$(dirname "$dart_bin")
  for c in "$dir/dartaotruntime" "$dir/cache/dart-sdk/bin/dartaotruntime"; do
    [[ -x "$c" ]] && export RUNTIME_AOT_BIN="$c" && break
  done
fi
exec ./runtime/target/release/runtime "$@"
