#!/usr/bin/env bash
# Build the runtime and compile every examples/<name> into apps/ (see below).
# Also fetches Dart and the prebuilt rust_http library into .cache/ when missing:
# the node's fallback for builds made before apps carried their own libraries.
# BUILD_EXAMPLES=0 skips the examples (install.sh: a server deploys with dod).
set -euo pipefail
cd "$(dirname "$0")"
source ./env.sh

if [[ ! -x "$DART" ]]; then
  [[ "$DART_SDK" == "$CACHE/dart-sdk" ]] || { echo "no dart in DART_SDK=$DART_SDK" >&2; exit 1; }
  echo "downloading Dart $DART_VERSION ($OS-$ARCH)"
  mkdir -p "$CACHE"
  curl -fsSL -o "$CACHE/sdk.zip" \
    "https://storage.googleapis.com/dart-archive/channels/stable/release/$DART_VERSION/sdk/dartsdk-$OS-$ARCH-release.zip"
  (cd "$CACHE" && unzip -q sdk.zip && rm sdk.zip)
fi
"$DART" --version

sha256() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }

cargo build --release --workspace   # target/release/runtime (the node), dod (the CLI) and api (the deploy service)

# Each example builds with `dod build`, as `dod deploy` builds it: the snapshot,
# and the native libraries its packages' build hooks make (rust_http, sqlite3).
# Without libraries it becomes apps/<name>.aot; with them, apps/<name>/ with
# the snapshot in bin/<name>.aot and the libraries in lib/, which the node runs
# as it runs deployed versions.
mkdir -p apps
[[ "${BUILD_EXAMPLES:-1}" == 0 ]] || for dir in examples/*/; do
  name=$(basename "$dir")
  # Workspaces (serverpod_hello) and Dart Frog projects build with `dod deploy`.
  [[ -f "$dir/bin/server.dart" ]] || { echo "skipping $name (no bin/server.dart)"; continue; }
  pkg=$(sed -n 's/^name:[[:space:]]*\([A-Za-z0-9_]*\).*/\1/p' "$dir/pubspec.yaml")
  out="$dir/.dart_tool/dod/$pkg"
  ./target/release/dod build "$dir" >/dev/null || { echo "dod build $dir failed" >&2; exit 1; }
  rm -rf "apps/$name" "apps/$name.aot"
  if [[ -d "$out/lib" ]]; then
    echo "compiling $name -> apps/$name/ (native libraries: $(ls "$out/lib" | tr '\n' ' '))"
    mkdir -p "apps/$name/bin"
    cp "$out/bin/$pkg.aot" "apps/$name/bin/$name.aot"
    cp -R "$out/lib" "apps/$name/lib"
  else
    echo "compiling $name -> apps/$name.aot"
    cp "$out/bin/$pkg.aot" "apps/$name.aot"
  fi
  # Its settings, e.g. listen = "port".
  if [[ -f "$dir/app.toml" ]]; then cp "$dir/app.toml" "apps/$name.toml"; fi
done

# rust_http's prebuilt library, for the node's RUST_HTTP_LIB: the fallback for
# snapshots that carry no libraries of their own (versions deployed before
# they did, and the benchmark's apps, which share one). Take the release tag
# and SHA-256 from the rust_http version pub resolved.
if [[ ! -f "$RUST_HTTP_LIB" || "$RUST_HTTP_LIB" == "$CACHE/lib/"* ]]; then
  (cd sdk && "$DART" pub get >/dev/null)
  pkg=$("$DART" run tool/rust_http_dir.dart sdk)
  manifest="$pkg/lib/src/native_build/prebuilt_manifest.dart"
  tag=$(sed -n "s/.*tag: '\([^']*\)'.*/\1/p" "$manifest")
  asset="$OS-$ARCH-librust_http.$LIB_EXT"
  sha=$(sed -n "s/.*'$asset': '\([0-9a-f]*\)'.*/\1/p" "$manifest")
  [[ -n "$tag" && -n "$sha" ]] || { echo "no prebuilt rust_http for $asset in $manifest" >&2; exit 1; }
  have=$( [[ -f "$RUST_HTTP_LIB" ]] && sha256 "$RUST_HTTP_LIB" || true)
  if [[ "$have" != "$sha" ]]; then
    echo "downloading rust_http library $tag/$asset"
    mkdir -p "$(dirname "$RUST_HTTP_LIB")"
    curl -fsSL -o "$RUST_HTTP_LIB.part" "https://github.com/ishafiul/dart_orpc/releases/download/$tag/$asset"
    got=$(sha256 "$RUST_HTTP_LIB.part")
    [[ "$got" == "$sha" ]] || { rm -f "$RUST_HTTP_LIB.part"; echo "SHA-256 mismatch for $asset" >&2; exit 1; }
    mv "$RUST_HTTP_LIB.part" "$RUST_HTTP_LIB"
  fi
fi
ls -lh apps "$RUST_HTTP_LIB"
