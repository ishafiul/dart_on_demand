#!/usr/bin/env bash
# Build the runtime and compile every examples/<name> into apps/<name>.aot
set -euo pipefail
cd "$(dirname "$0")"
(cd runtime && cargo build --release)
mkdir -p apps
for dir in examples/*/; do
  name=$(basename "$dir")
  (cd "$dir" && dart pub get >/dev/null && dart compile aot-snapshot bin/server.dart -o "../../apps/$name.aot")
done
ls -lh apps
