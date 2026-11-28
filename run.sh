#!/usr/bin/env bash
# Run the runtime. Apps inherit RUST_HTTP_LIB; snapshots run on DART_SDK's dartaotruntime.
set -euo pipefail
cd "$(dirname "$0")"
source ./env.sh
export RUNTIME_AOT_BIN="${RUNTIME_AOT_BIN:-$DART_SDK/bin/dartaotruntime}"
[[ -x "$RUNTIME_AOT_BIN" ]] || { echo "missing $RUNTIME_AOT_BIN, run ./build.sh" >&2; exit 1; }
[[ -f "$RUST_HTTP_LIB" ]] || { echo "missing $RUST_HTTP_LIB, run ./build.sh" >&2; exit 1; }
exec ./runtime/target/release/runtime "$@"
