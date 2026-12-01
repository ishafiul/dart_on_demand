#!/usr/bin/env bash
# Build the runtime and compile every examples/<name> into apps/<name>.aot.
# Also fetches Dart and the prebuilt rust_http library into .cache/ when missing.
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

# `dart compile aot-snapshot` refuses packages with build hooks (rust_http has one),
# so run the two steps it runs itself: AOT kernel, then gen_snapshot.
# The hook isn't needed: the app loads the library from RUST_HTTP_LIB at run time.
aot() { # <package dir> <out.aot>
  local dill
  dill=$(mktemp "${TMPDIR:-/tmp}/runtime-aot.XXXXXX")
  (cd "$1" && "$DART" pub get >/dev/null &&
    "$DART_SDK/bin/dartaotruntime" "$DART_SDK/bin/snapshots/gen_kernel_aot.dart.snapshot" \
      --platform "$DART_SDK/lib/_internal/vm_platform_product.dill" \
      --aot --tfa -Ddart.vm.product=true \
      --packages .dart_tool/package_config.json -o "$dill" bin/server.dart)
  # dartaotruntime loads a Mach-O dylib on macOS (Dart 3.14 refuses an ELF there).
  if [[ "$(uname)" == Darwin ]]; then
    "$DART_SDK/bin/utils/gen_snapshot" --snapshot_kind=app-aot-macho-dylib --macho="$2" "$dill"
  else
    "$DART_SDK/bin/utils/gen_snapshot" --snapshot_kind=app-aot-elf --elf="$2" "$dill"
  fi
  rm -f "$dill"
}
mkdir -p apps
[[ "${BUILD_EXAMPLES:-1}" == 0 ]] || for dir in examples/*/; do
  name=$(basename "$dir")
  # Workspaces (serverpod_hello) and Dart Frog projects build with `dod build`.
  [[ -f "$dir/bin/server.dart" ]] || { echo "skipping $name (no bin/server.dart)"; continue; }
  echo "compiling $name -> apps/$name.aot"
  aot "$dir" "apps/$name.aot"
  # Its settings, e.g. listen = "port".
  if [[ -f "$dir/app.toml" ]]; then cp "$dir/app.toml" "apps/$name.toml"; fi
done

# rust_http's prebuilt library. `dart compile aot-snapshot` runs no build hooks,
# so take the release tag and SHA-256 from the rust_http version pub resolved.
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
